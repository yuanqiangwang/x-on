//! Snippet library v2 data model: a nested KV tree.
//!
//! Node forms (on disk, inside `snippets.json`):
//! - branch  = JSON object; reserved keys `$uid` (stable UUID), `$alias` (alias array)
//! - normal leaf = JSON object `{ "$uid": ..., "$value": "...", "$paste"?: ... }`
//!   (legacy bare string leaves are still read and get a `$uid` on next save)
//! - secret leaf = JSON object `{ "$secret": "<base64 DPAPI ciphertext>", "$uid": ...,
//!   "$modifiedAt": ..., "$pending": ..., "$pendingSince": ..., "$history": [...],
//!   "$policy": {...}, "$alias"?: [...], "$paste"?: ... }`
//!
//! User keys beginning with `$` are illegal. The tree is structurally transparent:
//! branch structure, key names and normal leaf values are plaintext; only secret
//! leaf payloads (and pending password candidates / history fingerprints) are
//! protected. `snippets.json` is NOT an encrypted database.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::snippets::crypto::sha256;

pub const SNIPPETS_FILE: &str = "snippets.json";
pub const V1_BACKUP_FILE: &str = "snippets.v1.bak.json";
pub const SNIPPET_FILE_VERSION: u32 = 2;
pub const HISTORY_LIMIT: usize = 5;
pub const MAX_DEPTH: usize = 16;
pub const ROOT_BREADCRUMB: &str = "根层";

/// Per-secret password generation policy (stored as `$policy` on secret leaves).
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

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

static UID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generate a stable UUID-shaped identifier for a node. Written to disk on save so
/// frecency history stays attached across renames / restarts.
pub fn new_uid() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = UID_COUNTER.fetch_add(1, Ordering::SeqCst);
    let pid = std::process::id();
    let mut seed = Vec::with_capacity(32);
    seed.extend_from_slice(&nanos.to_le_bytes());
    seed.extend_from_slice(&(pid as u64).to_le_bytes());
    seed.extend_from_slice(&n.to_le_bytes());
    let h = sha256(&seed);
    let b = &h[..16];
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-4{:01x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], (b[6] & 0x0f), b[7],
        (b[8] & 0x3f) | 0x80, b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    Branch,
    Normal,
    Secret,
}

impl NodeKind {
    pub fn label(self) -> &'static str {
        match self {
            NodeKind::Branch => "分支",
            NodeKind::Normal => "普通",
            NodeKind::Secret => "敏感",
        }
    }
    pub fn emoji(self) -> &'static str {
        match self {
            NodeKind::Branch => "📁",
            NodeKind::Normal => "📋",
            NodeKind::Secret => "🔒",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub uid: String,
    /// Alias list attached to this branch; participates in full-path search.
    pub aliases: Vec<String>,
    pub children: BTreeMap<String, Node>,
}

impl Default for Branch {
    fn default() -> Self {
        Self::new()
    }
}

impl Branch {
    pub fn new() -> Self {
        Self { uid: new_uid(), aliases: Vec::new(), children: BTreeMap::new() }
    }

    /// Number of direct children.
    pub fn child_count(&self) -> usize {
        self.children.len()
    }

    /// Total number of descendants (branches + leaves) under this branch.
    pub fn descendant_count(&self) -> usize {
        self.children.values().map(|n| 1 + n.descendant_count()).sum()
    }

    /// Whether any descendant is a secret leaf (branch itself is not a leaf).
    pub fn has_secret_descendant(&self) -> bool {
        self.children.values().any(|n| match n {
            Node::Secret(_) => true,
            Node::Branch(b) => b.has_secret_descendant(),
            Node::Leaf(_) => false,
        })
    }

    /// Whether any direct child is a secret leaf (login-point layer).
    pub fn has_secret_child(&self) -> bool {
        self.children.values().any(|n| matches!(n, Node::Secret(_)))
    }

    /// Layer default paste mode: replace when the same layer contains any
    /// secret leaf, otherwise append.
    pub fn default_paste_mode(&self) -> PasteMode {
        if self.has_secret_child() { PasteMode::Replace } else { PasteMode::Append }
    }

    /// Children keys in the deterministic browsing order: branches first, then
    /// leaves, each group sorted by key (BTreeMap order).
    pub fn ordered_child_keys(&self) -> Vec<String> {
        let mut branches: Vec<String> = Vec::new();
        let mut leaves: Vec<String> = Vec::new();
        for (k, v) in &self.children {
            match v {
                Node::Branch(_) => branches.push(k.clone()),
                _ => leaves.push(k.clone()),
            }
        }
        branches.extend(leaves);
        branches
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SecretLeaf {
    pub uid: String,
    pub aliases: Vec<String>,
    /// base64(DPAPI(secret)) — never plaintext.
    pub secret_enc: String,
    /// base64(DPAPI(pending candidate)) waiting for user confirmation.
    pub pending_enc: Option<String>,
    pub pending_since: Option<i64>,
    /// HMAC-SHA256 fingerprints of recent secrets (never plaintext).
    pub history: Vec<String>,
    pub policy: PasswordPolicy,
    pub modified_at: i64,
    /// `$paste` override; see [`Leaf::paste`].
    pub paste: Option<PasteMode>,
}

impl fmt::Debug for SecretLeaf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretLeaf")
            .field("uid", &self.uid)
            .field("aliases", &self.aliases)
            .field("has_secret", &!self.secret_enc.is_empty())
            .field("has_pending", &self.pending_enc.is_some())
            .field("pending_since", &self.pending_since)
            .field("history_len", &self.history.len())
            .field("modified_at", &self.modified_at)
            .finish()
    }
}

impl SecretLeaf {
    pub fn new(enc: String, now: i64) -> Self {
        Self {
            uid: new_uid(),
            aliases: Vec::new(),
            secret_enc: enc,
            pending_enc: None,
            pending_since: None,
            history: Vec::new(),
            policy: PasswordPolicy::default(),
            modified_at: now,
            paste: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Node {
    Branch(Branch),
    Leaf(Leaf),
    Secret(SecretLeaf),
}

impl fmt::Debug for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Node::Branch(b) => f.debug_tuple("Branch").field(b).finish(),
            Node::Leaf(v) => f.debug_tuple("Leaf").field(v).finish(),
            Node::Secret(s) => f.debug_tuple("Secret").field(s).finish(),
        }
    }
}

impl Node {
    pub fn kind(&self) -> NodeKind {
        match self {
            Node::Branch(_) => NodeKind::Branch,
            Node::Leaf(_) => NodeKind::Normal,
            Node::Secret(_) => NodeKind::Secret,
        }
    }
    pub fn is_branch(&self) -> bool {
        matches!(self, Node::Branch(_))
    }
    pub fn as_branch(&self) -> Option<&Branch> {
        match self {
            Node::Branch(b) => Some(b),
            _ => None,
        }
    }
    pub fn as_branch_mut(&mut self) -> Option<&mut Branch> {
        match self {
            Node::Branch(b) => Some(b),
            _ => None,
        }
    }
    pub fn as_secret(&self) -> Option<&SecretLeaf> {
        match self {
            Node::Secret(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_secret_mut(&mut self) -> Option<&mut SecretLeaf> {
        match self {
            Node::Secret(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_leaf(&self) -> Option<&Leaf> {
        match self {
            Node::Leaf(l) => Some(l),
            _ => None,
        }
    }
    pub fn uid(&self) -> Option<&str> {
        match self {
            Node::Branch(b) => Some(&b.uid),
            Node::Secret(s) => Some(&s.uid),
            Node::Leaf(l) => Some(&l.uid),
        }
    }
    pub fn aliases(&self) -> &[String] {
        match self {
            Node::Branch(b) => &b.aliases,
            Node::Secret(s) => &s.aliases,
            Node::Leaf(_) => &[],
        }
    }
    pub fn has_pending(&self) -> bool {
        matches!(self, Node::Secret(s) if s.pending_enc.is_some())
    }
    pub fn paste_override(&self) -> Option<PasteMode> {
        match self {
            Node::Leaf(l) => l.paste,
            Node::Secret(s) => s.paste,
            Node::Branch(_) => None,
        }
    }
    pub fn has_secret_in_subtree(&self) -> bool {
        match self {
            Node::Secret(_) => true,
            Node::Branch(b) => b.has_secret_descendant(),
            Node::Leaf(_) => false,
        }
    }
    pub fn descendant_count(&self) -> usize {
        match self {
            Node::Branch(b) => b.descendant_count(),
            _ => 0,
        }
    }

    /// Normal leaf string or secret ciphertext wrapper serialized to JSON.
    pub fn to_json(&self) -> Value {
        match self {
            Node::Leaf(l) => l.to_json(),
            Node::Branch(b) => b.to_json(),
            Node::Secret(s) => s.to_json(),
        }
    }
}

impl Branch {
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("$uid".to_string(), Value::String(self.uid.clone()));
        if !self.aliases.is_empty() {
            map.insert(
                "$alias".to_string(),
                Value::Array(self.aliases.iter().map(|s| Value::String(s.clone())).collect()),
            );
        }
        for (k, v) in &self.children {
            map.insert(k.clone(), v.to_json());
        }
        Value::Object(map)
    }
}

impl SecretLeaf {
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("$secret".to_string(), Value::String(self.secret_enc.clone()));
        map.insert("$uid".to_string(), Value::String(self.uid.clone()));
        if !self.aliases.is_empty() {
            map.insert(
                "$alias".to_string(),
                Value::Array(self.aliases.iter().map(|s| Value::String(s.clone())).collect()),
            );
        }
        map.insert("$modifiedAt".to_string(), Value::Number(self.modified_at.into()));
        if let Some(p) = &self.pending_enc {
            map.insert("$pending".to_string(), Value::String(p.clone()));
        }
        if let Some(s) = self.pending_since {
            map.insert("$pendingSince".to_string(), Value::Number(s.into()));
        }
        if !self.history.is_empty() {
            map.insert(
                "$history".to_string(),
                Value::Array(self.history.iter().map(|s| Value::String(s.clone())).collect()),
            );
        }
        if self.policy != PasswordPolicy::default() {
            map.insert("$policy".to_string(), serde_json::to_value(&self.policy).unwrap_or(Value::Null));
        }
        if let Some(mode) = self.paste {
            map.insert("$paste".to_string(), Value::String(mode.as_str().to_string()));
        }
        Value::Object(map)
    }
}

/// Paste behavior for a leaf pasted into the target window.
/// `Append` keeps the current text, `Replace` selects all (`Ctrl+A`) before
/// pasting (`Ctrl+V`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PasteMode {
    Append,
    Replace,
}

impl PasteMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PasteMode::Append => "append",
            PasteMode::Replace => "replace",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "append" => Some(PasteMode::Append),
            "replace" => Some(PasteMode::Replace),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            PasteMode::Append => "追加",
            PasteMode::Replace => "替换",
        }
    }
}

/// Normal leaf. Always serialized as `{ "$uid": "...", "$value": "...", "$paste"?: ... }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaf {
    pub uid: String,
    pub value: String,
    /// `$paste` override; `None` = follow the layer default (replace when the
    /// same layer contains any secret leaf, otherwise append).
    pub paste: Option<PasteMode>,
}

impl Leaf {
    pub fn new(value: impl Into<String>) -> Self {
        Self { uid: new_uid(), value: value.into(), paste: None }
    }
}

impl From<String> for Leaf {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for Leaf {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl Leaf {
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("$uid".to_string(), Value::String(self.uid.clone()));
        map.insert("$value".to_string(), Value::String(self.value.clone()));
        if let Some(mode) = self.paste {
            map.insert("$paste".to_string(), Value::String(mode.as_str().to_string()));
        }
        Value::Object(map)
    }
}

/// Validate a user-visible key name. Reserved keys begin with `$`.
pub fn validate_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("键名不能为空".to_string());
    }
    if key.trim() != key {
        return Err("键名首尾不能有空白".to_string());
    }
    if key.starts_with('$') {
        return Err("键名不能以 $ 开头（保留键）".to_string());
    }
    if key.chars().any(|c| c.is_control() || c == '\u{1f}') {
        return Err("键名包含非法控制字符".to_string());
    }
    Ok(())
}

/// Parsing report for tolerant per-node loading.
#[derive(Clone, Debug, Default)]
pub struct ParseReport {
    pub skipped: usize,
    pub errors: Vec<String>,
}

impl ParseReport {
    pub fn skip(&mut self, path: &str, reason: impl Into<String>) {
        self.skipped += 1;
        let where_ = if path.is_empty() { ROOT_BREADCRUMB } else { path };
        self.errors.push(format!("{where_}：{}", reason.into()));
    }
    pub fn has_problems(&self) -> bool {
        self.skipped > 0
    }
}

fn path_display(path: &[String]) -> String {
    if path.is_empty() {
        ROOT_BREADCRUMB.to_string()
    } else {
        path.join(" › ")
    }
}

fn parse_aliases(v: &Value) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    match v {
        Value::Array(arr) => {
            for item in arr {
                let s = item.as_str().ok_or_else(|| "$alias 必须是字符串数组".to_string())?;
                let t = s.trim();
                if !t.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                    out.push(t.to_string());
                }
            }
        }
        Value::String(s) => {
            for part in split_list(s) {
                if !out.iter().any(|x| x.eq_ignore_ascii_case(&part)) {
                    out.push(part);
                }
            }
        }
        _ => return Err("$alias 必须是字符串数组".to_string()),
    }
    Ok(out)
}

fn parse_branch_obj(obj: &Map<String, Value>, depth: usize, report: &mut ParseReport, path: &[String]) -> Result<Branch, String> {
    if depth > MAX_DEPTH {
        return Err(format!("超过最大深度 {MAX_DEPTH} 层"));
    }
    let mut branch = Branch::new();
    if let Some(v) = obj.get("$uid") {
        match v.as_str().filter(|s| !s.trim().is_empty()) {
            Some(s) => branch.uid = s.trim().to_string(),
            None => {
                report.skip(&path_display(path), "$uid 必须是非空字符串，已重新生成");
            }
        }
    }
    if let Some(v) = obj.get("$alias") {
        match parse_aliases(v) {
            Ok(aliases) => branch.aliases = aliases,
            Err(e) => {
                report.skip(&path_display(path), e);
            }
        }
    }
    for (k, v) in obj {
        if k.starts_with('$') {
            if k != "$uid" && k != "$alias" {
                report.skip(&path_display(path), format!("未知保留键 {k}，已跳过"));
            }
            continue;
        }
        if let Err(e) = validate_key(k) {
            report.skip(&path_display(path), format!("键 {k:?} 非法：{e}，已跳过"));
            continue;
        }
        let mut child_path = path.to_vec();
        child_path.push(k.clone());
        match parse_node(v, depth + 1, report, &child_path) {
            Ok(node) => {
                branch.children.insert(k.clone(), node);
            }
            Err(e) => report.skip(&path_display(&child_path), format!("{e}，已跳过")),
        }
    }
    Ok(branch)
}

fn parse_secret_obj(obj: &Map<String, Value>, report: &mut ParseReport, path: &[String]) -> Result<SecretLeaf, String> {
    let sec = obj
        .get("$secret")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "$secret 必须是非空密文字符串".to_string())?;
    let mut leaf = SecretLeaf::new(sec.trim().to_string(), 0);
    for (k, v) in obj {
        match k.as_str() {
            "$secret" => {}
            "$uid" => match v.as_str().filter(|s| !s.trim().is_empty()) {
                Some(s) => leaf.uid = s.trim().to_string(),
                None => report.skip(&path_display(path), "$uid 必须是非空字符串，已重新生成"),
            },
            "$alias" => match parse_aliases(v) {
                Ok(aliases) => leaf.aliases = aliases,
                Err(e) => report.skip(&path_display(path), e),
            },
            "$modifiedAt" => match v.as_i64() {
                Some(n) => leaf.modified_at = n,
                None => report.skip(&path_display(path), "$modifiedAt 必须是整数，已忽略"),
            },
            "$pending" => match v.as_str().filter(|s| !s.trim().is_empty()) {
                Some(s) => leaf.pending_enc = Some(s.to_string()),
                None => report.skip(&path_display(path), "$pending 必须是密文字符串，已忽略"),
            },
            "$pendingSince" => match v.as_i64() {
                Some(n) => leaf.pending_since = Some(n),
                None => report.skip(&path_display(path), "$pendingSince 必须是整数，已忽略"),
            },
            "$history" => match v.as_array() {
                Some(arr) => {
                    let ok = arr.iter().all(|x| x.is_string());
                    if ok {
                        leaf.history = arr
                            .iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .take(64)
                            .collect();
                    } else {
                        report.skip(&path_display(path), "$history 必须是字符串数组，已忽略");
                    }
                }
                None => report.skip(&path_display(path), "$history 必须是字符串数组，已忽略"),
            },
            "$policy" => {
                if let Ok(p) = serde_json::from_value::<PasswordPolicy>(v.clone()) {
                    leaf.policy = p;
                } else {
                    report.skip(&path_display(path), "$policy 无效，已使用默认策略");
                }
            }
            "$paste" => match v.as_str().and_then(PasteMode::parse) {
                Some(m) => leaf.paste = Some(m),
                None => report.skip(&path_display(path), "$paste 必须是 append 或 replace，已忽略"),
            },
            other if other.starts_with('$') => {
                report.skip(&path_display(path), format!("敏感叶含未知保留键 {other}，已忽略"));
            }
            other => {
                return Err(format!("敏感叶不能包含普通键 {other}"));
            }
        }
    }
    Ok(leaf)
}

fn parse_leaf_obj(obj: &Map<String, Value>, report: &mut ParseReport, path: &[String]) -> Result<Leaf, String> {
    let value = obj
        .get("$value")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "$value 必须是字符串".to_string())?;
    let mut leaf = Leaf::new(value);
    for (k, v) in obj {
        match k.as_str() {
            "$value" => {}
            "$uid" => match v.as_str().filter(|s| !s.trim().is_empty()) {
                Some(s) => leaf.uid = s.trim().to_string(),
                None => report.skip(&path_display(path), "$uid 必须是非空字符串，已重新生成"),
            },
            "$paste" => match v.as_str().and_then(PasteMode::parse) {
                Some(m) => leaf.paste = Some(m),
                None => report.skip(&path_display(path), "$paste 必须是 append 或 replace，已忽略"),
            },
            other if other.starts_with('$') => {
                report.skip(&path_display(path), format!("普通叶含未知保留键 {other}，已忽略"));
            }
            other => {
                return Err(format!("普通叶不能包含普通键 {other}"));
            }
        }
    }
    Ok(leaf)
}

fn parse_node(v: &Value, depth: usize, report: &mut ParseReport, path: &[String]) -> Result<Node, String> {
    if depth > MAX_DEPTH {
        return Err(format!("超过最大深度 {MAX_DEPTH} 层"));
    }
    match v {
        Value::String(s) => Ok(Node::Leaf(Leaf::new(s.clone()))),
        Value::Object(obj) => {
            if obj.contains_key("$secret") {
                parse_secret_obj(obj, report, path).map(Node::Secret)
            } else if obj.contains_key("$value") {
                parse_leaf_obj(obj, report, path).map(Node::Leaf)
            } else {
                parse_branch_obj(obj, depth, report, path).map(Node::Branch)
            }
        }
        _ => Err("节点只能是字符串（普通叶）、对象（分支）、$secret 对象（敏感叶）或 $value 对象（带覆盖项的普通叶）".to_string()),
    }
}

/// Parse a root branch value tolerantly. Fatal only when the root itself is not an
/// object; bad descendants are skipped and reported in `report`.
pub fn parse_root(value: &Value, report: &mut ParseReport) -> Result<Branch, String> {
    let obj = value.as_object().ok_or_else(|| "root 必须是对象".to_string())?;
    if obj.contains_key("$secret") {
        return Err("root 不能是敏感叶".to_string());
    }
    parse_branch_obj(obj, 0, report, &[])
}

/// Parse an arbitrary node subtree (used by tests / helpers).
pub fn parse_node_at(value: &Value, depth: usize, report: &mut ParseReport, path: &[String]) -> Result<Node, String> {
    parse_node(value, depth, report, path)
}

/// Parse alias/tag list from comma/Chinese-comma/newline separated input.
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
/// ShellExecute protocols such as file:, javascript:, etc.).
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
    use serde_json::json;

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

    #[test]
    fn reserved_key_validation() {
        assert!(validate_key("账号").is_ok());
        assert!(validate_key("hosp-1").is_ok());
        assert!(validate_key("$id").is_err());
        assert!(validate_key("$alias").is_err());
        assert!(validate_key("$secret").is_err());
        assert!(validate_key("").is_err());
        assert!(validate_key(" a ").is_err());
        assert!(validate_key("a\nb").is_err());
    }

    #[test]
    fn tree_roundtrip_serialization() {
        let mut root = Branch::new();
        let mut hos = Branch::new();
        hos.aliases = vec!["HOSP001".into(), "常州二院".into()];
        hos.children.insert("账号".into(), Node::Leaf(Leaf::new("zhangsan")));
        host_secret(&mut hos, "密码", "ZW5j", 1234);
        root.children.insert("常州二院".into(), Node::Branch(hos));
        let v = root.to_json();
        assert!(v["常州二院"]["$uid"].is_string());
        assert_eq!(v["常州二院"]["$alias"][0], "HOSP001");
        assert_eq!(v["常州二院"]["账号"]["$value"], "zhangsan");
        assert!(v["常州二院"]["账号"]["$uid"].is_string());
        assert_eq!(v["常州二院"]["密码"]["$secret"], "ZW5j");
        assert!(v["常州二院"]["密码"]["$alias"].is_array());
        assert!(v.get("$alias").is_none());
        let mut report = ParseReport::default();
        let back = parse_root(&v, &mut report).unwrap();
        assert!(!report.has_problems());
        assert_eq!(back.children["常州二院"].to_json(), v["常州二院"]);
        assert_eq!(format!("{back:?}").contains("ZW5j"), false);
    }

    #[test]
    fn paste_mode_override_roundtrip_and_tolerant_parse() {
        let mut root = Branch::new();
        let mut leaf = Leaf::new("value");
        leaf.paste = Some(PasteMode::Replace);
        root.children.insert("替换叶".into(), Node::Leaf(leaf));
        let mut sec = SecretLeaf::new("ZW5j".into(), 1);
        sec.paste = Some(PasteMode::Append);
        root.children.insert("追加敏感".into(), Node::Secret(sec));
        root.children.insert("默认叶".into(), Node::Leaf(Leaf::new("plain")));

        let v = root.to_json();
        assert_eq!(v["默认叶"]["$value"], "plain");
        assert!(v["默认叶"]["$uid"].is_string());
        assert!(v["默认叶"].get("$paste").is_none());
        assert_eq!(v["替换叶"]["$value"], "value");
        assert_eq!(v["替换叶"]["$paste"], "replace");
        assert_eq!(v["追加敏感"]["$paste"], "append");

        let mut report = ParseReport::default();
        let back = parse_root(&v, &mut report).unwrap();
        assert!(!report.has_problems(), "{:?}", report.errors);
        let replaced = back.children["替换叶"].as_leaf().unwrap();
        assert_eq!(replaced.uid, v["替换叶"]["$uid"].as_str().unwrap());
        assert_eq!(replaced.value, "value");
        assert_eq!(replaced.paste, Some(PasteMode::Replace));
        assert_eq!(back.children["追加敏感"].paste_override(), Some(PasteMode::Append));
        assert_eq!(back.children["默认叶"].paste_override(), None);

        // Invalid $paste is ignored with a report instead of dropping the leaf.
        let bad = json!({
            "$uid": "r",
            "坏覆盖": {"$value": "still-here", "$paste": "bogus"},
            "坏敏感": {"$secret": "ZW5j", "$paste": "bogus"}
        });
        let mut report = ParseReport::default();
        let node = parse_node_at(&bad["坏覆盖"], 1, &mut report, &["坏覆盖".into()]).unwrap();
        assert!(matches!(&node, Node::Leaf(l) if l.value == "still-here" && l.paste.is_none()));
        assert_eq!(report.skipped, 1);
        let mut report = ParseReport::default();
        let node = parse_node_at(&bad["坏敏感"], 1, &mut report, &["坏敏感".into()]).unwrap();
        assert!(matches!(&node, Node::Secret(s) if s.paste.is_none()));
        assert_eq!(report.skipped, 1);
    }

    fn host_secret(branch: &mut Branch, key: &str, enc: &str, now: i64) {
        let mut s = SecretLeaf::new(enc.to_string(), now);
        s.uid = "11111111-1111-4111-8111-111111111111".into();
        s.aliases = vec!["P1".into()];
        s.pending_enc = Some("cGVuZA==".into());
        s.pending_since = Some(now + 1);
        s.history = vec!["fp1".into()];
        branch.children.insert(key.into(), Node::Secret(s));
    }

    #[test]
    fn legacy_id_key_is_not_recognized_as_alias() {
        let v = json!({
            "$uid": "root-uid",
            "医院": {
                "$uid": "hosp-uid",
                "$id": ["OLD-ALIAS"],
                "$alias": ["NEW-ALIAS"],
                "账号": "u"
            },
            "密码": {"$secret": "ZW5j", "$uid": "sec-uid", "$id": ["OLD-PW"], "$alias": ["NEW-PW"]},
            "旧普通叶": {"$value": "v", "$id": ["OLD-LEAF"]}
        });
        let mut report = ParseReport::default();
        let root = parse_root(&v, &mut report).unwrap();
        let hos = root.children["医院"].as_branch().unwrap();
        assert_eq!(hos.aliases, vec!["NEW-ALIAS"]);
        assert!(!hos.aliases.iter().any(|a| a == "OLD-ALIAS"));
        let sec = root.children["密码"].as_secret().unwrap();
        assert_eq!(sec.aliases, vec!["NEW-PW"]);
        let leaf = root.children["旧普通叶"].as_leaf().unwrap();
        assert_eq!(leaf.value, "v");
        assert_eq!(leaf.paste, None);
        assert!(report.errors.iter().any(|e| e.contains("$id")), "{:?}", report.errors);
        assert!(report.skipped >= 3);
    }

    #[test]
    fn tolerant_parse_skips_bad_nodes_and_reports() {
        let v = json!({
            "$uid": "root-uid",
            "好分支": {
                "$alias": ["A1"],
                "账号": "ok",
                "$badmeta": "x",
                "$用户键": "bad",
                "深": {"再深": {"太深": 123}},
                "坏值": 42,
                "坏敏感": {"$secret": 123},
                "含普通键的敏感": {"$secret": "ZW5j", "账号": "leak"},
                "数组": ["x"]
            },
            "密码": {"$secret": "ZW5j", "$uid": "u1", "$modifiedAt": 9},
            "顶层坏": true
        });
        let mut report = ParseReport::default();
        let root = parse_root(&v, &mut report).unwrap();
        assert_eq!(root.uid, "root-uid");
        let good = root.children["好分支"].as_branch().unwrap();
        assert_eq!(good.children.len(), 2);
        assert!(good.children.contains_key("账号"));
        assert!(good.children.contains_key("深"));
        assert!(!good.children.contains_key("坏值"));
        assert!(!good.children.contains_key("坏敏感"));
        assert!(!good.children.contains_key("含普通键的敏感"));
        assert!(!good.children.contains_key("$用户键"));
        assert!(root.children.contains_key("密码"));
        assert!(!root.children.contains_key("顶层坏"));
        assert!(report.skipped >= 8, "skipped={} errs={:?}", report.skipped, report.errors);
        assert!(report.errors.iter().any(|e| e.contains("$")));
    }

    #[test]
    fn depth_limit_is_enforced() {
        let mut leaf = Value::String("v".into());
        for _ in 0..17 {
            let mut m = Map::new();
            m.insert("k".into(), leaf);
            leaf = Value::Object(m);
        }
        let mut report = ParseReport::default();
        let root = parse_root(&leaf, &mut report).unwrap();
        assert!(report.skipped > 0);
        // Remaining chain is at most MAX_DEPTH edges deep.
        let mut b = &root;
        let mut depth = 0;
        while let Some(child) = b.children.values().next() {
            depth += 1;
            match child {
                Node::Branch(bb) => b = bb,
                _ => break,
            }
        }
        assert!(depth <= MAX_DEPTH, "depth={depth}");
    }

    #[test]
    fn new_uid_shape_and_uniqueness() {
        let a = new_uid();
        let b = new_uid();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(a.as_bytes()[14], b'4');
        assert!(matches!(a.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }
}
