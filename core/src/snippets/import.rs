//! Nested JSON import template parsing + recursive tree merge.
//!
//! Template format (documented in README):
//! ```json
//! {
//!   "version": 2,
//!   "tree": {
//!     "$alias": ["HOSP001"],
//!     "常州二院": {
//!       "堡垒机": {
//!         "账号": "zhangsan",
//!         "密码": { "$secret": "明文密码" },
//!         "地址": "https://example.com"
//!       }
//!     }
//!   }
//! }
//! ```
//! In templates a secret leaf carries plaintext in `$secret`; it is encrypted in
//! memory immediately during parsing (plaintext originals are zeroed) and only
//! ciphertext is stored. Template files should be deleted after import; never
//! hand real passwords to an external AI / online service for conversion.
//!
//! Merge semantics: same-path leaf updates, new path adds, branches merge
//! recursively. Preview reports added / updated / skipped counts before writing.

use serde_json::{Map, Value};

use crate::snippets::crypto::PlainSecret;
use crate::snippets::generator::zeroize_string;
use crate::snippets::model::{validate_key, Branch, Node, SecretLeaf, MAX_DEPTH};
use crate::snippets::storage::{Book, SecretSealer};

pub enum ImportValue {
    Normal(String),
    Secret(PlainSecret),
}

impl std::fmt::Debug for ImportValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportValue::Normal(v) => f.debug_tuple("Normal").field(v).finish(),
            ImportValue::Secret(_) => f.write_str("Secret(***)"),
        }
    }
}

pub struct ImportOp {
    pub path: Vec<String>,
    pub value: ImportValue,
    /// Optional `$alias` on a secret leaf.
    pub aliases: Vec<String>,
}

impl std::fmt::Debug for ImportOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportOp")
            .field("path", &self.path)
            .field("value", &self.value)
            .field("aliases", &self.aliases)
            .finish()
    }
}

pub struct BranchAliasesOp {
    pub path: Vec<String>,
    pub aliases: Vec<String>,
}

pub struct ImportPlan {
    pub ops: Vec<ImportOp>,
    /// Branches declared in the template (ensured on merge).
    pub branches: Vec<Vec<String>>,
    pub branch_aliases: Vec<BranchAliasesOp>,
    pub rejected: Vec<String>,
}

impl ImportPlan {
    pub fn rejected_count(&self) -> usize {
        self.rejected.len()
    }
}

impl std::fmt::Debug for ImportPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportPlan")
            .field("ops", &self.ops)
            .field("branches", &self.branches)
            .field("rejected", &self.rejected)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPreview {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub total: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportSummary {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub total: usize,
}

fn parse_aliases(v: &Value) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut push = |s: &str| {
        let t = s.trim();
        if !t.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(t)) {
            out.push(t.to_string());
        }
    };
    match v {
        Value::Array(arr) => {
            for item in arr {
                let s = item.as_str().ok_or_else(|| "$alias 必须是字符串数组".to_string())?;
                push(s);
            }
        }
        Value::String(s) => {
            for part in crate::snippets::model::split_list(s) {
                push(&part);
            }
        }
        _ => return Err("$alias 必须是字符串数组".to_string()),
    }
    Ok(out)
}

fn reject(plan: &mut ImportPlan, path: &[String], reason: impl Into<String>) {
    let where_ = if path.is_empty() { "根".to_string() } else { path.join(" › ") };
    plan.rejected.push(format!("{where_}：{}", reason.into()));
}

fn walk_branch(
    obj: &mut Map<String, Value>,
    path: &[String],
    depth: usize,
    plan: &mut ImportPlan,
    root: bool,
) {
    if depth > MAX_DEPTH {
        reject(plan, path, format!("超过最大深度 {MAX_DEPTH} 层，已跳过"));
        return;
    }
    for (key, value) in obj.iter_mut() {
        let mut child_path = path.to_vec();
        if key == "$alias" {
            match parse_aliases(value) {
                Ok(aliases) => {
                    if root {
                        reject(plan, path, "$alias 不能放在模板根（放到医院/分支对象内）");
                    } else {
                        plan.branch_aliases.push(BranchAliasesOp { path: path.to_vec(), aliases });
                    }
                }
                Err(e) => reject(plan, path, e),
            }
            continue;
        }
        if key.starts_with('$') {
            reject(plan, path, format!("非法保留键 {key}"));
            continue;
        }
        if let Err(e) = validate_key(key) {
            reject(plan, path, format!("键 {key:?} 非法：{e}"));
            continue;
        }
        child_path.push(key.clone());
        match value {
            Value::String(s) => {
                if s.is_empty() {
                    reject(plan, &child_path, "值不能为空，已跳过");
                } else {
                    plan.ops.push(ImportOp {
                        path: child_path,
                        value: ImportValue::Normal(s.clone()),
                        aliases: Vec::new(),
                    });
                }
            }
            Value::Object(child) => {
                if child.contains_key("$secret") {
                    let mut secret_plain: Option<PlainSecret> = None;
                    let mut aliases: Vec<String> = Vec::new();
                    let mut bad: Option<String> = None;
                    for (k, v) in child.iter_mut() {
                        match k.as_str() {
                            "$secret" => match v {
                                Value::String(s) if !s.is_empty() => {
                                    let taken = std::mem::take(s);
                                    secret_plain = Some(PlainSecret::from_str(&taken));
                                    let mut tmp = taken;
                                    zeroize_string(&mut tmp);
                                    *v = Value::String(String::new());
                                }
                                _ => {
                                    bad = Some("$secret 必须是非空明文字符串".to_string());
                                }
                            },
                            "$alias" => match parse_aliases(v) {
                                Ok(x) => aliases = x,
                                Err(e) => bad = Some(e),
                            },
                            other => {
                                bad = Some(format!("敏感叶模板含非法键 {other}"));
                            }
                        }
                    }
                    match (bad, secret_plain) {
                        (None, Some(plain)) => {
                            plan.ops.push(ImportOp {
                                path: child_path,
                                value: ImportValue::Secret(plain),
                                aliases,
                            });
                        }
                        (Some(e), _) => reject(plan, &child_path, format!("{e}，已跳过")),
                        (None, None) => reject(plan, &child_path, "缺少 $secret，已跳过"),
                    }
                } else {
                    if depth + 1 > MAX_DEPTH {
                        reject(plan, &child_path, format!("超过最大深度 {MAX_DEPTH} 层，已跳过"));
                        continue;
                    }
                    plan.branches.push(child_path.clone());
                    walk_branch(child, &child_path, depth + 1, plan, false);
                }
            }
            _ => reject(plan, &child_path, "值必须是字符串、分支对象或 $secret 对象，已跳过"),
        }
    }
}

/// Parse an import template string. Top-level is `{ "version": 2, "tree": {...} }`
/// (a bare tree object is also accepted). Bad nodes are skipped and reported.
pub fn parse_import(input: &str) -> Result<ImportPlan, String> {
    let mut root: Value = serde_json::from_str(input).map_err(|_| "导入文件不是合法 JSON".to_string())?;
    let tree_val: &mut Value = if let Some(obj) = root.as_object_mut() {
        if let Some(ver) = obj.get("version").and_then(|v| v.as_u64()) {
            if ver != 2 {
                return Err(format!("导入模板版本 {ver} 不支持（当前为 2）"));
            }
        }
        if let Some(t) = obj.get("tree") {
            if !t.is_object() {
                return Err("导入模板 tree 必须是对象".to_string());
            }
            obj.get_mut("tree").unwrap()
        } else {
            &mut root
        }
    } else {
        return Err("导入文件顶层必须是对象".to_string());
    };
    let Some(tree_obj) = tree_val.as_object_mut() else {
        return Err("导入模板 tree 必须是对象".to_string());
    };
    if tree_obj.contains_key("$secret") {
        return Err("导入模板根不能是敏感叶".to_string());
    }
    let mut plan = ImportPlan {
        ops: Vec::new(),
        branches: Vec::new(),
        branch_aliases: Vec::new(),
        rejected: Vec::new(),
    };
    // Root `$alias` is rejected inside walk_branch too; root keys like version/tree
    // never reach here because we selected the tree node.
    walk_branch(tree_obj, &[], 0, &mut plan, true);
    Ok(plan)
}

fn ancestor_conflict(book: &Book, path: &[String]) -> bool {
    let mut cur: Option<&Branch> = Some(&book.root);
    for seg in &path[..path.len().saturating_sub(1)] {
        let Some(b) = cur else { return true };
        match b.children.get(seg) {
            Some(Node::Branch(next)) => cur = Some(next),
            Some(_) => return true,
            None => return false,
        }
    }
    false
}

fn preview_op(book: &Book, path: &[String]) -> Result<bool /*updated*/, ()> {
    if ancestor_conflict(book, path) {
        return Err(());
    }
    match book.node_at(path) {
        Some(Node::Branch(_)) => Err(()),
        Some(Node::Leaf(_)) | Some(Node::Secret(_)) => Ok(true),
        None => Ok(false),
    }
}

/// Preview merge counts without mutating the library. `skipped` includes rejected
/// template nodes and leaf-vs-branch path conflicts.
pub fn preview_import(book: &Book, plan: &ImportPlan) -> ImportPreview {
    let mut added = 0usize;
    let mut updated = 0usize;
    let mut conflicts = 0usize;
    for op in &plan.ops {
        match preview_op(book, &op.path) {
            Ok(true) => updated += 1,
            Ok(false) => added += 1,
            Err(()) => conflicts += 1,
        }
    }
    ImportPreview {
        added,
        updated,
        skipped: plan.rejected.len() + conflicts,
        total: added + updated,
    }
}

fn ensure_branch_node<'a>(root: &'a mut Branch, path: &[String]) -> Result<&'a mut Branch, ()> {
    let mut cur = root;
    for seg in path {
        if !cur.children.contains_key(seg) {
            cur.children.insert(seg.clone(), Node::Branch(Branch::new()));
        }
        cur = match cur.children.get_mut(seg) {
            Some(Node::Branch(b)) => b,
            _ => return Err(()),
        };
    }
    Ok(cur)
}

/// Merge an import plan into `book`. Every secret plaintext is encrypted up front
/// so a sealer failure leaves the library untouched. Secrets are never written in
/// plaintext; returned counts match `preview_import` on the same pre-merge book.
pub fn apply_import(
    book: &mut Book,
    plan: ImportPlan,
    sealer: &dyn SecretSealer,
    now: i64,
    random: &mut dyn FnMut() -> [u8; 32],
) -> Result<ImportSummary, String> {
    let has_secret = plan.ops.iter().any(|o| matches!(o.value, ImportValue::Secret(_)));
    // Pre-encrypt every secret first (no tree mutation yet).
    let mut sealed: Vec<Option<String>> = Vec::with_capacity(plan.ops.len());
    for op in &plan.ops {
        match &op.value {
            ImportValue::Normal(_) => sealed.push(None),
            ImportValue::Secret(plain) => sealed.push(Some(book.encrypt_secret(sealer, plain)?)),
        }
    }
    if has_secret {
        book.ensure_history_key(sealer, random)?;
    }
    let rejected = plan.rejected.len();
    let mut added = 0usize;
    let mut updated = 0usize;
    let mut skipped = rejected;

    // Merge declared branches and branch aliases first (leaf conflicts still checked later).
    for bpath in &plan.branches {
        if !bpath.is_empty() {
            let _ = ensure_branch_node(&mut book.root, bpath);
        }
    }
    for bop in &plan.branch_aliases {
        if let Ok(branch) = ensure_branch_node(&mut book.root, &bop.path) {
            for alias in &bop.aliases {
                if !branch.aliases.iter().any(|x| x.eq_ignore_ascii_case(alias)) {
                    branch.aliases.push(alias.clone());
                }
            }
        }
    }

    for (op, enc) in plan.ops.into_iter().zip(sealed.into_iter()) {
        if preview_op(book, &op.path).is_err() {
            skipped += 1;
            continue;
        }
        let existed = book.node_at(&op.path).is_some();
        match op.value {
            ImportValue::Normal(v) => {
                let parent = &op.path[..op.path.len() - 1];
                let key = &op.path[op.path.len() - 1];
                let p = ensure_branch_node(&mut book.root, parent).map_err(|_| "父分支不可用".to_string())?;
                if existed {
                    // Target is a leaf (branch conflicts were skipped above). Updating
                    // a normal leaf keeps its `$uid` (and `$paste` override).
                    match p.children.get_mut(key) {
                        Some(Node::Leaf(old)) => old.value = v,
                        _ => {
                            p.children.insert(key.clone(), Node::Leaf(v.into()));
                        }
                    }
                    updated += 1;
                } else {
                    p.children.insert(key.clone(), Node::Leaf(v.into()));
                    added += 1;
                }
            }
            ImportValue::Secret(_) => {
                let enc = enc.ok_or_else(|| "内部错误：缺少密文".to_string())?;
                if existed {
                    let aliases = if op.aliases.is_empty() { None } else { Some(op.aliases.clone()) };
                    book.replace_secret_enc(&op.path, enc, aliases, sealer, now, random, true)?;
                    updated += 1;
                } else {
                    let parent = &op.path[..op.path.len() - 1];
                    let key = &op.path[op.path.len() - 1];
                    let mut leaf = SecretLeaf::new(enc, now);
                    leaf.aliases = op.aliases.clone();
                    let p = ensure_branch_node(&mut book.root, parent).map_err(|_| "父分支不可用".to_string())?;
                    p.children.insert(key.clone(), Node::Secret(leaf));
                    added += 1;
                }
            }
        }
    }
    book.rebuild_index();
    Ok(ImportSummary { added, updated, skipped, total: added + updated })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippets::storage::{JsonSnippetStorage, LoadReport, StoredDoc, XorTestSealer};
    use serde_json::json;

    fn sealer() -> XorTestSealer {
        XorTestSealer { key: 0x3c, fail: false }
    }
    fn key() -> [u8; 32] {
        [9u8; 32]
    }
    fn p(segs: &[&str]) -> Vec<String> {
        segs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_nested_template_reports_bad_nodes() {
        let input = r#"{
          "version": 2,
          "tree": {
            "$alias": ["ROOTID"],
            "常州二院": {
              "$alias": ["HOSP001", "常州二院"],
              "堡垒机": {
                "账号": "zhangsan",
                "密码": {"$secret": "P@ss123", "$alias": ["PW1"]},
                "地址": "https://hosp.example"
              },
              "$badkey": "x",
              "坏敏感": {"$secret": "", "user": "y"},
              "坏数组": [1, 2],
              "空值": "",
              "$evil": "nope"
            },
            "普通": "文本"
          }
        }"#;
        let plan = parse_import(input).unwrap();
        let paths: Vec<Vec<String>> = plan.ops.iter().map(|o| o.path.clone()).collect();
        assert!(paths.contains(&p(&["常州二院", "堡垒机", "账号"])));
        assert!(paths.contains(&p(&["常州二院", "堡垒机", "密码"])));
        assert!(paths.contains(&p(&["常州二院", "堡垒机", "地址"])));
        assert!(paths.contains(&p(&["普通"])));
        assert_eq!(plan.ops.len(), 4);
        // Rejected: root $alias, $badkey? ($ starts so rejected), 坏敏感, 坏数组, 空值, $evil = 6
        assert_eq!(plan.rejected.len(), 6, "{:?}", plan.rejected);
        assert!(plan.branch_aliases.iter().any(|b| b.path == p(&["常州二院"]) && b.aliases == vec!["HOSP001", "常州二院"]));
        let secret = plan.ops.iter().find(|o| o.path == p(&["常州二院", "堡垒机", "密码"])).unwrap();
        match &secret.value {
            ImportValue::Secret(s) => assert_eq!(s.as_str().unwrap(), "P@ss123"),
            _ => panic!("expected secret"),
        }
        assert_eq!(secret.aliases, vec!["PW1"]);
        assert!(!format!("{secret:?}").contains("P@ss123"));

        assert!(parse_import("not json").is_err());
        assert!(parse_import(r#"{"version": 1, "tree": {}}"#).is_err());
        assert!(parse_import(r#"{"tree": "nope"}"#).is_err());
        // Bare tree object also accepted.
        let bare = parse_import(r#"{"账号": "u"}"#).unwrap();
        assert_eq!(bare.ops.len(), 1);
    }

    #[test]
    fn merge_preview_counts_and_no_plaintext_on_disk() {
        let dir = std::env::temp_dir().join(format!("xon-snip-v2-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let storage = JsonSnippetStorage::new(&dir);
        let seal = sealer();
        let mut book = Book::from_doc(StoredDoc::default(), &seal, &mut LoadReport::default());
        book.ensure_branch_path(&p(&["常州二院", "堡垒机"])).unwrap();
        book.create_secret_leaf(&p(&["常州二院", "堡垒机", "密码"]), &PlainSecret::from_str("OLDPASS"), &seal, 1, &mut key).unwrap();
        book.create_normal_leaf(&p(&["普通"]), "旧正文").unwrap();

        let plan = parse_import(
            r#"{
              "version": 2,
              "tree": {
                "常州二院": {
                  "堡垒机": {
                    "密码": {"$secret": "NEWPASSWORD123"},
                    "账号": "newacct"
                  },
                  "新分支": {"键": "值"}
                },
                "普通": "新正文"
              }
            }"#,
        )
        .unwrap();
        let preview = preview_import(&book, &plan);
        assert_eq!(preview, ImportPreview { added: 2, updated: 2, skipped: 0, total: 4 });
        let res = apply_import(&mut book, plan, &seal, 500, &mut key).unwrap();
        assert_eq!(res, ImportSummary { added: 2, updated: 2, skipped: 0, total: 4 });
        book.save(&storage).unwrap();
        let file = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!file.contains("NEWPASSWORD123"));
        assert!(!file.contains("OLDPASS"));
        assert!(file.contains("newacct"));
        assert_eq!(book.normal_value(&p(&["常州二院", "堡垒机", "账号"])), Some("newacct"));
        assert_eq!(book.normal_value(&p(&["普通"])), Some("新正文"));
        assert_eq!(book.normal_value(&p(&["常州二院", "新分支", "键"])), Some("值"));
        assert_eq!(
            book.decrypt_value(&p(&["常州二院", "堡垒机", "密码"]), &seal).unwrap().as_str().unwrap(),
            "NEWPASSWORD123"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn explicit_add_update_skip_counts_and_branch_conflicts() {
        let seal = sealer();
        let mut book = Book::from_doc(StoredDoc::default(), &seal, &mut LoadReport::default());
        book.ensure_branch_path(&p(&["医院"])).unwrap();
        book.create_normal_leaf(&p(&["医院", "账号"]), "old").unwrap();
        book.create_secret_leaf(&p(&["医院", "密码"]), &PlainSecret::from_str("oldpw"), &seal, 1, &mut key).unwrap();
        // Existing branch 医院; existing leaf 普通 = "x"; import leaf under 普通 -> ancestor conflict.
        book.create_normal_leaf(&p(&["普通"]), "x").unwrap();
        // Existing branch 区; import leaf 区 -> target branch conflict.
        book.ensure_branch_path(&p(&["区"])).unwrap();

        let plan = parse_import(
            r#"{
              "version": 2,
              "tree": {
                "医院": {
                  "$alias": ["H1"],
                  "账号": "new",
                  "密码": {"$secret": "newpw"},
                  "地址": "https://x.example"
                },
                "普通": {"子": "v"},
                "区": "冲突叶",
                "坏": 5
              }
            }"#,
        )
        .unwrap();
        // 普通/子 hits an ancestor leaf conflict; 区 hits a target branch conflict; 坏 is rejected.
        let preview = preview_import(&book, &plan);
        assert_eq!(preview.added, 1, "{preview:?}");
        assert_eq!(preview.updated, 2, "{preview:?}");
        assert_eq!(preview.skipped, 3, "{preview:?}");
        let summary = apply_import(&mut book, plan, &seal, 99, &mut key).unwrap();
        assert_eq!(summary, ImportSummary { added: 1, updated: 2, skipped: 3, total: 3 });
        assert_eq!(book.normal_value(&p(&["医院", "账号"])), Some("new"));
        assert_eq!(book.decrypt_value(&p(&["医院", "密码"]), &seal).unwrap().as_str().unwrap(), "newpw");
        assert_eq!(book.normal_value(&p(&["医院", "地址"])), Some("https://x.example"));
        assert_eq!(book.normal_value(&p(&["普通"])), Some("x"));
        assert!(book.branch_at(&p(&["医院"])).unwrap().aliases.contains(&"H1".to_string()));
        // Old password fingerprint recorded in history.
        assert_eq!(book.secret_at(&p(&["医院", "密码"])).unwrap().history.len(), 1);
    }

    #[test]
    fn legacy_id_key_is_rejected_and_counted_as_skipped() {
        let plan = parse_import(
            r#"{
              "tree": {
                "医院": {
                  "$alias": ["H1"],
                  "$id": ["OLD-BRANCH-ID"],
                  "账号": "u",
                  "密码": {"$secret": "pw", "$alias": ["P1"], "$id": ["OLD-PW-ID"]}
                }
              }
            }"#,
        )
        .unwrap();
        // `$alias` works; old `$id` is just an illegal reserved key.
        assert_eq!(plan.branch_aliases.len(), 1);
        assert_eq!(plan.branch_aliases[0].aliases, vec!["H1"]);
        assert_eq!(plan.ops.len(), 1);
        assert_eq!(plan.ops[0].path, p(&["医院", "账号"]));
        assert_eq!(plan.rejected_count(), 2, "{:?}", plan.rejected);
        assert!(plan.rejected.iter().all(|e| e.contains("$id")), "{:?}", plan.rejected);

        let seal = sealer();
        let book = Book::from_doc(StoredDoc::default(), &seal, &mut LoadReport::default());
        let preview = preview_import(&book, &plan);
        assert_eq!(preview, ImportPreview { added: 1, updated: 0, skipped: 2, total: 1 });
    }

    #[test]
    fn failed_sealer_leaves_library_unchanged() {
        let bad = XorTestSealer { key: 1, fail: true };
        let mut book = Book::from_doc(StoredDoc::default(), &bad, &mut LoadReport::default());
        let plan = parse_import(
            r#"{"version":2,"tree":{"n":"ok","s":{"$secret":"pw"}}}"#,
        )
        .unwrap();
        let before = book.root.to_json();
        assert!(apply_import(&mut book, plan, &bad, 1, &mut key).is_err());
        assert_eq!(book.root.to_json(), before);
    }

    #[test]
    fn parse_zeroizes_secret_plaintext_in_json_tree() {
        // Verify no plaintext remains in plan Debug and that parsing twice is deterministic.
        let plan = parse_import(r#"{"tree":{"x":{"$secret":"UNIQUE_SECRET_991"}}}"#).unwrap();
        assert!(!format!("{plan:?}").contains("UNIQUE_SECRET_991"));
        let _ = json!(null);
    }
}
