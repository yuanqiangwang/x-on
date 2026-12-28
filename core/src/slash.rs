//! `/` command table & filtering — port of `src/commands.ts` (data + pure rules only).

use crate::palettes::PALETTES;
use crate::theme::{parse_theme_pref, THEME_PREFS};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOption {
    pub value: String,
    pub label: Option<String>,
    pub hint: String,
    pub emoji: String,
    /// Present on palette preset options (commit as palette, preview as palette).
    pub is_palette: bool,
}

impl CommandOption {
    pub fn display_label(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDef {
    pub name: &'static str,
    pub hint: &'static str,
    pub emoji: &'static str,
    pub options: Vec<CommandOption>,
}

impl CommandDef {
    pub fn has_options(&self) -> bool {
        !self.options.is_empty()
    }
}

pub fn build_commands() -> Vec<CommandDef> {
    let theme_options: Vec<CommandOption> = THEME_PREFS
        .iter()
        .map(|pref| {
            let (hint, emoji) = match *pref {
                "light" => ("固定浅色", "☀️"),
                "dark" => ("固定深色", "🌙"),
                _ => ("跟随 Windows", "🔄"),
            };
            CommandOption {
                value: (*pref).to_string(),
                label: None,
                hint: hint.to_string(),
                emoji: emoji.to_string(),
                is_palette: false,
            }
        })
        .collect();

    let mut theme_opts = theme_options;
    for p in PALETTES.iter() {
        theme_opts.push(CommandOption {
            value: p.id.to_string(),
            label: Some(p.label.to_string()),
            hint: p.hint.to_string(),
            emoji: p.emoji.to_string(),
            is_palette: true,
        });
    }
    theme_opts.push(CommandOption {
        value: "default".to_string(),
        label: Some("默认配色".to_string()),
        hint: "主题默认值".to_string(),
        emoji: "🎨".to_string(),
        is_palette: false,
    });

    vec![
        CommandDef {
            name: "theme",
            hint: "切换主题与配色",
            emoji: "🌗",
            options: theme_opts,
        },
        CommandDef { name: "light", hint: "切到浅色", emoji: "☀️", options: Vec::new() },
        CommandDef { name: "dark", hint: "切到深色", emoji: "🌙", options: Vec::new() },
        CommandDef { name: "auto", hint: "跟随 Windows", emoji: "🔄", options: Vec::new() },
        CommandDef { name: "config", hint: "打开 settings.json", emoji: "📄", options: Vec::new() },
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
            o.value.to_lowercase().starts_with(&q)
                || o.label.as_deref().unwrap_or("").to_lowercase().starts_with(&q)
        })
        .collect()
}

/// Apply a non-palette option's default action (`parse_theme_pref` normalization).
pub fn option_theme_pref(value: &str) -> &'static str {
    parse_theme_pref(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_table_and_filters() {
        let cmds = build_commands();
        assert_eq!(cmds.len(), 5);
        assert_eq!(cmds[0].options.len(), 3 + 5 + 1);
        assert_eq!(filter_commands(&cmds, "").len(), 5);
        assert_eq!(filter_commands(&cmds, " th ")[0].name, "theme");
        assert_eq!(filter_commands(&cmds, "n").len(), 1); // only "config" contains 'n'
    }

    #[test]
    fn filter_options_prefix_only() {
        let cmds = build_commands();
        let opts = &cmds[0].options;
        let ocean = filter_options(opts, "o");
        assert_eq!(ocean.len(), 1);
        assert_eq!(ocean[0].value, "ocean");
        assert!(filter_options(opts, "ark").is_empty()); // dark contains "ark" but prefix filter rejects
        assert_eq!(filter_options(opts, "深")[0].value, "ocean"); // 深 prefixes 深海蓝
        assert_eq!(filter_options(opts, "深海")[0].value, "ocean");
    }
}
