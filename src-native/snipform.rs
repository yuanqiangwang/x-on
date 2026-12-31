//! In-window KV editor form state (pure data; rendering/actions live in main.rs).
//!
//! Modes:
//! - New: create a key-value pair in the current branch (choose normal/sensitive)
//! - NewBranch: create an empty branch (folder) under the current branch
//! - Rename: rename an existing key in a branch
//! - EditLeaf: edit a leaf value; sensitive leaves never prefill plaintext and
//!   leave-empty means unchanged; input replaces on save.

use xon_core::snippets::generator::zeroize_string;
use xon_core::snippets::model::{validate_key, Branch, Node, PasswordPolicy, MAX_DEPTH};
use xon_core::snippets::storage::{Book, LoadReport, SecretSealer, SnippetStorage};
use xon_core::snippets::PlainSecret;

/// Result of persisting committed form state at a save point (field commit,
/// kind/policy toggle, close, hide or retry). Partial field edits live only in
/// the edit buffer and are never written unless committed with Enter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormSaveOutcome {
    /// Nothing changed, nothing written.
    Noop,
    /// Validation failed (key/value missing or malformed); message shown in form.
    Invalid(String),
    /// Written to storage (atomic write + `.bak`).
    Saved { mode_changed: bool, next_mode: Option<FormMode>, clear_secret_input: bool },
    /// Write failed; in-memory book was rolled back to the pre-call snapshot and
    /// the message must be shown while keeping the form open for retry.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormMode {
    New { parent: Vec<String> },
    NewBranch { parent: Vec<String> },
    Rename { parent: Vec<String>, old_key: String },
    EditLeaf { path: Vec<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormField {
    Key,
    Kind,
    Value,
    Length,
    Classes,
    Exclude,
    Generate,
    CopyPending,
    ConfirmPending,
    CancelPending,
    Close,
}

impl FormField {
    pub fn editable(self) -> bool {
        matches!(self, FormField::Key | FormField::Value | FormField::Length | FormField::Classes)
    }
}

pub struct FormRow {
    pub field: FormField,
    pub emoji: &'static str,
    pub label: String,
    pub value: String,
}

pub struct FormState {
    pub mode: FormMode,
    pub is_secret: bool,
    pub key: String,
    /// Normal leaf text, or typed replacement secret (held only until save;
    /// zeroized on clear/drop, never rendered in cleartext when secret).
    pub value_input: String,
    pub policy: PasswordPolicy,
    pub active: usize,
    pub editing: bool,
    pub editing_field: Option<FormField>,
    /// Uncommitted edit-buffer text kept in memory while the window is hidden
    /// mid-edit (never written; restored on show; cleared on commit/cancel).
    pub edit_draft: Option<String>,
    pub has_pending: bool,
    pub status: Option<String>,
}

impl FormState {
    pub fn new(parent: Vec<String>) -> Self {
        Self {
            mode: FormMode::New { parent },
            is_secret: false,
            key: String::new(),
            value_input: String::new(),
            policy: PasswordPolicy::default(),
            active: 0,
            editing: false,
            editing_field: None,
            edit_draft: None,
            has_pending: false,
            status: None,
        }
    }

    pub fn new_branch(parent: Vec<String>) -> Self {
        Self {
            mode: FormMode::NewBranch { parent },
            is_secret: false,
            key: String::new(),
            value_input: String::new(),
            policy: PasswordPolicy::default(),
            active: 0,
            editing: false,
            editing_field: None,
            edit_draft: None,
            has_pending: false,
            status: None,
        }
    }

    pub fn rename(parent: Vec<String>, old_key: &str) -> Self {
        Self {
            mode: FormMode::Rename { parent, old_key: old_key.to_string() },
            is_secret: false,
            key: old_key.to_string(),
            value_input: String::new(),
            policy: PasswordPolicy::default(),
            active: 0,
            editing: false,
            editing_field: None,
            edit_draft: None,
            has_pending: false,
            status: None,
        }
    }

    pub fn edit_leaf(path: Vec<String>, key: &str, is_secret: bool, value: Option<&str>, has_pending: bool, policy: PasswordPolicy) -> Self {
        Self {
            mode: FormMode::EditLeaf { path },
            is_secret,
            key: key.to_string(),
            value_input: if is_secret { String::new() } else { value.unwrap_or("").to_string() },
            policy,
            active: 0,
            editing: false,
            editing_field: None,
            edit_draft: None,
            has_pending,
            status: None,
        }
    }

    pub fn clear_value_input(&mut self) {
        zeroize_string(&mut self.value_input);
    }

    pub fn clear_edit_draft(&mut self) {
        if let Some(mut d) = self.edit_draft.take() {
            zeroize_string(&mut d);
        }
    }

    /// Persist the committed form state. `hint` is `Some(field)` when called
    /// right after the user committed that field, so validation reasons are
    /// reported in-form; `None` for silent flush on close/hide/toggle.
    ///
    /// Secret values are encrypted only when `value_input` holds a committed
    /// input; partial typing lives in the top edit buffer and never reaches
    /// this function. On storage failure the in-memory book is rolled back to
    /// the pre-call snapshot so a retry recomputes the same diff.
    pub fn save(
        &self,
        book: &mut Book,
        sealer: &dyn SecretSealer,
        now: i64,
        storage: &dyn SnippetStorage,
        random: &mut dyn FnMut() -> [u8; 32],
        hint: Option<FormField>,
    ) -> FormSaveOutcome {
        let snapshot = book.to_doc();
        let mut changed = false;
        let mut mode_changed = false;
        let mut next_mode: Option<FormMode> = None;
        let mut clear_secret_input = false;
        let res: Result<Option<String>, String> = (|| {
            match &self.mode {
                FormMode::New { parent } => {
                    let key = self.key.trim();
                    let show_hint = matches!(hint, Some(FormField::Key) | Some(FormField::Value));
                    if key.is_empty() {
                        return Ok(if hint == Some(FormField::Key) { Some("键名不能为空".to_string()) } else { None });
                    }
                    if let Err(e) = validate_key(key) {
                        return Ok(if show_hint { Some(format!("键名不合法：{e}")) } else { None });
                    }
                    let Some(parent_branch) = book.branch_at(parent) else {
                        return Ok(if show_hint { Some("父分支不存在".to_string()) } else { None });
                    };
                    if parent_branch.children.contains_key(key) {
                        return Ok(if show_hint { Some("同层已存在同名键".to_string()) } else { None });
                    }
                    if parent.len() + 1 > MAX_DEPTH {
                        return Ok(if show_hint { Some(format!("超过最大深度 {MAX_DEPTH} 层")) } else { None });
                    }
                    if self.value_input.is_empty() {
                        let msg = match hint {
                            Some(FormField::Key) => Some(if self.is_secret { "请继续输入敏感值（必填）" } else { "请继续输入值" }.to_string()),
                            Some(FormField::Value) => Some(if self.is_secret { "敏感值不能为空" } else { "值不能为空" }.to_string()),
                            _ => None,
                        };
                        return Ok(msg);
                    }
                    let mut path = parent.clone();
                    path.push(key.to_string());
                    if self.is_secret {
                        let mut tmp = self.value_input.clone();
                        let sec = PlainSecret::from_str(&tmp);
                        zeroize_string(&mut tmp);
                        book.create_secret_leaf(&path, &sec, sealer, now, random)?;
                        book.set_secret_policy(&path, &self.policy.normalized())?;
                        clear_secret_input = true;
                    } else {
                        book.create_normal_leaf(&path, &self.value_input)?;
                    }
                    next_mode = Some(FormMode::EditLeaf { path });
                    mode_changed = true;
                    changed = true;
                    Ok(None)
                }
                FormMode::NewBranch { parent } => {
                    let key = self.key.trim();
                    if key.is_empty() {
                        return Ok(if hint == Some(FormField::Key) { Some("键名不能为空".to_string()) } else { None });
                    }
                    if let Err(e) = validate_key(key) {
                        return Ok(if hint == Some(FormField::Key) { Some(format!("键名不合法：{e}")) } else { None });
                    }
                    let Some(parent_branch) = book.branch_at(parent) else {
                        return Ok(if hint == Some(FormField::Key) { Some("父分支不存在".to_string()) } else { None });
                    };
                    if parent_branch.children.contains_key(key) {
                        return Ok(if hint == Some(FormField::Key) { Some("同层已存在同名键".to_string()) } else { None });
                    }
                    if parent.len() + 1 > MAX_DEPTH {
                        return Ok(if hint == Some(FormField::Key) { Some(format!("超过最大深度 {MAX_DEPTH} 层")) } else { None });
                    }
                    let mut path = parent.clone();
                    path.push(key.to_string());
                    book.insert_node(&path, Node::Branch(Branch::new()))?;
                    mode_changed = true;
                    changed = true;
                    Ok(None)
                }
                FormMode::Rename { parent, old_key } => {
                    let key = self.key.trim();
                    if key == old_key {
                        return Ok(None);
                    }
                    let show_hint = hint == Some(FormField::Key);
                    if let Err(e) = validate_key(key) {
                        return Ok(if show_hint { Some(format!("键名不合法：{e}")) } else { None });
                    }
                    match book.rename_child(parent, old_key, key) {
                        Ok(()) => {
                            next_mode = Some(FormMode::Rename { parent: parent.clone(), old_key: key.to_string() });
                            mode_changed = true;
                            changed = true;
                            Ok(None)
                        }
                        Err(e) => Ok(if show_hint { Some(format!("重命名失败：{e}")) } else { None }),
                    }
                }
                FormMode::EditLeaf { path } => {
                    match book.node_at(path).map(|n| n.kind()) {
                        Some(xon_core::snippets::model::NodeKind::Normal) => {
                            let cur = book.normal_value(path).unwrap_or("").to_string();
                            if cur != self.value_input {
                                book.set_normal_value(path, &self.value_input)?;
                                changed = true;
                            }
                        }
                        Some(xon_core::snippets::model::NodeKind::Secret) => {
                            let policy = self.policy.normalized();
                            if book.secret_at(path).map(|s| s.policy.clone()) != Some(policy.clone()) {
                                book.set_secret_policy(path, &policy)?;
                                changed = true;
                            }
                            if !self.value_input.is_empty() {
                                let mut tmp = self.value_input.clone();
                                let sec = PlainSecret::from_str(&tmp);
                                zeroize_string(&mut tmp);
                                book.replace_secret(path, &sec, sealer, now, random)?;
                                clear_secret_input = true;
                                changed = true;
                            }
                        }
                        _ => return Err("目标不是叶节点".to_string()),
                    }
                    Ok(None)
                }
            }
        })();
        match res {
            Ok(Some(msg)) => FormSaveOutcome::Invalid(msg),
            Ok(None) => {
                if !changed {
                    return FormSaveOutcome::Noop;
                }
                match book.save(storage) {
                    Ok(()) => FormSaveOutcome::Saved { mode_changed, next_mode, clear_secret_input },
                    Err(e) => {
                        let mut report = LoadReport::default();
                        *book = Book::from_doc(snapshot, sealer, &mut report);
                        FormSaveOutcome::Failed(format!("保存失败：{e}"))
                    }
                }
            }
            Err(e) => {
                let mut report = LoadReport::default();
                *book = Book::from_doc(snapshot, sealer, &mut report);
                FormSaveOutcome::Failed(format!("保存失败：{e}"))
            }
        }
    }

    /// True while the top input holds a secret being typed (renderer masks it,
    /// trace redacts it).
    pub fn is_secret_input(&self) -> bool {
        self.editing && self.editing_field == Some(FormField::Value) && self.is_secret
    }

    pub fn toggle_kind(&mut self) {
        self.is_secret = !self.is_secret;
        self.clear_value_input();
        if self.is_secret {
            self.policy = PasswordPolicy::default();
        }
        self.status = None;
    }

    pub fn classes_string(p: &PasswordPolicy) -> String {
        let mut s = String::new();
        if p.upper {
            s.push('U');
        }
        if p.lower {
            s.push('L');
        }
        if p.digits {
            s.push('D');
        }
        if p.symbols {
            s.push('S');
        }
        if s.is_empty() {
            s.push('L');
        }
        s
    }

    pub fn apply_classes(&mut self, text: &str) {
        let up = text.to_ascii_uppercase();
        let has = |c: char| up.contains(c);
        let upper = has('U');
        let lower = has('L');
        let digits = has('D');
        let symbols = has('S');
        if upper || lower || digits || symbols {
            self.policy.upper = upper;
            self.policy.lower = lower;
            self.policy.digits = digits;
            self.policy.symbols = symbols;
        }
    }

    fn masked_value(&self, prefix: &str, empty_hint: &str) -> String {
        if self.value_input.is_empty() {
            empty_hint.to_string()
        } else {
            format!("••••••••（{prefix}）")
        }
    }

    pub fn rows(&self) -> Vec<FormRow> {
        let mut rows = Vec::new();
        match &self.mode {
            FormMode::New { .. } => {
                rows.push(FormRow {
                    field: FormField::Key,
                    emoji: "🔑",
                    label: "键名".into(),
                    value: if self.key.trim().is_empty() { "（必填，回车编辑）".into() } else { self.key.clone() },
                });
                rows.push(FormRow {
                    field: FormField::Kind,
                    emoji: "🏷️",
                    label: "类型".into(),
                    value: if self.is_secret {
                        "敏感 · DPAPI 密文，提交即加密保存".into()
                    } else {
                        "普通 · 明文，提交即保存".into()
                    },
                });
                let val = if self.is_secret {
                    self.masked_value("已输入，回车即保存", "（必填，回车输入，输入时掩码）")
                } else if self.value_input.is_empty() {
                    "（必填，回车编辑）".into()
                } else {
                    self.value_input.replace('\n', " ↵ ")
                };
                rows.push(FormRow {
                    field: FormField::Value,
                    emoji: "📝",
                    label: "值".into(),
                    value: val,
                });
            }
            FormMode::NewBranch { .. } => {
                rows.push(FormRow {
                    field: FormField::Key,
                    emoji: "📁",
                    label: "分支名".into(),
                    value: if self.key.trim().is_empty() { "（必填，回车编辑）".into() } else { self.key.clone() },
                });
            }
            FormMode::Rename { .. } => {
                rows.push(FormRow {
                    field: FormField::Key,
                    emoji: "🔑",
                    label: "新键名".into(),
                    value: if self.key.trim().is_empty() { "（必填，回车编辑）".into() } else { self.key.clone() },
                });
            }
            FormMode::EditLeaf { .. } => {
                if !self.is_secret {
                    rows.push(FormRow {
                        field: FormField::Value,
                        emoji: "📝",
                        label: "值".into(),
                        value: if self.value_input.is_empty() {
                            "（空，回车编辑）".into()
                        } else {
                            self.value_input.replace('\n', " ↵ ")
                        },
                    });
                } else {
                    rows.push(FormRow {
                        field: FormField::Value,
                        emoji: "🔐",
                        label: "新值".into(),
                        value: self.masked_value("已输入，回车即替换", "留空 = 不修改"),
                    });
                    rows.push(FormRow {
                        field: FormField::Length,
                        emoji: "📏",
                        label: "密码长度".into(),
                        value: format!("{} 位（6–64）", self.policy.length),
                    });
                    rows.push(FormRow {
                        field: FormField::Classes,
                        emoji: "🔤",
                        label: "字符集".into(),
                        value: format!("{}（U大写 L小写 D数字 S符号）", Self::classes_string(&self.policy)),
                    });
                    rows.push(FormRow {
                        field: FormField::Exclude,
                        emoji: "🚫",
                        label: "排除易混".into(),
                        value: if self.policy.exclude_ambiguous { "开（排除 0 O 1 l I）".into() } else { "关".into() },
                    });
                    rows.push(FormRow {
                        field: FormField::Generate,
                        emoji: "✨",
                        label: "生成新密码".into(),
                        value: if self.has_pending {
                            "重新生成待确认密码并复制（旧密码不变）".into()
                        } else {
                            "生成待确认密码并复制（旧密码不变）".into()
                        },
                    });
                    if self.has_pending {
                        rows.push(FormRow {
                            field: FormField::CopyPending,
                            emoji: "📋",
                            label: "复制待确认密码".into(),
                            value: "重新复制已持久化的待确认密码".into(),
                        });
                        rows.push(FormRow {
                            field: FormField::ConfirmPending,
                            emoji: "✅",
                            label: "确认改密成功".into(),
                            value: "目标系统改密成功后确认：更新密码与修改时间".into(),
                        });
                        rows.push(FormRow {
                            field: FormField::CancelPending,
                            emoji: "❌",
                            label: "放弃待确认".into(),
                            value: "丢弃待确认密码，旧密码保持不变".into(),
                        });
                    }
                }
            }
        }
        rows.push(FormRow {
            field: FormField::Close,
            emoji: "↩️",
            label: "关闭".into(),
            value: "已提交更改自动保存（Esc）".into(),
        });
        rows
    }

    pub fn field_text(&self, f: FormField) -> String {
        match f {
            FormField::Key => self.key.clone(),
            FormField::Value => {
                if self.is_secret {
                    String::new()
                } else {
                    self.value_input.clone()
                }
            }
            FormField::Length => self.policy.length.to_string(),
            FormField::Classes => Self::classes_string(&self.policy),
            // Secret input always starts empty when editing.
            _ => String::new(),
        }
    }

    pub fn apply_field_text(&mut self, f: FormField, text: String) {
        match f {
            FormField::Key => self.key = text.trim().to_string(),
            FormField::Value => {
                self.clear_value_input();
                self.value_input = text;
            }
            FormField::Length => {
                if let Ok(n) = text.trim().parse::<u8>() {
                    self.policy.length = n.clamp(6, 64);
                }
            }
            FormField::Classes => self.apply_classes(&text),
            _ => {}
        }
    }
}

impl Drop for FormState {
    fn drop(&mut self) {
        self.clear_value_input();
        self.clear_edit_draft();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xon_core::snippets::storage::{JsonSnippetStorage, StoredDoc};

    #[test]
    fn new_form_toggles_kind_and_never_renders_secret_input() {
        let mut f = FormState::new(vec!["医院".into()]);
        f.apply_field_text(FormField::Key, " 密码 ".into());
        assert_eq!(f.key, "密码");
        f.toggle_kind();
        assert!(f.is_secret);
        f.editing = true;
        f.editing_field = Some(FormField::Value);
        f.apply_field_text(FormField::Value, "Sup3rSecret!".into());
        assert_eq!(f.field_text(FormField::Value), "");
        assert!(f.is_secret_input());
        let rows = f.rows();
        for r in &rows {
            assert!(!r.value.contains("Sup3rSecret"), "row {} leaked", r.label);
        }
        let val = rows.iter().find(|r| r.field == FormField::Value).unwrap();
        assert!(val.value.contains("••"));
        f.clear_value_input();
        assert!(f.value_input.is_empty());
    }

    #[test]
    fn edit_secret_starts_empty_and_empty_means_unchanged() {
        let f = FormState::edit_leaf(
            vec!["医院".into(), "密码".into()],
            "密码",
            true,
            Some("should-not-be-used"),
            false,
            PasswordPolicy::default(),
        );
        assert!(f.value_input.is_empty());
        assert_eq!(f.field_text(FormField::Value), "");
        let rows = f.rows();
        let val = rows.iter().find(|r| r.field == FormField::Value).unwrap();
        assert_eq!(val.value, "留空 = 不修改");
        assert!(!rows.iter().any(|r| r.field == FormField::ConfirmPending));
        let mut f = f;
        f.has_pending = true;
        let fields: Vec<FormField> = f.rows().into_iter().map(|r| r.field).collect();
        assert!(fields.contains(&FormField::CopyPending));
        assert!(fields.contains(&FormField::ConfirmPending));
        assert!(fields.contains(&FormField::CancelPending));
    }

    #[test]
    fn normal_edit_prefills_value_and_rename_prefills_key() {
        let f = FormState::edit_leaf(vec!["公司".into(), "地址".into()], "地址", false, Some("北京市"), false, PasswordPolicy::default());
        assert_eq!(f.field_text(FormField::Value), "北京市");
        assert!(!f.is_secret_input());
        let r = FormState::rename(vec![], "旧键");
        assert_eq!(r.key, "旧键");
        assert_eq!(r.field_text(FormField::Key), "旧键");
        assert!(!r.rows().iter().any(|x| x.field == FormField::Value));
    }

    #[test]
    fn every_form_mode_ends_with_autosave_close_row_without_save_row() {
        let forms = vec![
            FormState::new(vec!["医院".into()]),
            FormState::new_branch(vec!["医院".into()]),
            FormState::edit_leaf(vec!["公司".into(), "地址".into()], "地址", false, Some("x"), false, PasswordPolicy::default()),
            FormState::edit_leaf(vec!["公司".into(), "密码".into()], "密码", true, None, false, PasswordPolicy::default()),
            FormState::rename(vec![], "旧键"),
        ];
        for f in forms {
            let rows = f.rows();
            let last = rows.last().unwrap();
            assert_eq!(last.field, FormField::Close);
            assert!(last.value.contains("自动保存"));
            assert_eq!(rows.iter().filter(|r| r.field == FormField::Close).count(), 1);
        }
    }

    #[test]
    fn policy_edits_clamp_and_parse() {
        let mut f = FormState::edit_leaf(vec!["x".into()], "密码", true, None, false, PasswordPolicy::default());
        f.apply_field_text(FormField::Length, "200".into());
        assert_eq!(f.policy.length, 64);
        f.apply_field_text(FormField::Length, "x".into());
        assert_eq!(f.policy.length, 64);
        f.apply_field_text(FormField::Classes, "LD".into());
        assert!(f.policy.lower && f.policy.digits && !f.policy.upper && !f.policy.symbols);
        f.apply_field_text(FormField::Classes, "??".into());
        assert!(f.policy.lower && f.policy.digits);
    }

    struct XorSealer;
    impl SecretSealer for XorSealer {
        fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
            Ok(plaintext.iter().map(|b| b ^ 0x5a).collect())
        }
        fn unseal(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
            Ok(ciphertext.iter().map(|b| b ^ 0x5a).collect())
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("xon-snipform-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn empty_book(sealer: &XorSealer) -> Book {
        Book::from_doc(StoredDoc::default(), sealer, &mut LoadReport::default())
    }

    #[test]
    fn field_commit_persists_normal_edit_and_new_leaf() {
        let dir = temp_dir("commit");
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorSealer;
        let mut rng = || [7u8; 32];
        let mut book = empty_book(&sealer);
        book.create_normal_leaf(&["账号".into()], "old").unwrap();
        book.save(&storage).unwrap();

        // EditLeaf normal: committing the field (apply_field_text + save) writes.
        let mut f = FormState::edit_leaf(vec!["账号".into()], "账号", false, Some("old"), false, PasswordPolicy::default());
        f.apply_field_text(FormField::Value, "new".into());
        let out = f.save(&mut book, &sealer, 10, &storage, &mut rng, Some(FormField::Value));
        assert!(matches!(out, FormSaveOutcome::Saved { mode_changed: false, clear_secret_input: false, .. }));
        let (loaded, _) = Book::load(&storage, &sealer);
        assert_eq!(loaded.normal_value(&["账号".into()]), Some("new"));

        // Re-committing unchanged text is a no-op.
        let same = FormState::edit_leaf(vec!["账号".into()], "账号", false, Some("new"), false, PasswordPolicy::default());
        assert_eq!(same.save(&mut book, &sealer, 11, &storage, &mut rng, Some(FormField::Value)), FormSaveOutcome::Noop);

        // New normal leaf: key + value valid -> written, mode switches to EditLeaf.
        let mut nf = FormState::new(vec![]);
        nf.apply_field_text(FormField::Key, "站点".into());
        nf.apply_field_text(FormField::Value, "https://example.com".into());
        let out = nf.save(&mut book, &sealer, 20, &storage, &mut rng, Some(FormField::Value));
        match out {
            FormSaveOutcome::Saved { mode_changed: true, next_mode: Some(FormMode::EditLeaf { path }), clear_secret_input: false } => {
                assert_eq!(path, vec!["站点".to_string()]);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }
        let (loaded, _) = Book::load(&storage, &sealer);
        assert_eq!(loaded.normal_value(&["站点".into()]), Some("https://example.com"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_branch_form_creates_empty_branch_and_rejects_bad_keys() {
        let dir = temp_dir("newbranch");
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorSealer;
        let mut rng = || [1u8; 32];
        let mut book = empty_book(&sealer);
        book.create_normal_leaf(&["账号".into()], "zhangsan").unwrap();
        book.save(&storage).unwrap();
        let before = std::fs::read(storage.path()).unwrap();

        // Empty key commit is rejected in-form.
        let mut f = FormState::new_branch(vec![]);
        assert_eq!(
            f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Key)),
            FormSaveOutcome::Invalid("键名不能为空".into())
        );
        f.apply_field_text(FormField::Key, "$bad".into());
        match f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Key)) {
            FormSaveOutcome::Invalid(msg) => assert!(msg.contains("键名不合法"), "{msg}"),
            other => panic!("unexpected: {other:?}"),
        }
        f.apply_field_text(FormField::Key, "账号".into());
        assert_eq!(
            f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Key)),
            FormSaveOutcome::Invalid("同层已存在同名键".into())
        );
        assert_eq!(std::fs::read(storage.path()).unwrap(), before);

        f.apply_field_text(FormField::Key, "常州二院".into());
        let out = f.save(&mut book, &sealer, 2, &storage, &mut rng, Some(FormField::Key));
        assert!(matches!(out, FormSaveOutcome::Saved { mode_changed: true, next_mode: None, .. }));
        let (loaded, _) = Book::load(&storage, &sealer);
        assert!(loaded.branch_at(&["常州二院".into()]).is_some_and(|b| b.children.is_empty()));

        // Nested branch under the freshly created (empty) branch.
        let mut child = FormState::new_branch(vec!["常州二院".into()]);
        child.apply_field_text(FormField::Key, "堡垒机".into());
        assert!(matches!(
            child.save(&mut book, &sealer, 3, &storage, &mut rng, Some(FormField::Key)),
            FormSaveOutcome::Saved { mode_changed: true, next_mode: None, .. }
        ));
        let (loaded, _) = Book::load(&storage, &sealer);
        assert!(loaded.branch_at(&["常州二院".into(), "堡垒机".into()]).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_new_does_not_write_and_reports_reason() {
        let dir = temp_dir("invalid");
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorSealer;
        let mut rng = || [9u8; 32];
        let mut book = empty_book(&sealer);
        book.create_normal_leaf(&["账号".into()], "zhangsan").unwrap();
        book.save(&storage).unwrap();
        let before = std::fs::read(storage.path()).unwrap();

        // Empty key on key commit.
        let mut f = FormState::new(vec![]);
        f.apply_field_text(FormField::Value, "v".into());
        assert_eq!(
            f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Key)),
            FormSaveOutcome::Invalid("键名不能为空".into())
        );
        // Reserved `$` key.
        let mut f = FormState::new(vec![]);
        f.apply_field_text(FormField::Key, "$bad".into());
        f.apply_field_text(FormField::Value, "v".into());
        match f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Key)) {
            FormSaveOutcome::Invalid(msg) => assert!(msg.contains("键名不合法"), "{msg}"),
            other => panic!("unexpected: {other:?}"),
        }
        // Duplicate sibling key.
        let mut f = FormState::new(vec![]);
        f.apply_field_text(FormField::Key, "账号".into());
        f.apply_field_text(FormField::Value, "v".into());
        assert_eq!(
            f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Key)),
            FormSaveOutcome::Invalid("同层已存在同名键".into())
        );
        // Normal leaf: key committed but value still empty.
        let mut f = FormState::new(vec![]);
        f.apply_field_text(FormField::Key, "新键".into());
        assert_eq!(
            f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Key)),
            FormSaveOutcome::Invalid("请继续输入值".into())
        );
        assert_eq!(
            f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Value)),
            FormSaveOutcome::Invalid("值不能为空".into())
        );
        // Secret leaf with no value: key commit and value commit both refuse.
        let mut f = FormState::new(vec![]);
        f.toggle_kind();
        f.apply_field_text(FormField::Key, "密码".into());
        assert_eq!(
            f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Key)),
            FormSaveOutcome::Invalid("请继续输入敏感值（必填）".into())
        );
        assert_eq!(
            f.save(&mut book, &sealer, 1, &storage, &mut rng, Some(FormField::Value)),
            FormSaveOutcome::Invalid("敏感值不能为空".into())
        );
        // Every refused attempt left the file content untouched (no write, no .bak).
        assert_eq!(std::fs::read(storage.path()).unwrap(), before);

        // Secret leaf with a valid value writes ciphertext (no plaintext on disk).
        f.apply_field_text(FormField::Value, "Sup3rSecret!".into());
        let out = f.save(&mut book, &sealer, 2, &storage, &mut rng, Some(FormField::Value));
        assert!(matches!(out, FormSaveOutcome::Saved { mode_changed: true, clear_secret_input: true, .. }));
        let raw = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!raw.contains("Sup3rSecret!"));
        assert!(book.secret_at(&["密码".into()]).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn secret_replaced_only_after_field_commit() {
        let dir = temp_dir("secret");
        let storage = JsonSnippetStorage::new(&dir);
        let sealer = XorSealer;
        let mut rng = || [5u8; 32];
        let mut book = empty_book(&sealer);
        book.create_secret_leaf(&["密码".into()], &PlainSecret::from_str("oldpass"), &sealer, 1, &mut rng).unwrap();
        book.save(&storage).unwrap();
        let before = book.secret_at(&["密码".into()]).unwrap().secret_enc.clone();

        // While typing (not committed) value_input stays empty: hide/flush is a Noop
        // and the stored ciphertext is unchanged.
        let mut f = FormState::edit_leaf(vec!["密码".into()], "密码", true, None, false, PasswordPolicy::default());
        f.editing = true;
        f.editing_field = Some(FormField::Value);
        assert_eq!(f.save(&mut book, &sealer, 2, &storage, &mut rng, None), FormSaveOutcome::Noop);
        assert_eq!(book.secret_at(&["密码".into()]).unwrap().secret_enc, before);

        // Esc cancel discards the draft without touching value_input either.
        f.editing = false;
        f.editing_field = None;
        f.clear_edit_draft();
        assert_eq!(f.save(&mut book, &sealer, 2, &storage, &mut rng, None), FormSaveOutcome::Noop);
        assert_eq!(book.secret_at(&["密码".into()]).unwrap().secret_enc, before);

        // Field commit applies the text, then save encrypts and replaces once.
        f.apply_field_text(FormField::Value, "newpass".into());
        let out = f.save(&mut book, &sealer, 3, &storage, &mut rng, Some(FormField::Value));
        assert!(matches!(out, FormSaveOutcome::Saved { clear_secret_input: true, .. }));
        let after = book.secret_at(&["密码".into()]).unwrap().secret_enc.clone();
        assert_ne!(after, before);
        let raw = std::fs::read_to_string(storage.path()).unwrap();
        assert!(!raw.contains("newpass") && !raw.contains("oldpass"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_failure_rolls_back_and_retry_after_fixing_storage_succeeds() {
        let dir = temp_dir("fail");
        let good = JsonSnippetStorage::new(&dir);
        let sealer = XorSealer;
        let mut rng = || [3u8; 32];
        let mut book = empty_book(&sealer);
        book.create_normal_leaf(&["账号".into()], "old").unwrap();
        book.save(&good).unwrap();
        let before = std::fs::read(good.path()).unwrap();

        // Block the atomic temp path with a directory so the write fails.
        let blocker = good.path().with_extension("json.tmp");
        std::fs::create_dir_all(&blocker).unwrap();
        let mut f = FormState::edit_leaf(vec!["账号".into()], "账号", false, Some("old"), false, PasswordPolicy::default());
        f.apply_field_text(FormField::Value, "new".into());
        match f.save(&mut book, &sealer, 10, &good, &mut rng, Some(FormField::Value)) {
            FormSaveOutcome::Failed(msg) => assert!(msg.starts_with("保存失败："), "{msg}"),
            other => panic!("unexpected: {other:?}"),
        }
        // Book rolled back: in-memory value is old again, disk unchanged.
        assert_eq!(book.normal_value(&["账号".into()]), Some("old"));
        assert_eq!(std::fs::read(good.path()).unwrap(), before);
        // Form keeps the committed text after failure so the retry can succeed.
        assert_eq!(f.value_input, "new");
        std::fs::remove_dir_all(&blocker).unwrap();
        let retry = f.save(&mut book, &sealer, 11, &good, &mut rng, Some(FormField::Value));
        assert!(matches!(retry, FormSaveOutcome::Saved { .. }));
        let (loaded, _) = Book::load(&good, &sealer);
        assert_eq!(loaded.normal_value(&["账号".into()]), Some("new"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
