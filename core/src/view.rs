//! Pure launcher view model: derives rows, selection, footer, target height,
//! theme preview target and empty-state text from the query and matcher.
//!
//! No HWND, no Win32, no side effects — the native layer only executes the
//! resulting `ViewState` (resize, icon requests, draw).

use crate::config::MaterialPref;
use crate::layout::logical_height;
use crate::matcher::AppMatcher;
use crate::slash::{filter_commands, filter_options, CommandAction, CommandDef};
use crate::snippets::model::{NodeKind, PasteMode};
use crate::snippets::search::{
    browse_level, search_nodes, SnippetFilter, SnippetHit,
};
use crate::snippets::storage::Book;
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
    Snippet(SnippetRef),
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetRef {
    pub path: Vec<String>,
    pub kind: NodeKind,
}

/// Snippet library context passed by the app when `snippets_enabled` is on.
/// `None` in `ViewParams` means the zero-cost disabled path.
pub struct SnippetContext<'a> {
    pub book: &'a Book,
    /// Current navigation path (empty = root).
    pub path: &'a [String],
    /// Active browse filter (`/vault` carries VaultOnly into entered branches).
    pub filter: SnippetFilter,
    pub now_ms: i64,
    /// True when a session restore is active and its remembered parent is the
    /// root: the empty root start screen still lists the root's snippet entries
    /// so the restored sibling selection stays visible.
    pub root_restore: bool,
    /// Effective `Enter` paste mode on snippet leaves (from `snippet_paste_default`).
    pub paste_default: PasteMode,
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
    /// True when the selected row is a snippet row (footer shows snippet hints).
    pub snippet_selected: bool,
    /// True only when the selected snippet row is a leaf (Normal/Secret, not Branch).
    pub snippet_leaf_selected: bool,
    /// True when `snippet_paste_default` is `"replace"` (Enter replaces, Ctrl+Enter appends).
    pub snippet_enter_replace: bool,
    /// In-window editor form mode (footer shows form key hints).
    pub form_mode: bool,
    /// Editing one form field inside the top input.
    pub form_editing: bool,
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
    /// Enabled snippet library context; `None` when disabled (zero path).
    pub snippets: Option<&'a SnippetContext<'a>>,
}

pub fn parse_snippet_scope(q: &str) -> Option<(SnippetFilter, &str)> {
    if let Some(rest) = q.strip_prefix("/snip") {
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            return Some((SnippetFilter::All, rest.trim_start()));
        }
    }
    if let Some(rest) = q.strip_prefix("/vault") {
        if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
            return Some((SnippetFilter::VaultOnly, rest.trim_start()));
        }
    }
    None
}

fn snippet_row(i: usize, hit: &SnippetHit, selected: bool, hover: bool) -> ViewRow {
    ViewRow {
        idx: i,
        name: hit.name.clone(),
        sub: Some(hit.subtitle.clone()),
        sub_current: hit.pending,
        selected,
        hover,
        avatar: Some(AvatarSpec::Emoji(hit.kind.emoji().to_string())),
        is_note: false,
        action: ViewAction::Snippet(SnippetRef { path: hit.path.clone(), kind: hit.kind }),
    }
}

fn snippet_view(
    p: &ViewParams<'_>,
    hits: Vec<SnippetHit>,
    empty_note: Option<String>,
    in_slash: bool,
    paste_default: PasteMode,
) -> ViewState {
    let count = hits.len();
    let mut sel = p.selected;
    if count == 0 {
        sel = 0;
    } else if sel < 0 || sel as usize >= count {
        sel = (count as i32 - 1).max(0);
    }
    let sel_leaf = hits
        .get(sel.max(0) as usize)
        .is_some_and(|h| h.kind != NodeKind::Branch);
    let mut rows: Vec<ViewRow> = hits
        .iter()
        .enumerate()
        .map(|(i, h)| snippet_row(i, h, sel == i as i32, p.hover_row == Some(i)))
        .collect();
    if count == 0 {
        let msg = empty_note.unwrap_or_else(|| "无匹配片段".to_string());
        rows.push(note_row(&msg));
    }
    let target_height = logical_height(true, rows.len());
    let note_text = if count == 0 {
        Some(rows.iter().find(|r| r.is_note).map(|r| r.name.clone()).unwrap_or_default())
    } else {
        None
    };
    ViewState {
        rows,
        row_count: count,
        show_list: true,
        no_hits: count == 0,
        filtered: Vec::new(),
        selected: sel,
        active_cmd: None,
        footer: FooterView {
            show_list: true,
            no_hits: count == 0,
            in_slash,
            active_cmd: false,
            has_valid_selection: count > 0 && sel >= 0 && (sel as usize) < count,
            browsing: false,
            acrylic_adjust: false,
            snippet_selected: count > 0,
            snippet_leaf_selected: count > 0 && sel_leaf,
            snippet_enter_replace: paste_default == PasteMode::Replace,
            form_mode: false,
            form_editing: false,
        },
        target_height,
        preview_target: None,
        empty_note: note_text,
    }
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
        let selected_action = if i >= 0 { self.rows.get(i as usize).map(|r| &r.action) } else { None };
        self.footer.snippet_selected = matches!(selected_action, Some(ViewAction::Snippet(_)));
        self.footer.snippet_leaf_selected = matches!(
            selected_action,
            Some(ViewAction::Snippet(s)) if s.kind != NodeKind::Branch
        );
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

fn snippet_level_view(
    p: &ViewParams<'_>,
    ctx: &SnippetContext<'_>,
    filter: SnippetFilter,
    query: &str,
    in_slash: bool,
) -> ViewState {
    let branch = ctx.book.branch_at(ctx.path).unwrap_or(&ctx.book.root);
    let effective_path: &[String] = if ctx.book.branch_at(ctx.path).is_some() { ctx.path } else { &[] };
    let hits = browse_level(
        branch,
        effective_path,
        &ctx.book.index,
        &ctx.book.usage,
        query,
        filter,
        ctx.now_ms,
        p.max_rows,
    );
    let note = if hits.is_empty() {
        if ctx.book.root.children.is_empty() {
            Some("暂无片段 · Ctrl+N 新建 / 托盘导入".to_string())
        } else if !query.trim().is_empty() {
            Some("当前层无匹配 · Esc 返回上层".to_string())
        } else if !effective_path.is_empty() {
            Some("空分支 · Ctrl+N 在此新建".to_string())
        } else if filter == SnippetFilter::VaultOnly {
            Some("该范围暂无条目".to_string())
        } else {
            Some("暂无片段 · Ctrl+N 新建 / 托盘导入".to_string())
        }
    } else {
        None
    };
    snippet_view(p, hits, note, in_slash, ctx.paste_default)
}

pub fn derive_view(p: &ViewParams<'_>) -> ViewState {
    let slash_owned = p.query.strip_prefix('/');
    let mut active_cmd = p.active_cmd.map(str::to_string);
    if let Some(ac) = &active_cmd {
        if !slash_owned.is_some_and(|s| s.starts_with(ac.as_str())) {
            active_cmd = None;
        }
    }

    if let Some(ctx) = p.snippets {
        if let Some((filter, rest)) = parse_snippet_scope(p.query) {
            if rest.trim().is_empty() {
                return snippet_level_view(p, ctx, filter, "", true);
            }
            let hits: Vec<SnippetHit> = search_nodes(
                &ctx.book.index,
                &ctx.book.usage,
                rest,
                filter,
                ctx.now_ms,
            )
            .into_iter()
            .take(p.max_rows)
            .collect();
            let note = if hits.is_empty() { Some("无匹配片段 · 试试拼音、ID 或路径".to_string()) } else { None };
            return snippet_view(p, hits, note, true, ctx.paste_default);
        }
        if !p.query.starts_with('/') {
            if !ctx.path.is_empty() && ctx.book.branch_at(ctx.path).is_some() {
                return snippet_level_view(p, ctx, ctx.filter, p.query, false);
            }
            // Root level with empty input keeps the original empty launch screen;
            // snippets appear only once the user types, uses /snip or /vault, or
            // a session restore lands on the root (show its entries for restoring).
            if p.query.trim().is_empty() && ctx.root_restore && !ctx.book.root.children.is_empty() {
                return snippet_level_view(p, ctx, ctx.filter, "", false);
            }
        }
    } else if parse_snippet_scope(p.query).is_some() {
        return snippet_view(
            p,
            Vec::new(),
            Some("片段库未启用 · 在 settings.json 设置 snippets_enabled 为 true".to_string()),
            true,
            PasteMode::default(),
        );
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
        if !query.is_empty() && p.snippets.is_some() {
            let ctx = p.snippets.unwrap();
            let app_hits = p.matcher.search_scored(p.query);
            let snip_hits = search_nodes(&ctx.book.index, &ctx.book.usage, p.query, ctx.filter, ctx.now_ms);
            let fam = |t: u32| if t == 5 || t == 6 { t - 1 } else { t };
            let mut merged: Vec<(u32, usize, f64, usize, Option<usize>, Option<SnippetHit>)> = Vec::new();
            let mut order = 0usize;
            for (idx, tier, len, w) in app_hits {
                merged.push((fam(tier), len, w, order, Some(idx), None));
                order += 1;
            }
            for h in snip_hits {
                // ID exact tier 0, ID prefix tier 1; pinyin tiers start at 2 (+2 shift)
                // and map back onto the shared app tier scale; content tiers are
                // pushed below every name/path tier (~11+) so name hits always win.
                let key_tier = if h.tier >= crate::snippets::search::CONTENT_TIER_BASE {
                    h.tier - crate::snippets::search::CONTENT_TIER_BASE + 11
                } else if h.tier >= 2 {
                    fam(h.tier - 1)
                } else {
                    h.tier
                };
                merged.push((key_tier, h.len, h.weight, order, None, Some(h)));
                order += 1;
            }
            merged.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then(a.1.cmp(&b.1))
                    .then_with(|| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal))
                    .then(a.3.cmp(&b.3))
            });
            merged.truncate(p.max_rows);
            let total = merged.len();
            let mut sel = p.selected;
            if sel < 0 || sel >= total as i32 {
                sel = (total as i32 - 1).max(0);
            }
            selected = sel;
            show_list = true;
            no_hits = total == 0;
            for (i, (_, _, _, _, app_idx, hit)) in merged.into_iter().enumerate() {
                if let Some(ai) = app_idx {
                    filtered.push(ai);
                    let app = p.matcher.apps()[ai].clone();
                    let avatar = if let Some(e) = system_emoji(&app.launch_path) {
                        AvatarSpec::Emoji(e.to_string())
                    } else if (p.has_icon)(&app.launch_path) {
                        AvatarSpec::Icon(app.launch_path.clone())
                    } else {
                        AvatarSpec::Letter(
                            app.name.trim().chars().next().unwrap_or('?').to_uppercase().to_string(),
                        )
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
                } else if let Some(h) = hit {
                    rows.push(snippet_row(i, &h, selected == i as i32, p.hover_row == Some(i)));
                }
            }
            if no_hits {
                let msg = "无匹配 · 试试拼音首字母或缩短关键词";
                empty_note = Some(msg.to_string());
                rows.push(note_row(msg));
            }
            row_count = total;
        } else {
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
    }

    let preview_target = if active_cmd.is_some() && selected >= 0 && (selected as usize) < opt_values.len() {
        Some(opt_values[selected as usize].clone())
    } else {
        None
    };

    let acrylic_adjust = preview_target.as_ref().and_then(|a| a.material_pref()) == Some(MaterialPref::Acrylic);
    let sel_snip_kind = if selected >= 0 {
        rows.get(selected as usize).and_then(|r| match &r.action {
            ViewAction::Snippet(s) => Some(s.kind),
            _ => None,
        })
    } else {
        None
    };
    let footer = FooterView {
        show_list,
        no_hits,
        in_slash: p.query.starts_with('/'),
        active_cmd: active_cmd.is_some(),
        has_valid_selection: row_count > 0 && selected >= 0 && (selected as usize) < row_count,
        browsing: p.browsing,
        acrylic_adjust,
        snippet_selected: sel_snip_kind.is_some(),
        snippet_leaf_selected: matches!(sel_snip_kind, Some(k) if k != NodeKind::Branch),
        snippet_enter_replace: p.snippets.is_some_and(|c| c.paste_default == PasteMode::Replace),
        form_mode: false,
        form_editing: false,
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
    use crate::snippets::model::parse_root;
    use crate::snippets::model::ParseReport;
    use crate::snippets::storage::{Book, LoadReport, StoredDoc};
    use crate::theme::ThemePref;
    use crate::usage::UsageEntry;
    use serde_json::json;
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
        });
        assert_eq!(state.row_count, 11);
        assert_eq!(
            state.preview_target,
            Some(CommandAction::Material(crate::config::MaterialPref::Acrylic))
        );
        assert_eq!(state.preview_target.as_ref().and_then(|a| a.theme_choice()), None);
        assert_eq!(state.rows[10].name, "材质 · Acrylic（浓度 80%）");
        assert_eq!(state.rows[10].sub.as_deref(), Some("当前 · 半透明微透 · ←→ 调浓度"));
        assert!(state.rows[10].sub_current);
        assert_eq!(state.rows[9].sub.as_deref(), Some("默认不透明底"));
        assert!(!state.rows[9].sub_current);
        assert!(state.footer.acrylic_adjust);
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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
            snippets: None,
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

    // ------------------------- snippet library tests -------------------------

    fn book_with_sample() -> Book {
        let v = json!({
            "$uid": "root",
            "常州二院": {
                "$uid": "hosp",
                "$alias": ["HOSP001"],
                "堡垒机": {
                    "$uid": "bj",
                    "账号": "zhangsan",
                    "密码": {"$secret": "ZW5j", "$uid": "pw", "$modifiedAt": 10},
                    "地址": "https://vault.example"
                }
            },
            "公司": {
                "$uid": "corp",
                "名称": "张三明"
            }
        });
        let root = parse_root(&v, &mut ParseReport::default()).unwrap();
        let doc = StoredDoc { version: 2, hmac_key: None, root, usage: HashMap::new() };
        let sealer = crate::snippets::storage::XorTestSealer { key: 1, fail: false };
        Book::from_doc(doc, &sealer, &mut LoadReport::default())
    }

    fn params<'a>(
        m: &'a AppMatcher,
        commands: &'a [crate::slash::CommandDef],
        sc: Option<&'a SnippetContext<'a>>,
        query: &'a str,
        selected: i32,
    ) -> ViewParams<'a> {
        ViewParams {
            query,
            selected,
            browsing: false,
            active_cmd: None,
            hover_row: None,
            max_rows: 6,
            commands,
            matcher: m,
            is_option_current: &no_current,
            has_icon: &no_icon,
            acrylic_percent: 80,
            snippets: sc,
        }
    }

    #[test]
    fn snippets_disabled_never_enters_search_pool_and_snip_scope_explains() {
        let m = matcher_with(vec![app("Chrome")]);
        let commands = build_commands();
        let state = derive_view(&params(&m, &commands, None, "hosp001", 0));
        assert_eq!(state.row_count, 0);
        assert!(state.rows.iter().all(|r| !matches!(r.action, ViewAction::Snippet(_))));

        let state = derive_view(&params(&m, &commands, None, "/snip", 0));
        assert_eq!(state.row_count, 0);
        assert!(state.empty_note.as_deref().unwrap_or("").contains("片段库未启用"));
        let state = derive_view(&params(&m, &commands, None, "/vault", 0));
        assert!(state.empty_note.as_deref().unwrap_or("").contains("片段库未启用"));

        let state = derive_view(&params(&m, &commands, None, "", 0));
        assert!(!state.show_list);
    }

    #[test]
    fn empty_root_hides_snippets_but_search_scopes_and_restore_show_them() {
        let m = matcher_with(vec![app("Chrome")]);
        let commands = build_commands();
        let book = book_with_sample();
        let path: Vec<String> = Vec::new();
        let ctx = SnippetContext { book: &book, path: &path, filter: SnippetFilter::All, now_ms: 1000, root_restore: false, paste_default: PasteMode::Append };

        // Empty root keeps the original empty start screen (no snippet roots).
        let state = derive_view(&params(&m, &commands, Some(&ctx), "", 0));
        assert!(!state.show_list);
        assert!(state.rows.is_empty());
        assert_eq!(state.row_count, 0);
        assert_eq!(state.target_height, 94.0);
        let blank = derive_view(&params(&m, &commands, Some(&ctx), "   ", 0));
        assert!(!blank.show_list);
        assert!(blank.rows.is_empty());

        // Typing a search term brings snippets back (merged with apps).
        let state = derive_view(&params(&m, &commands, Some(&ctx), "hosp001", 0));
        assert!(state.show_list);
        assert_eq!(state.rows[0].name, "常州二院");
        assert!(matches!(&state.rows[0].action, ViewAction::Snippet(s) if s.path == vec!["常州二院"]));
        let state = derive_view(&params(&m, &commands, Some(&ctx), "chr", 0));
        assert_eq!(state.row_count, 1);
        assert_eq!(state.rows[0].name, "Chrome");

        // /snip and /vault remain the explicit ways to list the root level.
        let all = derive_view(&params(&m, &commands, Some(&ctx), "/snip", 0));
        assert_eq!(all.row_count, 2);
        // Root branches sorted: 公司 (U+516C) before 常州二院 (U+5E38).
        assert_eq!(all.rows[0].name, "公司");
        assert_eq!(all.rows[0].avatar, Some(AvatarSpec::Emoji("📁".into())));
        assert_eq!(all.rows[1].name, "常州二院");
        assert!(all.footer.snippet_selected);
        assert!(matches!(&all.rows[1].action, ViewAction::Snippet(s) if s.kind == NodeKind::Branch && s.path == vec!["常州二院"]));
        let vault = derive_view(&params(&m, &commands, Some(&ctx), "/vault", 0));
        assert_eq!(vault.row_count, 1);
        assert_eq!(vault.rows[0].name, "常州二院");

        // Session restore on the root still lists the root entries.
        let restore_ctx = SnippetContext { book: &book, path: &path, filter: SnippetFilter::All, now_ms: 1000, root_restore: true, paste_default: PasteMode::Append };
        let restored = derive_view(&params(&m, &commands, Some(&restore_ctx), "", 0));
        assert!(restored.show_list);
        assert_eq!(restored.row_count, 2);
        assert_eq!(restored.rows[0].name, "公司");

        // Entered branch with empty input still shows its children.
        let deep = vec!["常州二院".into(), "堡垒机".into()];
        let deep_ctx = SnippetContext { book: &book, path: &deep, filter: SnippetFilter::All, now_ms: 1000, root_restore: false, paste_default: PasteMode::Append };
        let level = derive_view(&params(&m, &commands, Some(&deep_ctx), "", 0));
        assert_eq!(level.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), vec!["地址", "密码", "账号"]);

        // Empty library with root restore still falls back to the empty start screen.
        let empty_book = Book::from_doc(StoredDoc::default(), &crate::snippets::storage::XorTestSealer { key: 1, fail: false }, &mut LoadReport::default());
        let empty_ctx = SnippetContext { book: &empty_book, path: &[], filter: SnippetFilter::All, now_ms: 1, root_restore: true, paste_default: PasteMode::Append };
        let state = derive_view(&params(&m, &commands, Some(&empty_ctx), "", 0));
        assert!(!state.show_list);
        assert!(state.rows.is_empty());
    }

    #[test]
    fn nav_level_filters_and_breadcrumb_hits() {
        let m = matcher_with(vec![]);
        let commands = build_commands();
        let book = book_with_sample();
        let path = vec!["常州二院".into(), "堡垒机".into()];
        let ctx = SnippetContext { book: &book, path: &path, filter: SnippetFilter::All, now_ms: 1000, root_restore: false, paste_default: PasteMode::Append };
        let state = derive_view(&params(&m, &commands, Some(&ctx), "", 0));
        let names: Vec<&str> = state.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["地址", "密码", "账号"]);
        assert_eq!(state.rows[1].avatar, Some(AvatarSpec::Emoji("🔒".into())));
        assert!(matches!(&state.rows[1].action, ViewAction::Snippet(s) if s.kind == NodeKind::Secret));
        // Filter inside current level by pinyin initial.
        let state = derive_view(&params(&m, &commands, Some(&ctx), "mm", 0));
        assert_eq!(state.row_count, 1);
        assert_eq!(state.rows[0].name, "密码");
        // Global search from root: full path initials hits password with breadcrumb.
        let root_path: Vec<String> = Vec::new();
        let root_ctx = SnippetContext { book: &book, path: &root_path, filter: SnippetFilter::All, now_ms: 1000, root_restore: false, paste_default: PasteMode::Append };
        let state = derive_view(&params(&m, &commands, Some(&root_ctx), "czeybljmm", 0));
        assert_eq!(state.rows[0].name, "密码");
        assert_eq!(state.rows[0].sub.as_deref(), Some("常州二院 › 堡垒机"));
        // ID exact ranks first.
        let state = derive_view(&params(&m, &commands, Some(&root_ctx), "HOSP001", 0));
        assert_eq!(state.rows[0].name, "常州二院");
    }

    #[test]
    fn merged_search_puts_id_exact_first_and_content_low_priority() {
        let m = matcher_with(vec![app("HOSP001 工具"), app("Chrome")]);
        let commands = build_commands();
        let book = book_with_sample();
        let path: Vec<String> = Vec::new();
        let ctx = SnippetContext { book: &book, path: &path, filter: SnippetFilter::All, now_ms: 1000, root_restore: false, paste_default: PasteMode::Append };
        let state = derive_view(&params(&m, &commands, Some(&ctx), "HOSP001", 0));
        assert_eq!(state.rows[0].name, "常州二院");
        assert!(matches!(&state.rows[0].action, ViewAction::Snippet(s) if s.path == vec!["常州二院"]));
        assert!(state.rows.iter().any(|r| matches!(r.action, ViewAction::Launch(_))));

        // Content search zsm hits normal leaf 名称 (value 张三明) low priority.
        let state = derive_view(&params(&m, &commands, Some(&ctx), "zsm", 0));
        assert_eq!(state.row_count, 1);
        assert_eq!(state.rows[0].name, "名称");
        assert!(state.rows[0].sub.as_deref().unwrap_or("").contains("命中"));
    }

    #[test]
    fn snip_and_vault_scopes_filter_tree() {
        let m = matcher_with(vec![]);
        let commands = build_commands();
        let book = book_with_sample();
        let path: Vec<String> = Vec::new();
        let ctx = SnippetContext { book: &book, path: &path, filter: SnippetFilter::All, now_ms: 1000, root_restore: false, paste_default: PasteMode::Append };
        let all = derive_view(&params(&m, &commands, Some(&ctx), "/snip", 0));
        assert_eq!(all.row_count, 2);
        assert!(all.footer.in_slash && all.footer.snippet_selected);

        let vault = derive_view(&params(&m, &commands, Some(&ctx), "/vault", 0));
        assert_eq!(vault.row_count, 1);
        assert_eq!(vault.rows[0].name, "常州二院");
        // Entering vault-only branch keeps only sensitive-bearing children.
        let vpath = vec!["常州二院".into(), "堡垒机".into()];
        let vctx = SnippetContext { book: &book, path: &vpath, filter: SnippetFilter::VaultOnly, now_ms: 1000, root_restore: false, paste_default: PasteMode::Append };
        let vault_level = derive_view(&params(&m, &commands, Some(&vctx), "", 0));
        assert_eq!(vault_level.row_count, 1);
        assert_eq!(vault_level.rows[0].name, "密码");

        let hit = derive_view(&params(&m, &commands, Some(&ctx), "/snip czeybljmm", 0));
        assert_eq!(hit.row_count, 1);
        assert_eq!(hit.rows[0].name, "密码");
        let miss = derive_view(&params(&m, &commands, Some(&ctx), "/vault 普通", 0));
        assert_eq!(miss.row_count, 0);
        assert!(miss.empty_note.as_deref().unwrap_or("").contains("无匹配片段"));
    }

    #[test]
    fn snippet_footer_tracks_leaf_vs_branch_and_reversed_default() {
        let m = matcher_with(vec![]);
        let commands = build_commands();
        let book = book_with_sample();
        let root: Vec<String> = Vec::new();
        let ctx = SnippetContext { book: &book, path: &root, filter: SnippetFilter::All, now_ms: 1, root_restore: false, paste_default: PasteMode::Append };
        let mut state = derive_view(&params(&m, &commands, Some(&ctx), "/snip", 0));
        assert!(state.footer.snippet_selected && !state.footer.snippet_leaf_selected);
        assert!(!state.footer.snippet_enter_replace);

        let leaf_path = vec!["常州二院".to_string(), "堡垒机".to_string()];
        let leaf_ctx = SnippetContext { book: &book, path: &leaf_path, filter: SnippetFilter::All, now_ms: 1, root_restore: false, paste_default: PasteMode::Append };
        state = derive_view(&params(&m, &commands, Some(&leaf_ctx), "", 0));
        assert!(state.footer.snippet_leaf_selected && !state.footer.snippet_enter_replace);

        let rev_ctx = SnippetContext { paste_default: PasteMode::Replace, ..leaf_ctx };
        let mut rev = derive_view(&params(&m, &commands, Some(&rev_ctx), "", 0));
        assert!(rev.footer.snippet_leaf_selected && rev.footer.snippet_enter_replace);
        // Moving selection away keeps the config flag and updates leaf/branch flags.
        rev.rows.push(ViewRow { idx: 99, name: "n".into(), sub: None, sub_current: false, selected: false, hover: false, avatar: None, is_note: false, action: ViewAction::None });
        rev.row_count = rev.rows.len();
        rev.select((rev.rows.len() - 1) as i32);
        assert!(!rev.footer.snippet_selected && !rev.footer.snippet_leaf_selected);
        assert!(rev.footer.snippet_enter_replace);
    }
}
