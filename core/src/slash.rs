//! `/` command table & filtering — port of `src/commands.ts` (data + pure rules only).

use crate::config::MaterialPref;
use crate::palettes::PALETTES;
use crate::theme::{ThemeChoice, ThemePref};

/// Structured intent carried by commands and their options.
///
/// Search keys and display labels live on `CommandOption`; this type carries only
/// what executing or previewing an item should do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandAction {
    ThemePref(ThemePref),
    Palette(String), // palette id
    DefaultColors,
    OpenConfig,
    Material(MaterialPref),
}

impl CommandAction {
    /// Theme choice for preview/commit of theme-related actions; `None` for actions
    /// that do not drive theme preview (e.g. opening settings or switching material).
    pub fn theme_choice(&self) -> Option<ThemeChoice> {
        match self {
            CommandAction::ThemePref(pref) => Some(ThemeChoice::Theme(pref.as_str().to_string())),
            CommandAction::Palette(id) => Some(ThemeChoice::Palette(id.clone())),
            CommandAction::DefaultColors => Some(ThemeChoice::Default),
            CommandAction::OpenConfig | CommandAction::Material(_) => None,
        }
    }

    /// Material preference for preview/commit of material actions; `None` otherwise.
    pub fn material_pref(&self) -> Option<MaterialPref> {
        match self {
            CommandAction::Material(m) => Some(*m),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOption {
    /// Search key matched by prefix in `filter_options`; also the fallback display text.
    pub search_key: String,
    pub label: Option<String>,
    pub hint: String,
    pub emoji: String,
    pub action: CommandAction,
}

impl CommandOption {
    pub fn display_label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.search_key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDef {
    pub name: &'static str,
    pub hint: &'static str,
    pub emoji: &'static str,
    /// Direct action for leaf commands; `None` for commands with sub-options.
    pub action: Option<CommandAction>,
    pub options: Vec<CommandOption>,
}

impl CommandDef {
    pub fn has_options(&self) -> bool {
        !self.options.is_empty()
    }
}

pub fn build_commands() -> Vec<CommandDef> {
    let theme_options: Vec<CommandOption> = [ThemePref::Auto, ThemePref::Light, ThemePref::Dark]
        .iter()
        .map(|pref| {
            let (hint, emoji) = match *pref {
                ThemePref::Light => ("固定浅色", "☀️"),
                ThemePref::Dark => ("固定深色", "🌙"),
                ThemePref::Auto => ("跟随 Windows", "🔄"),
            };
            CommandOption {
                search_key: pref.as_str().to_string(),
                label: None,
                hint: hint.to_string(),
                emoji: emoji.to_string(),
                action: CommandAction::ThemePref(*pref),
            }
        })
        .collect();

    let mut theme_opts = theme_options;
    for p in PALETTES.iter() {
        theme_opts.push(CommandOption {
            search_key: p.id.to_string(),
            label: Some(p.label.to_string()),
            hint: p.hint.to_string(),
            emoji: p.emoji.to_string(),
            action: CommandAction::Palette(p.id.to_string()),
        });
    }
    theme_opts.push(CommandOption {
        search_key: "default".to_string(),
        label: Some("默认配色".to_string()),
        hint: "主题默认值".to_string(),
        emoji: "🎨".to_string(),
        action: CommandAction::DefaultColors,
    });
    for (key, label, hint, emoji, m) in [
        ("opaque", "材质 · 不透明", "默认不透明底", "⬜", MaterialPref::Opaque),
        ("acrylic", "材质 · Acrylic", "半透明毛玻璃", "💠", MaterialPref::Acrylic),
    ] {
        theme_opts.push(CommandOption {
            search_key: key.to_string(),
            label: Some(label.to_string()),
            hint: hint.to_string(),
            emoji: emoji.to_string(),
            action: CommandAction::Material(m),
        });
    }

    vec![
        CommandDef {
            name: "theme",
            hint: "切换主题与配色",
            emoji: "🌗",
            action: None,
            options: theme_opts,
        },
        CommandDef {
            name: "light",
            hint: "切到浅色",
            emoji: "☀️",
            action: Some(CommandAction::ThemePref(ThemePref::Light)),
            options: Vec::new(),
        },
        CommandDef {
            name: "dark",
            hint: "切到深色",
            emoji: "🌙",
            action: Some(CommandAction::ThemePref(ThemePref::Dark)),
            options: Vec::new(),
        },
        CommandDef {
            name: "auto",
            hint: "跟随 Windows",
            emoji: "🔄",
            action: Some(CommandAction::ThemePref(ThemePref::Auto)),
            options: Vec::new(),
        },
        CommandDef {
            name: "config",
            hint: "打开 settings.json",
            emoji: "📄",
            action: Some(CommandAction::OpenConfig),
            options: Vec::new(),
        },
    ]
}

pub fn filter_commands<'a>(commands: &'a [CommandDef], query: &str) -> Vec<&'a CommandDef> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return commands.iter().collect();
    }
    let mut prefix = Vec::new();
    let mut contains = Vec::new();
    for c in commands {
        let name = c.name.to_lowercase();
        if name.starts_with(&q) {
            prefix.push(c);
        } else if name.contains(&q) {
            contains.push(c);
        }
    }
    prefix.extend(contains);
    prefix
}

pub fn filter_options<'a>(options: &'a [CommandOption], query: &str) -> Vec<&'a CommandOption> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return options.iter().collect();
    }
    options
        .iter()
        .filter(|o| {
            o.search_key.to_lowercase().starts_with(&q)
                || o.label.as_deref().unwrap_or("").to_lowercase().starts_with(&q)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_table_structure_and_leaf_actions() {
        let cmds = build_commands();
        assert_eq!(cmds.iter().map(|c| c.name).collect::<Vec<_>>(), ["theme", "light", "dark", "auto", "config"]);
        assert_eq!(cmds[0].action, None);
        assert!(cmds[0].has_options());
        assert_eq!(cmds[0].options.len(), 3 + 5 + 1 + 2);

        for (c, want) in cmds[1..].iter().zip([
            CommandAction::ThemePref(ThemePref::Light),
            CommandAction::ThemePref(ThemePref::Dark),
            CommandAction::ThemePref(ThemePref::Auto),
            CommandAction::OpenConfig,
        ]) {
            assert_eq!(c.action, Some(want));
            assert!(c.options.is_empty() && !c.has_options());
        }

        assert_eq!(filter_commands(&cmds, "").len(), 5);
        assert_eq!(filter_commands(&cmds, " th ")[0].name, "theme");
        assert_eq!(filter_commands(&cmds, "n").len(), 1); // only "config" contains 'n'
    }

    #[test]
    fn theme_options_order_labels_hints_emoji_and_actions() {
        let cmds = build_commands();
        let opts = &cmds[0].options;

        let expected_head = [
            ("auto", "auto", "跟随 Windows", "🔄", ThemePref::Auto),
            ("light", "light", "固定浅色", "☀️", ThemePref::Light),
            ("dark", "dark", "固定深色", "🌙", ThemePref::Dark),
        ];
        for (i, (key, label, hint, emoji, pref)) in expected_head.into_iter().enumerate() {
            let o = &opts[i];
            assert_eq!(o.search_key, key);
            assert_eq!(o.display_label(), label);
            assert_eq!(o.hint, hint);
            assert_eq!(o.emoji, emoji);
            assert_eq!(o.action, CommandAction::ThemePref(pref));
            assert_eq!(o.action.theme_choice(), Some(ThemeChoice::Theme(pref.as_str().to_string())));
        }

        for (j, p) in PALETTES.iter().enumerate() {
            let o = &opts[3 + j];
            assert_eq!(o.search_key, p.id);
            assert_eq!(o.display_label(), p.label);
            assert_eq!(o.hint, p.hint);
            assert_eq!(o.emoji, p.emoji);
            assert_eq!(o.action, CommandAction::Palette(p.id.to_string()));
            assert_eq!(o.action.theme_choice(), Some(ThemeChoice::Palette(p.id.to_string())));
        }

        let default_opt = &opts[8];
        assert_eq!(default_opt.search_key, "default");
        assert_eq!(default_opt.display_label(), "默认配色");
        assert_eq!(default_opt.hint, "主题默认值");
        assert_eq!(default_opt.emoji, "🎨");
        assert_eq!(default_opt.action, CommandAction::DefaultColors);
        assert_eq!(default_opt.action.theme_choice(), Some(ThemeChoice::Default));

        let expected_tail = [
            ("opaque", "材质 · 不透明", "默认不透明底", "⬜", MaterialPref::Opaque),
            ("acrylic", "材质 · Acrylic", "半透明毛玻璃", "💠", MaterialPref::Acrylic),
        ];
        for (j, (key, label, hint, emoji, mat)) in expected_tail.into_iter().enumerate() {
            let o = &opts[9 + j];
            assert_eq!(o.search_key, key);
            assert_eq!(o.display_label(), label);
            assert_eq!(o.hint, hint);
            assert_eq!(o.emoji, emoji);
            assert_eq!(o.action, CommandAction::Material(mat));
            assert_eq!(o.action.material_pref(), Some(mat));
            assert_eq!(o.action.theme_choice(), None);
        }
        assert_eq!(CommandAction::OpenConfig.theme_choice(), None);
        assert_eq!(CommandAction::OpenConfig.material_pref(), None);
    }

    #[test]
    fn filter_options_prefix_only() {
        let cmds = build_commands();
        let opts = &cmds[0].options;
        let ocean = filter_options(opts, "oc");
        assert_eq!(ocean.len(), 1);
        assert_eq!(ocean[0].search_key, "ocean");
        let o_prefix = filter_options(opts, "o");
        assert_eq!(o_prefix.len(), 2);
        assert_eq!(o_prefix[0].search_key, "ocean");
        assert_eq!(o_prefix[1].search_key, "opaque");
        assert_eq!(ocean[0].action, CommandAction::Palette("ocean".into()));
        assert!(filter_options(opts, "ark").is_empty()); // dark contains "ark" but prefix filter rejects
        assert_eq!(filter_options(opts, "OCE")[0].search_key, "ocean"); // case-insensitive
        assert_eq!(filter_options(opts, "深")[0].search_key, "ocean"); // 深 prefixes 深海蓝
        assert_eq!(filter_options(opts, "深海")[0].search_key, "ocean");
        assert_eq!(filter_options(opts, "  ")[0].search_key, "auto"); // whitespace-only query -> all options
        assert_eq!(filter_options(opts, "ac")[0].action, CommandAction::Material(MaterialPref::Acrylic));
        assert_eq!(filter_options(opts, "opaque")[0].action, CommandAction::Material(MaterialPref::Opaque));
        assert_eq!(filter_options(opts, "材质").len(), 2);
    }
}
