//! Import template parsing + merge. Format documented in README.
//!
//! Import files may contain plaintext passwords — they are only held in memory
//! (zeroized on drop), and the UI reminds the user to delete the file after
//! import. Never store an import copy inside the app.

use serde_json::Value;

use crate::snippets::crypto::PlainSecret;
use crate::snippets::model::{
    is_allowed_address, split_list, PasswordPolicy, Snippet, SnippetKind,
};
use crate::snippets::storage::{Book, SecretSealer};

pub struct ImportEntry {
    pub name: String,
    pub kind: SnippetKind,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub address: String,
    pub account: String,
    pub body: String,
    pub password: Option<PlainSecret>,
    pub policy: PasswordPolicy,
}

impl std::fmt::Debug for ImportEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportEntry")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("has_password", &self.password.is_some())
            .finish()
    }
}

pub struct ImportPlan {
    pub entries: Vec<ImportEntry>,
    pub rejected: Vec<String>,
}

impl ImportPlan {
    pub fn total(&self) -> usize {
        self.entries.len()
    }
    pub fn rejected_count(&self) -> usize {
        self.rejected.len()
    }
}

fn parse_string_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => split_list(s),
        Some(Value::Array(arr)) => {
            let mut out = Vec::new();
            for item in arr {
                if let Some(s) = item.as_str() {
                    for part in split_list(s) {
                        if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&part)) {
                            out.push(part);
                        }
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

fn parse_entry(item: &Value) -> Result<ImportEntry, String> {
    let obj = item.as_object().ok_or_else(|| "条目不是对象".to_string())?;
    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "缺少 name".to_string())?
        .to_string();
    let kind = match obj.get("kind").and_then(|v| v.as_str()) {
        None => SnippetKind::Normal,
        Some(s) => SnippetKind::parse(s).ok_or_else(|| "未知 kind".to_string())?,
    };
    let address = obj
        .get("address")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if !address.is_empty() && !is_allowed_address(&address) {
        return Err("地址协议不在白名单（仅 http/https）".to_string());
    }
    let mut aliases = parse_string_list(obj.get("aliases"));
    if let Some(id) = obj.get("id").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
        if !aliases.iter().any(|a| a.eq_ignore_ascii_case(id)) {
            aliases.insert(0, id.to_string());
        }
    }
    let tags = parse_string_list(obj.get("tags"));
    let account = obj.get("account").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let body = obj.get("body").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let password = obj
        .get("password")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(PlainSecret::from_str);
    let policy = match obj.get("policy") {
        Some(v) => serde_json::from_value::<PasswordPolicy>(v.clone()).unwrap_or_default(),
        None => PasswordPolicy::default(),
    };
    if kind == SnippetKind::Sensitive && !body.is_empty() {
        return Err("敏感条目不能带明文正文（请用 password 字段）".to_string());
    }
    Ok(ImportEntry {
        name,
        kind,
        aliases,
        tags,
        address,
        account,
        body: if kind == SnippetKind::Normal { body } else { String::new() },
        password,
        policy,
    })
}

/// Parse an import template. Top-level is `{ "version": 1, "snippets": [...] }`
/// (a bare array is also accepted). Bad entries are skipped and reported.
pub fn parse_import(input: &str) -> Result<ImportPlan, String> {
    let root: Value = serde_json::from_str(input).map_err(|_| "导入文件不是合法 JSON".to_string())?;
    let items: &Vec<Value> = match &root {
        Value::Array(a) => a,
        Value::Object(o) => o
            .get("snippets")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "导入文件缺少 snippets 数组".to_string())?,
        _ => return Err("导入文件格式不支持".to_string()),
    };
    let mut entries = Vec::new();
    let mut rejected = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match parse_entry(item) {
            Ok(e) => entries.push(e),
            Err(e) => rejected.push(format!("第 {} 条：{}", i + 1, e)),
        }
    }
    Ok(ImportPlan { entries, rejected })
}

pub fn preview_import(book: &Book, plan: &ImportPlan) -> (usize, usize) {
    let mut added = 0usize;
    let mut updated = 0usize;
    let mut seen: Vec<&str> = Vec::new();
    for e in &plan.entries {
        let existed = book.find_by_name(&e.name).is_some() || seen.iter().any(|n| *n == e.name);
        if existed {
            updated += 1;
        } else {
            added += 1;
        }
        seen.push(&e.name);
    }
    (added, updated)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSummary {
    pub total: usize,
    pub added: usize,
    pub updated: usize,
    pub rejected: usize,
}

/// Merge import entries by name: same name updates, new name adds. All
/// passwords are encrypted before any in-memory mutation, so a sealer failure
/// leaves the library untouched.
pub fn apply_import(
    book: &mut Book,
    plan: ImportPlan,
    sealer: &dyn SecretSealer,
    now: i64,
    random: &mut dyn FnMut() -> [u8; 32],
) -> Result<ImportSummary, String> {
    if plan.entries.iter().any(|e| e.password.is_some()) {
        book.ensure_history_key(sealer, random)?;
    }
    // Pre-encrypt every password so a DPAPI failure cannot leave partial state.
    let mut sealed: Vec<Option<String>> = Vec::with_capacity(plan.entries.len());
    for e in &plan.entries {
        match &e.password {
            Some(pw) => sealed.push(Some(book.encrypt_secret(sealer, pw)?)),
            None => sealed.push(None),
        }
    }
    let rejected = plan.rejected.len();
    let mut added = 0;
    let mut updated = 0;
    for (e, enc) in plan.entries.into_iter().zip(sealed.into_iter()) {
        if let Some(existing) = book.find_by_name(&e.name).map(|s| s.id.clone()) {
            // Update metadata first.
            {
                let s = book.find_mut(&existing).unwrap();
                s.kind = e.kind;
                s.aliases = e.aliases;
                s.tags = e.tags;
                s.address = e.address;
                s.account = e.account;
                s.policy = e.policy;
                if e.kind == SnippetKind::Normal {
                    s.body = e.body;
                    s.password_enc = None;
                    s.pending_enc = None;
                    s.pending_since = None;
                } else {
                    s.body.clear();
                }
                s.modified_at = now;
            }
            if let Some(enc) = enc {
                let s = book.find_mut(&existing).unwrap();
                s.password_enc = Some(enc);
                s.pending_enc = None;
                s.pending_since = None;
            }
            updated += 1;
        } else {
            let mut s = match e.kind {
                SnippetKind::Normal => Snippet::new_normal(&e.name, &e.body, now),
                SnippetKind::Sensitive => Snippet::new_sensitive(&e.name, &e.account, now),
            };
            s.aliases = e.aliases;
            s.tags = e.tags;
            s.address = e.address;
            s.account = e.account;
            s.policy = e.policy;
            s.password_enc = enc;
            book.entries.push(s);
            added += 1;
        }
    }
    Ok(ImportSummary {
        total: added + updated,
        added,
        updated,
        rejected,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippets::storage::{JsonSnippetStorage, LoadReport, StoredDoc, XorTestSealer};

    fn sealer() -> XorTestSealer {
        XorTestSealer { key: 0x3c, fail: false }
    }
    fn key() -> [u8; 32] {
        [9u8; 32]
    }

    #[test]
    fn parse_template_with_bad_entries_reported() {
        let input = r#"{
          "version": 1,
          "snippets": [
            {"name":"医院A","id":"hosp-a","aliases":["H1","SR001"],"kind":"sensitive","account":"u1","password":"p@ss123","address":"https://a.example","tags":["医院"],"policy":{"length":20}},
            {"name":"地址","kind":"normal","body":"hello world","tags":"常用,文本"},
            {"kind":"normal","body":"缺名"},
            {"name":"坏协议","kind":"sensitive","address":"file:///C:/Windows/calc.exe"},
            {"name":"坏类型","kind":"???"},
            "not object",
            {"name":"明文敏感","kind":"sensitive","body":"leak"}
          ]
        }"#;
        let plan = parse_import(input).unwrap();
        assert_eq!(plan.total(), 2);
        assert_eq!(plan.rejected_count(), 5);
        assert!(plan.rejected.iter().any(|r| r.contains("第 3 条")));
        let a = &plan.entries[0];
        assert_eq!(a.name, "医院A");
        assert_eq!(a.aliases, vec!["hosp-a", "H1", "SR001"]);
        assert_eq!(a.kind, SnippetKind::Sensitive);
        assert!(a.password.is_some());
        assert_eq!(a.policy.length, 20);
        let b = &plan.entries[1];
        assert_eq!(b.tags, vec!["常用", "文本"]);
        assert_eq!(b.body, "hello world");

        assert!(parse_import("not json").is_err());
        assert!(parse_import(r#"{"version":1}"#).is_err());
        let arr = parse_import(r#"[{"name":"直数组","kind":"normal","body":"x"}]"#).unwrap();
        assert_eq!(arr.total(), 1);
    }

    #[test]
    fn merge_updates_same_name_adds_new_and_never_writes_plaintext() {
        let dir = std::env::temp_dir().join(format!("xon-snip-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let storage = JsonSnippetStorage::new(&dir);
        let seal = sealer();
        let mut book = Book::from_doc(StoredDoc::default(), &seal, &mut LoadReport::default());
        let existing = Snippet::new_sensitive("医院A", "old", 1);
        let existing_id = existing.id.clone();
        book.entries.push(existing);

        let plan = parse_import(
            r#"{
              "snippets": [
                {"name":"医院A","aliases":["HOSP-A"],"kind":"sensitive","account":"newacct","password":"NEWPASSWORD123"},
                {"name":"新片段","kind":"normal","body":"新正文"},
                {"name":"坏地址","kind":"normal","body":"x","address":"javascript:alert(1)"}
              ]
            }"#,
        )
        .unwrap();
        assert_eq!(preview_import(&book, &plan), (1, 1));
        let summary = apply_import(&mut book, plan, &seal, 500, &mut key).unwrap();
        assert_eq!(summary, ImportSummary { total: 2, added: 1, updated: 1, rejected: 1 });
        assert_eq!(book.entries.len(), 2);
        let updated = book.find(&existing_id).unwrap();
        assert_eq!(updated.account, "newacct");
        assert_eq!(updated.modified_at, 500);
        assert_eq!(book.decrypt_password(&existing_id, &seal).unwrap().as_str().unwrap(), "NEWPASSWORD123");
        book.save(&storage).unwrap();
        let file = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!file.contains("NEWPASSWORD123"));
        assert!(file.contains("新正文")); // normal body is plaintext by design
        assert!(file.contains("\"aliases\"") && file.contains("HOSP-A"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_sealer_leaves_library_unchanged() {
        let bad = XorTestSealer { key: 1, fail: true };
        let mut book = Book::from_doc(StoredDoc::default(), &bad, &mut LoadReport::default());
        let plan = parse_import(
            r#"[{"name":"n","kind":"normal","body":"ok"},{"name":"s","kind":"sensitive","password":"pw"}]"#,
        )
        .unwrap();
        let before = book.entries.len();
        assert!(apply_import(&mut book, plan, &bad, 1, &mut key).is_err());
        assert_eq!(book.entries.len(), before);
    }
}
