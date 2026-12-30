//! Theme state machine — faithful port of `src/theme.ts`, plus default tokens & CSS color parsing.

use std::collections::HashMap;

use crate::config::ConfigStore;
use crate::palettes::{Palette, PALETTES};

pub const THEME_PREFS: [&str; 3] = ["auto", "light", "dark"];

pub const THEME_COLOR_KEYS: [&str; 17] = [
    "bg",
    "bg-raised",
    "text",
    "text-head",
    "muted",
    "accent",
    "accent-dim",
    "accent-faint",
    "accent-row",
    "accent-zero",
    "border-raised",
    "hover",
    "border",
    "sub-on-accent",
    "glow-color",
    "shadow-1",
    "shadow-2",
];

pub type ThemeColors = HashMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemePref {
    Auto,
    Light,
    Dark,
}

impl ThemePref {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemePref::Auto => "auto",
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
        }
    }
}

impl ThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    Palette(String), // palette id
    Theme(String),   // "auto" | "light" | "dark"
    Default,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeSettings {
    pub theme: Option<String>,
    pub colors: ThemeColors,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeAppearance {
    pub theme: ThemeMode,
    pub colors: ThemeColors,
}

pub trait ThemePersist {
    fn set_theme(&self, theme: &str) -> Result<ThemeSettings, String>;
    fn set_palette(&self, theme: &str, colors: &ThemeColors) -> Result<ThemeSettings, String>;
}

impl ThemePersist for ConfigStore {
    fn set_theme(&self, theme: &str) -> Result<ThemeSettings, String> {
        let c = ConfigStore::set_theme(self, theme)?;
        Ok(ThemeSettings { theme: Some(c.theme), colors: c.colors })
    }
    fn set_palette(&self, theme: &str, colors: &ThemeColors) -> Result<ThemeSettings, String> {
        let c = ConfigStore::set_palette(self, theme, colors)?;
        Ok(ThemeSettings { theme: Some(c.theme), colors: c.colors })
    }
}

pub fn parse_theme_pref(value: Option<&str>) -> &'static str {
    match value.map(str::trim).unwrap_or("").to_ascii_lowercase().as_str() {
        "light" => "light",
        "dark" => "dark",
        _ => "auto",
    }
}

fn effective_theme(pref: &str, system: ThemeMode) -> ThemeMode {
    match pref {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => system,
    }
}

fn same_colors(a: &ThemeColors, b: &ThemeColors) -> bool {
    a == b
}

fn palette_id_for(colors: &ThemeColors) -> String {
    if colors.is_empty() {
        return "default".to_string();
    }
    for p in PALETTES.iter() {
        if same_colors(colors, &p.colors) {
            return p.id.to_string();
        }
    }
    "custom".to_string()
}

fn should_drop_preset_colors(pref: &str, system: ThemeMode, colors: &ThemeColors) -> bool {
    let target = effective_theme(pref, system);
    PALETTES.iter().any(|p| p.theme != target && same_colors(colors, &p.colors))
}

fn find_palette_opt(id: &str) -> Option<&'static Palette> {
    crate::palettes::find_palette(id)
}

pub struct ThemeModule {
    committed_pref: String,
    committed_colors: ThemeColors,
    applied: bool,
    system: ThemeMode,
    preview: Option<ThemeChoice>,
    preview_key: String,
}

impl ThemeModule {
    pub fn new(system_theme: ThemeMode) -> Self {
        Self {
            committed_pref: "auto".to_string(),
            committed_colors: HashMap::new(),
            applied: false,
            system: system_theme,
            preview: None,
            preview_key: String::new(),
        }
    }

    pub fn current_theme(&self) -> &str {
        &self.committed_pref
    }

    pub fn current_palette(&self) -> String {
        palette_id_for(&self.committed_colors)
    }

    pub fn committed_colors(&self) -> &ThemeColors {
        &self.committed_colors
    }

    fn preview_signature(choice: &Option<ThemeChoice>) -> String {
        match choice {
            Some(ThemeChoice::Palette(id)) => format!("palette:{id}"),
            Some(ThemeChoice::Theme(pref)) => format!("theme:{pref}"),
            Some(ThemeChoice::Default) => "default".to_string(),
            None => String::new(),
        }
    }

    fn normalize_preview(&self, choice: &ThemeChoice) -> Option<ThemeChoice> {
        match choice {
            ThemeChoice::Palette(id) => {
                let p = find_palette_opt(id)?;
                if self.committed_pref == p.theme.as_str() && self.current_palette() == p.id {
                    None
                } else {
                    Some(choice.clone())
                }
            }
            ThemeChoice::Theme(pref) => {
                if self.committed_pref == *pref
                    && !should_drop_preset_colors(pref, self.system, &self.committed_colors)
                {
                    None
                } else {
                    Some(choice.clone())
                }
            }
            ThemeChoice::Default => {
                if self.current_palette() == "default" {
                    None
                } else {
                    Some(choice.clone())
                }
            }
        }
    }

    pub fn appearance(&self) -> ThemeAppearance {
        let mut pref = self.committed_pref.as_str();
        let mut colors = self.committed_colors.clone();
        match &self.preview {
            Some(ThemeChoice::Palette(id)) => {
                if let Some(p) = find_palette_opt(id) {
                    pref = p.theme.as_str();
                    colors = p.colors.clone();
                }
            }
            Some(ThemeChoice::Theme(p)) => {
                pref = p.as_str();
                if should_drop_preset_colors(pref, self.system, &self.committed_colors) {
                    colors.clear();
                }
            }
            Some(ThemeChoice::Default) => colors.clear(),
            None => {}
        }
        ThemeAppearance {
            theme: effective_theme(pref, self.system),
            colors,
        }
    }

    pub fn apply_settings(&mut self, theme: Option<&str>, colors: &ThemeColors) -> Option<ThemeAppearance> {
        let pref = parse_theme_pref(theme);
        if self.applied && pref == self.committed_pref && colors == &self.committed_colors {
            return None;
        }
        self.committed_pref = pref.to_string();
        self.committed_colors = colors.clone();
        self.applied = true;
        Some(self.appearance())
    }

    pub fn set_system_theme(&mut self, next: ThemeMode) -> Option<ThemeAppearance> {
        self.system = next;
        if !self.applied {
            return None;
        }
        let shown_pref = match &self.preview {
            Some(ThemeChoice::Palette(id)) => find_palette_opt(id).map(|p| p.theme.as_str()).unwrap_or(&self.committed_pref),
            Some(ThemeChoice::Theme(p)) => p.as_str(),
            _ => self.committed_pref.as_str(),
        };
        if shown_pref == "auto" {
            Some(self.appearance())
        } else {
            None
        }
    }

    pub fn preview(&mut self, choice: Option<ThemeChoice>) -> Option<ThemeAppearance> {
        let next = choice.as_ref().and_then(|c| self.normalize_preview(c));
        let key = Self::preview_signature(&next);
        if key == self.preview_key {
            return None;
        }
        self.preview = next;
        self.preview_key = key;
        Some(self.appearance())
    }

    pub fn is_option_current(&self, action: &crate::slash::CommandAction) -> bool {
        use crate::slash::CommandAction;
        match action {
            CommandAction::ThemePref(pref) => self.current_theme() == pref.as_str(),
            CommandAction::Palette(id) => {
                crate::palettes::find_palette(id).is_some() && self.current_palette() == *id
            }
            CommandAction::DefaultColors => self.current_palette() == "default",
            CommandAction::OpenConfig | CommandAction::Material(_) => false,
        }
    }

    /// Commit a choice: write through `persist`, update committed values and clear preview.
    /// On failure clears preview and returns `Err`; caller should redraw `appearance()`.
    pub fn commit(&mut self, choice: &ThemeChoice, persist: &dyn ThemePersist) -> Result<(), String> {
        let res = match choice {
            ThemeChoice::Palette(id) => {
                let p = find_palette_opt(id).ok_or_else(|| format!("unknown palette {id}"))?;
                persist.set_palette(p.theme.as_str(), &p.colors)
            }
            ThemeChoice::Theme(pref) => {
                if should_drop_preset_colors(pref, self.system, &self.committed_colors) {
                    persist.set_palette(pref, &ThemeColors::new())
                } else {
                    persist.set_theme(pref)
                }
            }
            ThemeChoice::Default => persist.set_palette(&self.committed_pref, &ThemeColors::new()),
        };
        match res {
            Ok(cfg) => {
                self.preview = None;
                self.preview_key.clear();
                self.committed_pref = parse_theme_pref(cfg.theme.as_deref()).to_string();
                self.committed_colors = cfg.colors;
                self.applied = true;
                Ok(())
            }
            Err(e) => {
                self.preview = None;
                self.preview_key.clear();
                Err(e)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Default 17 tokens from style.css + CSS color parser for the D2D renderer.
// ---------------------------------------------------------------------------

pub fn default_color_pairs(mode: ThemeMode) -> [(&'static str, &'static str); 17] {
    match mode {
        ThemeMode::Dark => [
            ("bg", "#05060a"),
            ("bg-raised", "#0a0d12"),
            ("text", "#a7bdae"),
            ("text-head", "#e6f2ea"),
            ("muted", "#8b9d92"),
            ("accent", "#3dff9e"),
            ("accent-dim", "rgba(61, 255, 158, 0.35)"),
            ("accent-faint", "rgba(61, 255, 158, 0.1)"),
            ("accent-row", "rgba(61, 255, 158, 0.14)"),
            ("accent-zero", "rgba(61, 255, 158, 0)"),
            ("border-raised", "rgba(61, 255, 158, 0.18)"),
            ("hover", "rgba(167, 189, 174, 0.06)"),
            ("border", "rgba(167, 189, 174, 0.14)"),
            ("sub-on-accent", "#9fb3a7"),
            ("glow-color", "rgba(61, 255, 158, 0.35)"),
            ("shadow-1", "rgba(0, 0, 0, 0.5)"),
            ("shadow-2", "rgba(0, 0, 0, 0.45)"),
        ],
        ThemeMode::Light => [
            ("bg", "#f2f5f1"),
            ("bg-raised", "#ffffff"),
            ("text", "#3a4b40"),
            ("text-head", "#14201a"),
            ("muted", "#404f46"),
            ("accent", "#056a3b"),
            ("accent-dim", "rgba(5, 106, 59, 0.35)"),
            ("accent-faint", "rgba(5, 106, 59, 0.1)"),
            ("accent-row", "rgba(5, 106, 59, 0.14)"),
            ("accent-zero", "rgba(5, 106, 59, 0)"),
            ("border-raised", "rgba(5, 106, 59, 0.18)"),
            ("hover", "rgba(58, 75, 64, 0.06)"),
            ("border", "rgba(58, 75, 64, 0.14)"),
            ("sub-on-accent", "#38473e"),
            ("glow-color", "transparent"),
            ("shadow-1", "rgba(20, 32, 26, 0.16)"),
            ("shadow-2", "rgba(20, 32, 26, 0.14)"),
        ],
    }
}

/// Resolved 17 colors (RGBA straight 0..1) with one named field per color token.
/// Named fields replace positional indexing so token order is no longer part of
/// the core → native interface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedColors {
    pub bg: [f32; 4],
    pub bg_raised: [f32; 4],
    pub text: [f32; 4],
    pub text_head: [f32; 4],
    pub muted: [f32; 4],
    pub accent: [f32; 4],
    pub accent_dim: [f32; 4],
    pub accent_faint: [f32; 4],
    pub accent_row: [f32; 4],
    pub accent_zero: [f32; 4],
    pub border_raised: [f32; 4],
    pub hover: [f32; 4],
    pub border: [f32; 4],
    pub sub_on_accent: [f32; 4],
    pub glow_color: [f32; 4],
    pub shadow_1: [f32; 4],
    pub shadow_2: [f32; 4],
}

impl ResolvedColors {
    pub fn from_appearance(app: &ThemeAppearance) -> Self {
        let defaults = default_color_pairs(app.theme);
        let pick = |key: &str| -> [f32; 4] {
            let def = defaults
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| *v)
                .unwrap_or("transparent");
            let chosen = app
                .colors
                .get(key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(def);
            parse_css_color(chosen).unwrap_or_else(|| parse_css_color(def).unwrap_or([0.0; 4]))
        };
        Self {
            bg: pick("bg"),
            bg_raised: pick("bg-raised"),
            text: pick("text"),
            text_head: pick("text-head"),
            muted: pick("muted"),
            accent: pick("accent"),
            accent_dim: pick("accent-dim"),
            accent_faint: pick("accent-faint"),
            accent_row: pick("accent-row"),
            accent_zero: pick("accent-zero"),
            border_raised: pick("border-raised"),
            hover: pick("hover"),
            border: pick("border"),
            sub_on_accent: pick("sub-on-accent"),
            glow_color: pick("glow-color"),
            shadow_1: pick("shadow-1"),
            shadow_2: pick("shadow-2"),
        }
    }
}

/// Resolved 17 colors (RGBA straight 0..1) for the appearance — theme defaults
/// overridden by non-empty trimmed values from `appearance.colors` for known keys.
pub fn resolved_colors(app: &ThemeAppearance) -> ResolvedColors {
    ResolvedColors::from_appearance(app)
}

fn hex_val(c: char) -> Option<u8> {
    c.to_digit(16).map(|v| v as u8)
}

fn parse_component(s: &str) -> Option<f32> {
    let t = s.trim();
    if let Some(pct) = t.strip_suffix('%') {
        return pct.trim().parse::<f32>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0));
    }
    t.parse::<f32>().ok().map(|v| (v / 255.0).clamp(0.0, 1.0))
}

fn parse_alpha(s: &str) -> Option<f32> {
    let t = s.trim();
    if let Some(pct) = t.strip_suffix('%') {
        return pct.trim().parse::<f32>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0));
    }
    t.parse::<f32>().ok().map(|v| v.clamp(0.0, 1.0))
}

pub fn parse_css_color(input: &str) -> Option<[f32; 4]> {
    let s = input.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if s == "transparent" {
        return Some([0.0, 0.0, 0.0, 0.0]);
    }
    if let Some(hex) = s.strip_prefix('#') {
        let bytes: Vec<char> = hex.chars().collect();
        let (r, g, b, a) = match bytes.len() {
            3 => (
                hex_val(bytes[0])? * 17,
                hex_val(bytes[1])? * 17,
                hex_val(bytes[2])? * 17,
                255u8,
            ),
            4 => (
                hex_val(bytes[0])? * 17,
                hex_val(bytes[1])? * 17,
                hex_val(bytes[2])? * 17,
                hex_val(bytes[3])? * 17,
            ),
            6 | 8 => {
                let n = u32::from_str_radix(hex, 16).ok()?;
                if hex.len() == 6 {
                    (((n >> 16) & 0xff) as u8, ((n >> 8) & 0xff) as u8, (n & 0xff) as u8, 255)
                } else {
                    (((n >> 24) & 0xff) as u8, ((n >> 16) & 0xff) as u8, ((n >> 8) & 0xff) as u8, (n & 0xff) as u8)
                }
            }
            _ => return None,
        };
        return Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0]);
    }
    if let Some(rest) = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb(")) {
        let body = rest.strip_suffix(')')?;
        let parts: Vec<&str> = body
            .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() < 3 || parts.len() > 4 {
            return None;
        }
        let r = parse_component(parts[0])?;
        let g = parse_component(parts[1])?;
        let b = parse_component(parts[2])?;
        let a = if parts.len() == 4 { parse_alpha(parts[3])? } else { 1.0 };
        return Some([r, g, b, a]);
    }
    match s.as_str() {
        "black" => Some([0.0, 0.0, 0.0, 1.0]),
        "white" => Some([1.0, 1.0, 1.0, 1.0]),
        "red" => Some([1.0, 0.0, 0.0, 1.0]),
        "green" => Some([0.0, 0.5, 0.0, 1.0]),
        "blue" => Some([0.0, 0.0, 1.0, 1.0]),
        "yellow" => Some([1.0, 1.0, 0.0, 1.0]),
        "orange" => Some([1.0, 0xA5 as f32 / 255.0, 0.0, 1.0]),
        "purple" => Some([0.5, 0.0, 0.5, 1.0]),
        "gray" | "grey" => Some([0.5, 0.5, 0.5, 1.0]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Mutex;

    struct FakePersist {
        calls: Mutex<Vec<String>>,
        reply: RefCell<Result<ThemeSettings, String>>,
    }

    impl FakePersist {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                reply: RefCell::new(Ok(ThemeSettings::default())),
            }
        }
        fn set_reply(&self, r: Result<ThemeSettings, String>) {
            *self.reply.borrow_mut() = r;
        }
    }

    impl ThemePersist for FakePersist {
        fn set_theme(&self, theme: &str) -> Result<ThemeSettings, String> {
            self.calls.lock().unwrap().push(format!("setTheme:{theme}"));
            self.reply.borrow().clone()
        }
        fn set_palette(&self, theme: &str, colors: &ThemeColors) -> Result<ThemeSettings, String> {
            self.calls.lock().unwrap().push(format!("setPalette:{theme}:{}", colors.len()));
            self.reply.borrow().clone()
        }
    }

    fn ocean() -> Palette {
        crate::palettes::find_palette("ocean").unwrap().clone()
    }
    fn paper() -> Palette {
        crate::palettes::find_palette("paper").unwrap().clone()
    }

    #[test]
    fn parse_theme_pref_fallbacks() {
        assert_eq!(parse_theme_pref(Some(" Light ")), "light");
        assert_eq!(parse_theme_pref(Some("DARK")), "dark");
        assert_eq!(parse_theme_pref(Some("system")), "auto");
        assert_eq!(parse_theme_pref(Some("")), "auto");
        assert_eq!(parse_theme_pref(None), "auto");
    }

    #[test]
    fn theme_vocab_complete() {
        assert_eq!(THEME_PREFS, ["auto", "light", "dark"]);
        assert_eq!(THEME_COLOR_KEYS.len(), 17);
        for p in PALETTES.iter() {
            assert_eq!(p.colors.len(), 17, "{}", p.id);
            for k in THEME_COLOR_KEYS {
                assert!(p.colors.contains_key(k), "{} missing {k}", p.id);
            }
        }
    }

    fn resolved_field(c: &ResolvedColors, key: &str) -> [f32; 4] {
        match key {
            "bg" => c.bg,
            "bg-raised" => c.bg_raised,
            "text" => c.text,
            "text-head" => c.text_head,
            "muted" => c.muted,
            "accent" => c.accent,
            "accent-dim" => c.accent_dim,
            "accent-faint" => c.accent_faint,
            "accent-row" => c.accent_row,
            "accent-zero" => c.accent_zero,
            "border-raised" => c.border_raised,
            "hover" => c.hover,
            "border" => c.border,
            "sub-on-accent" => c.sub_on_accent,
            "glow-color" => c.glow_color,
            "shadow-1" => c.shadow_1,
            "shadow-2" => c.shadow_2,
            other => panic!("unmapped token {other}"),
        }
    }

    #[test]
    fn resolved_colors_named_fields_match_defaults_and_overrides() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let app = ThemeAppearance { theme: mode, colors: ThemeColors::new() };
            let resolved = resolved_colors(&app);
            for (k, v) in default_color_pairs(mode) {
                assert_eq!(
                    resolved_field(&resolved, k),
                    parse_css_color(v).unwrap(),
                    "default mismatch for {k} ({mode:?})"
                );
            }
        }

        // A user override must land on its own named field only.
        let mut overrides = ThemeColors::new();
        overrides.insert("accent".into(), "#ff8800".into());
        overrides.insert("bg-raised".into(), "rgba(10, 20, 30, 0.5)".into());
        let base = resolved_colors(&ThemeAppearance { theme: ThemeMode::Dark, colors: ThemeColors::new() });
        let custom = resolved_colors(&ThemeAppearance { theme: ThemeMode::Dark, colors: overrides });
        assert_eq!(custom.accent, parse_css_color("#ff8800").unwrap());
        assert_eq!(custom.bg_raised, parse_css_color("rgba(10, 20, 30, 0.5)").unwrap());
        assert_eq!(custom.bg, base.bg);
        assert_eq!(custom.accent_row, base.accent_row);
    }

    #[test]
    fn apply_settings_auto_and_no_redraw_when_unchanged() {
        let mut t = ThemeModule::new(ThemeMode::Light);
        let a = t.apply_settings(Some("auto"), &HashMap::new()).unwrap();
        assert_eq!(a.theme, ThemeMode::Light);
        assert_eq!(t.current_theme(), "auto");
        assert_eq!(t.current_palette(), "default");

        assert!(t.apply_settings(Some("auto"), &HashMap::new()).is_none());
        let mut c = HashMap::new();
        c.insert("bg".to_string(), "#111111".to_string());
        assert!(t.apply_settings(Some("auto"), &c).is_some());
        assert!(t.apply_settings(Some("auto"), &c).is_none());
    }

    #[test]
    fn set_system_before_first_apply_does_not_draw() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        assert!(t.set_system_theme(ThemeMode::Light).is_none());
        let a = t.apply_settings(Some("auto"), &HashMap::new()).unwrap();
        assert_eq!(a.theme, ThemeMode::Light);
    }

    #[test]
    fn palette_preview_and_commit() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        let p = FakePersist::new();
        t.apply_settings(Some("auto"), &HashMap::new());
        let shown = t.preview(Some(ThemeChoice::Palette("ocean".into()))).unwrap();
        assert_eq!(shown.theme, ThemeMode::Dark);
        assert_eq!(shown.colors, ocean().colors);
        assert_eq!(t.current_theme(), "auto");
        assert_eq!(t.current_palette(), "default");
        assert!(p.calls.lock().unwrap().is_empty());

        p.set_reply(Ok(ThemeSettings { theme: Some("dark".into()), colors: ocean().colors.clone() }));
        t.commit(&ThemeChoice::Palette("ocean".into()), &p).unwrap();
        assert_eq!(p.calls.lock().unwrap().as_slice(), &["setPalette:dark:17".to_string()]);
        assert_eq!(t.current_theme(), "dark");
        assert_eq!(t.current_palette(), "ocean");
        assert_eq!(t.appearance().colors, ocean().colors);
        assert!(t.preview(None).is_none());
    }

    #[test]
    fn theme_switch_drops_cross_end_preset_via_set_palette() {
        let mut t = ThemeModule::new(ThemeMode::Light);
        let p = FakePersist::new();
        t.apply_settings(Some("light"), &ocean().colors);
        let shown = t.preview(Some(ThemeChoice::Theme("light".into()))).unwrap();
        assert_eq!(shown.theme, ThemeMode::Light);
        assert!(shown.colors.is_empty());
        p.set_reply(Ok(ThemeSettings { theme: Some("light".into()), colors: HashMap::new() }));
        t.commit(&ThemeChoice::Theme("light".into()), &p).unwrap();
        assert_eq!(p.calls.lock().unwrap().as_slice(), &["setPalette:light:0".to_string()]);
        assert_eq!(t.current_palette(), "default");
    }

    #[test]
    fn theme_switch_keeps_custom_colors_via_set_theme() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        let p = FakePersist::new();
        let mut custom = HashMap::new();
        custom.insert("bg".to_string(), "#123456".to_string());
        t.apply_settings(Some("auto"), &custom);
        let shown = t.preview(Some(ThemeChoice::Theme("light".into()))).unwrap();
        assert_eq!(shown.theme, ThemeMode::Light);
        assert_eq!(shown.colors, custom);
        p.set_reply(Ok(ThemeSettings { theme: Some("light".into()), colors: custom.clone() }));
        t.commit(&ThemeChoice::Theme("light".into()), &p).unwrap();
        assert_eq!(p.calls.lock().unwrap().as_slice(), &["setTheme:light".to_string()]);
        assert_eq!(t.current_theme(), "light");
        assert_eq!(t.current_palette(), "custom");
    }

    #[test]
    fn default_palette_preview_and_commit() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        let p = FakePersist::new();
        t.apply_settings(Some("light"), &paper().colors);
        let shown = t.preview(Some(ThemeChoice::Default)).unwrap();
        assert_eq!(shown.theme, ThemeMode::Light);
        assert!(shown.colors.is_empty());
        assert_eq!(t.current_palette(), "paper");
        p.set_reply(Ok(ThemeSettings { theme: Some("light".into()), colors: HashMap::new() }));
        t.commit(&ThemeChoice::Default, &p).unwrap();
        assert_eq!(p.calls.lock().unwrap().as_slice(), &["setPalette:light:0".to_string()]);
        assert_eq!(t.current_theme(), "light");
        assert_eq!(t.current_palette(), "default");
    }

    #[test]
    fn preview_already_active_is_noop_and_repeat_deduped() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        t.apply_settings(Some("auto"), &HashMap::new());
        assert!(t.preview(Some(ThemeChoice::Theme("auto".into()))).is_none());
        assert!(t.preview(Some(ThemeChoice::Default)).is_none());

        t.apply_settings(Some("dark"), &ocean().colors);
        assert!(t.preview(Some(ThemeChoice::Palette("ocean".into()))).is_none());

        let mut t2 = ThemeModule::new(ThemeMode::Dark);
        t2.apply_settings(Some("auto"), &HashMap::new());
        assert!(t2.preview(Some(ThemeChoice::Palette("ocean".into()))).is_some());
        assert!(t2.preview(Some(ThemeChoice::Palette("ocean".into()))).is_none());
        let back = t2.preview(None).unwrap();
        assert_eq!(back.theme, ThemeMode::Dark);
        assert!(back.colors.is_empty());
    }

    #[test]
    fn commit_failure_rolls_back_and_clears_preview() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        let p = FakePersist::new();
        t.apply_settings(Some("auto"), &HashMap::new());
        t.preview(Some(ThemeChoice::Palette("ocean".into())));
        p.set_reply(Err("disk full".into()));
        assert!(t.commit(&ThemeChoice::Palette("ocean".into()), &p).is_err());
        let rolled = t.appearance();
        assert_eq!(rolled.theme, ThemeMode::Dark);
        assert!(rolled.colors.is_empty());
        assert_eq!(t.current_theme(), "auto");
        assert_eq!(t.current_palette(), "default");
        assert!(t.preview(None).is_none());
    }

    #[test]
    fn external_settings_change_during_preview_keeps_preview() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        t.apply_settings(Some("auto"), &HashMap::new());
        t.preview(Some(ThemeChoice::Palette("ocean".into())));

        t.apply_settings(Some("light"), &paper().colors);
        assert_eq!(t.current_theme(), "light");
        assert_eq!(t.current_palette(), "paper");
        assert_eq!(t.appearance().colors, ocean().colors);

        let back = t.preview(None).unwrap();
        assert_eq!(back.colors, paper().colors);
    }

    #[test]
    fn system_change_only_redraws_when_auto_shown() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        t.apply_settings(Some("auto"), &HashMap::new());
        assert_eq!(t.set_system_theme(ThemeMode::Light).unwrap().theme, ThemeMode::Light);
        t.apply_settings(Some("dark"), &HashMap::new());
        assert!(t.set_system_theme(ThemeMode::Dark).is_none());
    }

    #[test]
    fn current_palette_value_match_order_independent() {
        let mut t = ThemeModule::new(ThemeMode::Dark);
        let ocean = ocean();
        t.apply_settings(Some("dark"), &ocean.colors);
        assert_eq!(t.current_palette(), "ocean");
        let mut modded = ocean.colors.clone();
        modded.insert("bg".into(), "#000001".into());
        t.apply_settings(Some("dark"), &modded);
        assert_eq!(t.current_palette(), "custom");
    }

    #[test]
    fn is_option_current_by_structured_action() {
        use crate::slash::CommandAction;
        let mut t = ThemeModule::new(ThemeMode::Dark);
        t.apply_settings(Some("dark"), &ocean().colors);
        assert_eq!(t.is_option_current(&CommandAction::Palette("ocean".into())), true);
        assert_eq!(t.is_option_current(&CommandAction::ThemePref(ThemePref::Dark)), true);
        assert_eq!(t.is_option_current(&CommandAction::ThemePref(ThemePref::Light)), false);
        assert_eq!(t.is_option_current(&CommandAction::ThemePref(ThemePref::Auto)), false);
        assert_eq!(t.is_option_current(&CommandAction::DefaultColors), false);
        assert_eq!(t.is_option_current(&CommandAction::Palette("default".into())), false); // not a palette id
        assert_eq!(t.is_option_current(&CommandAction::OpenConfig), false);

        t.apply_settings(Some("auto"), &ThemeColors::new());
        assert_eq!(t.is_option_current(&CommandAction::ThemePref(ThemePref::Auto)), true);
        assert_eq!(t.is_option_current(&CommandAction::DefaultColors), true);
        assert_eq!(t.is_option_current(&CommandAction::Palette("ocean".into())), false);
    }

    #[test]
    fn secondary_tokens_have_high_contrast_and_keep_hierarchy() {
        fn rel_lum(c: [f32; 4]) -> f32 {
            let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
        }
        let contrast = |a: [f32; 4], b: [f32; 4]| {
            let (la, lb) = (rel_lum(a), rel_lum(b));
            (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
        };
        let check = |name: &str, app: ThemeAppearance| {
            let c = resolved_colors(&app);
            let bg = c.bg;
            let m_cr = contrast(c.muted, bg);
            let s_cr = contrast(c.sub_on_accent, bg);
            let head_cr = contrast(c.text_head, bg);
            assert!(m_cr >= 7.0, "{name}: muted contrast {m_cr:.2} below 7.0");
            assert!(s_cr >= 8.5, "{name}: sub-on-accent contrast {s_cr:.2} below 8.5");
            assert!(m_cr < head_cr && s_cr < head_cr, "{name}: secondary text must stay below result-title (text-head) contrast");
            // Direction: dark themes brighten muted, light themes darken muted toward black.
            if app.theme == ThemeMode::Dark {
                assert!(rel_lum(c.muted) > 0.20, "{name}: dark muted should be brightened");
            } else {
                assert!(rel_lum(c.muted) < 0.12, "{name}: light muted should be darkened");
            }
        };
        check("default-dark", ThemeAppearance { theme: ThemeMode::Dark, colors: ThemeColors::new() });
        check("default-light", ThemeAppearance { theme: ThemeMode::Light, colors: ThemeColors::new() });
        for p in PALETTES.iter() {
            check(p.id, ThemeAppearance { theme: p.theme, colors: p.colors.clone() });
        }
    }

    #[test]
    fn css_color_parser_handles_palette_tokens_and_user_formats() {
        assert_eq!(parse_css_color("transparent"), Some([0.0, 0.0, 0.0, 0.0]));
        let c = parse_css_color("rgba(61, 255, 158, 0.35)").unwrap();
        assert!((c[3] - 0.35).abs() < 1e-6 && (c[1] - 1.0).abs() < 1e-6);
        assert_eq!(parse_css_color("#05060a").unwrap()[2], 0x0a as f32 / 255.0);
        assert_eq!(parse_css_color("rgb(10 20 30 / 0.5)").unwrap()[3], 0.5);
        for (k, v) in default_color_pairs(ThemeMode::Dark) {
            assert!(parse_css_color(v).is_some(), "default {k} parse failed");
        }
    }
}
