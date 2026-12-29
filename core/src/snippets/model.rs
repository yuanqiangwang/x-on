//! Snippet data model + JSON (de)serialization helpers.
//!
//! Only metadata (name / aliases / tags / address / account / normal body) is
//! stored in plaintext. Sensitive payloads live exclusively as base64 DPAPI
//! ciphertext strings (`passwordEnc` / `pendingEnc`); history is HMAC-SHA256
//! fingerprints only. `snippets.json` is NOT an encrypted database.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

pub const SNIPPETS_FILE: &str = "snippets.json";
pub const SNIPPET_FILE_VERSION: u32 = 1;
pub const HISTORY_LIMIT: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SnippetKind {
    #[default]
    Normal,
    Sensitive,
}

impl SnippetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SnippetKind::Normal => "normal",
            SnippetKind::Sensitive => "sensitive",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            SnippetKind::Normal => "普通",
            SnippetKind::Sensitive => "敏感",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "normal" | "普通" | "plain" => Some(SnippetKind::Normal),
            "sensitive" | "敏感" | "secret" => Some(SnippetKind::Sensitive),
            _ => None,
        }
    }
}

/// Per-entry password generation policy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PasswordPolicy {
    pub length: u8,
    pub upper: bool,
    pub lower: bool,
    pub digits: bool,
    pub symbols: bool,
    /// Exclude visually ambiguous characters: 0 O 1 l I.
    pub exclude_ambiguous: bool,
}

impl Default for PasswordPolicy {
    fn default() -> Self {
        Self {
            length: 16,
            upper: true,
            lower: true,
            digits: true,
            symbols: true,
            exclude_ambiguous: true,
        }
    }
}

impl PasswordPolicy {
    /// Clamp length into the generator's supported range and enforce at least one class.
    pub fn normalized(&self) -> Self {
        let mut p = self.clone();
        p.length = p.length.clamp(6, 64);
        if !(p.upper || p.lower || p.digits || p.symbols) {
            p.lower = true;
        }
        p
    }

    /// Short human-readable summary, e.g. `16 位 · ULDS · 排除易混`.
    pub fn summary(&self) -> String {
        let mut classes = String::new();
        if self.upper {
            classes.push('U');
        }
        if self.lower {
            classes.push('L');
        }
        if self.digits {
            classes.push('D');
        }
        if self.symbols {
            classes.push('S');
        }
        format!(
            "{} 位 · {}{}",
            self.length,
            if classes.is_empty() { "L" } else { &classes },
            if self.exclude_ambiguous { " · 排除易混" } else { "" }
        )
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn new_snippet_id() -> String {
    let now = now_ms() as u64;
    let n = ID_COUNTER.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id() as u64;
    format!("s{:x}{:x}{:x}", now & 0xffff_ffff, pid & 0xffff, n)
}

/// One snippet entry. Sensitive entries keep only ciphertext; `body` is forced
/// empty for them. Use `Debug` carefully: no plaintext secret is present here,
/// but keep ciphertext out of logs anyway.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    #[serde(default)]
    pub kind: SnippetKind,
    #[serde(default)]
    pub name: String,
    /// User-defined stable IDs / aliases (e.g. hospital IDs), searchable and
    /// prioritized above pinyin matches when exact/prefix.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub address: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account: String,
    /// Normal snippet plaintext body. Always empty for sensitive entries.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    /// base64(DPAPI(password)) for sensitive entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_enc: Option<String>,
    /// base64(DPAPI(pending password)) waiting for user confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_enc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_since: Option<i64>,
    /// HMAC-SHA256 fingerprints of recent passwords (never plaintext).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<String>,
    #[serde(default)]
    pub policy: PasswordPolicy,
    #[serde(default = "now_ms")]
    pub created_at: i64,
    #[serde(default = "now_ms")]
    pub modified_at: i64,
}

impl Snippet {
    pub fn new_normal(name: &str, body: &str, now: i64) -> Self {
        Self {
            id: new_snippet_id(),
            kind: SnippetKind::Normal,
            name: name.to_string(),
            aliases: Vec::new(),
            tags: Vec::new(),
            address: String::new(),
            account: String::new(),
            body: body.to_string(),
            password_enc: None,
            pending_enc: None,
            pending_since: None,
            history: Vec::new(),
            policy: PasswordPolicy::default(),
            created_at: now,
            modified_at: now,
        }
    }

    pub fn new_sensitive(name: &str, account: &str, now: i64) -> Self {
        Self {
            id: new_snippet_id(),
            kind: SnippetKind::Sensitive,
            name: name.to_string(),
            aliases: Vec::new(),
            tags: Vec::new(),
            address: String::new(),
            account: account.to_string(),
            body: String::new(),
            password_enc: None,
            pending_enc: None,
            pending_since: None,
            history: Vec::new(),
            policy: PasswordPolicy::default(),
            created_at: now,
            modified_at: now,
        }
    }

    pub fn is_sensitive(&self) -> bool {
        self.kind == SnippetKind::Sensitive
    }

    pub fn has_password(&self) -> bool {
        self.password_enc.is_some()
    }

    pub fn has_pending(&self) -> bool {
        self.pending_enc.is_some()
    }

    /// Short non-secret subtitle used in result rows. Never includes a password.
    pub fn subtitle(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        parts.push(self.kind.label().to_string());
        if self.has_pending() {
            parts.push("待确认改密".to_string());
        }
        if !self.account.trim().is_empty() {
            parts.push(format!("账号 {}", self.account.trim()));
        }
        if let Some(alias) = self.aliases.iter().map(|s| s.trim()).find(|s| !s.is_empty()) {
            parts.push(format!("ID {alias}"));
        }
        if !self.tags.is_empty() {
            let tag_text: Vec<&str> = self.tags.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
            if !tag_text.is_empty() {
                parts.push(tag_text.join(" #"));
            }
        }
        if !self.is_sensitive() && !self.body.trim().is_empty() {
            let preview: String = self.body.trim().chars().take(18).collect();
            parts.push(preview);
        }
        parts.join(" · ")
    }
}

impl fmt::Debug for Snippet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snippet")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("aliases", &self.aliases)
            .field("tags", &self.tags)
            .field("has_password", &self.password_enc.is_some())
            .field("has_pending", &self.pending_enc.is_some())
            .finish()
    }
}

/// Parsed alias/tag list from comma/Chinese-comma/newline separated input.
pub fn split_list(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in input.split(|c: char| c == ',' || c == '，' || c == ';' || c == '；' || c == '\n') {
        let s = part.trim();
        if !s.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(s)) {
            out.push(s.to_string());
        }
    }
    out
}

pub fn join_list(items: &[String]) -> String {
    items.join("，")
}

/// Allowed address protocols: http / https only (whitelist, no arbitrary
/// ShellExecute protocols such as file:, javascript:, ms-settings:, etc.).
pub fn is_allowed_address(addr: &str) -> bool {
    let s = addr.trim();
    if s.is_empty() || s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    !rest.is_empty() && !rest.starts_with('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippet_roundtrip_serialization_and_defaults() {
        let mut s = Snippet::new_sensitive("医院A", "zhangsan", 1000);
        s.aliases = vec!["hosp-a".into(), "SR001".into()];
        s.tags = vec!["医院".into()];
        s.address = "https://example.com".into();
        s.password_enc = Some("ZW5j".into());
        s.pending_enc = Some("cGVuZA==".into());
        s.pending_since = Some(2000);
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"kind\":\"sensitive\""));
        assert!(json.contains("\"passwordEnc\":\"ZW5j\""));
        assert!(json.contains("\"pendingSince\":2000"));
        let back: Snippet = serde_json::from_str(&json).unwrap();
        assert_eq!(back.name, "医院A");
        assert_eq!(back.kind, SnippetKind::Sensitive);
        assert_eq!(back.aliases, vec!["hosp-a", "SR001"]);
        assert_eq!(back.policy, PasswordPolicy::default());
        assert_eq!(back.password_enc.as_deref(), Some("ZW5j"));
        assert_eq!(back.pending_since, Some(2000));

        let minimal = r#"{"id":"x","name":"n"}"#;
        let s: Snippet = serde_json::from_str(minimal).unwrap();
        assert_eq!(s.kind, SnippetKind::Normal);
        assert_eq!(s.policy.length, 16);
        assert!(s.policy.exclude_ambiguous);
        assert_eq!(s.created_at > 0, true);
        assert!(!format!("{s:?}").contains("ZW5j"));
    }

    #[test]
    fn policy_summary_and_normalization() {
        let p = PasswordPolicy::default();
        assert_eq!(p.summary(), "16 位 · ULDS · 排除易混");
        let mut q = PasswordPolicy { length: 2, upper: false, lower: false, digits: false, symbols: false, exclude_ambiguous: false };
        q = q.normalized();
        assert_eq!(q.length, 6);
        assert!(q.lower);
        assert_eq!(q.summary(), "6 位 · L");
    }

    #[test]
    fn address_whitelist_blocks_non_http() {
        assert!(is_allowed_address("https://example.com/a?b=1"));
        assert!(is_allowed_address("http://localhost:8080"));
        assert!(!is_allowed_address("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_allowed_address("javascript:alert(1)"));
        assert!(!is_allowed_address("ms-settings:display"));
        assert!(!is_allowed_address(""));
        assert!(!is_allowed_address("https://a b"));
        assert!(!is_allowed_address("https:"));
    }

    #[test]
    fn split_and_join_lists_dedup() {
        assert_eq!(split_list("a, b，A；c\n"), vec!["a", "b", "c"]);
        assert_eq!(join_list(&["a".into(), "b".into()]), "a，b");
    }
}
