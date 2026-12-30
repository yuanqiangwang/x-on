//! Built-in color palettes — exact port of `src/palettes.ts` (17 tokens each).

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::finish::{default_finish, FinishTokens};
use crate::theme::ThemeMode;

#[derive(Clone, Debug)]
pub struct Palette {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub emoji: &'static str,
    pub theme: ThemeMode,
    pub colors: HashMap<String, String>,
    /// Surface finish tokens (hairline, inner highlight, noise) for this palette.
    pub finish: FinishTokens,
}

fn map(pairs: [(&str, &str); 17]) -> HashMap<String, String> {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

pub static PALETTES: LazyLock<Vec<Palette>> = LazyLock::new(|| {
    vec![
        Palette {
            id: "ocean",
            label: "深海蓝",
            hint: "深色 · 青蓝强调",
            emoji: "🌊",
            theme: ThemeMode::Dark,
            colors: map([
                ("bg", "#071018"),
                ("bg-raised", "#0c1a26"),
                ("text", "#a9c2d4"),
                ("text-head", "#e6f2f8"),
                ("muted", "#8ca8be"),
                ("accent", "#4cc9f0"),
                ("accent-dim", "rgba(76, 201, 240, 0.35)"),
                ("accent-faint", "rgba(76, 201, 240, 0.1)"),
                ("accent-row", "rgba(76, 201, 240, 0.14)"),
                ("accent-zero", "rgba(76, 201, 240, 0)"),
                ("border-raised", "rgba(76, 201, 240, 0.18)"),
                ("hover", "rgba(169, 194, 212, 0.06)"),
                ("border", "rgba(169, 194, 212, 0.14)"),
                ("sub-on-accent", "#a2bdd1"),
                ("glow-color", "rgba(76, 201, 240, 0.35)"),
                ("shadow-1", "rgba(0, 0, 0, 0.5)"),
                ("shadow-2", "rgba(0, 0, 0, 0.45)"),
            ]),
            finish: default_finish(ThemeMode::Dark),
        },
        Palette {
            id: "amber",
            label: "琥珀",
            hint: "深色 · 暖橙强调",
            emoji: "🍂",
            theme: ThemeMode::Dark,
            colors: map([
                ("bg", "#100c07"),
                ("bg-raised", "#1a140c"),
                ("text", "#d6c4a8"),
                ("text-head", "#f5ead8"),
                ("muted", "#b8a487"),
                ("accent", "#ffb454"),
                ("accent-dim", "rgba(255, 180, 84, 0.35)"),
                ("accent-faint", "rgba(255, 180, 84, 0.1)"),
                ("accent-row", "rgba(255, 180, 84, 0.14)"),
                ("accent-zero", "rgba(255, 180, 84, 0)"),
                ("border-raised", "rgba(255, 180, 84, 0.18)"),
                ("hover", "rgba(214, 196, 168, 0.06)"),
                ("border", "rgba(214, 196, 168, 0.14)"),
                ("sub-on-accent", "#cbb799"),
                ("glow-color", "rgba(255, 180, 84, 0.35)"),
                ("shadow-1", "rgba(0, 0, 0, 0.55)"),
                ("shadow-2", "rgba(0, 0, 0, 0.5)"),
            ]),
            finish: default_finish(ThemeMode::Dark),
        },
        Palette {
            id: "violet",
            label: "赛博紫",
            hint: "深色 · 霓虹紫强调",
            emoji: "🔮",
            theme: ThemeMode::Dark,
            colors: map([
                ("bg", "#0b0712"),
                ("bg-raised", "#140d20"),
                ("text", "#c4b8db"),
                ("text-head", "#f0e9ff"),
                ("muted", "#a898c8"),
                ("accent", "#c77dff"),
                ("accent-dim", "rgba(199, 125, 255, 0.35)"),
                ("accent-faint", "rgba(199, 125, 255, 0.1)"),
                ("accent-row", "rgba(199, 125, 255, 0.14)"),
                ("accent-zero", "rgba(199, 125, 255, 0)"),
                ("border-raised", "rgba(199, 125, 255, 0.18)"),
                ("hover", "rgba(196, 184, 219, 0.06)"),
                ("border", "rgba(196, 184, 219, 0.14)"),
                ("sub-on-accent", "#bdb0d8"),
                ("glow-color", "rgba(199, 125, 255, 0.35)"),
                ("shadow-1", "rgba(0, 0, 0, 0.5)"),
                ("shadow-2", "rgba(0, 0, 0, 0.45)"),
            ]),
            finish: default_finish(ThemeMode::Dark),
        },
        Palette {
            id: "paper",
            label: "纸墨",
            hint: "浅色 · 纸白朱砂",
            emoji: "📜",
            theme: ThemeMode::Light,
            colors: map([
                ("bg", "#f7f5f0"),
                ("bg-raised", "#ffffff"),
                ("text", "#3b3a36"),
                ("text-head", "#1c1b18"),
                ("muted", "#524e46"),
                ("accent", "#a8362a"),
                ("accent-dim", "rgba(168, 54, 42, 0.35)"),
                ("accent-faint", "rgba(168, 54, 42, 0.1)"),
                ("accent-row", "rgba(168, 54, 42, 0.14)"),
                ("accent-zero", "rgba(168, 54, 42, 0)"),
                ("border-raised", "rgba(168, 54, 42, 0.18)"),
                ("hover", "rgba(59, 58, 54, 0.06)"),
                ("border", "rgba(59, 58, 54, 0.14)"),
                ("sub-on-accent", "#43403a"),
                ("glow-color", "transparent"),
                ("shadow-1", "rgba(30, 28, 24, 0.14)"),
                ("shadow-2", "rgba(30, 28, 24, 0.12)"),
            ]),
            finish: default_finish(ThemeMode::Light),
        },
        Palette {
            id: "graphite",
            label: "石墨",
            hint: "深色 · 单色高对比",
            emoji: "🌑",
            theme: ThemeMode::Dark,
            colors: map([
                ("bg", "#0a0a0a"),
                ("bg-raised", "#151515"),
                ("text", "#c8c8c8"),
                ("text-head", "#ffffff"),
                ("muted", "#a8a8a8"),
                ("accent", "#e8e8e8"),
                ("accent-dim", "rgba(232, 232, 232, 0.35)"),
                ("accent-faint", "rgba(232, 232, 232, 0.1)"),
                ("accent-row", "rgba(232, 232, 232, 0.14)"),
                ("accent-zero", "rgba(232, 232, 232, 0)"),
                ("border-raised", "rgba(232, 232, 232, 0.18)"),
                ("hover", "rgba(200, 200, 200, 0.06)"),
                ("border", "rgba(200, 200, 200, 0.14)"),
                ("sub-on-accent", "#c0c0c0"),
                ("glow-color", "rgba(232, 232, 232, 0.3)"),
                ("shadow-1", "rgba(0, 0, 0, 0.6)"),
                ("shadow-2", "rgba(0, 0, 0, 0.5)"),
            ]),
            finish: default_finish(ThemeMode::Dark),
        },
    ]
});

pub fn find_palette(id: &str) -> Option<&'static Palette> {
    PALETTES.iter().find(|p| p.id == id)
}
