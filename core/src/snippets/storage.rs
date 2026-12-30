//! Snippet persistence v2: single `snippets.json` containing the KV tree, the
//! DPAPI-sealed per-library HMAC key (history fingerprints) and usage records.
//! Atomic write + `.bak`; tolerant per-node parsing; one-shot v1 migration that
//! preserves the old file as `snippets.v1.bak.json`.
//!
//! The storage layer depends on `SecretSealer` (DPAPI in the native layer) and
//! never touches Win32 itself. Only secret leaf payloads / pending candidates /
//! history fingerprints / the sealed key are ciphertext; tree structure, keys
//! and normal leaf values are plaintext by design.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};

use crate::snippets::crypto::{hmac_fingerprint, zeroize_bytes, PlainSecret};
use crate::snippets::generator::{generate_unique_password, RngSource};
use crate::snippets::migrate::{migrate_v1, MigrationReport};
use crate::snippets::model::{
    new_uid, parse_root, validate_key, Branch, Leaf, Node, ParseReport, PasswordPolicy,
    SecretLeaf, HISTORY_LIMIT, MAX_DEPTH, SNIPPETS_FILE, SNIPPET_FILE_VERSION, V1_BACKUP_FILE,
};
use crate::snippets::search::SnippetIndex;
use crate::usage::UsageEntry;

pub trait SecretSealer {
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, String>;
    fn unseal(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String>;
}

#[derive(Clone, Debug)]
pub struct StoredDoc {
    pub version: u32,
    pub hmac_key: Option<String>,
    pub root: Branch,
    pub usage: HashMap<String, UsageEntry>,
}

impl Default for StoredDoc {
    fn default() -> Self {
        Self { version: SNIPPET_FILE_VERSION, hmac_key: None, root: Branch::new(), usage: HashMap::new() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LoadReport {
    /// `snippets.json` did not exist. Startup treats this as an empty library;
    /// an explicit manual reload treats it as a failure so old data is kept.
    pub missing: bool,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub key_error: Option<String>,
    pub fatal: Option<String>,
    pub unsupported: Option<String>,
    pub migrated_v1: bool,
    pub migration_failed: bool,
    pub migration: Option<MigrationReport>,
}

impl LoadReport {
    pub fn has_problems(&self) -> bool {
        self.skipped > 0
            || self.key_error.is_some()
            || self.fatal.is_some()
            || self.unsupported.is_some()
            || self.migration_failed
    }
}

/// Result of an explicit manual reload (`reload_library`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReloadOutcome {
    /// Library disabled: nothing was read and the slot is untouched.
    Disabled,
    /// New data parsed and replaced the slot; counts describe the new book.
    Reloaded { top_level: usize, total: usize, skipped: usize },
    /// File missing / unparsable / unsupported: slot keeps the old data.
    Failed { reason: String, had_old: bool },
}

/// Manually reload the snippet library from storage without a file watcher.
/// On any load-level failure the existing book (if any) is left untouched.
pub fn reload_library(
    enabled: bool,
    slot: &mut Option<Book>,
    storage: &dyn SnippetStorage,
    sealer: &dyn SecretSealer,
) -> ReloadOutcome {
    if !enabled {
        return ReloadOutcome::Disabled;
    }
    let had_old = slot.is_some();
    let (doc, mut report) = storage.load();
    let reason = if report.missing {
        Some("snippets.json 不存在".to_string())
    } else if report.migration_failed {
        Some(report.fatal.clone().unwrap_or_else(|| "v1 迁移失败".to_string()))
    } else if report.migrated_v1 {
        Some("检测到 v1 旧格式，请重启 xon 完成迁移".to_string())
    } else if let Some(u) = &report.unsupported {
        Some(u.clone())
    } else {
        report.fatal.clone()
    };
    if let Some(reason) = reason {
        return ReloadOutcome::Failed { reason, had_old };
    }
    let book = Book::from_doc(doc, sealer, &mut report);
    let top_level = book.root.children.len();
    let total = book.index.entries.len();
    let skipped = report.skipped;
    *slot = Some(book);
    ReloadOutcome::Reloaded { top_level, total, skipped }
}

pub trait SnippetStorage {
    /// Load the stored document. Never panics on corrupt data; issues are
    /// reported in `LoadReport` while valid nodes are still returned.
    fn load(&self) -> (StoredDoc, LoadReport);
    fn save(&self, doc: &StoredDoc) -> Result<(), String>;
}

pub struct JsonSnippetStorage {
    path: PathBuf,
}

impl JsonSnippetStorage {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join(SNIPPETS_FILE) }
    }
    pub fn from_path(path: PathBuf) -> Self {
        Self { path }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn v1_backup_path(&self) -> PathBuf {
        self.path
            .parent()
            .map(|p| p.join(V1_BACKUP_FILE))
            .unwrap_or_else(|| PathBuf::from(V1_BACKUP_FILE))
    }

    fn write_doc(&self, doc: &StoredDoc) -> Result<(), String> {
        let dir = self.path.parent().ok_or_else(|| "无效的 snippets.json 路径".to_string())?;
        std::fs::create_dir_all(dir).map_err(|_| "无法创建配置目录".to_string())?;
        let mut usage: Vec<(&String, &UsageEntry)> =
            doc.usage.iter().filter(|(k, _)| !k.starts_with("p:")).collect();
        usage.sort_by(|a, b| a.0.cmp(b.0));
        let mut usage_map = serde_json::Map::new();
        for (k, v) in usage {
            usage_map.insert(k.clone(), serde_json::to_value(v).unwrap_or(Value::Null));
        }
        let root = json!({
            "version": SNIPPET_FILE_VERSION.max(doc.version),
            "hmacKey": doc.hmac_key,
            "root": doc.root.to_json(),
            "usage": usage_map,
        });
        let text = serde_json::to_string_pretty(&root).map_err(|_| "无法序列化 snippets.json".to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp).map_err(|_| "无法写入临时片段文件".to_string())?;
            f.write_all(text.as_bytes()).map_err(|_| "无法写入临时片段文件".to_string())?;
            let _ = f.sync_all();
        }
        if self.path.exists() {
            let bak = self.path.with_extension("json.bak");
            let _ = std::fs::copy(&self.path, bak);
        }
        std::fs::rename(&tmp, &self.path).map_err(|_| "无法替换 snippets.json".to_string())?;
        Ok(())
    }

    /// After a v1 document was converted in memory: preserve the exact old file
    /// as `snippets.v1.bak.json` FIRST (write + verify), then atomically write v2.
    /// Any failure leaves the original `snippets.json` untouched.
    pub fn save_after_v1_migration(&self, doc: &StoredDoc) -> Result<(), String> {
        let old = std::fs::read(&self.path).map_err(|_| "无法读取 v1 原文件，迁移中止".to_string())?;
        let bak = self.v1_backup_path();
        let tmp = bak.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp).map_err(|_| "无法写入 v1 备份文件，迁移中止".to_string())?;
            f.write_all(&old).map_err(|_| "无法写入 v1 备份文件，迁移中止".to_string())?;
            let _ = f.sync_all();
        }
        if std::fs::rename(&tmp, &bak).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err("无法保留旧文件 snippets.v1.bak.json，迁移中止".to_string());
        }
        let verify = std::fs::read(&bak).map_err(|_| "v1 备份校验失败，迁移中止".to_string())?;
        if verify != old {
            return Err("v1 备份校验不一致，迁移中止".to_string());
        }
        self.write_doc(doc)
    }
}

impl SnippetStorage for JsonSnippetStorage {
    fn load(&self) -> (StoredDoc, LoadReport) {
        let mut report = LoadReport::default();
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                report.missing = true;
                return (StoredDoc::default(), report)
            }
            Err(_) => {
                report.fatal = Some("无法读取 snippets.json".to_string());
                return (StoredDoc::default(), report);
            }
        };
        let root: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                report.fatal = Some(format!(
                    "snippets.json 格式损坏（第 {} 行第 {} 列）：{e}",
                    e.line(),
                    e.column()
                ));
                return (StoredDoc::default(), report);
            }
        };
        let version = root.get("version").and_then(|v| v.as_u64()).map(|v| v as u32);
        let looks_v1 = version == Some(1)
            || (root.get("snippets").is_some() && root.get("root").is_none() && version != Some(2));
        if looks_v1 {
            return match migrate_v1(&root) {
                Ok(m) => {
                    let mut doc = StoredDoc {
                        version: SNIPPET_FILE_VERSION,
                        hmac_key: m.hmac_key,
                        root: m.root,
                        usage: m.usage,
                    };
                    // Ensure migrated root has metadata uid; Branch::new did.
                    let _ = &mut doc;
                    report.migrated_v1 = true;
                    report.skipped = m.report.skipped;
                    report.errors = m.report.errors.clone();
                    report.migration = Some(m.report);
                    (doc, report)
                }
                Err(e) => {
                    report.migration_failed = true;
                    report.fatal = Some(format!("v1 迁移失败：{e}"));
                    (StoredDoc::default(), report)
                }
            };
        }
        if let Some(v) = version {
            if v > SNIPPET_FILE_VERSION {
                report.unsupported = Some(format!("snippets.json 版本 {v} 高于支持的版本 {SNIPPET_FILE_VERSION}，已禁用片段库"));
                return (StoredDoc::default(), report);
            }
        }
        let Some(root_value) = root.get("root") else {
            report.fatal = Some("snippets.json 缺少 root，已按空库处理".to_string());
            return (StoredDoc::default(), report);
        };
        let mut parse = ParseReport::default();
        let tree = match parse_root(root_value, &mut parse) {
            Ok(b) => b,
            Err(e) => {
                report.fatal = Some(format!("snippets.json 根节点损坏：{e}"));
                return (StoredDoc::default(), report);
            }
        };
        report.skipped = parse.skipped;
        report.errors = parse.errors;
        let mut usage = HashMap::new();
        if let Some(u) = root.get("usage").and_then(|v| v.as_object()) {
            for (k, uv) in u {
                // Legacy path-keyed usage (`p:<path>`) is discarded, never migrated.
                if k.starts_with("p:") {
                    continue;
                }
                if let Ok(entry) = serde_json::from_value::<UsageEntry>(uv.clone()) {
                    usage.insert(k.clone(), entry);
                }
            }
        }
        let doc = StoredDoc {
            version: SNIPPET_FILE_VERSION,
            hmac_key: root
                .get("hmacKey")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            root: tree,
            usage,
        };
        (doc, report)
    }

    fn save(&self, doc: &StoredDoc) -> Result<(), String> {
        self.write_doc(doc)
    }
}

pub struct Book {
    pub root: Branch,
    pub usage: HashMap<String, UsageEntry>,
    pub index: SnippetIndex,
    hmac_key: Option<[u8; 32]>,
    hmac_key_sealed: Option<String>,
}

impl std::fmt::Debug for Book {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Book")
            .field("root", &self.root)
            .field("usage", &self.usage)
            .field("has_key", &self.hmac_key.is_some())
            .finish()
    }
}

impl Drop for Book {
    fn drop(&mut self) {
        if let Some(k) = self.hmac_key.as_mut() {
            zeroize_bytes(k);
        }
    }
}

fn node_at_ref<'a>(branch: &'a Branch, path: &[String]) -> Option<&'a Node> {
    let (key, rest) = path.split_last()?;
    let mut cur = branch;
    for seg in rest {
        match cur.children.get(seg)? {
            Node::Branch(b) => cur = b,
            _ => return None,
        }
    }
    cur.children.get(key)
}

fn node_at_mut<'a>(branch: &'a mut Branch, path: &[String]) -> Option<&'a mut Node> {
    let (key, rest) = path.split_last()?;
    let mut cur = branch;
    for seg in rest {
        match cur.children.get_mut(seg)? {
            Node::Branch(b) => cur = b,
            _ => return None,
        }
    }
    cur.children.get_mut(key)
}

fn branch_at_ref<'a>(root: &'a Branch, path: &[String]) -> Option<&'a Branch> {
    let mut cur = root;
    for seg in path {
        match cur.children.get(seg)? {
            Node::Branch(b) => cur = b,
            _ => return None,
        }
    }
    Some(cur)
}

fn ensure_branch_in<'a>(cur: &'a mut Branch, path: &[String]) -> Result<&'a mut Branch, String> {
    let mut cur = cur;
    for seg in path {
        validate_key(seg)?;
        if !cur.children.contains_key(seg) {
            cur.children.insert(seg.clone(), Node::Branch(Branch::new()));
        }
        match cur.children.get_mut(seg) {
            Some(Node::Branch(b)) => cur = b,
            _ => return Err(format!("路径 {seg} 不是分支")),
        }
    }
    Ok(cur)
}

fn collect_usage_uids(node: &Node, out: &mut Vec<String>) {
    if let Some(uid) = node.uid() {
        out.push(uid.to_string());
    }
    if let Node::Branch(b) = node {
        for child in b.children.values() {
            collect_usage_uids(child, out);
        }
    }
}

fn count_pending(node: &Node) -> usize {
    match node {
        Node::Secret(s) => s.pending_enc.is_some() as usize,
        Node::Branch(b) => b.children.values().map(count_pending).sum(),
        Node::Leaf(_) => 0,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteInfo {
    pub removed_sensitive: usize,
    pub removed_nodes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeafKind {
    Normal,
    Secret,
}

impl Book {
    pub fn from_doc(doc: StoredDoc, sealer: &dyn SecretSealer, report: &mut LoadReport) -> Self {
        let mut key = None;
        if let Some(sealed_b64) = &doc.hmac_key {
            match B64.decode(sealed_b64) {
                Ok(ct) => match sealer.unseal(&ct) {
                    Ok(mut plain) => {
                        if plain.len() == 32 {
                            let mut arr = [0u8; 32];
                            arr.copy_from_slice(&plain);
                            key = Some(arr);
                        } else {
                            report.key_error = Some("历史密钥长度异常（DPAPI 解密失败）".to_string());
                        }
                        zeroize_bytes(&mut plain);
                    }
                    Err(_) => {
                        report.key_error = Some("历史密钥不可用（DPAPI 解密失败）".to_string());
                    }
                },
                Err(_) => {
                    report.key_error = Some("历史密钥格式损坏".to_string());
                }
            }
        }
        let index = SnippetIndex::build(&doc.root);
        Self {
            root: doc.root,
            usage: doc.usage,
            index,
            hmac_key: key,
            hmac_key_sealed: doc.hmac_key,
        }
    }

    pub fn load(storage: &dyn SnippetStorage, sealer: &dyn SecretSealer) -> (Self, LoadReport) {
        let (doc, mut report) = storage.load();
        let book = Self::from_doc(doc, sealer, &mut report);
        (book, report)
    }

    pub fn to_doc(&self) -> StoredDoc {
        StoredDoc {
            version: SNIPPET_FILE_VERSION,
            hmac_key: self.hmac_key_sealed.clone(),
            root: self.root.clone(),
            usage: self.usage.clone(),
        }
    }

    pub fn save(&self, storage: &dyn SnippetStorage) -> Result<(), String> {
        storage.save(&self.to_doc())
    }

    pub fn rebuild_index(&mut self) {
        self.index = SnippetIndex::build(&self.root);
    }

    pub fn has_history_key(&self) -> bool {
        self.hmac_key.is_some()
    }

    /// Create + store the per-library random history key (sealed through
    /// `sealer`). Never silently overwrites an undecryptable existing key.
    pub fn ensure_history_key(
        &mut self,
        sealer: &dyn SecretSealer,
        random: &mut dyn FnMut() -> [u8; 32],
    ) -> Result<(), String> {
        if self.hmac_key.is_some() {
            return Ok(());
        }
        if self.hmac_key_sealed.is_some() {
            return Err("历史密钥不可用（DPAPI 解密失败）".to_string());
        }
        let key = random();
        let sealed = sealer.seal(&key).map_err(|_| "DPAPI 加密失败".to_string())?;
        self.hmac_key_sealed = Some(B64.encode(&sealed));
        self.hmac_key = Some(key);
        Ok(())
    }

    pub fn encrypt_secret(&self, sealer: &dyn SecretSealer, plain: &PlainSecret) -> Result<String, String> {
        let sealed = sealer.seal(plain.as_bytes()).map_err(|_| "DPAPI 加密失败".to_string())?;
        Ok(B64.encode(sealed))
    }

    pub fn decrypt_secret(&self, sealer: &dyn SecretSealer, enc: &str) -> Result<PlainSecret, String> {
        let sealed = B64.decode(enc).map_err(|_| "密文格式损坏".to_string())?;
        let plain = sealer.unseal(&sealed).map_err(|_| "DPAPI 解密失败".to_string())?;
        Ok(PlainSecret::new(plain))
    }

    pub fn branch_at(&self, path: &[String]) -> Option<&Branch> {
        branch_at_ref(&self.root, path)
    }

    pub fn node_at(&self, path: &[String]) -> Option<&Node> {
        node_at_ref(&self.root, path)
    }

    pub fn normal_value(&self, path: &[String]) -> Option<&str> {
        match node_at_ref(&self.root, path)? {
            Node::Leaf(l) => Some(l.value.as_str()),
            _ => None,
        }
    }

    pub fn secret_at(&self, path: &[String]) -> Option<&SecretLeaf> {
        match node_at_ref(&self.root, path)? {
            Node::Secret(s) => Some(s),
            _ => None,
        }
    }

    pub fn pending_count(&self) -> usize {
        self.root.children.values().map(count_pending).sum()
    }

    /// Create a new normal leaf at `path` (parent must be a branch; all
    /// ancestors must already exist as branches).
    pub fn create_normal_leaf(&mut self, path: &[String], value: &str) -> Result<(), String> {
        self.validate_new_leaf(path)?;
        let (parent, key) = path.split_at(path.len() - 1);
        let key = &key[0];
        let p = self.parent_branch_mut(parent)?;
        p.children.insert(key.clone(), Node::Leaf(Leaf::new(value)));
        self.rebuild_index();
        Ok(())
    }

    /// Create a new secret leaf at `path`, encrypting before any mutation.
    pub fn create_secret_leaf(
        &mut self,
        path: &[String],
        plain: &PlainSecret,
        sealer: &dyn SecretSealer,
        now: i64,
        random: &mut dyn FnMut() -> [u8; 32],
    ) -> Result<(), String> {
        self.validate_new_leaf(path)?;
        let enc = self.encrypt_secret(sealer, plain)?;
        self.ensure_history_key(sealer, random)?;
        let (parent, key) = path.split_at(path.len() - 1);
        let leaf = SecretLeaf::new(enc, now);
        let p = self.parent_branch_mut(parent)?;
        p.children.insert(key[0].clone(), Node::Secret(leaf));
        self.rebuild_index();
        Ok(())
    }

    fn validate_new_leaf(&self, path: &[String]) -> Result<(), String> {
        if path.is_empty() {
            return Err("路径不能为空".to_string());
        }
        if path.len() > MAX_DEPTH {
            return Err(format!("超过最大深度 {MAX_DEPTH} 层"));
        }
        for seg in path {
            validate_key(seg)?;
        }
        let (parent, key) = path.split_at(path.len() - 1);
        let p = self
            .branch_at(parent)
            .ok_or_else(|| "父分支不存在".to_string())?;
        if p.children.contains_key(&key[0]) {
            return Err("同一层已存在同名键".to_string());
        }
        Ok(())
    }

    fn parent_branch_mut(&mut self, parent: &[String]) -> Result<&mut Branch, String> {
        let mut cur = &mut self.root;
        for seg in parent {
            cur = match cur.children.get_mut(seg) {
                Some(Node::Branch(b)) => b,
                _ => return Err("父分支不存在".to_string()),
            };
        }
        Ok(cur)
    }

    /// Create missing intermediate branches for `path` (used by import/tests).
    pub fn ensure_branch_path(&mut self, path: &[String]) -> Result<&mut Branch, String> {
        if path.len() > MAX_DEPTH {
            return Err(format!("超过最大深度 {MAX_DEPTH} 层"));
        }
        ensure_branch_in(&mut self.root, path)
    }

    /// Update a normal leaf's value. Secret leaves are rejected here.
    pub fn set_normal_value(&mut self, path: &[String], value: &str) -> Result<(), String> {
        let node = node_at_mut(&mut self.root, path).ok_or_else(|| "键不存在".to_string())?;
        match node {
            Node::Leaf(l) => {
                l.value = value.to_string();
            }
            _ => return Err("目标不是普通叶".to_string()),
        }
        self.rebuild_index();
        Ok(())
    }

    /// Replace a secret leaf's secret with new plaintext. Records the replaced
    /// password's fingerprint in history, clears any pending candidate, updates
    /// `$modifiedAt` (when `touch_modified`).
    pub fn replace_secret(
        &mut self,
        path: &[String],
        plain: &PlainSecret,
        sealer: &dyn SecretSealer,
        now: i64,
        random: &mut dyn FnMut() -> [u8; 32],
    ) -> Result<(), String> {
        if !matches!(node_at_ref(&self.root, path), Some(Node::Secret(_))) {
            return Err("只有敏感叶可以设置敏感值".to_string());
        }
        // Encrypt first so a sealer failure never leaves partial state.
        let enc = self.encrypt_secret(sealer, plain)?;
        self.ensure_history_key(sealer, random)?;
        let old = self.decrypt_secret_at(path, sealer).ok();
        let node = node_at_mut(&mut self.root, path).unwrap();
        if let Node::Secret(s) = node {
            s.secret_enc = enc;
            s.pending_enc = None;
            s.pending_since = None;
            s.modified_at = now;
        }
        if let Some(old) = old {
            self.record_fingerprint(path, &old);
        }
        self.rebuild_index();
        Ok(())
    }

    /// Replace a secret leaf value from pre-computed ciphertext (import path);
    /// optionally update its `$alias`. Records old fingerprint when decryptable.
    pub fn replace_secret_enc(
        &mut self,
        path: &[String],
        enc: String,
        aliases: Option<Vec<String>>,
        sealer: &dyn SecretSealer,
        now: i64,
        random: &mut dyn FnMut() -> [u8; 32],
        touch_modified: bool,
    ) -> Result<(), String> {
        if !matches!(node_at_ref(&self.root, path), Some(Node::Secret(_))) {
            return Err("只有敏感叶可以设置敏感值".to_string());
        }
        self.ensure_history_key(sealer, random)?;
        let old = self.decrypt_secret_at(path, sealer).ok();
        let node = node_at_mut(&mut self.root, path).unwrap();
        if let Node::Secret(s) = node {
            s.secret_enc = enc;
            s.pending_enc = None;
            s.pending_since = None;
            if let Some(aliases) = aliases {
                s.aliases = aliases;
            }
            if touch_modified {
                s.modified_at = now;
            }
        }
        if let Some(old) = old {
            self.record_fingerprint(path, &old);
        }
        self.rebuild_index();
        Ok(())
    }

    /// Insert an arbitrary prebuilt node at `path` (import / migration helpers).
    pub fn insert_node(&mut self, path: &[String], node: Node) -> Result<(), String> {
        self.validate_new_leaf(path)?;
        let (parent, key) = path.split_at(path.len() - 1);
        let p = self.parent_branch_mut(parent)?;
        p.children.insert(key[0].clone(), node);
        self.rebuild_index();
        Ok(())
    }

    /// Rename a child key in place (uid and usage stay attached).
    pub fn rename_child(&mut self, parent: &[String], old: &str, new: &str) -> Result<(), String> {
        validate_key(new)?;
        if old == new {
            return Ok(());
        }
        let p = self.parent_branch_mut(parent)?;
        if !p.children.contains_key(old) {
            return Err("键不存在".to_string());
        }
        if p.children.contains_key(new) {
            return Err("同一层已存在同名键".to_string());
        }
        let node = p.children.remove(old).unwrap();
        p.children.insert(new.to_string(), node);
        // Usage is keyed by the node's `$uid`, which stays attached across renames.
        self.rebuild_index();
        Ok(())
    }

    /// Delete a node and its subtree; removes orphan usage entries.
    pub fn delete_node(&mut self, path: &[String]) -> Result<DeleteInfo, String> {
        if path.is_empty() {
            return Err("不能删除根".to_string());
        }
        let (parent, key) = path.split_at(path.len() - 1);
        let p = self.parent_branch_mut(parent)?;
        let removed = p.children.remove(&key[0]).ok_or_else(|| "键不存在".to_string())?;
        let mut keys = Vec::new();
        collect_usage_uids(&removed, &mut keys);
        for k in keys {
            self.usage.remove(&k);
        }
        let info = DeleteInfo {
            removed_sensitive: if removed.has_secret_in_subtree() { 1 } else { 0 },
            removed_nodes: 1 + removed.descendant_count(),
        };
        self.rebuild_index();
        Ok(info)
    }

    fn record_fingerprint(&mut self, path: &[String], pw: &PlainSecret) {
        let Some(key) = self.hmac_key else { return };
        let fp = hmac_fingerprint(&key, pw.as_bytes());
        if let Some(Node::Secret(s)) = node_at_mut(&mut self.root, path) {
            if s.history.iter().any(|h| h == &fp) {
                s.history.retain(|h| h != &fp);
            }
            s.history.push(fp);
            if s.history.len() > HISTORY_LIMIT {
                let drop_n = s.history.len() - HISTORY_LIMIT;
                s.history.drain(0..drop_n);
            }
        }
    }

    fn decrypt_secret_at(&self, path: &[String], sealer: &dyn SecretSealer) -> Result<PlainSecret, String> {
        let s = self.secret_at(path).ok_or_else(|| "敏感叶不存在".to_string())?;
        self.decrypt_secret(sealer, &s.secret_enc)
    }

    pub fn decrypt_value(&self, path: &[String], sealer: &dyn SecretSealer) -> Result<PlainSecret, String> {
        self.decrypt_secret_at(path, sealer)
    }

    pub fn decrypt_pending(&self, path: &[String], sealer: &dyn SecretSealer) -> Result<PlainSecret, String> {
        let s = self.secret_at(path).ok_or_else(|| "敏感叶不存在".to_string())?;
        let enc = s.pending_enc.as_deref().ok_or_else(|| "没有待确认密码".to_string())?;
        self.decrypt_secret(sealer, enc)
    }

    /// Two-phase change, phase 1: persist the generated candidate encrypted as
    /// pending. Existing secret, history and modified time are untouched.
    pub fn begin_pending(
        &mut self,
        path: &[String],
        plain: &PlainSecret,
        sealer: &dyn SecretSealer,
        now: i64,
        random: &mut dyn FnMut() -> [u8; 32],
    ) -> Result<(), String> {
        if !matches!(node_at_ref(&self.root, path), Some(Node::Secret(_))) {
            return Err("只有敏感叶可以设置待确认密码".to_string());
        }
        self.ensure_history_key(sealer, random)?;
        let enc = self.encrypt_secret(sealer, plain)?;
        if let Some(Node::Secret(s)) = node_at_mut(&mut self.root, path) {
            s.pending_enc = Some(enc);
            s.pending_since = Some(now);
        }
        self.rebuild_index();
        Ok(())
    }

    /// Two-phase change, phase 2 (confirm): move pending to current, record the
    /// old secret's HMAC fingerprint, update `$modifiedAt`.
    pub fn confirm_pending(
        &mut self,
        path: &[String],
        sealer: &dyn SecretSealer,
        now: i64,
        random: &mut dyn FnMut() -> [u8; 32],
    ) -> Result<(), String> {
        if !self.secret_at(path).is_some_and(|s| s.pending_enc.is_some()) {
            return Err("没有待确认密码".to_string());
        }
        let _pending = self.decrypt_pending(path, sealer)?;
        self.ensure_history_key(sealer, random)?;
        let old = self.decrypt_secret_at(path, sealer).ok();
        if let Some(Node::Secret(s)) = node_at_mut(&mut self.root, path) {
            let enc = s.pending_enc.take();
            s.pending_since = None;
            if let Some(enc) = enc {
                s.secret_enc = enc;
            }
            s.modified_at = now;
        }
        if let Some(old) = old {
            self.record_fingerprint(path, &old);
        }
        self.rebuild_index();
        Ok(())
    }

    /// Abandon a pending candidate. Existing secret and modified time stay intact.
    pub fn cancel_pending(&mut self, path: &[String]) -> bool {
        let Some(Node::Secret(s)) = node_at_mut(&mut self.root, path) else { return false };
        let had = s.pending_enc.is_some();
        s.pending_enc = None;
        s.pending_since = None;
        if had {
            self.rebuild_index();
        }
        had
    }

    pub fn avoid_fingerprints(&self, path: &[String], sealer: &dyn SecretSealer) -> Vec<String> {
        let Some(key) = self.hmac_key.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        if let Some(s) = self.secret_at(path) {
            out.extend(s.history.iter().cloned());
            if let Ok(cur) = self.decrypt_secret_at(path, sealer) {
                out.push(hmac_fingerprint(key, cur.as_bytes()));
            }
        }
        out
    }

    pub fn generate_for<R: RngSource + ?Sized>(
        &self,
        path: &[String],
        policy: &PasswordPolicy,
        sealer: &dyn SecretSealer,
        rng: &mut R,
    ) -> Result<(PlainSecret, String), String> {
        let key = self.hmac_key.as_ref().ok_or_else(|| "历史密钥不可用".to_string())?;
        let avoid = self.avoid_fingerprints(path, sealer);
        generate_unique_password(&policy.normalized(), rng, key, &avoid)
    }

    /// Record a use against the node's stable `$uid` (all node kinds carry one).
    /// Persist the password-generation policy attached to a secret leaf.
    pub fn set_secret_policy(&mut self, path: &[String], policy: &PasswordPolicy) -> Result<(), String> {
        let Some(Node::Secret(s)) = node_at_mut(&mut self.root, path) else {
            return Err("敏感叶不存在".to_string());
        };
        s.policy = policy.normalized();
        Ok(())
    }

    pub fn record_use(&mut self, path: &[String], now: i64) {
        let Some(node) = node_at_ref(&self.root, path) else { return };
        let Some(key) = node.uid().map(str::to_string) else { return };
        let e = self.usage.entry(key).or_insert(UsageEntry { count: 0, last_used: now });
        e.count = e.count.saturating_add(1);
        e.last_used = now;
    }

    pub fn set_branch_aliases(&mut self, path: &[String], aliases: &[String]) -> Result<(), String> {
        let mut cur = &mut self.root;
        for seg in path {
            cur = match cur.children.get_mut(seg) {
                Some(Node::Branch(b)) => b,
                _ => return Err("分支不存在".to_string()),
            };
        }
        let mut out = Vec::new();
        for alias in aliases {
            let t = alias.trim();
            if !t.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(t)) {
                out.push(t.to_string());
            }
        }
        cur.aliases = out;
        self.rebuild_index();
        Ok(())
    }

    /// Merge/append branch aliases (migration helper).
    pub fn merge_branch_aliases(&mut self, path: &[String], aliases: &[String]) -> Result<(), String> {
        let mut cur = &mut self.root;
        for seg in path {
            cur = match cur.children.get_mut(seg) {
                Some(Node::Branch(b)) => b,
                _ => return Err("分支不存在".to_string()),
            };
        }
        for alias in aliases {
            let t = alias.trim();
            if !t.is_empty() && !cur.aliases.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                cur.aliases.push(t.to_string());
            }
        }
        self.rebuild_index();
        Ok(())
    }

    pub fn make_secret_leaf(enc: String, now: i64, aliases: Vec<String>) -> SecretLeaf {
        let mut s = SecretLeaf::new(enc, now);
        s.aliases = aliases;
        s
    }

    pub fn fresh_branch() -> Branch {
        let mut b = Branch::new();
        b.uid = new_uid();
        b
    }
}

/// In-memory sealer used only by core tests (never in the native binary).
#[cfg(test)]
pub struct XorTestSealer {
    pub key: u8,
    pub fail: bool,
}

#[cfg(test)]
impl SecretSealer for XorTestSealer {
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        if self.fail {
            return Err("simulated seal failure".into());
        }
        let mut out = Vec::with_capacity(plaintext.len() + 1);
        out.push(0xA5);
        out.extend(plaintext.iter().map(|b| b ^ self.key));
        Ok(out)
    }
    fn unseal(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        if self.fail {
            return Err("simulated unseal failure".into());
        }
        if ciphertext.first() != Some(&0xA5) {
            return Err("bad header".into());
        }
        Ok(ciphertext[1..].iter().map(|b| b ^ self.key).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippets::crypto::to_hex;
    use crate::snippets::generator::RngSource;
    use serde_json::json;

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("xon-snip-v2-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn fixed_key() -> [u8; 32] {
        [0x42u8; 32]
    }

    fn p(segs: &[&str]) -> Vec<String> {
        segs.iter().map(|s| s.to_string()).collect()
    }

    struct SeqRng(u64);
    impl RngSource for SeqRng {
        fn fill_bytes(&mut self, buf: &mut [u8]) -> Result<(), String> {
            for b in buf.iter_mut() {
                self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *b = (self.0 >> 33) as u8;
            }
            Ok(())
        }
    }

    #[test]
    fn secret_never_written_in_plaintext_and_bak_kept() {
        let dir = temp_dir("plaintext");
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorTestSealer { key: 0x5a, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        book.ensure_branch_path(&p(&["常州二院", "堡垒机"])).unwrap();
        book.set_branch_aliases(&p(&["常州二院"]), &["HOSP001".into()]).unwrap();
        book.create_normal_leaf(&p(&["常州二院", "堡垒机", "账号"]), "zhangsan").unwrap();
        book.create_secret_leaf(
            &p(&["常州二院", "堡垒机", "密码"]),
            &PlainSecret::from_str("P@ssw0rd-SECRET-123"),
            &sealer,
            1000,
            &mut fixed_key,
        )
        .unwrap();
        book.save(&storage).unwrap();

        let text = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!text.contains("P@ssw0rd-SECRET-123"), "plaintext leaked: {text}");
        assert!(!text.contains("SECRET"));
        assert!(text.contains("\"$secret\""));
        assert!(text.contains("常州二院")); // structure/keys plaintext documented
        assert!(text.contains("zhangsan")); // normal leaf plaintext documented
        assert!(text.contains("\"$uid\""));
        assert!(!text.contains(&to_hex(&[0x42u8; 32])));

        book.record_use(&p(&["常州二院", "堡垒机", "密码"]), 2000);
        book.save(&storage).unwrap();
        let bak = dir.join("snippets.json.bak");
        assert!(bak.exists());
        let bak_text = std::fs::read_to_string(&bak).unwrap();
        assert!(!bak_text.contains("P@ssw0rd-SECRET-123"));

        let (loaded, report) = Book::load(&storage, &sealer);
        assert!(!report.has_problems(), "{report:?}");
        let dec = loaded.decrypt_value(&p(&["常州二院", "堡垒机", "密码"]), &sealer).unwrap();
        assert_eq!(dec.as_str().unwrap(), "P@ssw0rd-SECRET-123");
        assert!(!format!("{loaded:?}").contains("P@ssw0rd"));
        assert!(!format!("{:?}", loaded.node_at(&p(&["常州二院", "堡垒机", "密码"]))).contains("ZW5j"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_lifecycle_and_recovery() {
        let dir = temp_dir("pending");
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorTestSealer { key: 0x33, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        let key_path = p(&["银行", "密码"]);
        book.ensure_branch_path(&p(&["银行"])).unwrap();
        book.create_secret_leaf(&key_path, &PlainSecret::from_str("old-pass"), &sealer, 500, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();

        let pending = PlainSecret::from_str("new-pass");
        book.begin_pending(&key_path, &pending, &sealer, 600, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();
        assert_eq!(book.decrypt_value(&key_path, &sealer).unwrap().as_str().unwrap(), "old-pass");
        assert_eq!(book.secret_at(&key_path).unwrap().modified_at, 500);
        let text = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!text.contains("new-pass"));

        let (mut book, report) = Book::load(&storage, &sealer);
        assert!(!report.has_problems());
        assert!(book.secret_at(&key_path).unwrap().pending_enc.is_some());
        assert_eq!(book.pending_count(), 1);
        assert_eq!(book.decrypt_pending(&key_path, &sealer).unwrap().as_str().unwrap(), "new-pass");

        assert!(book.cancel_pending(&key_path));
        book.save(&storage).unwrap();
        let (mut book, _) = Book::load(&storage, &sealer);
        assert!(!book.secret_at(&key_path).unwrap().pending_enc.is_some());
        assert_eq!(book.secret_at(&key_path).unwrap().modified_at, 500);
        assert_eq!(book.decrypt_value(&key_path, &sealer).unwrap().as_str().unwrap(), "old-pass");

        book.begin_pending(&key_path, &PlainSecret::from_str("new-pass-2"), &sealer, 700, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();
        let (mut book, _) = Book::load(&storage, &sealer);
        book.confirm_pending(&key_path, &sealer, 900, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();
        let (book, _) = Book::load(&storage, &sealer);
        assert_eq!(book.decrypt_value(&key_path, &sealer).unwrap().as_str().unwrap(), "new-pass-2");
        assert_eq!(book.secret_at(&key_path).unwrap().modified_at, 900);
        assert!(book.secret_at(&key_path).unwrap().pending_enc.is_none());
        let hist = &book.secret_at(&key_path).unwrap().history;
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0], hmac_fingerprint(&[0x42u8; 32], b"old-pass"));
        let file = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!file.contains("old-pass"));
        assert!(!file.contains("new-pass-2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_nodes_are_skipped_without_losing_tree() {
        let dir = temp_dir("corrupt");
        let path = dir.join("snippets.json");
        let content = json!({
            "version": 2,
            "root": {
                "$uid": "root",
                "好分支": {
                    "$uid": "good",
                    "账号": "ok",
                    "$bad": "skip",
                    "坏值": 123,
                    "坏敏感": {"$secret": 5}
                },
                "直接敏感": {"$secret": "ZW5j", "$uid": "sec", "$modifiedAt": 9}
            },
            "usage": {
                "sec": {"count": 2, "lastUsed": 10},
                "bad": {"nope": 1},
                "p:好分支\u{1f}账号": {"count": 5, "lastUsed": 7}
            }
        });
        std::fs::write(&path, serde_json::to_string_pretty(&content).unwrap()).unwrap();
        let storage = JsonSnippetStorage::from_path(path.clone());
        let sealer = XorTestSealer { key: 1, fail: false };
        let (book, report) = Book::load(&storage, &sealer);
        assert_eq!(report.skipped, 3, "{report:?}");
        assert_eq!(report.errors.len(), 3);
        let good = book.branch_at(&p(&["好分支"])).unwrap();
        assert_eq!(good.children.len(), 1);
        assert!(book.secret_at(&p(&["直接敏感"])).is_some());
        assert_eq!(book.usage.get("sec").unwrap().count, 2);
        assert_eq!(book.usage.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dpapi_failure_degrades_secret_but_keeps_normal() {
        let dir = temp_dir("dpapi");
        let storage = JsonSnippetStorage::new(&dir);
        let good = XorTestSealer { key: 0x11, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &good, &mut LoadReport::default());
        book.ensure_branch_path(&p(&["普通"])).unwrap();
        book.create_normal_leaf(&p(&["普通", "正文"]), "正文内容").unwrap();
        let sec = p(&["VIP", "密码"]);
        book.ensure_branch_path(&p(&["VIP"])).unwrap();
        book.create_secret_leaf(&sec, &PlainSecret::from_str("top-secret"), &good, 10, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();

        let bad = XorTestSealer { key: 0x99, fail: true };
        let (book, report) = Book::load(&storage, &bad);
        assert!(report.key_error.is_some());
        assert_eq!(book.normal_value(&p(&["普通", "正文"])), Some("正文内容"));
        let err = book.decrypt_value(&sec, &bad).unwrap_err();
        assert!(err.contains("DPAPI") && !err.contains("top-secret"));
        let mut book = book;
        assert!(book.replace_secret(&sec, &PlainSecret::from_str("x"), &bad, 20, &mut fixed_key).is_err());
        let text = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!text.contains("top-secret"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generator_avoids_recent_history() {
        let sealer = XorTestSealer { key: 0x22, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        let path = p(&["x", "密码"]);
        book.ensure_branch_path(&p(&["x"])).unwrap();
        book.create_secret_leaf(&path, &PlainSecret::from_str("old"), &sealer, 1, &mut fixed_key).unwrap();
        let (pw, _fp) = book
            .generate_for(&path, &PasswordPolicy { length: 16, ..Default::default() }, &sealer, &mut SeqRng(7))
            .unwrap();
        assert_eq!(pw.as_str().unwrap().chars().count(), 16);
        let avoid = book.avoid_fingerprints(&path, &sealer);
        assert!(!avoid.contains(&hmac_fingerprint(&[0x42u8; 32], pw.as_bytes())));
        assert!(avoid.contains(&hmac_fingerprint(&[0x42u8; 32], b"old")));
    }

    #[test]
    fn normal_leaf_usage_is_by_uid_and_survives_rename() {
        let sealer = XorTestSealer { key: 1, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        book.ensure_branch_path(&p(&["A", "B"])).unwrap();
        book.create_normal_leaf(&p(&["A", "B", "k1"]), "v").unwrap();
        book.create_secret_leaf(&p(&["A", "B", "k2"]), &PlainSecret::from_str("pw"), &sealer, 1, &mut fixed_key).unwrap();
        let leaf_uid = book.node_at(&p(&["A", "B", "k1"])).unwrap().uid().unwrap().to_string();
        assert!(!leaf_uid.is_empty());
        assert_eq!(leaf_uid.len(), 36);
        book.record_use(&p(&["A", "B", "k1"]), 10);
        assert!(book.usage.contains_key(&leaf_uid));
        assert_eq!(book.usage.len(), 1);
        assert!(book.usage.keys().all(|k| !k.starts_with("p:") && k.len() == 36));
        book.rename_child(&p(&["A", "B"]), "k1", "renamed").unwrap();
        assert!(book.normal_value(&p(&["A", "B", "renamed"])).is_some());
        assert_eq!(book.node_at(&p(&["A", "B", "renamed"])).unwrap().uid(), Some(leaf_uid.as_str()));
        // Rename keeps the same uid, so usage/frecency is not lost.
        assert!(book.usage.contains_key(&leaf_uid));
        assert_eq!(book.usage[&leaf_uid].count, 1);
        // Reserved / duplicate key validation.
        assert!(book.rename_child(&p(&["A", "B"]), "renamed", "$bad").is_err());
        assert!(book.rename_child(&p(&["A", "B"]), "renamed", "k2").is_err());
        // Deleting branch removes nested usage too.
        let sec_path = p(&["A", "B", "k2"]);
        book.record_use(&sec_path, 11);
        let sec_uid = book.secret_at(&sec_path).unwrap().uid.clone();
        assert!(book.usage.contains_key(&sec_uid));
        let info = book.delete_node(&p(&["A"])).unwrap();
        assert_eq!(info.removed_nodes, 4); // A, B, renamed, k2
        assert_eq!(info.removed_sensitive, 1);
        assert!(book.node_at(&p(&["A"])).is_none());
        assert!(!book.usage.contains_key(&sec_uid));
        assert!(!book.usage.contains_key(&leaf_uid));
        assert!(book.index.get(&p(&["A"])).is_none());
    }

    #[test]
    fn legacy_nodes_get_uid_on_load_saved_back_and_path_usage_dropped() {
        let dir = temp_dir("legacy-uid");
        let path = dir.join("snippets.json");
        let content = json!({
            "version": 2,
            "root": {
                "分支": {
                    "旧普通叶": "legacy-value",
                    "带覆盖": {"$value": "obj-value", "$paste": "replace"},
                    "密码": {"$secret": "ZW5j", "$modifiedAt": 1},
                    "子分支": {}
                }
            },
            "usage": {
                "p:分支\u{1f}旧普通叶": {"count": 9, "lastUsed": 7}
            }
        });
        std::fs::write(&path, serde_json::to_string_pretty(&content).unwrap()).unwrap();
        let storage = JsonSnippetStorage::from_path(path.clone());
        let sealer = XorTestSealer { key: 0x5a, fail: false };
        let (book, report) = Book::load(&storage, &sealer);
        assert!(!report.has_problems(), "{:?}", report.errors);
        // Legacy path-keyed usage is dropped without migration.
        assert!(book.usage.is_empty(), "{:?}", book.usage);
        let root_uid = book.root.uid.clone();
        let branch_uid = book.branch_at(&p(&["分支"])).unwrap().uid.clone();
        let leaf_uid = book.node_at(&p(&["分支", "旧普通叶"])).unwrap().uid().unwrap().to_string();
        let covered_uid = book.node_at(&p(&["分支", "带覆盖"])).unwrap().uid().unwrap().to_string();
        let secret_uid = book.secret_at(&p(&["分支", "密码"])).unwrap().uid.clone();
        let sub_uid = book.branch_at(&p(&["分支", "子分支"])).unwrap().uid.clone();
        let uids = [root_uid.as_str(), branch_uid.as_str(), leaf_uid.as_str(), covered_uid.as_str(), secret_uid.as_str(), sub_uid.as_str()];
        assert!(uids.iter().all(|u| u.len() == 36));
        let unique: std::collections::HashSet<&str> = uids.into_iter().collect();
        assert_eq!(unique.len(), uids.len(), "generated uids must be unique");

        book.save(&storage).unwrap();
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let b = &saved["root"]["分支"];
        assert_eq!(saved["root"]["$uid"], root_uid);
        assert_eq!(b["$uid"], branch_uid);
        assert_eq!(b["旧普通叶"]["$uid"], leaf_uid);
        assert_eq!(b["旧普通叶"]["$value"], "legacy-value");
        assert_eq!(b["带覆盖"]["$uid"], covered_uid);
        assert_eq!(b["带覆盖"]["$value"], "obj-value");
        assert!(b["带覆盖"].get("$paste").is_none(), "legacy $paste must be dropped on save");
        assert_eq!(b["密码"]["$uid"], secret_uid);
        assert_eq!(b["子分支"]["$uid"], sub_uid);
        assert!(saved["usage"].as_object().unwrap().is_empty());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("p:"));

        // Reload keeps the written uids stable.
        let (book2, _) = Book::load(&storage, &sealer);
        assert_eq!(book2.root.uid, root_uid);
        assert_eq!(book2.node_at(&p(&["分支", "旧普通叶"])).unwrap().uid(), Some(leaf_uid.as_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v1_file_migrates_and_old_file_preserved() {
        let dir = temp_dir("v1");
        let storage = JsonSnippetStorage::new(&dir);
        let v1 = json!({
            "version": 1,
            "snippets": [
                {
                    "id": "s1",
                    "kind": "sensitive",
                    "name": "常州二院 · 堡垒机",
                    "aliases": ["HOSP001"],
                    "tags": ["医院"],
                    "account": "zhangsan",
                    "address": "https://hosp.example",
                    "passwordEnc": "ZW5j",
                    "pendingEnc": "cGVuZA==",
                    "pendingSince": 5,
                    "history": ["fp"],
                    "policy": {"length": 20},
                    "modifiedAt": 6
                },
                {"id": "s2", "kind": "normal", "name": "公司地址", "body": "北京市"}
            ],
            "usage": {"s1": {"count": 4, "lastUsed": 100}}
        });
        let v1_text = serde_json::to_string_pretty(&v1).unwrap();
        std::fs::write(storage.path(), &v1_text).unwrap();
        let sealer = XorTestSealer { key: 7, fail: false };
        let (book, report) = Book::load(&storage, &sealer);
        assert!(report.migrated_v1);
        assert_eq!(report.migration.as_ref().unwrap().migrated, 2);
        assert!(report.migration_failed == false);
        assert_eq!(book.normal_value(&p(&["公司地址", "正文"])), Some("北京市"));
        assert_eq!(book.secret_at(&p(&["常州二院", "堡垒机", "密码"])).unwrap().pending_enc.as_deref(), Some("cGVuZA=="));
        assert_eq!(book.pending_count(), 1);

        // Before saving, old file is untouched.
        assert_eq!(std::fs::read_to_string(storage.path()).unwrap(), v1_text);

        storage.save_after_v1_migration(&book.to_doc()).unwrap();
        let backup = dir.join("snippets.v1.bak.json");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), v1_text);
        let v2_text = std::fs::read_to_string(storage.path()).unwrap();
        let v2: Value = serde_json::from_str(&v2_text).unwrap();
        assert_eq!(v2["version"], 2);
        assert!(v2["root"]["常州二院"]["堡垒机"]["密码"]["$secret"].is_string());
        // Reloading v2 is stable and no longer reports migration.
        let (_, report2) = Book::load(&storage, &sealer);
        assert!(!report2.migrated_v1);
        assert!(!report2.has_problems());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_backup_failure_leaves_original_file_intact() {
        let dir = temp_dir("v1fail");
        let storage = JsonSnippetStorage::new(&dir);
        let v1_text = r#"{"version":1,"snippets":[{"id":"s1","name":"A","body":"x"}]}"#;
        std::fs::write(storage.path(), v1_text).unwrap();
        // Make the backup target path a non-empty directory so rename fails.
        let bak = dir.join("snippets.v1.bak.json");
        std::fs::create_dir_all(bak.join("blocker")).unwrap();
        let sealer = XorTestSealer { key: 1, fail: false };
        let (book, report) = Book::load(&storage, &sealer);
        assert!(report.migrated_v1);
        let res = storage.save_after_v1_migration(&book.to_doc());
        assert!(res.is_err());
        assert_eq!(std::fs::read_to_string(storage.path()).unwrap(), v1_text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn future_version_is_unsupported_not_overwritten() {
        let dir = temp_dir("future");
        let storage = JsonSnippetStorage::new(&dir);
        let txt = r#"{"version":9,"root":{}}"#;
        std::fs::write(storage.path(), txt).unwrap();
        let sealer = XorTestSealer { key: 1, fail: false };
        let (book, report) = Book::load(&storage, &sealer);
        assert!(report.unsupported.is_some());
        assert!(report.has_problems());
        assert_eq!(book.root.children.len(), 0);
        assert_eq!(std::fs::read_to_string(storage.path()).unwrap(), txt);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn book_with_branch_key(tag: &str, top: &str) -> (PathBuf, JsonSnippetStorage, XorTestSealer, Book) {
        let dir = temp_dir(tag);
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorTestSealer { key: 0x21, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        book.ensure_branch_path(&p(&[top])).unwrap();
        book.create_normal_leaf(&p(&[top, "账号"]), "zhangsan").unwrap();
        book.save(&storage).unwrap();
        (dir, storage, sealer, book)
    }

    #[test]
    fn reload_success_replaces_book_and_counts_nodes() {
        let (dir, storage, sealer, old_book) = book_with_branch_key("reload-ok", "合肥三院");
        let mut slot = Some(old_book);
        // Simulate a manual edit of snippets.json: rename the top-level branch.
        let text = std::fs::read_to_string(storage.path()).unwrap();
        let edited = text.replace("\"合肥三院\"", "\"1288-合肥三院\"");
        assert_ne!(text, edited);
        std::fs::write(storage.path(), edited).unwrap();

        let outcome = reload_library(true, &mut slot, &storage, &sealer);
        assert_eq!(outcome, ReloadOutcome::Reloaded { top_level: 1, total: 2, skipped: 0 });
        let book = slot.as_ref().expect("reloaded book");
        assert!(book.node_at(&p(&["合肥三院"])).is_none());
        assert!(book.branch_at(&p(&["1288-合肥三院"])).is_some());
        assert!(book.index.get(&p(&["1288-合肥三院", "账号"])).is_some());
        assert!(book.index.get(&p(&["合肥三院", "账号"])).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_parse_failure_and_missing_file_keep_old_data() {
        let (dir, storage, sealer, old_book) = book_with_branch_key("reload-bad", "合肥三院");
        let mut slot = Some(old_book);
        std::fs::write(storage.path(), "{\n  \"version\": 2,\n  \"root\": {\n").unwrap();
        let outcome = reload_library(true, &mut slot, &storage, &sealer);
        match outcome {
            ReloadOutcome::Failed { reason, had_old } => {
                assert!(had_old);
                assert!(reason.contains("第 4 行") || reason.contains("第 3 行"), "{reason}");
                assert!(reason.contains("列"), "{reason}");
            }
            other => panic!("expected failure, got {other:?}"),
        }
        let kept = slot.as_ref().expect("old book kept");
        assert!(kept.branch_at(&p(&["合肥三院"])).is_some());
        assert_eq!(kept.normal_value(&p(&["合肥三院", "账号"])), Some("zhangsan"));

        std::fs::remove_file(storage.path()).unwrap();
        let outcome = reload_library(true, &mut slot, &storage, &sealer);
        assert_eq!(
            outcome,
            ReloadOutcome::Failed { reason: "snippets.json 不存在".to_string(), had_old: true }
        );
        let kept = slot.as_ref().expect("old book kept after missing file");
        assert_eq!(kept.normal_value(&p(&["合肥三院", "账号"])), Some("zhangsan"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_disabled_skips_without_touching_slot() {
        let (dir, storage, sealer, old_book) = book_with_branch_key("reload-off", "合肥三院");
        let mut slot = Some(old_book);
        std::fs::write(storage.path(), "not json").unwrap();
        assert_eq!(reload_library(false, &mut slot, &storage, &sealer), ReloadOutcome::Disabled);
        assert!(slot.as_ref().is_some_and(|b| b.branch_at(&p(&["合肥三院"])).is_some()));

        let mut empty: Option<Book> = None;
        assert_eq!(reload_library(false, &mut empty, &storage, &sealer), ReloadOutcome::Disabled);
        assert!(empty.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
