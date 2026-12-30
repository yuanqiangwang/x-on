//! DirectWrite text layout + Natural (grayscale) glyph rendering onto a GDI-compatible
//! bitmap render target. Replaces GDI ClearType HFONT text for both the main panel
//! and the self-drawn context menu.

use windows::core::{PCWSTR, Result};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteGdiInterop, IDWriteRenderingParams,
    IDWriteTextFormat, IDWriteBitmapRenderTarget, IDWriteBitmapRenderTarget1, IDWriteTextRenderer,
    IDWritePixelSnapping_Impl, IDWriteTextRenderer_Impl, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_RENDERING_MODE_NATURAL, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_TEXT_METRICS,
    DWRITE_HIT_TEST_METRICS, DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION, DWRITE_MEASURING_MODE,
    DWRITE_MATRIX,
};
use windows::core::Interface;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontId {
    Input,
    /// Search box empty-state placeholder: Regular weight (secondary hint, not body text).
    Placeholder,
    Name,
    Sub,
    Idx,
    Footer,
    Letter,
    Menu,
    Emoji,
}

/// Body weight target for result titles and typed search input (500 Medium).
pub const FONT_WEIGHT_MEDIUM: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
}

struct GlyphRenderer {
    target: IDWriteBitmapRenderTarget,
    params: IDWriteRenderingParams,
    color: COLORREF,
}

#[windows::core::implement(IDWriteTextRenderer)]
struct GlyphSink {
    inner: GlyphRenderer,
}

impl IDWritePixelSnapping_Impl for GlyphSink_Impl {
    fn IsPixelSnappingDisabled(&self, _ctx: *const core::ffi::c_void) -> Result<windows::core::BOOL> {
        Ok(windows::core::BOOL(0))
    }
    fn GetCurrentTransform(&self, _ctx: *const core::ffi::c_void, transform: *mut DWRITE_MATRIX) -> Result<()> {
        unsafe {
            if !transform.is_null() {
                *transform = DWRITE_MATRIX {
                    m11: 1.0,
                    m12: 0.0,
                    m21: 0.0,
                    m22: 1.0,
                    dx: 0.0,
                    dy: 0.0,
                };
            }
        }
        Ok(())
    }
    fn GetPixelsPerDip(&self, _ctx: *const core::ffi::c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for GlyphSink_Impl {
    fn DrawGlyphRun(
        &self,
        _ctx: *const core::ffi::c_void,
        baseline_x: f32,
        baseline_y: f32,
        measuring_mode: DWRITE_MEASURING_MODE,
        glyph_run: *const DWRITE_GLYPH_RUN,
        _glyph_run_description: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _effect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> Result<()> {
        unsafe {
            let target = &self.inner.target;
            target.DrawGlyphRun(
                baseline_x,
                baseline_y,
                measuring_mode,
                glyph_run,
                &self.inner.params,
                self.inner.color,
                None,
            )
        }
    }
    fn DrawUnderline(
        &self,
        _ctx: *const core::ffi::c_void,
        _baseline_x: f32,
        _baseline_y: f32,
        _underline: *const windows::Win32::Graphics::DirectWrite::DWRITE_UNDERLINE,
        _effect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
    fn DrawStrikethrough(
        &self,
        _ctx: *const core::ffi::c_void,
        _baseline_x: f32,
        _baseline_y: f32,
        _strikethrough: *const windows::Win32::Graphics::DirectWrite::DWRITE_STRIKETHROUGH,
        _effect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
    fn DrawInlineObject(
        &self,
        _ctx: *const core::ffi::c_void,
        _origin_x: f32,
        _origin_y: f32,
        _inline_object: windows::core::Ref<'_, windows::Win32::Graphics::DirectWrite::IDWriteInlineObject>,
        _is_sideways: windows::core::BOOL,
        _is_right_to_left: windows::core::BOOL,
        _effect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
}

pub struct TextSystem {
    factory: IDWriteFactory,
    gdi: IDWriteGdiInterop,
    params: IDWriteRenderingParams,
    input: IDWriteTextFormat,
    placeholder: IDWriteTextFormat,
    name: IDWriteTextFormat,
    sub: IDWriteTextFormat,
    idx: IDWriteTextFormat,
    footer: IDWriteTextFormat,
    letter: IDWriteTextFormat,
    menu: IDWriteTextFormat,
    emoji: IDWriteTextFormat,
}

fn font_metrics(coll: Option<&IDWriteFontCollection>, family: &str, weight: DWRITE_FONT_WEIGHT) -> DWRITE_FONT_METRICS {
    unsafe {
        let Some(coll) = coll else { return DWRITE_FONT_METRICS::default() };
        let fam_w = wide(family);
        let mut index = 0u32;
        let mut exists = windows::core::BOOL(0);
        if coll.FindFamilyName(PCWSTR(fam_w.as_ptr()), &mut index, &mut exists).is_err() || !exists.as_bool() {
            return DWRITE_FONT_METRICS::default();
        }
        let Ok(fam) = coll.GetFontFamily(index) else { return DWRITE_FONT_METRICS::default() };
        let Ok(font) = fam.GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL) else {
            return DWRITE_FONT_METRICS::default();
        };
        let mut m = DWRITE_FONT_METRICS::default();
        font.GetMetrics(&mut m);
        m
    }
}

/// Resolve the body weight (500 Medium) for `family`:
/// - Uses the real 500 face when the family actually contains one (`font.GetWeight() == 500`).
/// - Otherwise falls back to Regular 400 (`DWRITE_FONT_WEIGHT_NORMAL`), NOT synthetic bold.
///
/// Fallback policy (chosen deliberately): **保持常规 Regular 400**。
/// 1. 默认 `Microsoft YaHei` 只有 Light 300 / Regular 400 / Bold 700，没有 Medium 500；若直接把
///    500 交给 `CreateTextFormat`，DirectWrite 的最近字重匹配行为随字体族漂移（可能选 400 也可能选 700）。
/// 2. 不选「合成加粗」（偏移叠画两遍）：在 12–18px 中文灰度抗锯齿下叠画会让笔画发灰、边缘发虚，
///    与本次「字体清晰度」目标相悖；也不会意外跳到 Bold 700 过重。
/// 字体族自带 Medium 500 字面（如部分第三方字体）时仍使用真实 500 字面。
fn medium_or_regular_weight(coll: Option<&IDWriteFontCollection>, family: &str) -> DWRITE_FONT_WEIGHT {
    unsafe {
        let Some(coll) = coll else { return DWRITE_FONT_WEIGHT_NORMAL };
        let fam_w = wide(family);
        let mut index = 0u32;
        let mut exists = windows::core::BOOL(0);
        if coll.FindFamilyName(PCWSTR(fam_w.as_ptr()), &mut index, &mut exists).is_err() || !exists.as_bool() {
            return DWRITE_FONT_WEIGHT_NORMAL;
        }
        let Ok(fam) = coll.GetFontFamily(index) else { return DWRITE_FONT_WEIGHT_NORMAL };
        for i in 0..fam.GetFontCount() {
            if let Ok(f) = fam.GetFont(i) {
                if f.GetWeight() == FONT_WEIGHT_MEDIUM {
                    return FONT_WEIGHT_MEDIUM;
                }
            }
        }
        DWRITE_FONT_WEIGHT_NORMAL
    }
}

fn make_format(
    factory: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    line_height: Option<f32>,
    metrics: DWRITE_FONT_METRICS,
) -> Result<IDWriteTextFormat> {
    unsafe {
        let fam_w = wide(family);
        let loc_w = wide("zh-cn");
        let fmt: IDWriteTextFormat = factory.CreateTextFormat(
            PCWSTR(fam_w.as_ptr()),
            None::<&IDWriteFontCollection>,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(loc_w.as_ptr()),
        )?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        if let Some(lh) = line_height {
            let units = metrics.designUnitsPerEm.max(1) as f32;
            let ascent = metrics.ascent as f32 / units * size;
            let descent = metrics.descent as f32 / units * size;
            let half_leading = (lh - (ascent + descent)) / 2.0;
            let baseline = half_leading + ascent;
            fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh, baseline)?;
        }
        Ok(fmt)
    }
}

impl TextSystem {
    pub fn new(font_name: &str) -> Result<Self> {
        let family = if font_name.trim().is_empty() { "Microsoft YaHei" } else { font_name.trim() };
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let gdi = factory.GetGdiInterop()?;
            let sys = factory.CreateRenderingParams()?;
            let params = factory.CreateCustomRenderingParams(
                sys.GetGamma(),
                sys.GetEnhancedContrast(),
                sys.GetClearTypeLevel(),
                sys.GetPixelGeometry(),
                DWRITE_RENDERING_MODE_NATURAL,
            )?;
            let mut coll: Option<IDWriteFontCollection> = None;
            let _ = factory.GetSystemFontCollection(&mut coll, false);
            let body_weight = medium_or_regular_weight(coll.as_ref(), family);
            let m_normal = font_metrics(coll.as_ref(), family, DWRITE_FONT_WEIGHT_NORMAL);
            let m_body = font_metrics(coll.as_ref(), family, body_weight);
            let m_bold = font_metrics(coll.as_ref(), family, DWRITE_FONT_WEIGHT_BOLD);
            let m_emoji = font_metrics(coll.as_ref(), "Segoe UI Emoji", DWRITE_FONT_WEIGHT_NORMAL);
            let input = make_format(&factory, family, 18.0, body_weight, Some(24.0), m_body)?;
            let placeholder = make_format(&factory, family, 18.0, DWRITE_FONT_WEIGHT_NORMAL, Some(24.0), m_normal)?;
            let name = make_format(&factory, family, 14.0, body_weight, Some(17.5), m_body)?;
            let sub = make_format(&factory, family, 12.0, DWRITE_FONT_WEIGHT_NORMAL, Some(16.0), m_normal)?;
            let idx = make_format(&factory, family, 12.0, DWRITE_FONT_WEIGHT_NORMAL, Some(16.0), m_normal)?;
            let footer = make_format(&factory, family, 12.0, DWRITE_FONT_WEIGHT_NORMAL, Some(16.0), m_normal)?;
            let letter = make_format(&factory, family, 16.0, DWRITE_FONT_WEIGHT_BOLD, None, m_bold)?;
            let menu = make_format(&factory, family, 12.0, DWRITE_FONT_WEIGHT_NORMAL, Some(18.0), m_normal)?;
            let emoji = make_format(&factory, "Segoe UI Emoji", 20.0, DWRITE_FONT_WEIGHT_NORMAL, Some(20.0), m_emoji)?;
            Ok(Self { factory, gdi, params, input, placeholder, name, sub, idx, footer, letter, menu, emoji })
        }
    }

    pub fn create_target(&self, width: u32, height: u32, scale: f32) -> Result<IDWriteBitmapRenderTarget> {
        unsafe {
            let target = self.gdi.CreateBitmapRenderTarget(None, width, height)?;
            target.SetPixelsPerDip(scale)?;
            if let Ok(t1) = target.cast::<IDWriteBitmapRenderTarget1>() {
                let _ = t1.SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            }
            Ok(target)
        }
    }

    fn format(&self, font: FontId) -> &IDWriteTextFormat {
        match font {
            FontId::Input => &self.input,
            FontId::Placeholder => &self.placeholder,
            FontId::Name => &self.name,
            FontId::Sub => &self.sub,
            FontId::Idx => &self.idx,
            FontId::Footer => &self.footer,
            FontId::Letter => &self.letter,
            FontId::Menu => &self.menu,
            FontId::Emoji => &self.emoji,
        }
    }

    pub fn measure_width(&self, font: FontId, text: &str) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        self.layout_metrics(font, text).map(|m| m.widthIncludingTrailingWhitespace).unwrap_or(0.0)
    }

    fn layout_metrics(&self, font: FontId, text: &str) -> Result<DWRITE_TEXT_METRICS> {
        unsafe {
            let u = wide_str(text);
            let layout = self.factory.CreateTextLayout(&u, self.format(font), 100000.0, 100000.0)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(metrics)
        }
    }

    /// Cumulative prefix widths in DIP for every UTF-16 offset (used by caret / hit testing).
    pub fn prefix_widths(&self, font: FontId, text: &str) -> Vec<f32> {
        let u = wide_str(text);
        let n = u.len();
        let mut out = vec![0.0f32; n + 1];
        if n == 0 {
            return out;
        }
        unsafe {
            let Ok(layout) = self.factory.CreateTextLayout(&u, self.format(font), 100000.0, 100000.0) else {
                return out;
            };
            for i in 0..=n {
                let mut x = 0.0f32;
                let mut y = 0.0f32;
                let mut ht = DWRITE_HIT_TEST_METRICS::default();
                if layout.HitTestTextPosition(i as u32, false, &mut x, &mut y, &mut ht).is_ok() {
                    out[i] = x;
                }
            }
        }
        out
    }

    fn fit_ellipsis(&self, font: FontId, text: &str, max_width: f32) -> String {
        if self.measure_width(font, text) <= max_width {
            return text.to_string();
        }
        let ell = "…";
        if self.measure_width(font, ell) >= max_width {
            return String::new();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut lo = 0usize;
        let mut hi = chars.len();
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            let mut cand: String = chars[..mid].iter().collect();
            cand.push_str(ell);
            if self.measure_width(font, &cand) <= max_width {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let mut out: String = chars[..lo].iter().collect();
        out.push_str(ell);
        out
    }

    /// Draw a single line of text into `rect` (DIP coordinates) on the DirectWrite bitmap target.
    pub fn draw(
        &self,
        target: &IDWriteBitmapRenderTarget,
        font: FontId,
        text: &str,
        color: COLORREF,
        rect: (f32, f32, f32, f32),
        align: HAlign,
        ellipsis: bool,
    ) {
        if text.is_empty() {
            return;
        }
        let (left, top, right, bottom) = rect;
        let w = (right - left).max(1.0);
        let h = (bottom - top).max(1.0);
        let fitted = if ellipsis { self.fit_ellipsis(font, text, w) } else { text.to_string() };
        if fitted.is_empty() {
            return;
        }
        let u = wide_str(&fitted);
        unsafe {
            let Ok(layout) = self.factory.CreateTextLayout(&u, self.format(font), w.max(1.0), h.max(1.0)) else {
                return;
            };
            let ta = match align {
                HAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                HAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            };
            let _ = layout.SetTextAlignment(ta);
            let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let sink = GlyphSink {
                inner: GlyphRenderer { target: target.clone(), params: self.params.clone(), color },
            };
            let renderer: IDWriteTextRenderer = sink.into();
            let _ = layout.Draw(None, &renderer, left, top);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_is_medium_or_regular_fallback_and_secondary_stays_regular() {
        let t = TextSystem::new("Microsoft YaHei").expect("text system");
        unsafe {
            let mut coll: Option<IDWriteFontCollection> = None;
            let _ = t.factory.GetSystemFontCollection(&mut coll, false);
            let expected_body = medium_or_regular_weight(coll.as_ref(), "Microsoft YaHei");
            assert_eq!(t.format(FontId::Input).GetFontWeight(), expected_body);
            assert_eq!(t.format(FontId::Name).GetFontWeight(), expected_body);
            assert_eq!(t.format(FontId::Placeholder).GetFontWeight(), DWRITE_FONT_WEIGHT_NORMAL);
            assert_eq!(t.format(FontId::Sub).GetFontWeight(), DWRITE_FONT_WEIGHT_NORMAL);
            assert_eq!(t.format(FontId::Footer).GetFontWeight(), DWRITE_FONT_WEIGHT_NORMAL);
            assert_eq!(t.format(FontId::Letter).GetFontWeight(), DWRITE_FONT_WEIGHT_BOLD);
        }
    }

    #[test]
    fn missing_medium_face_resolves_to_regular_400() {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let mut coll: Option<IDWriteFontCollection> = None;
            factory.GetSystemFontCollection(&mut coll, false).unwrap();
            // Consolas ships Regular(400) + Bold(700) without Medium(500); must fall back to 400, not Bold 700.
            assert_eq!(medium_or_regular_weight(coll.as_ref(), "Consolas"), DWRITE_FONT_WEIGHT_NORMAL);
            // Unknown family also falls back to Regular 400.
            assert_eq!(medium_or_regular_weight(coll.as_ref(), "No Such Font Family 12345"), DWRITE_FONT_WEIGHT_NORMAL);
            // A custom family name with non-existent family is handled without panicking for TextSystem too.
            assert!(TextSystem::new("No Such Font Family 12345").is_ok());
        }
    }
}
