//! Surface-finish tokens (hairline stroke, top inner highlight, background noise).
//!
//! These live in core next to palettes so `src-native/render.rs` never hardcodes visual
//! strength. Acrylic has its own calibrated alphas because low-alpha layers composited
//! over a semi-transparent tint behave differently from opaque backgrounds (same reason
//! as the selected-row backing boost). Three trial tiers plus `off` (baseline) are
//! switchable via `XON_FINISH_TIER` while the author picks a tier from the screenshot
//! matrix; the final tier/default is deliberately NOT fixed yet.

use std::sync::LazyLock;

use crate::palettes::PALETTES;
use crate::theme::{ThemeAppearance, ThemeMode};

pub const FINISH_TIER_ENV: &str = "XON_FINISH_TIER";
/// Default noise tile edge in physical pixels (one small cached premultiplied bitmap).
pub const NOISE_TILE_PX_DEFAULT: i32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishTier {
    /// Baseline: none of the three finish layers are drawn (review baseline image).
    Off,
    Conservative,
    Balanced,
    Strong,
}

impl FinishTier {
    pub fn as_str(self) -> &'static str {
        match self {
            FinishTier::Off => "off",
            FinishTier::Conservative => "conservative",
            FinishTier::Balanced => "balanced",
            FinishTier::Strong => "strong",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "baseline" => Some(FinishTier::Off),
            "conservative" => Some(FinishTier::Conservative),
            "balanced" => Some(FinishTier::Balanced),
            "strong" => Some(FinishTier::Strong),
            _ => None,
        }
    }

    /// Provisional review default; NOT a finalized product default.
    pub fn from_env() -> Self {
        std::env::var(FINISH_TIER_ENV)
            .ok()
            .and_then(|v| Self::parse(&v))
            .unwrap_or(FinishTier::Balanced)
    }

    pub fn alpha_scale(self) -> f32 {
        match self {
            FinishTier::Off => 0.0,
            FinishTier::Conservative => 0.6,
            FinishTier::Balanced => 1.0,
            FinishTier::Strong => 1.7,
        }
    }
}

/// Straight RGB channels + material-specific alpha for one finish layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FinishTokens {
    pub enabled: bool,
    pub hairline_rgb: [f32; 3],
    pub hairline_alpha: f32,
    pub hairline_alpha_acrylic: f32,
    pub highlight_rgb: [f32; 3],
    pub highlight_alpha: f32,
    pub highlight_alpha_acrylic: f32,
    /// Fraction of total highlight width spent fading out at EACH end (0..0.5).
    pub highlight_fade_ratio: f32,
    pub noise_light_rgb: [f32; 3],
    pub noise_light_alpha: f32,
    pub noise_light_alpha_acrylic: f32,
    pub noise_dark_rgb: [f32; 3],
    pub noise_dark_alpha: f32,
    pub noise_dark_alpha_acrylic: f32,
    pub noise_tile_px: i32,
}

impl FinishTokens {
    /// All layers off — pixel-identical to the pre-finish baseline.
    pub fn off() -> Self {
        Self {
            enabled: false,
            hairline_rgb: [1.0; 3],
            hairline_alpha: 0.0,
            hairline_alpha_acrylic: 0.0,
            highlight_rgb: [1.0; 3],
            highlight_alpha: 0.0,
            highlight_alpha_acrylic: 0.0,
            highlight_fade_ratio: 0.28,
            noise_light_rgb: [1.0; 3],
            noise_light_alpha: 0.0,
            noise_light_alpha_acrylic: 0.0,
            noise_dark_rgb: [0.0; 3],
            noise_dark_alpha: 0.0,
            noise_dark_alpha_acrylic: 0.0,
            noise_tile_px: NOISE_TILE_PX_DEFAULT,
        }
    }

    pub fn for_tier(self, tier: FinishTier) -> Self {
        if tier == FinishTier::Off {
            return Self::off();
        }
        let s = tier.alpha_scale();
        Self {
            hairline_alpha: (self.hairline_alpha * s).clamp(0.0, 1.0),
            hairline_alpha_acrylic: (self.hairline_alpha_acrylic * s).clamp(0.0, 1.0),
            highlight_alpha: (self.highlight_alpha * s).clamp(0.0, 1.0),
            highlight_alpha_acrylic: (self.highlight_alpha_acrylic * s).clamp(0.0, 1.0),
            noise_light_alpha: (self.noise_light_alpha * s).clamp(0.0, 1.0),
            noise_light_alpha_acrylic: (self.noise_light_alpha_acrylic * s).clamp(0.0, 1.0),
            noise_dark_alpha: (self.noise_dark_alpha * s).clamp(0.0, 1.0),
            noise_dark_alpha_acrylic: (self.noise_dark_alpha_acrylic * s).clamp(0.0, 1.0),
            ..self
        }
    }

    pub fn hairline(&self, acrylic: bool) -> [f32; 4] {
        let a = if acrylic { self.hairline_alpha_acrylic } else { self.hairline_alpha };
        [self.hairline_rgb[0], self.hairline_rgb[1], self.hairline_rgb[2], if self.enabled { a } else { 0.0 }]
    }

    pub fn highlight(&self, acrylic: bool) -> [f32; 4] {
        let a = if acrylic { self.highlight_alpha_acrylic } else { self.highlight_alpha };
        [self.highlight_rgb[0], self.highlight_rgb[1], self.highlight_rgb[2], if self.enabled { a } else { 0.0 }]
    }

    pub fn noise_light(&self, acrylic: bool) -> [f32; 4] {
        let a = if acrylic { self.noise_light_alpha_acrylic } else { self.noise_light_alpha };
        [self.noise_light_rgb[0], self.noise_light_rgb[1], self.noise_light_rgb[2], if self.enabled { a } else { 0.0 }]
    }

    pub fn noise_dark(&self, acrylic: bool) -> [f32; 4] {
        let a = if acrylic { self.noise_dark_alpha_acrylic } else { self.noise_dark_alpha };
        [self.noise_dark_rgb[0], self.noise_dark_rgb[1], self.noise_dark_rgb[2], if self.enabled { a } else { 0.0 }]
    }

    pub fn noise_active(&self, acrylic: bool) -> bool {
        self.noise_light(acrylic)[3] > 0.0 || self.noise_dark(acrylic)[3] > 0.0
    }
}

/// Per-mode base finish tokens. Neutral light stroke/highlight in dark themes, dark
/// stroke + white specular in light themes, two-tone (light/dark) grain so noise does
/// not shift base luminance in one direction.
pub fn default_finish(mode: ThemeMode) -> FinishTokens {
    match mode {
        ThemeMode::Dark => FinishTokens {
            enabled: true,
            hairline_rgb: [1.0, 1.0, 1.0],
            hairline_alpha: 0.10,
            hairline_alpha_acrylic: 0.18,
            highlight_rgb: [1.0, 1.0, 1.0],
            highlight_alpha: 0.16,
            highlight_alpha_acrylic: 0.24,
            highlight_fade_ratio: 0.28,
            noise_light_rgb: [1.0, 1.0, 1.0],
            noise_light_alpha: 0.024,
            noise_light_alpha_acrylic: 0.018,
            noise_dark_rgb: [0.0, 0.0, 0.0],
            noise_dark_alpha: 0.024,
            noise_dark_alpha_acrylic: 0.018,
            noise_tile_px: NOISE_TILE_PX_DEFAULT,
        },
        ThemeMode::Light => FinishTokens {
            enabled: true,
            hairline_rgb: [0.0, 0.0, 0.0],
            hairline_alpha: 0.10,
            hairline_alpha_acrylic: 0.16,
            highlight_rgb: [1.0, 1.0, 1.0],
            highlight_alpha: 0.50,
            highlight_alpha_acrylic: 0.58,
            highlight_fade_ratio: 0.28,
            noise_light_rgb: [1.0, 1.0, 1.0],
            noise_light_alpha: 0.025,
            noise_light_alpha_acrylic: 0.020,
            noise_dark_rgb: [0.0, 0.0, 0.0],
            noise_dark_alpha: 0.025,
            noise_dark_alpha_acrylic: 0.020,
            noise_tile_px: NOISE_TILE_PX_DEFAULT,
        },
    }
}

static DEFAULT_DARK: LazyLock<FinishTokens> = LazyLock::new(|| default_finish(ThemeMode::Dark));
static DEFAULT_LIGHT: LazyLock<FinishTokens> = LazyLock::new(|| default_finish(ThemeMode::Light));

/// Resolved finish tokens for a theme appearance + review tier. Palette appearances
/// use their palette's `finish` tokens; custom color overrides fall back to mode default.
pub fn resolve_finish(app: &ThemeAppearance, tier: FinishTier) -> FinishTokens {
    let base = PALETTES
        .iter()
        .find(|p| p.colors == app.colors && p.theme == app.theme)
        .map(|p| p.finish)
        .unwrap_or_else(|| match app.theme {
            ThemeMode::Dark => *DEFAULT_DARK,
            ThemeMode::Light => *DEFAULT_LIGHT,
        });
    base.for_tier(tier)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palettes::PALETTES;
    use crate::theme::ThemeColors;

    #[test]
    fn tier_parse_and_off_baseline() {
        assert_eq!(FinishTier::parse(" Off "), Some(FinishTier::Off));
        assert_eq!(FinishTier::parse("CONSERVATIVE"), Some(FinishTier::Conservative));
        assert_eq!(FinishTier::parse("balanced"), Some(FinishTier::Balanced));
        assert_eq!(FinishTier::parse("strong"), Some(FinishTier::Strong));
        assert_eq!(FinishTier::parse("bogus"), None);
        for m in [ThemeMode::Dark, ThemeMode::Light] {
            let t = default_finish(m).for_tier(FinishTier::Off);
            assert!(!t.enabled);
            assert!(!t.noise_active(false) && !t.noise_active(true));
            assert_eq!(t.hairline(false)[3], 0.0);
            assert_eq!(t.highlight(true)[3], 0.0);
        }
    }

    #[test]
    fn tiers_strictly_increase_alpha_and_preserve_rgb() {
        for m in [ThemeMode::Dark, ThemeMode::Light] {
            let b = default_finish(m);
            let c = b.for_tier(FinishTier::Conservative);
            let s = b.for_tier(FinishTier::Strong);
            assert!(c.hairline(false)[3] < b.hairline(false)[3]);
            assert!(b.hairline(false)[3] < s.hairline(false)[3]);
            assert!(c.highlight(true)[3] < b.highlight(true)[3]);
            assert!(b.highlight(true)[3] < s.highlight(true)[3]);
            assert!(c.noise_dark(true)[3] < b.noise_dark(true)[3]);
            assert!(b.noise_dark(false)[3] < s.noise_dark(false)[3]);
            assert_eq!(b.hairline_rgb, s.hairline_rgb);
            assert!((s.hairline_alpha - 0.17).abs() < 1e-6);
            assert!((c.hairline_alpha - 0.06).abs() < 1e-6);
        }
    }

    #[test]
    fn acrylic_alphas_calibrated_separately_for_all_palettes() {
        let mut all = vec![default_finish(ThemeMode::Dark), default_finish(ThemeMode::Light)];
        for p in PALETTES.iter() {
            all.push(p.finish);
        }
        for f in all {
            assert!(f.enabled);
            assert_ne!(f.hairline_alpha, f.hairline_alpha_acrylic);
            assert_ne!(f.highlight_alpha, f.highlight_alpha_acrylic);
            assert_ne!(f.noise_dark_alpha, f.noise_dark_alpha_acrylic);
            assert!(f.highlight_fade_ratio > 0.0 && f.highlight_fade_ratio <= 0.5);
            assert_eq!(f.noise_tile_px, NOISE_TILE_PX_DEFAULT);
            assert!((f.noise_light_alpha - f.noise_dark_alpha).abs() < 1e-6);
            assert!((f.noise_light_alpha_acrylic - f.noise_dark_alpha_acrylic).abs() < 1e-6);
            for rgba in [f.hairline(true), f.highlight(false), f.noise_light(true)] {
                assert!((0.0..=1.0).contains(&rgba[3]));
            }
        }
        // Mode direction: dark = light stroke, light = dark stroke.
        assert_eq!(default_finish(ThemeMode::Dark).hairline_rgb, [1.0, 1.0, 1.0]);
        assert_eq!(default_finish(ThemeMode::Light).hairline_rgb, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn resolve_finish_picks_palette_or_mode_default() {
        let ocean = PALETTES.iter().find(|p| p.id == "ocean").unwrap();
        let app = ThemeAppearance { theme: ocean.theme, colors: ocean.colors.clone() };
        assert_eq!(resolve_finish(&app, FinishTier::Balanced), ocean.finish);

        let mut custom = ocean.colors.clone();
        custom.insert("bg".into(), "#123456".into());
        let custom_app = ThemeAppearance { theme: ThemeMode::Dark, colors: custom };
        assert_eq!(resolve_finish(&custom_app, FinishTier::Balanced), default_finish(ThemeMode::Dark));

        let plain: ThemeColors = ThemeColors::new();
        let light_default = ThemeAppearance { theme: ThemeMode::Light, colors: plain };
        assert_eq!(resolve_finish(&light_default, FinishTier::Strong), default_finish(ThemeMode::Light).for_tier(FinishTier::Strong));
    }
}
