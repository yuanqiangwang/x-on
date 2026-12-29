//! Snippet persistence: JSON file format, atomic writes + `.bak`, fault-tolerant
//! per-entry loading, and the in-memory `Book` with sensitive payload operations.
//!
//! The storage layer depends on `SecretSealer` (implemented by the native layer
//! with DPAPI) and never touches Win32 itself. Files only contain base64
//! ciphertext for sensitive payloads; metadata is plaintext (documented).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};

use crate::snippets::crypto::{hmac_fingerprint, zeroize_bytes, PlainSecret};
use crate::snippets::generator::{generate_unique_password, RngSource};
use crate::snippets::model::{
    Snippet, HISTORY_LIMIT, SNIPPETS_FILE, SNIPPET_FILE_VERSION,
};
use crate::usage::UsageEntry;

pub trait SecretSealer {
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, String>;
    fn unseal(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String>;
}

#[derive(Clone, Debug, Default)]
pub struct StoredDoc {
    pub version: u32,
    pub hmac_key: Option<String>,
    pub snippets: Vec<Snippet>,
    pub usage: HashMap<String, UsageEntry>,
}

#[derive(Clone, Debug, Default)]
pub struct LoadReport {
    pub skipped: usize,
    pub errors: Vec<String>,
    pub key_error: Option<String>,
    pub fatal: Option<String>,
}

impl LoadReport {
    pub fn has_problems(&self) -> bool {
        self.skipped > 0 || self.key_error.is_some() || self.fatal.is_some()
    }
}

pub trait SnippetStorage {
    /// Load the stored document. Never panics on corrupt data; issues are
    /// reported in `LoadReport` while valid entries are still returned.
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
}

impl SnippetStorage for JsonSnippetStorage {
    fn load(&self) -> (StoredDoc, LoadReport) {
        let mut report = LoadReport::default();
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return (StoredDoc::default(), report)
            }
            Err(_) => {
                report.fatal = Some("无法读取 snippets.json".to_string());
                return (StoredDoc::default(), report);
            }
        };
        let root: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                report.fatal = Some("snippets.json 格式损坏，已按空库处理".to_string());
                return (StoredDoc::default(), report);
            }
        };
        let mut doc = StoredDoc {
            version: root
                .get("version")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32)
                .unwrap_or(SNIPPET_FILE_VERSION),
            hmac_key: root
                .get("hmacKey")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            snippets: Vec::new(),
            usage: HashMap::new(),
        };
        if let Some(arr) = root.get("snippets").and_then(|v| v.as_array()) {
            for (i, item) in arr.iter().enumerate() {
                match serde_json::from_value::<Snippet>(item.clone()) {
                    Ok(s) if !s.id.trim().is_empty() => doc.snippets.push(s),
                    Ok(_) => {
                        report.skipped += 1;
                        report.errors.push(format!("第 {} 条缺少 id，已跳过", i + 1));
                    }
                    Err(_) => {
                        report.skipped += 1;
                        report.errors.push(format!("第 {} 条字段损坏，已跳过", i + 1));
                    }
                }
            }
        }
        if let Some(usage) = root.get("usage").and_then(|v| v.as_object()) {
            for (id, uv) in usage {
                if let Ok(u) = serde_json::from_value::<UsageEntry>(uv.clone()) {
                    doc.usage.insert(id.clone(), u);
                }
            }
        }
        (doc, report)
    }

    fn save(&self, doc: &StoredDoc) -> Result<(), String> {
        let dir = self.path.parent().ok_or_else(|| "无效的 snippets.json 路径".to_string())?;
        std::fs::create_dir_all(dir).map_err(|_| "无法创建配置目录".to_string())?;
        let mut usage: Vec<(&String, &UsageEntry)> = doc.usage.iter().collect();
        usage.sort_by(|a, b| a.0.cmp(b.0));
        let usage_map: serde_json::Map<String, Value> = usage
            .into_iter()
            .map(|(k, v)| (k.clone(), serde_json::to_value(v).unwrap_or(Value::Null)))
            .collect();
        let root = json!({
            "version": doc.version.max(SNIPPET_FILE_VERSION),
            "hmacKey": doc.hmac_key,
            "snippets": doc.snippets,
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
}

pub struct Book {
    pub entries: Vec<Snippet>,
    pub usage: HashMap<String, UsageEntry>,
    hmac_key: Option<[u8; 32]>,
    hmac_key_sealed: Option<String>,
}

impl std::fmt::Debug for Book {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Book")
            .field("entries", &self.entries)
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
        Self {
            entries: doc.snippets,
            usage: doc.usage,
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
            snippets: self.entries.clone(),
            usage: self.usage.clone(),
        }
    }

    pub fn save(&self, storage: &dyn SnippetStorage) -> Result<(), String> {
        storage.save(&self.to_doc())
    }

    pub fn find(&self, id: &str) -> Option<&Snippet> {
        self.entries.iter().find(|s| s.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Snippet> {
        self.entries.iter_mut().find(|s| s.id == id)
    }

    pub fn find_by_name(&self, name: &str) -> Option<&Snippet> {
        let n = name.trim();
        self.entries.iter().find(|s| s.name.trim() == n)
    }

    pub fn pending_count(&self) -> usize {
        self.entries.iter().filter(|s| s.has_pending()).count()
    }

    pub fn has_history_key(&self) -> bool {
        self.hmac_key.is_some()
    }

    /// Create + store the per-library random history key (sealed through
    /// `sealer`). If a sealed key from an older file failed to open, do NOT
    /// silently overwrite it: return an error so sensitive history ops fail
    /// gracefully instead of destroying data.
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

    fn record_fingerprint(&mut self, id: &str, pw: &PlainSecret) {
        let Some(key) = self.hmac_key.as_ref() else { return };
        let fp = hmac_fingerprint(key, pw.as_bytes());
        if let Some(s) = self.find_mut(id) {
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

    pub fn decrypt_password(&self, id: &str, sealer: &dyn SecretSealer) -> Result<PlainSecret, String> {
        let s = self.find(id).ok_or_else(|| "条目不存在".to_string())?;
        let enc = s.password_enc.as_deref().ok_or_else(|| "未设置密码".to_string())?;
        self.decrypt_secret(sealer, enc)
    }

    pub fn decrypt_pending(&self, id: &str, sealer: &dyn SecretSealer) -> Result<PlainSecret, String> {
        let s = self.find(id).ok_or_else(|| "条目不存在".to_string())?;
        let enc = s.pending_enc.as_deref().ok_or_else(|| "没有待确认密码".to_string())?;
        self.decrypt_secret(sealer, enc)
    }

    /// Directly set/replace an entry's password (manual input or import).
    /// Records the replaced password's fingerprint in recent history.
    pub fn set_password(
        &mut self,
        id: &str,
        plain: &PlainSecret,
        sealer: &dyn SecretSealer,
        now: i64,
        random: &mut dyn FnMut() -> [u8; 32],
    ) -> Result<(), String> {
        if !self.find(id).is_some_and(|s| s.is_sensitive()) {
            return Err("只有敏感条目可以设置密码".to_string());
        }
        self.ensure_history_key(sealer, random)?;
        let old = self.decrypt_password(id, sealer).ok();
        let enc = self.encrypt_secret(sealer, plain)?;
        if let Some(old) = old {
            self.record_fingerprint(id, &old);
        }
        let s = self.find_mut(id).unwrap();
        s.password_enc = Some(enc);
        s.pending_enc = None;
        s.pending_since = None;
        s.body.clear();
        s.modified_at = now;
        Ok(())
    }

    /// Two-phase change, phase 1: persist the generated candidate encrypted as
    /// pending. The existing password and modified time are untouched.
    pub fn begin_pending(
        &mut self,
        id: &str,
        plain: &PlainSecret,
        sealer: &dyn SecretSealer,
        now: i64,
        random: &mut dyn FnMut() -> [u8; 32],
    ) -> Result<(), String> {
        if !self.find(id).is_some_and(|s| s.is_sensitive()) {
            return Err("只有敏感条目可以设置待确认密码".to_string());
        }
        // Ensure a key exists so confirm can fingerprint later.
        self.ensure_history_key(sealer, random)?;
        let enc = self.encrypt_secret(sealer, plain)?;
        let s = self.find_mut(id).unwrap();
        s.pending_enc = Some(enc);
        s.pending_since = Some(now);
        Ok(())
    }

    /// Two-phase change, phase 2 (confirm): move pending to current, record the
    /// old password's HMAC fingerprint, update modified_at.
    pub fn confirm_pending(
        &mut self,
        id: &str,
        sealer: &dyn SecretSealer,
        now: i64,
        random: &mut dyn FnMut() -> [u8; 32],
    ) -> Result<(), String> {
        if !self.find(id).is_some_and(|s| s.has_pending()) {
            return Err("没有待确认密码".to_string());
        }
        // Decrypt pending first to verify DPAPI still works before mutating.
        let _pending = self.decrypt_pending(id, sealer)?;
        self.ensure_history_key(sealer, random)?;
        let old = self.decrypt_password(id, sealer).ok();
        if let Some(old) = old {
            self.record_fingerprint(id, &old);
        }
        let s = self.find_mut(id).unwrap();
        let enc = s.pending_enc.take();
        s.pending_since = None;
        if enc.is_some() {
            s.password_enc = enc;
        }
        s.modified_at = now;
        Ok(())
    }

    /// Abandon a pending password. Old password and modified time stay intact.
    pub fn cancel_pending(&mut self, id: &str) -> bool {
        let Some(s) = self.find_mut(id) else { return false };
        let had = s.pending_enc.is_some();
        s.pending_enc = None;
        s.pending_since = None;
        had
    }

    /// Current password + recent history fingerprints to avoid when generating.
    pub fn avoid_fingerprints(&self, id: &str, sealer: &dyn SecretSealer) -> Vec<String> {
        let Some(key) = self.hmac_key.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        if let Some(s) = self.find(id) {
            out.extend(s.history.iter().cloned());
            if let Ok(cur) = self.decrypt_password(id, sealer) {
                out.push(hmac_fingerprint(key, cur.as_bytes()));
            }
        }
        out
    }

    pub fn generate_for<R: RngSource + ?Sized>(
        &self,
        id: &str,
        policy: &crate::snippets::model::PasswordPolicy,
        sealer: &dyn SecretSealer,
        rng: &mut R,
    ) -> Result<(PlainSecret, String), String> {
        let key = self
            .hmac_key
            .as_ref()
            .ok_or_else(|| "历史密钥不可用".to_string())?;
        let avoid = self.avoid_fingerprints(id, sealer);
        generate_unique_password(&policy.normalized(), rng, key, &avoid)
    }

    pub fn record_use(&mut self, id: &str, now: i64) {
        if self.find(id).is_none() {
            return;
        }
        let e = self.usage.entry(id.to_string()).or_insert(UsageEntry { count: 0, last_used: now });
        e.count = e.count.saturating_add(1);
        e.last_used = now;
    }

    pub fn delete(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|s| s.id != id);
        self.usage.remove(id);
        self.entries.len() != before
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
    use crate::snippets::model::PasswordPolicy;
    use crate::snippets::generator::RngSource;

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("xon-snip-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn fixed_key() -> [u8; 32] {
        [0x42u8; 32]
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
    fn sensitive_password_never_written_in_plaintext_and_bak_kept() {
        let dir = temp_dir("plaintext");
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorTestSealer { key: 0x5a, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        let mut s = Snippet::new_sensitive("医院账号", "zhangsan", 100);
        s.aliases = vec!["SR001".into()];
        let id = s.id.clone();
        book.entries.push(s);
        let secret = PlainSecret::from_str("P@ssw0rd-SECRET-123");
        book.set_password(&id, &secret, &sealer, 1000, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();

        let text = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!text.contains("P@ssw0rd-SECRET-123"), "plaintext leaked: {text}");
        assert!(!text.contains("SECRET"));
        assert!(text.contains("passwordEnc"));
        assert!(text.contains("\"name\": \"医院账号\"")); // metadata plaintext is documented
        assert!(!text.contains(&crate::snippets::crypto::to_hex(&[0x42u8; 32])));

        // Second save keeps previous version in .bak
        book.record_use(&id, 2000);
        book.save(&storage).unwrap();
        let bak = dir.join("snippets.json.bak");
        assert!(bak.exists());
        let bak_text = std::fs::read_to_string(&bak).unwrap();
        assert!(!bak_text.contains("P@ssw0rd-SECRET-123"));

        let (loaded, report) = Book::load(&storage, &sealer);
        assert!(!report.has_problems());
        let dec = loaded.decrypt_password(&id, &sealer).unwrap();
        assert_eq!(dec.as_str().unwrap(), "P@ssw0rd-SECRET-123");
        assert!(!format!("{loaded:?}").contains("P@ssw0rd"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_password_lifecycle_and_recovery() {
        let dir = temp_dir("pending");
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorTestSealer { key: 0x33, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        let s = Snippet::new_sensitive("银行", "acct", 100);
        let id = s.id.clone();
        book.entries.push(s);
        book.set_password(&id, &PlainSecret::from_str("old-pass"), &sealer, 500, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();

        let pending = PlainSecret::from_str("new-pass");
        book.begin_pending(&id, &pending, &sealer, 600, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();
        // Old password still pastes before confirmation, modified_at unchanged.
        assert_eq!(book.decrypt_password(&id, &sealer).unwrap().as_str().unwrap(), "old-pass");
        assert_eq!(book.find(&id).unwrap().modified_at, 500);
        let text = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!text.contains("new-pass"));

        // Simulate crash/restart: reload pending from disk.
        let (mut book, report) = Book::load(&storage, &sealer);
        assert!(!report.has_problems());
        assert!(book.find(&id).unwrap().has_pending());
        assert_eq!(book.pending_count(), 1);
        assert_eq!(book.decrypt_password(&id, &sealer).unwrap().as_str().unwrap(), "old-pass");
        assert_eq!(book.decrypt_pending(&id, &sealer).unwrap().as_str().unwrap(), "new-pass");

        // Cancel keeps old password and modified time.
        assert!(book.cancel_pending(&id));
        book.save(&storage).unwrap();
        let (mut book, _) = Book::load(&storage, &sealer);
        assert!(!book.find(&id).unwrap().has_pending());
        assert_eq!(book.find(&id).unwrap().modified_at, 500);
        assert_eq!(book.decrypt_password(&id, &sealer).unwrap().as_str().unwrap(), "old-pass");

        // Begin again then confirm: updates password, modified_at, history.
        book.begin_pending(&id, &PlainSecret::from_str("new-pass-2"), &sealer, 700, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();
        let (mut book, _) = Book::load(&storage, &sealer);
        book.confirm_pending(&id, &sealer, 900, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();
        let (book, _) = Book::load(&storage, &sealer);
        assert_eq!(book.decrypt_password(&id, &sealer).unwrap().as_str().unwrap(), "new-pass-2");
        assert_eq!(book.find(&id).unwrap().modified_at, 900);
        assert!(!book.find(&id).unwrap().has_pending());
        let hist = &book.find(&id).unwrap().history;
        assert_eq!(hist.len(), 1);
        let key = [0x42u8; 32];
        assert_eq!(hist[0], hmac_fingerprint(&key, b"old-pass"));
        let file = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!file.contains("old-pass"));
        assert!(!file.contains("new-pass-2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_entry_is_skipped_without_losing_whole_library() {
        let dir = temp_dir("corrupt");
        let path = dir.join("snippets.json");
        let good = json!({"id":"ok","kind":"normal","name":"正常","body":"hello"});
        let content = json!({
            "version": 1,
            "snippets": [
                {"id": "ok", "kind": "normal", "name": "正常", "body": "hello"},
                {"id": 12345, "kind": "broken"},
                "not-an-object",
                {"id": "badkind", "kind": "???"},
                {"id": "ok2", "name": "另一个", "body": "world"}
            ]
        });
        std::fs::write(&path, serde_json::to_string_pretty(&content).unwrap()).unwrap();
        let storage = JsonSnippetStorage::from_path(path.clone());
        let sealer = XorTestSealer { key: 1, fail: false };
        let (book, report) = Book::load(&storage, &sealer);
        assert_eq!(book.entries.len(), 2);
        assert_eq!(report.skipped, 3);
        assert_eq!(report.errors.len(), 3);
        assert!(book.entries.iter().any(|s| s.id == "ok2"));
        assert!(book.entries.iter().any(|s| s.name == "正常"));
        let _ = good;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dpapi_failure_degrades_sensitive_but_keeps_normal_snippets() {
        let dir = temp_dir("dpapi");
        let storage = JsonSnippetStorage::new(&dir);
        let good = XorTestSealer { key: 0x11, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &good, &mut LoadReport::default());
        let mut n = Snippet::new_normal("普通片段", "正文内容", 1);
        n.aliases = vec!["n1".into()];
        let nid = n.id.clone();
        book.entries.push(n);
        let sens = Snippet::new_sensitive("VIP", "user", 1);
        let sid = sens.id.clone();
        book.entries.push(sens);
        book.set_password(&sid, &PlainSecret::from_str("top-secret"), &good, 10, &mut fixed_key).unwrap();
        book.save(&storage).unwrap();

        // Different user / DPAPI failure: unseal fails.
        let bad = XorTestSealer { key: 0x99, fail: true };
        let (book, report) = Book::load(&storage, &bad);
        assert!(report.key_error.is_some());
        assert_eq!(book.entries.len(), 2);
        assert_eq!(book.find(&nid).unwrap().body, "正文内容");
        assert!(book.decrypt_password(&sid, &bad).is_err());
        // Normal snippet still usable; sensitive decrypt gracefully errors.
        let err = book.decrypt_password(&sid, &bad).unwrap_err();
        assert!(err.contains("DPAPI") && !err.contains("top-secret"));
        // Mutating sensitive with failing sealer must not corrupt file.
        let mut book = book;
        assert!(book.set_password(&sid, &PlainSecret::from_str("x"), &bad, 20, &mut fixed_key).is_err());
        let text = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!text.contains("top-secret"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generator_avoids_recent_history_from_book() {
        let sealer = XorTestSealer { key: 0x22, fail: false };
        let mut book = Book::from_doc(StoredDoc::default(), &sealer, &mut LoadReport::default());
        let s = Snippet::new_sensitive("x", "u", 1);
        let id = s.id.clone();
        book.entries.push(s);
        book.set_password(&id, &PlainSecret::from_str("old"), &sealer, 1, &mut fixed_key).unwrap();
        let (pw, _fp) = book
            .generate_for(
                &id,
                &PasswordPolicy { length: 16, ..Default::default() },
                &sealer,
                &mut SeqRng(7),
            )
            .unwrap();
        assert_eq!(pw.as_str().unwrap().chars().count(), 16);
        let avoid = book.avoid_fingerprints(&id, &sealer);
        let key = [0x42u8; 32];
        assert!(!avoid.contains(&hmac_fingerprint(&key, pw.as_bytes())));
        assert!(avoid.contains(&hmac_fingerprint(&key, b"old")));
    }
}
