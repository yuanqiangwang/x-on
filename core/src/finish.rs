//! Surface-finish tokens (hairline stroke, top inner highlight, background noise).
//!
//! These live in core next to palettes so `src-native/render.rs` never hardcodes visual
//! strength. Acrylic has its own calibrated alphas because low-alpha layers composited
//! over a semi-transparent tint behave differently from opaque backgrounds (same reason
//! as the selected-row backing boost). Default values are the finalized `balanced`
//! preset picked from the three-tier review matrix (ADR 0003 §6).

use std::sync::LazyLock;

use crate::palettes::PALETTES;
use crate::theme::{ThemeAppearance, ThemeMode};

/// Default noise tile edge in physical pixels (one small cached premultiplied bitmap).
pub const NOISE_TILE_PX_DEFAULT: i32 = 256;

/// Straight RGB channels + material-specific alpha for one finish layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FinishTokens {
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
    pub fn hairline(&self, acrylic: bool) -> [f32; 4] {
        let a = if acrylic { self.hairline_alpha_acrylic } else { self.hairline_alpha };
        [self.hairline_rgb[0], self.hairline_rgb[1], self.hairline_rgb[2], a]
    }

    pub fn highlight(&self, acrylic: bool) -> [f32; 4] {
        let a = if acrylic { self.highlight_alpha_acrylic } else { self.highlight_alpha };
        [self.highlight_rgb[0], self.highlight_rgb[1], self.highlight_rgb[2], a]
    }

    pub fn noise_light(&self, acrylic: bool) -> [f32; 4] {
        let a = if acrylic { self.noise_light_alpha_acrylic } else { self.noise_light_alpha };
        [self.noise_light_rgb[0], self.noise_light_rgb[1], self.noise_light_rgb[2], a]
    }

    pub fn noise_dark(&self, acrylic: bool) -> [f32; 4] {
        let a = if acrylic { self.noise_dark_alpha_acrylic } else { self.noise_dark_alpha };
        [self.noise_dark_rgb[0], self.noise_dark_rgb[1], self.noise_dark_rgb[2], a]
    }

    pub fn noise_active(&self, acrylic: bool) -> bool {
        self.noise_light(acrylic)[3] > 0.0 || self.noise_dark(acrylic)[3] > 0.0
    }
}

/// Per-mode finalized finish tokens (`balanced` preset). Light stroke + white highlight
/// in dark themes, dark stroke + white specular in light themes, two-tone (light/dark)
/// grain so noise does not shift base luminance in one direction.
pub fn default_finish(mode: ThemeMode) -> FinishTokens {
    match mode {
        ThemeMode::Dark => FinishTokens {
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

/// Resolved finish tokens for a theme appearance: palette appearances use their
/// palette's `finish` tokens; custom color overrides fall back to mode default.
pub fn resolve_finish(app: &ThemeAppearance) -> FinishTokens {
    PALETTES
        .iter()
        .find(|p| p.colors == app.colors && p.theme == app.theme)
        .map(|p| p.finish)
        .unwrap_or_else(|| match app.theme {
            ThemeMode::Dark => *DEFAULT_DARK,
            ThemeMode::Light => *DEFAULT_LIGHT,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palettes::PALETTES;
    use crate::theme::ThemeColors;

    #[test]
    fn finalized_balanced_alphas_snapshot() {
        let d = default_finish(ThemeMode::Dark);
        assert_eq!(
            (d.hairline(false)[3], d.hairline(true)[3], d.highlight(false)[3], d.highlight(true)[3], d.noise_dark(false)[3], d.noise_dark(true)[3]),
            (0.10, 0.18, 0.16, 0.24, 0.024, 0.018)
        );
        let l = default_finish(ThemeMode::Light);
        assert_eq!(
            (l.hairline(false)[3], l.hairline(true)[3], l.highlight(false)[3], l.highlight(true)[3], l.noise_dark(false)[3], l.noise_dark(true)[3]),
            (0.10, 0.16, 0.50, 0.58, 0.025, 0.020)
        );
        assert_eq!(d.highlight_fade_ratio, 0.28);
        assert_eq!(l.highlight_fade_ratio, 0.28);
    }

    #[test]
    fn acrylic_alphas_calibrated_separately_for_all_palettes() {
        let mut all = vec![default_finish(ThemeMode::Dark), default_finish(ThemeMode::Light)];
        for p in PALETTES.iter() {
            all.push(p.finish);
        }
        for f in all {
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
        assert_eq!(resolve_finish(&app), ocean.finish);

        let mut custom = ocean.colors.clone();
        custom.insert("bg".into(), "#123456".into());
        let custom_app = ThemeAppearance { theme: ThemeMode::Dark, colors: custom };
        assert_eq!(resolve_finish(&custom_app), default_finish(ThemeMode::Dark));

        let plain: ThemeColors = ThemeColors::new();
        let light_default = ThemeAppearance { theme: ThemeMode::Light, colors: plain };
        assert_eq!(resolve_finish(&light_default), default_finish(ThemeMode::Light));
    }
}
