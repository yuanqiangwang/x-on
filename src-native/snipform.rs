//! In-window KV editor form state (pure data; rendering/actions live in main.rs).
//!
//! Modes:
//! - New: create a key-value pair in the current branch (choose normal/sensitive)
//! - Rename: rename an existing key in a branch
//! - EditLeaf: edit a leaf value; sensitive leaves never prefill plaintext and
//!   leave-empty means unchanged; input replaces on save.

use xon_core::snippets::generator::zeroize_string;
use xon_core::snippets::model::PasswordPolicy;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormMode {
    New { parent: Vec<String> },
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
            has_pending,
            status: None,
        }
    }

    pub fn clear_value_input(&mut self) {
        zeroize_string(&mut self.value_input);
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
                        "敏感 · DPAPI 密文，回车自动加密保存".into()
                    } else {
                        "普通 · 明文，输入即自动保存".into()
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
            value: "更改已自动保存（Esc）".into(),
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            FormState::edit_leaf(vec!["公司".into(), "地址".into()], "地址", false, Some("x"), false, PasswordPolicy::default()),
            FormState::edit_leaf(vec!["公司".into(), "密码".into()], "密码", true, None, false, PasswordPolicy::default()),
            FormState::rename(vec![], "旧键"),
        ];
        for f in forms {
            let rows = f.rows();
            let last = rows.last().unwrap();
            assert_eq!(last.field, FormField::Close);
            assert!(last.value.contains("已自动保存"));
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
}
