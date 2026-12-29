//! In-window snippet editor form state (pure data; rendering/actions live in main.rs).

use xon_core::snippets::generator::zeroize_string;
use xon_core::snippets::model::{join_list, split_list, PasswordPolicy, Snippet, SnippetKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormField {
    Kind,
    Name,
    Aliases,
    Tags,
    Address,
    Account,
    Body,
    Password,
    Length,
    Classes,
    Exclude,
    Generate,
    CopyPending,
    ConfirmPending,
    CancelPending,
    Save,
    Cancel,
}

impl FormField {
    pub fn editable(self) -> bool {
        matches!(
            self,
            FormField::Name
                | FormField::Aliases
                | FormField::Tags
                | FormField::Address
                | FormField::Account
                | FormField::Body
                | FormField::Password
                | FormField::Length
                | FormField::Classes
        )
    }
}

pub struct FormRow {
    pub field: FormField,
    pub emoji: &'static str,
    pub label: String,
    pub value: String,
}

pub struct FormState {
    pub id: Option<String>,
    pub kind: SnippetKind,
    pub name: String,
    pub aliases: String,
    pub tags: String,
    pub address: String,
    pub account: String,
    pub body: String,
    /// Typed replacement password (only held until save; zeroized on clear/drop).
    pub password_input: String,
    pub policy: PasswordPolicy,
    pub active: usize,
    pub editing: bool,
    pub editing_field: Option<FormField>,
    pub has_pending: bool,
    pub status: Option<String>,
}

impl FormState {
    pub fn new(kind: SnippetKind) -> Self {
        Self {
            id: None,
            kind,
            name: String::new(),
            aliases: String::new(),
            tags: String::new(),
            address: String::new(),
            account: String::new(),
            body: String::new(),
            password_input: String::new(),
            policy: PasswordPolicy::default(),
            active: 0,
            editing: false,
            editing_field: None,
            has_pending: false,
            status: None,
        }
    }

    pub fn from_snippet(s: &Snippet) -> Self {
        Self {
            id: Some(s.id.clone()),
            kind: s.kind,
            name: s.name.clone(),
            aliases: join_list(&s.aliases),
            tags: join_list(&s.tags),
            address: s.address.clone(),
            account: s.account.clone(),
            body: s.body.clone(),
            password_input: String::new(),
            policy: s.policy.clone(),
            active: 0,
            editing: false,
            editing_field: None,
            has_pending: s.has_pending(),
            status: None,
        }
    }

    pub fn clear_password_input(&mut self) {
        zeroize_string(&mut self.password_input);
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

    pub fn rows(&self) -> Vec<FormRow> {
        let mut rows = Vec::new();
        let kind_value = if self.kind == SnippetKind::Sensitive {
            "敏感 · 密码仅 DPAPI 密文落盘".to_string()
        } else {
            "普通 · 正文明文存储".to_string()
        };
        rows.push(FormRow { field: FormField::Kind, emoji: "🏷️", label: "类型".into(), value: kind_value });
        rows.push(FormRow {
            field: FormField::Name,
            emoji: "📄",
            label: "名称".into(),
            value: if self.name.trim().is_empty() { "（必填，回车编辑）".into() } else { self.name.clone() },
        });
        rows.push(FormRow {
            field: FormField::Aliases,
            emoji: "🆔",
            label: "ID / 别名".into(),
            value: if self.aliases.trim().is_empty() { "（可多个，逗号分隔）".into() } else { self.aliases.clone() },
        });
        rows.push(FormRow {
            field: FormField::Tags,
            emoji: "#️⃣",
            label: "标签".into(),
            value: if self.tags.trim().is_empty() { "（逗号分隔）".into() } else { self.tags.clone() },
        });
        rows.push(FormRow {
            field: FormField::Address,
            emoji: "🔗",
            label: "地址".into(),
            value: if self.address.trim().is_empty() { "（仅 http/https）".into() } else { self.address.clone() },
        });
        rows.push(FormRow {
            field: FormField::Account,
            emoji: "👤",
            label: "账号".into(),
            value: if self.account.trim().is_empty() { "（可选）".into() } else { self.account.clone() },
        });
        if self.kind == SnippetKind::Sensitive {
            let pw_val = if self.password_input.is_empty() {
                "留空 = 不修改".to_string()
            } else {
                "••••••••（已输入，保存时替换）".to_string()
            };
            rows.push(FormRow { field: FormField::Password, emoji: "🔑", label: "新密码".into(), value: pw_val });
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
        } else {
            let body_val = if self.body.trim().is_empty() {
                "（必填，回车编辑）".to_string()
            } else {
                self.body.replace('\n', " ↵ ")
            };
            rows.push(FormRow { field: FormField::Body, emoji: "📝", label: "正文".into(), value: body_val });
        }
        rows.push(FormRow { field: FormField::Save, emoji: "💾", label: "保存".into(), value: "写入 snippets.json".into() });
        rows.push(FormRow { field: FormField::Cancel, emoji: "↩️", label: "返回".into(), value: "不保存当前修改".into() });
        rows
    }

    pub fn field_text(&self, f: FormField) -> String {
        match f {
            FormField::Name => self.name.clone(),
            FormField::Aliases => self.aliases.clone(),
            FormField::Tags => self.tags.clone(),
            FormField::Address => self.address.clone(),
            FormField::Account => self.account.clone(),
            FormField::Body => self.body.clone(),
            FormField::Length => self.policy.length.to_string(),
            FormField::Classes => Self::classes_string(&self.policy),
            // Password field always starts empty (leave empty = unchanged).
            FormField::Password | _ => String::new(),
        }
    }

    pub fn apply_field_text(&mut self, f: FormField, text: String) {
        match f {
            FormField::Name => self.name = text,
            FormField::Aliases => self.aliases = text,
            FormField::Tags => self.tags = text,
            FormField::Address => self.address = text,
            FormField::Account => self.account = text,
            FormField::Body => self.body = text,
            FormField::Length => {
                if let Ok(n) = text.trim().parse::<u8>() {
                    self.policy.length = n.clamp(6, 64);
                }
            }
            FormField::Classes => self.apply_classes(&text),
            FormField::Password => {
                self.clear_password_input();
                self.password_input = text;
            }
            _ => {}
        }
    }

    pub fn aliases_list(&self) -> Vec<String> {
        split_list(&self.aliases)
    }

    pub fn tags_list(&self) -> Vec<String> {
        split_list(&self.tags)
    }
}

impl Drop for FormState {
    fn drop(&mut self) {
        self.clear_password_input();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_field_is_always_masked_and_empty_when_editing() {
        let mut f = FormState::new(SnippetKind::Sensitive);
        f.apply_field_text(FormField::Password, "Sup3rSecret!".to_string());
        assert_eq!(f.field_text(FormField::Password), "");
        let rows = f.rows();
        let pw = rows.iter().find(|r| r.field == FormField::Password).unwrap();
        assert!(!pw.value.contains("Sup3rSecret"));
        assert!(pw.value.contains("••"));
        // Other fields never see the password either.
        for r in &rows {
            assert!(!r.value.contains("Sup3rSecret"), "row {} leaked", r.label);
        }
        assert!(rows.iter().any(|r| r.field == FormField::Generate));
        assert!(!rows.iter().any(|r| r.field == FormField::ConfirmPending));
        f.clear_password_input();
        assert!(f.password_input.is_empty());
        let rows = f.rows();
        let pw = rows.iter().find(|r| r.field == FormField::Password).unwrap();
        assert_eq!(pw.value, "留空 = 不修改");
    }

    #[test]
    fn pending_rows_and_policy_edits() {
        let mut f = FormState::new(SnippetKind::Sensitive);
        f.has_pending = true;
        let fields: Vec<FormField> = f.rows().into_iter().map(|r| r.field).collect();
        assert!(fields.contains(&FormField::CopyPending));
        assert!(fields.contains(&FormField::ConfirmPending));
        assert!(fields.contains(&FormField::CancelPending));
        f.apply_field_text(FormField::Length, "200".into());
        assert_eq!(f.policy.length, 64);
        f.apply_field_text(FormField::Length, "x".into());
        assert_eq!(f.policy.length, 64);
        f.apply_field_text(FormField::Classes, "LD".into());
        assert!(f.policy.lower && f.policy.digits && !f.policy.upper && !f.policy.symbols);
        f.apply_field_text(FormField::Classes, "??".into());
        assert!(f.policy.lower && f.policy.digits, "invalid input keeps previous classes");
        f.apply_field_text(FormField::Exclude, "ignored".into());
        let normal = FormState::new(SnippetKind::Normal);
        assert!(!normal.rows().iter().any(|r| r.field == FormField::Password));
    }

    #[test]
    fn from_snippet_does_not_copy_ciphertext_into_form() {
        let mut s = Snippet::new_sensitive("医院", "u", 1);
        s.id = "fixed".into();
        s.password_enc = Some("ZW5j".into());
        s.aliases = vec!["A".into(), "B".into()];
        let f = FormState::from_snippet(&s);
        assert_eq!(f.id.as_deref(), Some("fixed"));
        assert!(f.password_input.is_empty());
        assert_eq!(f.field_text(FormField::Password), "");
        assert!(f.aliases.contains('A') && f.aliases.contains('B'));
    }
}
