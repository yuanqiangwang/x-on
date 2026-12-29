//! Pure launcher view model: derives rows, selection, footer, target height,
//! theme preview target and empty-state text from the query and matcher.
//!
//! No HWND, no Win32, no side effects — the native layer only executes the
//! resulting `ViewState` (resize, icon requests, draw).

use crate::config::MaterialPref;
use crate::layout::logical_height;
use crate::matcher::AppMatcher;
use crate::slash::{filter_commands, filter_options, CommandAction, CommandDef};
use crate::system::system_emoji;
use crate::AppInfo;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AvatarSpec {
    Emoji(String),
    Icon(String),
    Letter(String),
}

#[derive(Clone, Debug)]
pub enum ViewAction {
    Launch(AppInfo),
    Command(usize),
    Option(CommandAction),
    None,
}

/// One row of the result list. The display text and the action it triggers are
/// produced together so they can never drift out of alignment.
#[derive(Clone, Debug)]
pub struct ViewRow {
    pub idx: usize,
    pub name: String,
    pub sub: Option<String>,
    pub sub_current: bool,
    pub selected: bool,
    pub hover: bool,
    pub avatar: Option<AvatarSpec>,
    pub is_note: bool,
    pub action: ViewAction,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FooterView {
    pub show_list: bool,
    pub no_hits: bool,
    pub in_slash: bool,
    pub active_cmd: bool,
    pub has_valid_selection: bool,
    pub browsing: bool,
    /// True only while the Acrylic material row is selected under `/theme`:
    /// the footer then advertises that ←/→ adjusts the opacity preview.
    pub acrylic_adjust: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ViewState {
    pub rows: Vec<ViewRow>,
    /// Selectable rows (excludes note rows).
    pub row_count: usize,
    pub show_list: bool,
    pub no_hits: bool,
    /// Indices into `matcher.apps()` currently shown (for icon requests).
    pub filtered: Vec<usize>,
    /// Selection after clamping/fixing for the current mode.
    pub selected: i32,
    pub active_cmd: Option<String>,
    pub footer: FooterView,
    pub target_height: f32,
    /// Action of the option under selection while a command with options is active.
    pub preview_target: Option<CommandAction>,
    pub empty_note: Option<String>,
}

pub struct ViewParams<'a> {
    pub query: &'a str,
    pub selected: i32,
    pub browsing: bool,
    pub active_cmd: Option<&'a str>,
    pub hover_row: Option<usize>,
    pub max_rows: usize,
    pub commands: &'a [CommandDef],
    pub matcher: &'a AppMatcher,
    pub is_option_current: &'a dyn Fn(&CommandAction) -> bool,
    pub has_icon: &'a dyn Fn(&str) -> bool,
    /// Effective Acrylic concentration shown in the dynamic Acrylic row label, in percent.
    pub acrylic_percent: u32,
}

impl ViewState {
    /// Move the selection and refresh the derived selection flags, footer flag
    /// and theme preview target without re-deriving the whole view.
    pub fn select(&mut self, i: i32) {
        self.selected = i;
        for (j, rv) in self.rows.iter_mut().enumerate() {
            if !rv.is_note {
                rv.selected = (j as i32) == i;
            }
        }
        self.footer.has_valid_selection = self.row_count > 0 && i >= 0 && (i as usize) < self.row_count;
        self.preview_target = if self.active_cmd.is_some() && i >= 0 {
            self.rows.get(i as usize).and_then(|r| match &r.action {
                ViewAction::Option(v) => Some(v.clone()),
                _ => None,
            })
        } else {
            None
        };
    }
}

pub fn app_subtitle(a: &AppInfo) -> Option<String> {
    let fold = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect() };
    let name_f = fold(&a.name);
    let native = a
        .aliases
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty() && fold(s) != name_f)
        .unwrap_or("");
    let comment = a.comment.as_deref().unwrap_or("").trim();
    if !native.is_empty() && !comment.is_empty() {
        Some(format!("{native} · {comment}"))
    } else if !native.is_empty() {
        Some(native.to_string())
    } else if !comment.is_empty() {
        Some(comment.to_string())
    } else {
        None
    }
}

fn note_row(text: &str) -> ViewRow {
    ViewRow {
        idx: 0,
        name: text.to_string(),
        sub: None,
        sub_current: false,
        selected: false,
        hover: false,
        avatar: None,
        is_note: true,
        action: ViewAction::None,
    }
}

pub fn derive_view(p: &ViewParams<'_>) -> ViewState {
    let slash_owned = p.query.strip_prefix('/');
    let mut active_cmd = p.active_cmd.map(str::to_string);
    if let Some(ac) = &active_cmd {
        if !slash_owned.is_some_and(|s| s.starts_with(ac.as_str())) {
            active_cmd = None;
        }
    }

    let mut rows: Vec<ViewRow> = Vec::new();
    let mut filtered: Vec<usize> = Vec::new();
    let mut opt_values: Vec<CommandAction> = Vec::new();
    let mut empty_note: Option<String> = None;
    let selected: i32;
    let show_list: bool;
    let mut no_hits = false;
    let row_count: usize;

    if let Some(sl) = slash_owned {
        show_list = true;
        if let Some(ac_name) = active_cmd.clone() {
            if let Some(ci) = p.commands.iter().position(|c| c.name == ac_name) {
                let q = sl.strip_prefix(ac_name.as_str()).unwrap_or("");
                let opts = filter_options(&p.commands[ci].options, q);
                row_count = opts.len();
                for (i, o) in opts.iter().enumerate() {
                    let is_cur = (p.is_option_current)(&o.action);
                    let is_acrylic = o.action.material_pref() == Some(MaterialPref::Acrylic);
                    let label = if is_acrylic {
                        format!("{}（浓度 {}%）", o.display_label(), p.acrylic_percent)
                    } else {
                        o.display_label().to_string()
                    };
                    let hint = if is_acrylic {
                        format!("{} · ←→ 调浓度", o.hint)
                    } else {
                        o.hint.clone()
                    };
                    let sub = if is_cur { format!("当前 · {hint}") } else { hint };
                    rows.push(ViewRow {
                        idx: i,
                        name: label,
                        sub: Some(sub),
                        sub_current: is_cur,
                        selected: p.selected == i as i32,
                        hover: p.hover_row == Some(i),
                        avatar: Some(AvatarSpec::Emoji(o.emoji.clone())),
                        is_note: false,
                        action: ViewAction::Option(o.action.clone()),
                    });
                    opt_values.push(o.action.clone());
                }
                if row_count == 0 {
                    let labels: Vec<&str> = p.commands[ci].options.iter().map(|o| o.display_label()).collect();
                    let msg = format!("无匹配 · 可选 {}", labels.join(" / "));
                    empty_note = Some(msg.clone());
                    rows.push(note_row(&msg));
                }
                selected = p.selected;
            } else {
                row_count = 0;
                let msg = "无此指令 · 退格查看全部指令".to_string();
                empty_note = Some(msg.clone());
                rows.push(note_row(&msg));
                selected = p.selected;
            }
        } else {
            let found = filter_commands(p.commands, sl);
            let ordered: Vec<(usize, &str, &str, &str)> = found
                .iter()
                .take(p.max_rows)
                .filter_map(|fc| {
                    p.commands
                        .iter()
                        .enumerate()
                        .find(|(_, c)| c.name == fc.name)
                        .map(|(i, c)| (i, c.name, c.hint, c.emoji))
                })
                .collect();
            selected = if sl.is_empty() { -1 } else { p.selected.max(0) };
            row_count = ordered.len();
            for (i, (ci, name, hint, emoji)) in ordered.iter().enumerate() {
                rows.push(ViewRow {
                    idx: i,
                    name: format!("/{name}"),
                    sub: Some((*hint).to_string()),
                    sub_current: false,
                    selected: selected == i as i32,
                    hover: p.hover_row == Some(i),
                    avatar: Some(AvatarSpec::Emoji((*emoji).to_string())),
                    is_note: false,
                    action: ViewAction::Command(*ci),
                });
            }
            if row_count == 0 {
                let msg = "无此指令 · 退格查看全部指令".to_string();
                empty_note = Some(msg.clone());
                rows.push(note_row(&msg));
            }
        }
    } else {
        let query = p.query.trim();
        filtered = if !query.is_empty() {
            p.matcher.search(p.query).into_iter().take(p.max_rows).collect()
        } else if p.browsing {
            p.matcher.frequent(p.max_rows)
        } else {
            Vec::new()
        };
        let mut sel = p.selected;
        if sel < 0 || sel >= filtered.len() as i32 {
            sel = (filtered.len() as i32 - 1).max(0);
        }
        selected = sel;
        show_list = !query.is_empty() || p.browsing;
        no_hits = show_list && filtered.is_empty();
        for (i, &ai) in filtered.iter().enumerate() {
            let app = p.matcher.apps()[ai].clone();
            let avatar = if let Some(e) = system_emoji(&app.launch_path) {
                AvatarSpec::Emoji(e.to_string())
            } else if (p.has_icon)(&app.launch_path) {
                AvatarSpec::Icon(app.launch_path.clone())
            } else {
                AvatarSpec::Letter(app.name.trim().chars().next().unwrap_or('?').to_uppercase().to_string())
            };
            rows.push(ViewRow {
                idx: i,
                name: app.name.clone(),
                sub: app_subtitle(&app),
                sub_current: false,
                selected: selected == i as i32,
                hover: p.hover_row == Some(i),
                avatar: Some(avatar),
                is_note: false,
                action: ViewAction::Launch(app),
            });
        }
        if no_hits {
            let msg = if !query.is_empty() {
                "无匹配 · 试试拼音首字母或缩短关键词"
            } else {
                "暂无条目 · 用托盘菜单添加便携应用"
            };
            empty_note = Some(msg.to_string());
            rows.push(note_row(msg));
        }
        row_count = filtered.len();
    }

    let preview_target = if active_cmd.is_some() && selected >= 0 && (selected as usize) < opt_values.len() {
        Some(opt_values[selected as usize].clone())
    } else {
        None
    };

    let acrylic_adjust = preview_target.as_ref().and_then(|a| a.material_pref()) == Some(MaterialPref::Acrylic);
    let footer = FooterView {
        show_list,
        no_hits,
        in_slash: p.query.starts_with('/'),
        active_cmd: active_cmd.is_some(),
        has_valid_selection: row_count > 0 && selected >= 0 && (selected as usize) < row_count,
        browsing: p.browsing,
        acrylic_adjust,
    };
    let target_height = logical_height(show_list, rows.len());

    ViewState {
        rows,
        row_count,
        show_list,
        no_hits,
        filtered,
        selected,
        active_cmd,
        footer,
        target_height,
        preview_target,
        empty_note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slash::build_commands;
    use crate::theme::ThemePref;
    use crate::usage::UsageEntry;
    use std::collections::HashMap;

    fn app(name: &str) -> AppInfo {
        AppInfo {
            name: name.to_string(),
            comment: None,
            launch_path: name.to_string(),
            target_path: name.to_string(),
            icon: None,
            aliases: Vec::new(),
        }
    }

    fn matcher_with(apps: Vec<AppInfo>) -> AppMatcher {
        let mut m = AppMatcher::new();
        m.index(apps);
        m
    }

    fn no_current(_: &CommandAction) -> bool {
        false
    }
    fn no_icon(_: &str) -> bool {
        false
    }

    #[test]
    fn normal_search_pairs_text_with_actions_and_clamps_selection() {
        let m = matcher_with(vec![app("Chrome"), app("Chrome Beta"), app("计算器")]);
        let commands = build_commands();
        let has_icon = |p: &str| p == "Chrome";
        let state = derive_view(&ViewParams {
            query: "chr",
            selected: 99,
            browsing: false,
            active_cmd: None,
            hover_row: Some(1),
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &has_icon,
            acrylic_percent: 80,
        });

        assert!(state.show_list);
        assert!(!state.no_hits);
        assert_eq!(state.row_count, 2);
        assert_eq!(state.rows.len(), 2);
        assert_eq!(state.selected, 1);
        assert_eq!(state.filtered, vec![0, 1]);
        assert_eq!(state.rows[0].name, "Chrome");
        assert_eq!(state.rows[1].name, "Chrome Beta");
        assert_eq!(state.rows[0].avatar, Some(AvatarSpec::Icon("Chrome".into())));
        assert_eq!(state.rows[1].avatar, Some(AvatarSpec::Letter("C".into())));
        assert!(state.rows[1].selected && state.rows[1].hover);
        assert!(matches!(&state.rows[1].action, ViewAction::Launch(a) if a.name == "Chrome Beta"));
        assert!(state.rows[0].action_is_launch());
        assert!(state.footer.show_list && state.footer.has_valid_selection && !state.footer.in_slash);
        assert_eq!(state.target_height, 94.0 + 8.0 + 2.0 * 38.0);
        assert_eq!(state.preview_target, None);
    }

    impl ViewRow {
        fn action_is_launch(&self) -> bool {
            matches!(self.action, ViewAction::Launch(_))
        }
    }

    #[test]
    fn empty_query_without_browsing_shows_no_list() {
        let m = matcher_with(vec![app("Chrome")]);
        let commands = build_commands();
        let state = derive_view(&ViewParams {
            query: "   ",
            selected: 0,
            browsing: false,
            active_cmd: None,
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert!(!state.show_list);
        assert!(!state.no_hits);
        assert!(state.rows.is_empty());
        assert_eq!(state.selected, 0);
        assert_eq!(state.target_height, 94.0);
        assert_eq!(state.empty_note, None);
        assert_eq!(state.footer, FooterView::default());
    }

    #[test]
    fn slash_command_list_rows_carry_command_actions() {
        let m = matcher_with(vec![]);
        let commands = build_commands();
        let state = derive_view(&ViewParams {
            query: "/",
            selected: -5,
            browsing: false,
            active_cmd: None,
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(state.row_count, 5);
        assert_eq!(state.selected, -1);
        assert_eq!(state.rows[0].name, "/theme");
        assert!(matches!(state.rows[0].action, ViewAction::Command(0)));
        assert!(state.footer.in_slash && !state.footer.active_cmd);
        assert!(!state.footer.has_valid_selection);
        assert_eq!(state.target_height, 292.0);
        assert_eq!(state.preview_target, None);

        let state = derive_view(&ViewParams {
            query: "/th",
            selected: -5,
            browsing: false,
            active_cmd: None,
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(state.row_count, 1);
        assert_eq!(state.selected, 0);
        assert_eq!(state.rows[0].name, "/theme");
        assert!(state.rows[0].selected);
        assert!(matches!(state.rows[0].action, ViewAction::Command(0)));
        assert!(state.footer.has_valid_selection);
    }

    #[test]
    fn active_theme_command_sets_preview_target_and_current_flags() {
        let m = matcher_with(vec![]);
        let commands = build_commands();
        let current_dark = |a: &CommandAction| a == &CommandAction::ThemePref(ThemePref::Dark);
        let state = derive_view(&ViewParams {
            query: "/theme",
            selected: 3,
            browsing: false,
            active_cmd: Some("theme"),
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &current_dark,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(state.row_count, 11);
        assert_eq!(state.active_cmd.as_deref(), Some("theme"));
        assert_eq!(state.selected, 3);
        assert_eq!(state.preview_target, Some(CommandAction::Palette("ocean".into())));
        assert_eq!(state.rows[2].sub.as_deref(), Some("当前 · 固定深色"));
        assert!(state.rows[2].sub_current);
        assert!(!state.rows[3].sub_current);
        assert!(state.rows[3].selected);
        assert_eq!(state.rows[3].action.as_option_action(), Some(&CommandAction::Palette("ocean".into())));
        assert!(state.footer.active_cmd && state.footer.in_slash && state.footer.has_valid_selection);
        assert_eq!(state.target_height, 520.0);

        let state = derive_view(&ViewParams {
            query: "/theme",
            selected: 0,
            browsing: false,
            active_cmd: Some("theme"),
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(state.preview_target, Some(CommandAction::ThemePref(ThemePref::Auto)));

        let mut state = state;
        state.select(5);
        assert_eq!(state.selected, 5);
        assert!(!state.rows[0].selected && state.rows[5].selected);
        assert_eq!(state.preview_target, Some(CommandAction::Palette("violet".into())));
        assert!(!state.rows[5].is_note);
    }

    #[test]
    fn material_option_is_preview_target_without_theme_preview() {
        let m = matcher_with(vec![]);
        let commands = build_commands();
        let committed_acrylic = |a: &CommandAction| {
            a.material_pref() == Some(crate::config::MaterialPref::Acrylic)
        };
        let state = derive_view(&ViewParams {
            query: "/theme",
            selected: 10,
            browsing: false,
            active_cmd: Some("theme"),
            hover_row: None,
            max_rows: 12,
            commands: &commands,
            matcher: &m,
            is_option_current: &committed_acrylic,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(state.row_count, 11);
        assert_eq!(
            state.preview_target,
            Some(CommandAction::Material(crate::config::MaterialPref::Acrylic))
        );
        assert_eq!(state.preview_target.as_ref().and_then(|a| a.theme_choice()), None);
        assert_eq!(state.rows[10].name, "材质 · Acrylic（浓度 80%）");
        assert_eq!(state.rows[10].sub.as_deref(), Some("当前 · 半透明毛玻璃 · ←→ 调浓度"));
        assert!(state.rows[10].sub_current);
        assert_eq!(state.rows[9].sub.as_deref(), Some("默认不透明底"));
        assert!(!state.rows[9].sub_current);
        assert!(state.footer.acrylic_adjust);
        // Selecting a non-Acrylic row clears the footer hint.
        let mut state = state;
        state.select(9);
        let state = derive_view(&ViewParams {
            query: "/theme",
            selected: 9,
            browsing: false,
            active_cmd: Some("theme"),
            hover_row: None,
            max_rows: 12,
            commands: &commands,
            matcher: &m,
            is_option_current: &committed_acrylic,
            has_icon: &no_icon,
            acrylic_percent: 72,
        });
        assert_eq!(state.rows[10].name, "材质 · Acrylic（浓度 72%）");
        assert!(!state.footer.acrylic_adjust);
        assert_eq!(state.rows[9].sub.as_deref(), Some("默认不透明底"));
    }

    impl ViewAction {
        fn as_option_action(&self) -> Option<&CommandAction> {
            match self {
                ViewAction::Option(a) => Some(a),
                _ => None,
            }
        }
    }

    #[test]
    fn active_command_clears_when_slash_prefix_no_longer_matches() {
        let m = matcher_with(vec![]);
        let commands = build_commands();
        let state = derive_view(&ViewParams {
            query: "/the",
            selected: 0,
            browsing: false,
            active_cmd: Some("theme"),
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(state.active_cmd, None);
        assert!(!state.footer.active_cmd);
        assert_eq!(state.row_count, 1);
        assert_eq!(state.rows[0].name, "/theme");
        assert_eq!(state.preview_target, None);
    }

    #[test]
    fn empty_states_produce_note_rows_and_expected_height() {
        let m = matcher_with(vec![app("Chrome")]);
        let commands = build_commands();

        let no_hits = derive_view(&ViewParams {
            query: "zzzz",
            selected: 0,
            browsing: false,
            active_cmd: None,
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert!(no_hits.show_list && no_hits.no_hits);
        assert_eq!(no_hits.row_count, 0);
        assert_eq!(no_hits.selected, 0);
        assert_eq!(no_hits.empty_note.as_deref(), Some("无匹配 · 试试拼音首字母或缩短关键词"));
        assert_eq!(no_hits.rows.len(), 1);
        assert!(no_hits.rows[0].is_note);
        assert!(matches!(no_hits.rows[0].action, ViewAction::None));
        assert_eq!(no_hits.target_height, 140.0);
        assert!(!no_hits.footer.has_valid_selection);

        let m_empty = matcher_with(vec![]);
        let browsing = derive_view(&ViewParams {
            query: "",
            selected: 0,
            browsing: true,
            active_cmd: None,
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m_empty,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert!(browsing.show_list && browsing.no_hits);
        assert_eq!(browsing.empty_note.as_deref(), Some("暂无条目 · 用托盘菜单添加便携应用"));
        assert!(browsing.footer.browsing);
        assert_eq!(browsing.target_height, 140.0);

        let no_opt = derive_view(&ViewParams {
            query: "/theme zzz",
            selected: 0,
            browsing: false,
            active_cmd: Some("theme"),
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(no_opt.row_count, 0);
        assert_eq!(no_opt.empty_note.as_deref().map(|s| s.starts_with("无匹配 · 可选 ")), Some(true));
        assert!(no_opt.rows[0].is_note);
        assert_eq!(no_opt.preview_target, None);
        assert_eq!(no_opt.target_height, 140.0);

        let unknown = derive_view(&ViewParams {
            query: "/nope",
            selected: 0,
            browsing: false,
            active_cmd: Some("nope"),
            hover_row: None,
            max_rows: 6,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(unknown.row_count, 0);
        assert_eq!(unknown.empty_note.as_deref(), Some("无此指令 · 退格查看全部指令"));
    }

    #[test]
    fn browsing_uses_frequent_and_max_rows_truncates() {
        let apps: Vec<AppInfo> = ["alpha", "beta", "gamma", "delta", "epsilon"].iter().map(|n| app(n)).collect();
        let mut m = matcher_with(apps);
        let usage = HashMap::from([
            ("gamma".to_string(), UsageEntry { count: 50, last_used: 1_000_000_000_000 }),
            ("alpha".to_string(), UsageEntry { count: 2, last_used: 1_000_000_000_000 }),
        ]);
        m.set_usage_map(&usage, 1_000_000_000_000);
        let commands = build_commands();
        let state = derive_view(&ViewParams {
            query: "",
            selected: 5,
            browsing: true,
            active_cmd: None,
            hover_row: None,
            max_rows: 2,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert!(state.show_list && !state.no_hits);
        assert_eq!(state.row_count, 2);
        assert_eq!(state.rows.len(), 2);
        assert_eq!(state.rows[0].name, "gamma");
        assert_eq!(state.rows[1].name, "alpha");
        assert_eq!(state.selected, 1);
        assert!(state.rows[1].selected);
        assert_eq!(state.target_height, 94.0 + 8.0 + 2.0 * 38.0);

        let state = derive_view(&ViewParams {
            query: "a",
            selected: 0,
            browsing: false,
            active_cmd: None,
            hover_row: None,
            max_rows: 2,
            commands: &commands,
            matcher: &m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
        });
        assert_eq!(state.row_count, 2);
        assert_eq!(state.rows.len(), 2);
    }

    #[test]
    fn app_subtitle_skips_duplicate_alias_and_joins_comment() {
        let mut a = app("控制面板");
        a.comment = Some("系统".into());
        a.aliases = vec!["控制 面板".into(), "Control Panel".into()];
        assert_eq!(app_subtitle(&a).as_deref(), Some("Control Panel · 系统"));
        a.aliases = vec!["控制面板".into()];
        assert_eq!(app_subtitle(&a).as_deref(), Some("系统"));
        a.comment = None;
        assert_eq!(app_subtitle(&a), None);
    }
}
