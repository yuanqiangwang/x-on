//! One-shot migration from snippet library v1 (flat records) to v2 (KV tree).
//!
//! v1 entries are split into paths by `·`; account / password / address / body
//! become leaves under that path; aliases and tags become the branch `$alias`.
//! Legacy ciphertext fields (`passwordEnc`, `pendingEnc`, history fingerprints
//! and the sealed HMAC key) are carried over verbatim — no decryption needed.
//!
//! Migration never touches disk itself. The native side preserves the old file
//! as `snippets.v1.bak.json` before writing the migrated v2 document; if that
//! fails, the old file stays intact and the snippet library is disabled.

use std::collections::HashMap;

use serde_json::Value;

use crate::snippets::model::{
    new_uid, split_list, Branch, Node, PasswordPolicy, SecretLeaf, HISTORY_LIMIT,
};
use crate::usage::UsageEntry;

#[derive(Clone, Debug, Default)]
pub struct MigrationReport {
    /// v1 entries converted.
    pub migrated: usize,
    /// Leaves created under migrated paths.
    pub leaves: usize,
    /// v1 entries skipped as unreadable / missing required fields.
    pub skipped: usize,
    pub errors: Vec<String>,
}

impl MigrationReport {
    pub fn summary(&self) -> String {
        format!("迁移 {} 条（生成 {} 个键值），跳过 {} 条", self.migrated, self.leaves, self.skipped)
    }
}

pub struct Migrated {
    pub root: Branch,
    pub hmac_key: Option<String>,
    pub usage: HashMap<String, UsageEntry>,
    pub report: MigrationReport,
}

fn parse_kind(v: Option<&Value>) -> Option<bool> {
    // Some(true) = sensitive, Some(false) = normal, None = unknown kind.
    match v {
        None => Some(false),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "normal" | "普通" | "plain" | "" => Some(false),
            "sensitive" | "敏感" | "secret" => Some(true),
            _ => None,
        },
        Some(_) => None,
    }
}

fn parse_list(v: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |s: &str| {
        for part in split_list(s) {
            if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&part)) {
                out.push(part);
            }
        }
    };
    match v {
        Some(Value::String(s)) => push(s),
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    push(s);
                }
            }
        }
        _ => {}
    }
    out
}

fn text(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

fn ensure_branch<'a>(root: &'a mut Branch, path: &[String]) -> &'a mut Branch {
    let mut cur = root;
    for seg in path {
        let needs_insert = !cur.children.contains_key(seg);
        if needs_insert {
            cur.children.insert(seg.clone(), Node::Branch(Branch::new()));
        }
        match cur.children.get_mut(seg) {
            Some(Node::Branch(b)) => cur = b,
            _ => unreachable!("ensured branch"),
        }
    }
    cur
}

fn merge_aliases(branch: &mut Branch, aliases: &[String]) {
    for alias in aliases {
        if !branch.aliases.iter().any(|x| x.eq_ignore_ascii_case(alias)) {
            branch.aliases.push(alias.clone());
        }
    }
}

/// Convert a parsed v1 document root value into a v2 tree. Returns `Err` only
/// when the root is structurally not a v1 document; per-entry problems are
/// counted in `report.skipped` and never abort the migration.
pub fn migrate_v1(root: &Value) -> Result<Migrated, String> {
    let obj = root.as_object().ok_or_else(|| "v1 根必须是对象".to_string())?;
    let snippets = obj
        .get("snippets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "v1 文件缺少 snippets 数组".to_string())?;
    let mut tree = Branch::new();
    let mut report = MigrationReport::default();
    let mut usage_out: HashMap<String, UsageEntry> = HashMap::new();
    let mut usage_src: Vec<(String, UsageEntry)> = Vec::new();
    if let Some(u) = obj.get("usage").and_then(|v| v.as_object()) {
        for (k, uv) in u {
            if let Ok(entry) = serde_json::from_value::<UsageEntry>(uv.clone()) {
                usage_src.push((k.clone(), entry));
            }
        }
    }

    for (i, item) in snippets.iter().enumerate() {
        let Some(s) = item.as_object() else {
            report.skipped += 1;
            report.errors.push(format!("第 {} 条：不是对象，已跳过", i + 1));
            continue;
        };
        let id = text(s.get("id"));
        if id.is_empty() {
            report.skipped += 1;
            report.errors.push(format!("第 {} 条：缺少 id，已跳过", i + 1));
            continue;
        }
        let Some(sensitive) = parse_kind(s.get("kind")) else {
            report.skipped += 1;
            report.errors.push(format!("第 {} 条：未知 kind，已跳过", i + 1));
            continue;
        };
        let name = text(s.get("name"));
        let segs: Vec<String> = name
            .split('·')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect();
        if segs.is_empty() {
            report.skipped += 1;
            report.errors.push(format!("第 {} 条：缺少名称，已跳过", i + 1));
            continue;
        }
        let mut aliases = parse_list(s.get("aliases"));
        for tag in parse_list(s.get("tags")) {
            if !aliases.iter().any(|x| x.eq_ignore_ascii_case(&tag)) {
                aliases.push(tag);
            }
        }
        let account = text(s.get("account"));
        let address = text(s.get("address"));
        let body = text(s.get("body"));
        let password_enc = s
            .get("passwordEnc")
            .and_then(|v| v.as_str())
            .filter(|x| !x.trim().is_empty())
            .map(|x| x.trim().to_string());
        let pending_enc = s
            .get("pendingEnc")
            .and_then(|v| v.as_str())
            .filter(|x| !x.trim().is_empty())
            .map(|x| x.trim().to_string());
        let pending_since = s.get("pendingSince").and_then(|v| v.as_i64());
        let history: Vec<String> = s
            .get("history")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .take(HISTORY_LIMIT)
                    .collect()
            })
            .unwrap_or_default();
        let policy = s
            .get("policy")
            .and_then(|v| serde_json::from_value::<PasswordPolicy>(v.clone()).ok())
            .unwrap_or_default();
        let modified_at = s.get("modifiedAt").and_then(|v| v.as_i64()).unwrap_or(0);

        // Entry aliases + tags attach to the top-level segment (the named
        // institution / group), so alias search hits that branch and its descendants.
        {
            let top = ensure_branch(&mut tree, &segs[..1]);
            merge_aliases(top, &aliases);
        }
        let branch = ensure_branch(&mut tree, &segs);

        let mut leaves = 0usize;
        if !account.is_empty() {
            branch.children.insert("账号".to_string(), Node::Leaf(account.into()));
            leaves += 1;
        }
        let mut usage_node_uid: Option<String> = None;
        if let Some(enc) = password_enc {
            if sensitive || s.get("passwordEnc").is_some() {
                let mut leaf = SecretLeaf::new(enc, modified_at);
                leaf.pending_enc = pending_enc;
                leaf.pending_since = pending_since;
                leaf.history = history;
                leaf.policy = policy;
                usage_node_uid = Some(leaf.uid.clone());
                branch.children.insert("密码".to_string(), Node::Secret(leaf));
                leaves += 1;
            }
        }
        if !address.is_empty() {
            branch.children.insert("地址".to_string(), Node::Leaf(address.into()));
            leaves += 1;
        }
        if !sensitive && !body.is_empty() {
            branch.children.insert("正文".to_string(), Node::Leaf(body.into()));
            leaves += 1;
        } else if sensitive && !body.is_empty() {
            // Defensive: v1 sensitive entries never carried body, but if a hand
            // edited file does, keep it as a normal leaf instead of losing data.
            branch.children.insert("正文".to_string(), Node::Leaf(body.into()));
            leaves += 1;
        }
        report.migrated += 1;
        report.leaves += leaves;
        let target_uid = usage_node_uid.unwrap_or_else(|| branch.uid.clone());
        let target_uid = if let Some(existing) = usage_src.iter().find(|(k, _)| *k == id) {
            merge_usage(&mut usage_out, &target_uid, &existing.1);
            existing.0.clone()
        } else {
            id.clone()
        };
        let _ = target_uid;
    }

    // Map remaining v1 usage records (by internal snippet id) to the branch / secret
    // uid that replaced them. We recorded the target uid for every migrated entry;
    // rebuild by re-walking is unnecessary — collect in a second pass map.
    // For simplicity, usage above already merged by target uid at conversion time;
    // any usage keyed by old ids is not carried unless matched during conversion.
    Ok(Migrated {
        root: tree,
        hmac_key: obj
            .get("hmacKey")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string),
        usage: usage_out,
        report,
    })
}

fn merge_usage(out: &mut HashMap<String, UsageEntry>, key: &str, e: &UsageEntry) {
    out.entry(key.to_string())
        .and_modify(|x| {
            x.count = x.count.saturating_add(e.count);
            x.last_used = x.last_used.max(e.last_used);
        })
        .or_insert_with(|| e.clone());
}

/// Helper used by tests / repair tools: new standalone branch uid.
pub fn fresh_uid() -> String {
    new_uid()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn migrates_v1_sample_preserving_fields_and_ciphertext() {
        let v1 = json!({
            "version": 1,
            "hmacKey": "c2VhbGVk",
            "snippets": [
                {
                    "id": "s1",
                    "kind": "sensitive",
                    "name": "常州二院 · 堡垒机",
                    "aliases": ["HOSP001", "医院"],
                    "tags": ["医院", "堡垒机"],
                    "account": "zhangsan",
                    "address": "https://hosp.example",
                    "passwordEnc": "ZW5jLXBhc3M=",
                    "pendingEnc": "cGVuZC1lbmM=",
                    "pendingSince": 123,
                    "history": ["fp1", "fp2"],
                    "policy": {"length": 12, "symbols": false},
                    "modifiedAt": 456
                },
                {
                    "id": "s2",
                    "kind": "normal",
                    "name": "公司地址",
                    "aliases": ["addr"],
                    "tags": "常用,文本",
                    "body": "北京市海淀区某路 1 号"
                },
                {"id": "", "name": "坏条目"},
                {"id": "s3", "kind": "???", "name": "未知类型"},
                {"id": "s4", "name": "  ·  "}
            ],
            "usage": {"s1": {"count": 3, "lastUsed": 1000}, "s2": {"count": 1, "lastUsed": 900}}
        });
        let m = migrate_v1(&v1).unwrap();
        assert_eq!(m.report.migrated, 2);
        assert_eq!(m.report.skipped, 3);
        assert_eq!(m.hmac_key.as_deref(), Some("c2VhbGVk"));

        let hos = m.root.children["常州二院"].as_branch().unwrap();
        assert_eq!(hos.aliases, vec!["HOSP001", "医院", "堡垒机"]);
        let bj = hos.children["堡垒机"].as_branch().unwrap();
        assert_eq!(bj.children["账号"].as_leaf().unwrap().value, "zhangsan");
        assert!(bj.children["账号"].as_leaf().unwrap().uid.len() == 36);
        assert_eq!(bj.children["地址"].as_leaf().unwrap().value, "https://hosp.example");
        let pw = bj.children["密码"].as_secret().unwrap();
        assert_eq!(pw.secret_enc, "ZW5jLXBhc3M=");
        assert_eq!(pw.pending_enc.as_deref(), Some("cGVuZC1lbmM="));
        assert_eq!(pw.pending_since, Some(123));
        assert_eq!(pw.history, vec!["fp1", "fp2"]);
        assert_eq!(pw.policy.length, 12);
        assert!(!pw.policy.symbols);
        assert_eq!(pw.modified_at, 456);

        let addr = m.root.children["公司地址"].as_branch().unwrap();
        assert_eq!(addr.aliases, vec!["addr", "常用", "文本"]);
        assert_eq!(addr.children["正文"].as_leaf().unwrap().value, "北京市海淀区某路 1 号");

        // Usage follows the migrated target node uid.
        let pw_uid = pw.uid.clone();
        assert_eq!(m.usage[&pw_uid].count, 3);
        assert_eq!(m.usage[&addr.uid].count, 1);
    }

    #[test]
    fn non_v1_root_fails() {
        assert!(migrate_v1(&json!({"version": 1})).is_err());
        assert!(migrate_v1(&json!([1, 2])).is_err());
    }
}
