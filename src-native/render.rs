//! Native renderer aligned with the Tauri version's CSS geometry and tokens.
//!
//! Draws GDI shapes/icons into a DirectWrite GDI-compatible bitmap render target and
//! renders text through DirectWrite (Natural grayscale antialiasing via
//! `IDWriteBitmapRenderTarget` + `IDWriteRenderingParams`).

use std::collections::HashMap;
use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::IDWriteBitmapRenderTarget;
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, CreateCompatibleDC, CreateDIBSection, CreatePen, CreateSolidBrush, DeleteDC,
    DeleteObject, Ellipse, FillRect, GetCurrentObject, GetDIBits, GetStockObject, GradientFill, LineTo,
    MoveToEx, RoundRect, SelectObject, SetBkMode, SetStretchBltMode, AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB,
    BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, GRADIENT_FILL_RECT_H, GRADIENT_RECT,
    HBITMAP, HBRUSH, HDC, HGDIOBJ, HPEN, HALFTONE, NULL_BRUSH, NULL_PEN, OBJ_BITMAP, PS_SOLID, TRANSPARENT,
    TRIVERTEX,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, UpdateLayeredWindow, ULW_ALPHA};

use crate::edit::{floor_boundary, EditBuffer};
use crate::text::{FontId, HAlign, TextSystem};
use xon_core::finish::{default_finish, FinishTokens};
use xon_core::layout::{
    footer_text_y, px, row_rect, ICON_SLOT_DIP, INPUT_RIGHT, INPUT_X, LIST_TOP, ROW_H,
    WINDOW_CORNER_RADIUS_DIP, WIN_W,
};
use xon_core::theme::{ResolvedColors, ThemeMode};
use xon_core::view::{AvatarSpec, FooterView, ViewRow};

/// Optional selection-transition state: the previously selected row fading out while
/// the current selection fades in. `progress` is eased 0..=1.
#[derive(Clone, Copy, Debug, Default)]
pub struct SelectionAnim {
    pub from: Option<usize>,
    pub progress: f32,
}

/// Layered-window presentation parameters: window-level fade alpha (`SourceConstantAlpha`)
/// and an optional screen-space target position (used by the wake rise animation).
#[derive(Clone, Copy, Debug)]
pub struct PresentParams {
    pub window_alpha: u8,
    pub dst_pos: Option<(i32, i32)>,
}

pub struct Renderer {
    text: TextSystem,
    font_name: String,
    colors: ResolvedColors,
    dpi: f32,
    pub scroll_x: f32,
    bmp_dc: HDC,
    target: Option<IDWriteBitmapRenderTarget>,
    buf_w: i32,
    buf_h: i32,
    ulw_dc: HDC,
    ulw_bmp: HBITMAP,
    ulw_old_bmp: HGDIOBJ,
    ulw_bits: *mut c_void,
    ulw_w: i32,
    ulw_h: i32,
    acrylic: bool,
    dark_theme: bool,
    finish: FinishTokens,
    noise_tile: PremulBuf,
    noise_dirty: bool,
    acrylic_opacity_preview: Option<f32>,
    acrylic_opacity_config: Option<f32>,
    solid_buf: PremulBuf,
    shape_buf: PremulBuf,
    mask_buf: PremulBuf,
    overlay_target: Option<IDWriteBitmapRenderTarget>,
    bitmaps: HashMap<String, (HBITMAP, i32, i32)>,
    input_masked: bool,
    placeholder: String,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            self.release_buffer();
            self.release_ulw();
            self.solid_buf.release();
            self.shape_buf.release();
            self.mask_buf.release();
            self.noise_tile.release();
            self.overlay_target = None;
            self.clear_bitmaps();
            if !self.bmp_dc.0.is_null() {
                let _ = DeleteDC(self.bmp_dc);
            }
            if !self.ulw_dc.0.is_null() {
                let _ = DeleteDC(self.ulw_dc);
            }
        }
    }
}

/// Alpha-blend a theme color (`0..1` channels + alpha) over an opaque background.
pub(crate) fn blend_rgb(c: [f32; 4], bg: [f32; 4]) -> (u8, u8, u8) {
    let a = c[3].clamp(0.0, 1.0);
    let ch = |f: f32, b: f32| ((f * a + b * (1.0 - a)).clamp(0.0, 1.0) * 255.0).round() as u8;
    (ch(c[0], bg[0]), ch(c[1], bg[1]), ch(c[2], bg[2]))
}

/// Force every BGRA pixel's alpha byte to 255 (little-endian `0xAARRGGBB`), keeping RGB intact.
/// At alpha = 255 premultiplied RGB equals straight RGB.
pub(crate) fn force_opaque_alpha(pixels: &mut [u32]) {
    for p in pixels {
        *p |= 0xFF00_0000;
    }
}

/// Named Acrylic tint alpha for the `bg` token (17 token definitions stay unchanged).
/// The main window is a layered ULW window, so this tint composites directly over the real
/// desktop behind it (DWM's system backdrop is kept off there):
/// - Dark 0.80: ~20% of whatever is behind the window shows through while the dark panel
///   keeps enough body for foreground rows to stand out over bright/variegated wallpapers.
/// - Light 0.85: light `bg` tint is bright so dark text keeps contrast while ~15% of the
///   desktop still shows through.
pub const ACRYLIC_BG_ALPHA_DARK: f32 = 0.80;
pub const ACRYLIC_BG_ALPHA_LIGHT: f32 = 0.85;

/// Acrylic-only multipliers for low-alpha backing layers (theme token definitions stay
/// unchanged; opaque mode keeps the raw token alphas so its pixel baseline cannot move).
/// With the default dark tokens these map effective alpha:
/// selected row fill 0.14 -> 0.24, selected row border 0.35 -> 0.55, hover 0.06 -> 0.10.
const ACRYLIC_ROW_FILL_BOOST: f32 = 0.24 / 0.14;
const ACRYLIC_ROW_BORDER_BOOST: f32 = 0.55 / 0.35;
const ACRYLIC_HOVER_BOOST: f32 = 0.10 / 0.06;

fn boost_alpha(c: [f32; 4], factor: f32) -> [f32; 4] {
    [c[0], c[1], c[2], (c[3] * factor).clamp(0.0, 1.0)]
}

/// Resolve the effective Acrylic background tint concentration:
/// preview value > configured value > theme default (dark 0.80 / light 0.85).
/// The result is clamped to the legal range as a last line of defence; config parsing
/// already rejects out-of-range entries (they fall back to auto).
pub fn acrylic_bg_alpha(dark: bool, preview: Option<f32>, config: Option<f32>) -> f32 {
    let default = if dark { ACRYLIC_BG_ALPHA_DARK } else { ACRYLIC_BG_ALPHA_LIGHT };
    let v = preview.or(config).unwrap_or(default);
    v.clamp(xon_core::config::ACRYLIC_OPACITY_MIN, xon_core::config::ACRYLIC_OPACITY_MAX)
}

/// Pack straight RGBA (0..1) into premultiplied little-endian `0xAARRGGBB` (BGRA bytes in memory),
/// scaled additionally by `cov` (0..1). Always satisfies `r,g,b <= a`.
pub(crate) fn premul_u32(c: [f32; 4], cov: f32) -> u32 {
    let a = (c[3].clamp(0.0, 1.0) * cov.clamp(0.0, 1.0) * 255.0).round() as u32;
    let ch = |v: f32| ((v.clamp(0.0, 1.0) * a as f32).round() as u32).min(a);
    (a << 24) | (ch(c[0]) << 16) | (ch(c[1]) << 8) | ch(c[2])
}

/// Premultiplied source-over: `top` over `bot` (both premultiplied `0xAARRGGBB`).
pub(crate) fn over_u32(top: u32, bot: u32) -> u32 {
    let ta = (top >> 24) & 0xff;
    let inv = 255 - ta;
    let ch = |shift: u32| -> u32 {
        let t = (top >> shift) & 0xff;
        let b = (bot >> shift) & 0xff;
        (t + (b * inv + 127) / 255).min(255)
    };
    let oa = ch(24);
    (oa << 24) | (ch(16).min(oa) << 16) | (ch(8).min(oa) << 8) | ch(0).min(oa)
}

/// Reusable premultiplied 32bpp source buffer for `AlphaBlend` onto the render target.
struct PremulBuf {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut c_void,
    w: i32,
    h: i32,
}

impl PremulBuf {
    fn new() -> Self {
        unsafe {
            Self {
                dc: CreateCompatibleDC(None),
                bmp: HBITMAP::default(),
                old: HGDIOBJ::default(),
                bits: std::ptr::null_mut(),
                w: 0,
                h: 0,
            }
        }
    }

    fn ensure(&mut self, w: i32, h: i32) -> bool {
        if self.w >= w && self.h >= h && !self.bmp.0.is_null() {
            return true;
        }
        self.release();
        let nw = w.max(self.w).max(64);
        let nh = h.max(self.h).max(64);
        unsafe {
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = nw;
            bmi.bmiHeader.biHeight = -nh;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0 as u32;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let Ok(hbmp) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                return false;
            };
            self.old = SelectObject(self.dc, HGDIOBJ(hbmp.0));
            self.bmp = hbmp;
            self.bits = bits;
            self.w = nw;
            self.h = nh;
        }
        true
    }

    fn release(&mut self) {
        unsafe {
            if !self.dc.0.is_null() && !self.old.0.is_null() {
                let _ = SelectObject(self.dc, self.old);
                self.old = HGDIOBJ::default();
            }
            if !self.bmp.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.bmp.0));
                self.bmp = HBITMAP::default();
            }
        }
        self.bits = std::ptr::null_mut();
        self.w = 0;
        self.h = 0;
    }

    fn write_px(&mut self, x: i32, y: i32, v: u32) {
        unsafe {
            let p = (self.bits as *mut u32).add((y * self.w + x) as usize);
            *p = v;
        }
    }

    fn read_px(&self, x: i32, y: i32) -> u32 {
        unsafe { *(self.bits as *const u32).add((y * self.w + x) as usize) }
    }

    fn blend_to(&self, mdc: HDC, x: i32, y: i32, w: i32, h: i32, const_alpha: u8) {
        unsafe {
            let _ = AlphaBlend(
                mdc,
                x,
                y,
                w,
                h,
                self.dc,
                0,
                0,
                w,
                h,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: const_alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            );
        }
    }

    fn clear_black(&self, w: i32, h: i32) {
        unsafe {
            let brush = solid_brush((0, 0, 0));
            let r = RECT { left: 0, top: 0, right: w, bottom: h };
            FillRect(self.dc, &r, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
    }

    /// Convert the white-on-black coverage mask in `mask` into premultiplied color in `self`
    /// (w×h pixels). Reads the mask DIB bits directly, not `self`'s own prior contents.
    fn premul_from_mask(&mut self, mask: &PremulBuf, w: i32, h: i32, rgba: [f32; 4]) {
        unsafe {
            let dst = self.bits as *mut u32;
            let src = mask.bits as *const u32;
            for y in 0..h {
                for x in 0..w {
                    let cov = (*src.add((y * mask.w + x) as usize) & 0xff) as f32 / 255.0;
                    *dst.add((y * self.w + x) as usize) = premul_u32(rgba, cov);
                }
            }
        }
    }

    /// Zero `w*h` pixels of this buffer using premultiplied zero (`0x00000000`).
    fn clear_px(&mut self, w: i32, h: i32) {
        unsafe {
            let base = self.bits as *mut u32;
            for y in 0..h {
                for x in 0..w {
                    *base.add((y * self.w + x) as usize) = 0;
                }
            }
        }
    }
}

pub(crate) fn to_colorref(rgb: (u8, u8, u8)) -> COLORREF {
    COLORREF(rgb.0 as u32 | ((rgb.1 as u32) << 8) | ((rgb.2 as u32) << 16))
}

fn colorref_for(c: [f32; 4], bg: [f32; 4]) -> COLORREF {
    to_colorref(blend_rgb(c, bg))
}

pub(crate) fn blend_over_u8(c: [f32; 4], bg: (u8, u8, u8)) -> (u8, u8, u8) {
    let a = c[3].clamp(0.0, 1.0);
    let ch = |f: f32, b: u8| ((f * a * 255.0) + (b as f32) * (1.0 - a)).clamp(0.0, 255.0).round() as u8;
    (ch(c[0], bg.0), ch(c[1], bg.1), ch(c[2], bg.2))
}

fn lerp_color(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

fn colorref_over(c: [f32; 4], bg: (u8, u8, u8)) -> COLORREF {
    to_colorref(blend_over_u8(c, bg))
}

pub(crate) fn solid_brush(rgb: (u8, u8, u8)) -> HBRUSH {
    unsafe { CreateSolidBrush(to_colorref(rgb)) }
}

pub(crate) fn pen_for(color: COLORREF, width_px: f32) -> HPEN {
    unsafe { CreatePen(PS_SOLID, (width_px.round() as i32).max(1), color) }
}

/// Hairline / highlight physical thickness: 1px at 100%, scales with DPI (min 1px).
fn edge_thickness_px(dpi: f32) -> i32 {
    (dpi / 96.0).round().max(1.0) as i32
}

fn point_in_round_rect_box(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32, radius: f32) -> bool {
    if x < l || x > r || y < t || y > b {
        return false;
    }
    if radius <= 0.0 {
        return true;
    }
    let cx = if x < l + radius {
        l + radius
    } else if x > r - radius {
        r - radius
    } else {
        return true;
    };
    let cy = if y < t + radius {
        t + radius
    } else if y > b - radius {
        b - radius
    } else {
        return true;
    };
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy <= radius * radius
}

/// Coverage (0..1) of one physical pixel inside the inner-edge hairline ring:
/// inside the DWM outer rounded rect and outside the inset inner rounded rect.
fn hairline_ring_coverage(
    sx: f32,
    sy: f32,
    pw: f32,
    ph: f32,
    radius: f32,
    inset: f32,
) -> f32 {
    let mut hits = 0u32;
    for yy in 0..4 {
        for xx in 0..4 {
            let x = sx + (xx as f32 + 0.5) / 4.0;
            let y = sy + (yy as f32 + 0.5) / 4.0;
            let outer = point_in_round_rect_box(x, y, 0.0, 0.0, pw, ph, radius);
            let inner = point_in_round_rect_box(
                x,
                y,
                inset,
                inset,
                pw - inset,
                ph - inset,
                (radius - inset).max(0.0),
            );
            if outer && !inner {
                hits += 1;
            }
        }
    }
    hits as f32 / 16.0
}

/// Horizontal fade of the top inner highlight: smoothstep from 0 at each end to 1
/// in the middle, fading over `fade_ratio` of the total span per side.
fn highlight_fade_factor(x_center: f32, width: f32, fade_ratio: f32) -> f32 {
    if width <= 0.0 {
        return 0.0;
    }
    let fade_px = width * fade_ratio.clamp(0.0, 0.5);
    if fade_px <= 0.0 {
        return 1.0;
    }
    let d = (x_center.min(width - x_center) / fade_px).clamp(0.0, 1.0);
    d * d * (3.0 - 2.0 * d)
}

/// Deterministic premultiplied two-tone grain tile (little-endian `0xAARRGGBB`).
/// Per-pixel alpha is uniform on `0..2*a_mean` (mean = token alpha); half light, half dark
/// speckles so tiling is statistically seamless and anchored to window origin (no shimmer).
fn generate_noise_pixels(tokens: &FinishTokens, acrylic: bool, n: i32) -> Vec<u32> {
    let light = tokens.noise_light(acrylic);
    let dark = tokens.noise_dark(acrylic);
    let mut out = vec![0u32; (n.max(0) as usize) * (n.max(0) as usize)];
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for p in &mut out {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let r = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
        let mag = (r >> 32) as f32 / u32::MAX as f32;
        let base_col = if r & 1 == 0 { light } else { dark };
        let mut col = base_col;
        // Mean alpha = base_col[3] (alpha uniform in 0..2a); keep RGB channels straight.
        col[3] = (base_col[3] * 2.0 * mag).clamp(0.0, 1.0);
        *p = premul_u32(col, 1.0);
    }
    out
}


impl Renderer {
    pub fn new(
        _hwnd: HWND,
        dpi: f32,
        font_name: &str,
        colors: ResolvedColors,
    ) -> windows::core::Result<Self> {
        let family = if font_name.trim().is_empty() { "Microsoft YaHei" } else { font_name.trim() };
        let text = TextSystem::new(family)?;
        unsafe {
            Ok(Self {
                text,
                font_name: family.to_string(),
                colors,
                dpi,
                scroll_x: 0.0,
                bmp_dc: CreateCompatibleDC(None),
                target: None,
                buf_w: 0,
                buf_h: 0,
                ulw_dc: CreateCompatibleDC(None),
                ulw_bmp: HBITMAP::default(),
                ulw_old_bmp: HGDIOBJ::default(),
                ulw_bits: std::ptr::null_mut(),
                ulw_w: 0,
                ulw_h: 0,
                acrylic: false,
                dark_theme: true,
                finish: default_finish(ThemeMode::Dark),
                noise_tile: PremulBuf::new(),
                noise_dirty: true,
                acrylic_opacity_preview: None,
                acrylic_opacity_config: None,
                solid_buf: PremulBuf::new(),
                shape_buf: PremulBuf::new(),
                mask_buf: PremulBuf::new(),
                overlay_target: None,
                bitmaps: HashMap::new(),
                input_masked: false,
                placeholder: "想到什么了？".to_string(),
            })
        }
    }

    pub fn set_input_masked(&mut self, masked: bool) {
        self.input_masked = masked;
    }

    pub fn set_placeholder(&mut self, placeholder: &str) {
        self.placeholder = placeholder.to_string();
    }

    pub fn set_dpi(&mut self, dpi: f32) {
        if (self.dpi - dpi).abs() > 0.01 {
            self.dpi = dpi;
            self.target = None;
            self.overlay_target = None;
            self.buf_w = 0;
            self.buf_h = 0;
            self.clear_bitmaps();
        }
    }

    pub fn set_theme(&mut self, colors: ResolvedColors) {
        self.colors = colors;
    }


    pub fn set_material_mode(&mut self, acrylic: bool, dark_theme: bool) {
        if self.acrylic != acrylic || self.dark_theme != dark_theme {
            self.noise_dirty = true;
        }
        self.acrylic = acrylic;
        self.dark_theme = dark_theme;
    }

    pub fn set_finish(&mut self, finish: FinishTokens) {
        if self.finish != finish {
            self.finish = finish;
            self.noise_dirty = true;
        }
    }

    /// Live preview opacity (←/→ on the Acrylic row) and committed config opacity
    /// (valid `acrylic_opacity`; `None` = auto theme default). Preview wins over config.
    pub fn set_acrylic_opacity(&mut self, preview: Option<f32>, config: Option<f32>) {
        self.acrylic_opacity_preview = preview;
        self.acrylic_opacity_config = config;
    }

    /// Solid premultiplied rectangle fill via a 1:1 `AlphaBlend` over the render target.
    /// Unlike GDI `FillRect` (which writes alpha=0), this preserves and accumulates alpha.
    fn fill_premul_rect(&mut self, mdc: HDC, r: RECT, rgba: [f32; 4]) {
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        if w <= 0 || h <= 0 || rgba[3] <= 0.0 {
            return;
        }
        if self.solid_buf.ensure(w, h) {
            let v = premul_u32(rgba, 1.0);
            unsafe {
                let base = self.solid_buf.bits as *mut u32;
                for y in 0..h {
                    let row = base.add((y * self.solid_buf.w) as usize);
                    for x in 0..w {
                        *row.add(x as usize) = v;
                    }
                }
            }
            self.solid_buf.blend_to(mdc, r.left, r.top, w, h, 255);
        }
    }

    /// Rounded-rect fill and/or border on translucent background using exact GDI masks
    /// rasterized white-on-black, composited in premultiplied space (fill then border).
    fn draw_round_rect_premul(
        &mut self,
        mdc: HDC,
        x0: i32,
        y0: i32,
        w: i32,
        h: i32,
        d: i32,
        pen_px: f32,
        fill: Option<[f32; 4]>,
        stroke: Option<[f32; 4]>,
    ) {
        if w <= 0 || h <= 0 || !self.shape_buf.ensure(w, h) || !self.mask_buf.ensure(w, h) {
            return;
        }
        self.mask_buf.clear_black(w, h);
        if let Some(fc) = fill {
            unsafe {
                let brush = solid_brush((255, 255, 255));
                let old_br = SelectObject(self.mask_buf.dc, HGDIOBJ(brush.0));
                let old_pen = SelectObject(self.mask_buf.dc, GetStockObject(NULL_PEN));
                let _ = RoundRect(self.mask_buf.dc, 0, 0, w, h, d, d);
                SelectObject(self.mask_buf.dc, old_pen);
                SelectObject(self.mask_buf.dc, old_br);
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
            self.shape_buf.premul_from_mask(&self.mask_buf, w, h, fc);
        } else {
            self.shape_buf.clear_px(w, h);
        }

        if let Some(sc) = stroke {
            self.mask_buf.clear_black(w, h);
            unsafe {
                let pen = pen_for(to_colorref((255, 255, 255)), pen_px);
                let old_pen = SelectObject(self.mask_buf.dc, HGDIOBJ(pen.0));
                let old_br = SelectObject(self.mask_buf.dc, GetStockObject(NULL_BRUSH));
                let _ = RoundRect(self.mask_buf.dc, 0, 0, w, h, d, d);
                SelectObject(self.mask_buf.dc, old_pen);
                SelectObject(self.mask_buf.dc, old_br);
                let _ = DeleteObject(HGDIOBJ(pen.0));
            }
            for y in 0..h {
                for x in 0..w {
                    let cov = (self.mask_buf.read_px(x, y) & 0xff) as f32 / 255.0;
                    if cov > 0.0 {
                        let cur = self.shape_buf.read_px(x, y);
                        self.shape_buf.write_px(x, y, over_u32(premul_u32(sc, cov), cur));
                    }
                }
            }
        }
        self.shape_buf.blend_to(mdc, x0, y0, w, h, 255);
    }

    fn bg_rgb_u8(&self) -> (u8, u8, u8) {
        blend_rgb(self.colors.bg, self.colors.bg)
    }

    fn bg_tint_rgba(&self, bg_rgb: (u8, u8, u8)) -> [f32; 4] {
        [
            bg_rgb.0 as f32 / 255.0,
            bg_rgb.1 as f32 / 255.0,
            bg_rgb.2 as f32 / 255.0,
            acrylic_bg_alpha(self.dark_theme, self.acrylic_opacity_preview, self.acrylic_opacity_config),
        ]
    }

    fn clear_overlay(&self, pw: i32, ph: i32) -> Option<IDWriteBitmapRenderTarget> {
        let gt = self.overlay_target.as_ref()?.clone();
        unsafe {
            let gm = gt.GetMemoryDC();
            let black = solid_brush((0, 0, 0));
            let r = RECT { left: 0, top: 0, right: pw, bottom: ph };
            FillRect(gm, &r, black);
            let _ = DeleteObject(HGDIOBJ(black.0));
        }
        Some(gt)
    }

    /// Premultiplied overlay blend from `overlay_target` (zero-cleared before drawing glyphs)
    /// onto `mdc` at window alpha scale `alpha` (0..1).
    fn blend_overlay(&self, mdc: HDC, gt: &IDWriteBitmapRenderTarget, pw: i32, ph: i32, alpha: f32) {
        if alpha <= 0.001 {
            return;
        }
        unsafe {
            let gm = gt.GetMemoryDC();
            let _ = AlphaBlend(
                mdc,
                0,
                0,
                pw,
                ph,
                gm,
                0,
                0,
                pw,
                ph,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            );
        }
    }

    /// Unified text entry: in opaque mode (or opaque foreground color) DirectWrite draws
    /// straight onto `mdc` producing alpha=255 glyph interiors. Semi-transparent custom text
    /// tokens go through a zero-cleared premultiplied overlay layer with exact token alpha.
    fn draw_text_layered(
        &mut self,
        target: &IDWriteBitmapRenderTarget,
        mdc: HDC,
        pw: i32,
        ph: i32,
        font: FontId,
        text: &str,
        rgba: [f32; 4],
        rect: D2D_RECT_F,
        align: HAlign,
        ellipsis: bool,
    ) {
        if !self.acrylic || rgba[3] >= 0.999 {
            self.draw_text(target, font, text, colorref_over(rgba, self.bg_rgb_u8()), rect, align, ellipsis);
            return;
        }
        if rgba[3] <= 0.001 {
            return;
        }
        if let Some(gt) = self.clear_overlay(pw, ph) {
            self.draw_text(&gt, font, text, colorref_over(rgba, (0, 0, 0)), rect, align, ellipsis);
            self.blend_overlay(mdc, &gt, pw, ph, rgba[3]);
        }
    }

    /// Draw Acrylic input text on a zero-cleared overlay and copy ONLY the input viewport
    /// band 1:1 onto the main buffer. This clips horizontal overflow without painting
    /// background-cover strips over the tint (which would double-composite the tint alpha
    /// and leave darker, nearly opaque boxes around the magnifier and right edge).
    fn draw_input_text_clipped_acrylic(
        &mut self,
        mdc: HDC,
        pw: i32,
        ph: i32,
        text: &str,
        rect: D2D_RECT_F,
    ) {
        let Some(gt) = self.clear_overlay(pw, ph) else { return };
        self.draw_text(&gt, FontId::Input, text, colorref_over(self.colors.accent, (0, 0, 0)), rect, HAlign::Left, false);
        let scale = self.dpi / 96.0;
        let cl = px(INPUT_X - 3.0, scale).max(0);
        let cr = px(INPUT_RIGHT + 3.0, scale).min(pw);
        let ct = px(10.0, scale).max(0);
        let cb = px(45.0, scale).min(ph);
        if cr <= cl || cb <= ct {
            return;
        }
        unsafe {
            let _ = AlphaBlend(
                mdc,
                cl,
                ct,
                cr - cl,
                cb - ct,
                gt.GetMemoryDC(),
                cl,
                ct,
                cr - cl,
                cb - ct,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            );
        }
    }

    pub fn set_font(&mut self, font_name: &str) {
        let family = if font_name.trim().is_empty() { "Microsoft YaHei" } else { font_name.trim() };
        if self.font_name != family {
            if let Ok(text) = TextSystem::new(family) {
                self.text = text;
                self.font_name = family.to_string();
            }
        }
    }

    pub fn clear_bitmaps(&mut self) {
        unsafe {
            for (_, (hbmp, _, _)) in self.bitmaps.drain() {
                if !hbmp.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(hbmp.0));
                }
            }
        }
    }

    /// Release the offscreen bitmap target while hidden to keep idle commit low.
    pub fn release_buffer(&mut self) {
        self.target = None;
        self.overlay_target = None;
        self.buf_w = 0;
        self.buf_h = 0;
        self.solid_buf.release();
        self.shape_buf.release();
        self.mask_buf.release();
        // Drop the noise tile while hidden too (idle memory stays at pre-finish levels);
        // it is deterministically regenerated on the next frame's background pass.
        self.noise_tile.release();
        self.noise_dirty = true;
        unsafe { self.release_ulw() };
    }

    unsafe fn release_ulw(&mut self) {
        if !self.ulw_dc.0.is_null() && !self.ulw_old_bmp.0.is_null() {
            let _ = SelectObject(self.ulw_dc, self.ulw_old_bmp);
            self.ulw_old_bmp = HGDIOBJ::default();
        }
        if !self.ulw_bmp.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(self.ulw_bmp.0));
            self.ulw_bmp = HBITMAP::default();
        }
        self.ulw_bits = std::ptr::null_mut();
        self.ulw_w = 0;
        self.ulw_h = 0;
    }

    unsafe fn ensure_ulw(&mut self, pw: i32, ph: i32) -> windows::core::Result<()> {
        if self.ulw_w == pw && self.ulw_h == ph && !self.ulw_bmp.0.is_null() && !self.ulw_bits.is_null() {
            return Ok(());
        }
        self.release_ulw();
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = pw;
        bmi.bmiHeader.biHeight = -ph;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0 as u32;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let prev = SelectObject(self.ulw_dc, HGDIOBJ(hbmp.0));
        self.ulw_bmp = hbmp;
        self.ulw_old_bmp = prev;
        self.ulw_bits = bits;
        self.ulw_w = pw;
        self.ulw_h = ph;
        Ok(())
    }

    /// Present the rendered 32bpp frame via `UpdateLayeredWindow` (`ULW_ALPHA`).
    ///
    /// Opaque mode writes alpha = 255 into every pixel (premultiplied RGB equals straight RGB
    /// at alpha 255); `window_alpha` drives the 100ms wake fade through `SourceConstantAlpha`.
    unsafe fn present_ulw(
        &mut self,
        hwnd: HWND,
        mdc: HDC,
        pw: i32,
        ph: i32,
        present: PresentParams,
    ) -> windows::core::Result<()> {
        self.ensure_ulw(pw, ph)?;
        let hobj = GetCurrentObject(mdc, OBJ_BITMAP);
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = pw;
        bmi.bmiHeader.biHeight = -ph;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0 as u32;
        GetDIBits(mdc, HBITMAP(hobj.0), 0, ph as u32, Some(self.ulw_bits), &mut bmi, DIB_RGB_COLORS);

        if !self.acrylic {
            let pixels = std::slice::from_raw_parts_mut(self.ulw_bits as *mut u32, (pw * ph) as usize);
            force_opaque_alpha(pixels);
        }

        let size = SIZE { cx: pw, cy: ph };
        let src_pt = POINT { x: 0, y: 0 };
        let dst_pt = present.dst_pos.map(|(x, y)| POINT { x, y });
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: present.window_alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            hwnd,
            None,
            dst_pt.as_ref().map(|p| p as *const POINT),
            Some(&size),
            Some(self.ulw_dc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }

    fn draw_text(
        &self,
        target: &IDWriteBitmapRenderTarget,
        font: FontId,
        text: &str,
        color: COLORREF,
        rect: D2D_RECT_F,
        align: HAlign,
        ellipsis: bool,
    ) {
        self.text.draw(target, font, text, color, (rect.left, rect.top, rect.right, rect.bottom), align, ellipsis);
    }

    pub fn caret_client_dip(&self, edit: &EditBuffer) -> (f32, f32) {
        let (rendered, _, visual_caret) = edit.rendered();
        let text = String::from_utf16_lossy(&rendered);
        let widths = self.text.prefix_widths(FontId::Input, &text);
        let pos = visual_caret.min(rendered.len());
        let x = INPUT_X - self.scroll_x + widths.get(pos).copied().unwrap_or(0.0);
        // Match the drawn caret's top-left (top=17, bottom=39 in render()).
        (x.clamp(20.0, WIN_W - 24.0), 17.0)
    }

    pub fn hit_test_input(&self, edit: &EditBuffer, x_dip: f32, _y_dip: f32) -> usize {
        let (rendered, _, _) = edit.rendered();
        let text = String::from_utf16_lossy(&rendered);
        let widths = self.text.prefix_widths(FontId::Input, &text);
        let rel_x = x_dip - INPUT_X + self.scroll_x;
        let n = rendered.len();
        let mut pos = n;
        for i in 0..n {
            let mid = (widths[i] + widths[i + 1]) * 0.5;
            if rel_x < mid {
                pos = i;
                break;
            }
        }
        floor_boundary(&rendered, pos)
    }

    fn draw_footer(&self, target: &IDWriteBitmapRenderTarget, f: &FooterView, rows_count: usize) {
        let mut groups: Vec<Vec<(&str, bool)>> = Vec::new();
        if f.form_mode {
            if f.form_editing {
                groups.push(vec![("↵", true), (" 提交", false)]);
                groups.push(vec![("Esc", true), (" 取消", false)]);
            } else {
                groups.push(vec![("↑↓", true), (" 选择", false)]);
                groups.push(vec![("↵", true), (" 编辑/执行", false)]);
                groups.push(vec![("Esc", true), (" 关闭", false)]);
            }
        } else {
            if !f.show_list {
                groups.push(vec![("↓", true), (" 常用", false)]);
                groups.push(vec![("/", true), (" 指令", false)]);
            } else if !f.no_hits {
                groups.push(vec![("↑↓", true), (" 选择", false)]);
                if f.acrylic_adjust {
                    groups.push(vec![("←→", true), (" 浓度", false)]);
                }
                if f.has_valid_selection {
                    if f.snippet_leaf_selected {
                        groups.push(vec![("↵", true), (if f.snippet_enter_replace { " 覆盖" } else { " 追加" }, false)]);
                        groups.push(vec![("Ctrl+↵", true), (if f.snippet_enter_replace { " 追加" } else { " 覆盖" }, false)]);
                        groups.push(vec![("Shift+↵", true), (" 仅复制", false)]);
                    } else if f.snippet_selected {
                        groups.push(vec![("↵", true), (" 进入", false)]);
                    } else {
                        let verb = if f.in_slash {
                            if f.active_cmd { " 应用" } else { " 确认" }
                        } else {
                            " 启动"
                        };
                        groups.push(vec![("↵", true), (verb, false)]);
                    }
                }
                if !f.in_slash && !f.snippet_selected {
                    groups.push(vec![
                        ("Ctrl+Shift+↵", true),
                        (" 管理员 · ", false),
                        ("Alt+序号", true),
                        (" 速启", false),
                    ]);
                }
            }
            let esc_label = if f.active_cmd {
                " 返回"
            } else if f.browsing || f.in_slash {
                " 收起"
            } else {
                " 隐藏"
            };
            groups.push(vec![("Esc", true), (esc_label, false)]);
        }

        let mut prepared: Vec<Vec<(String, bool, f32)>> = Vec::new();
        let mut total_w = 0.0f32;
        for g in &groups {
            let mut runs = Vec::new();
            let mut gw = 0.0f32;
            for (txt, key) in g {
                let w = self.text.measure_width(FontId::Footer, txt);
                gw += w;
                runs.push(((*txt).to_string(), *key, w));
            }
            total_w += gw;
            prepared.push(runs);
        }
        total_w += 12.0 * groups.len().saturating_sub(1) as f32;
        let mut x = ((WIN_W - total_w) * 0.5).max(16.0);
        let top = footer_text_y(f.show_list, rows_count);
        let c_key = colorref_for(self.colors.accent, self.colors.bg);
        let c_lbl = colorref_for(self.colors.muted, self.colors.bg);
        for runs in &prepared {
            let mut rx = x;
            for (txt, is_key, rw) in runs {
                self.text.draw(
                    target,
                    FontId::Footer,
                    txt,
                    if *is_key { c_key } else { c_lbl },
                    (rx, top, rx + *rw + 4.0, top + 16.0),
                    HAlign::Left,
                    false,
                );
                rx += *rw;
            }
            x += runs.iter().map(|r| r.2).sum::<f32>() + 12.0;
        }
    }

    fn bitmap_for_icon(
        &mut self,
        path: &str,
        icons: &HashMap<String, (Vec<u8>, u32, u32)>,
    ) -> Option<(HBITMAP, i32, i32)> {
        let (rgba, w, h) = icons.get(path)?;
        let key = format!("icon:{path}:{w}x{h}");
        if let Some(v) = self.bitmaps.get(&key) {
            return Some(*v);
        }
        if *w == 0 || *h == 0 {
            return None;
        }
        let radius = (*w as f32) / 6.0;
        let hbmp = rgba_to_rounded_bitmap(rgba, *w as i32, *h as i32, radius)?;
        if self.bitmaps.len() >= 64 {
            self.clear_bitmaps();
        }
        let v = (hbmp, *w as i32, *h as i32);
        self.bitmaps.insert(key, v);
        Some(v)
    }

    fn bitmap_for_emoji(&mut self, emoji: &str) -> Option<(HBITMAP, i32, i32)> {
        let key = format!("emoji:{emoji}");
        if let Some(v) = self.bitmaps.get(&key) {
            return Some(*v);
        }
        let bgra = crate::emoji_assets::emoji_bgra(emoji)?;
        let n = crate::emoji_assets::EMOJI_PX as i32;
        let hbmp = bgra_to_bitmap(bgra, n, n)?;
        if self.bitmaps.len() >= 64 {
            self.clear_bitmaps();
        }
        let v = (hbmp, n, n);
        self.bitmaps.insert(key, v);
        Some(v)
    }

    fn draw_bitmap_alpha(&self, mdc: HDC, bm: (HBITMAP, i32, i32), y_dip: f32, alpha: u8) {
        let scale = self.dpi / 96.0;
        let (hbmp, sw, sh) = bm;
        unsafe {
            let prev = SelectObject(self.bmp_dc, HGDIOBJ(hbmp.0));
            let _ = AlphaBlend(
                mdc,
                px(50.0, scale),
                px(y_dip + 6.0, scale),
                px(ICON_SLOT_DIP, scale),
                px(ICON_SLOT_DIP, scale),
                self.bmp_dc,
                0,
                0,
                sw,
                sh,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            );
            SelectObject(self.bmp_dc, prev);
        }
    }

    fn draw_letter_str(&mut self, target: &IDWriteBitmapRenderTarget, mdc: HDC, s: &str, y: f32) {
        let scale = self.dpi / 96.0;
        if self.acrylic {
            let x0 = px(50.0, scale);
            let y0 = px(y + 6.0, scale);
            let w = px(74.0, scale) - x0;
            let h = px(y + 30.0, scale) - y0;
            let d = (8.0 * scale).round() as i32;
            self.draw_round_rect_premul(mdc, x0, y0, w, h, d, scale, None, Some(self.colors.border));
        } else {
            let border_col = colorref_for(self.colors.border, self.colors.bg);
            let pen = pen_for(border_col, scale);
            unsafe {
                let null_brush = GetStockObject(NULL_BRUSH);
                let old_pen = SelectObject(mdc, HGDIOBJ(pen.0));
                let old_br = SelectObject(mdc, null_brush);
                let d = (8.0 * scale).round() as i32;
                let _ = RoundRect(
                    mdc,
                    px(50.0, scale),
                    px(y + 6.0, scale),
                    px(74.0, scale),
                    px(y + 30.0, scale),
                    d,
                    d,
                );
                SelectObject(mdc, old_pen);
                SelectObject(mdc, old_br);
                let _ = DeleteObject(HGDIOBJ(pen.0));
            }
        }
        self.draw_text(
            target,
            FontId::Letter,
            s,
            colorref_for(self.colors.accent, self.colors.bg),
            D2D_RECT_F { left: 50.0, top: y + 6.0, right: 74.0, bottom: y + 30.0 },
            HAlign::Center,
            false,
        );
    }

    fn draw_letter_avatar(&mut self, target: &IDWriteBitmapRenderTarget, mdc: HDC, name: &str, y: f32) {
        let ch = name.trim().chars().next().unwrap_or('?').to_uppercase().to_string();
        self.draw_letter_str(target, mdc, &ch, y);
    }

    fn draw_magnifier_and_gradient(&mut self, mdc: HDC) {
        let scale = self.dpi / 96.0;
        let l0 = px(16.0, scale);
        let t0 = px(52.0, scale);
        let x_mid = l0 + ((px(WIN_W - 16.0, scale) - l0) as f32 * 0.72).round() as i32;
        let r2 = px(WIN_W - 16.0, scale);
        let b2 = px(53.0, scale);

        if self.acrylic {
            // Magnifier icon: white-on-black GDI mask -> premultiplied `muted` -> AlphaBlend.
            let mw = px(40.0, scale).max(48);
            let mh = px(44.0, scale).max(48);
            if self.mask_buf.ensure(mw, mh) && self.shape_buf.ensure(mw, mh) {
                self.mask_buf.clear_black(mw, mh);
                unsafe {
                    let pen = pen_for(to_colorref((255, 255, 255)), 1.6 * scale);
                    let old_pen = SelectObject(self.mask_buf.dc, HGDIOBJ(pen.0));
                    let old_br = SelectObject(self.mask_buf.dc, GetStockObject(NULL_BRUSH));
                    let l = px(23.0 - 4.4, scale);
                    let t = px(27.0 - 4.4, scale);
                    let r = px(23.0 + 4.4, scale);
                    let b = px(27.0 + 4.4, scale);
                    let _ = Ellipse(self.mask_buf.dc, l, t, r, b);
                    let _ = MoveToEx(self.mask_buf.dc, px(26.4, scale), px(30.4, scale), None);
                    let _ = LineTo(self.mask_buf.dc, px(30.0, scale), px(34.0, scale));
                    SelectObject(self.mask_buf.dc, old_pen);
                    SelectObject(self.mask_buf.dc, old_br);
                    let _ = DeleteObject(HGDIOBJ(pen.0));
                }
                self.shape_buf.clear_px(mw, mh);
                for y in 0..mh {
                    for x in 0..mw {
                        let cov = (self.mask_buf.read_px(x, y) & 0xff) as f32 / 255.0;
                        if cov > 0.0 {
                            self.shape_buf.write_px(x, y, premul_u32(self.colors.muted, cov));
                        }
                    }
                }
                self.shape_buf.blend_to(mdc, 0, 0, mw, mh, 255);
            }

            // Premultiplied two-segment gradient bar (exact alpha fade instead of GDI GradientFill).
            let gh = (b2 - t0).max(1);
            if r2 > l0 && self.shape_buf.ensure(r2 - l0, gh) {
                for x in l0..r2 {
                    let col = if x < x_mid && x_mid > l0 {
                        lerp_color(self.colors.accent_dim, self.colors.accent_zero, (x - l0) as f32 / (x_mid - l0) as f32)
                    } else {
                        self.colors.accent_zero
                    };
                    let v = premul_u32(col, 1.0);
                    for y in 0..gh {
                        self.shape_buf.write_px(x - l0, y, v);
                    }
                }
                self.shape_buf.blend_to(mdc, l0, t0, r2 - l0, gh, 255);
            }
            return;
        }

        let muted = colorref_for(self.colors.muted, self.colors.bg);
        let pen = pen_for(muted, 1.6 * scale);
        unsafe {
            let null_brush = GetStockObject(NULL_BRUSH);
            let old_pen = SelectObject(mdc, HGDIOBJ(pen.0));
            let old_br = SelectObject(mdc, null_brush);
            let l = px(23.0 - 4.4, scale);
            let t = px(27.0 - 4.4, scale);
            let r = px(23.0 + 4.4, scale);
            let b = px(27.0 + 4.4, scale);
            let _ = Ellipse(mdc, l, t, r, b);
            let _ = MoveToEx(mdc, px(26.4, scale), px(30.4, scale), None);
            let _ = LineTo(mdc, px(30.0, scale), px(34.0, scale));
            SelectObject(mdc, old_pen);
            SelectObject(mdc, old_br);
            let _ = DeleteObject(HGDIOBJ(pen.0));

            // Two-segment horizontal gradient (0 -> 0.72 -> 1.0) matching the D2D stops.
            let c_start = blend_rgb(self.colors.accent_dim, self.colors.bg);
            let c_end = blend_rgb(self.colors.accent_zero, self.colors.bg);
            let tv = |x: i32, y: i32, rgb: (u8, u8, u8)| TRIVERTEX {
                x,
                y,
                Red: rgb.0 as u16 * 257,
                Green: rgb.1 as u16 * 257,
                Blue: rgb.2 as u16 * 257,
                Alpha: 0,
            };
            let verts = [
                tv(l0, t0, c_start),
                tv(x_mid, b2, c_end),
                tv(x_mid, t0, c_end),
                tv(r2, b2, c_end),
            ];
            let rects = [
                GRADIENT_RECT { UpperLeft: 0, LowerRight: 1 },
                GRADIENT_RECT { UpperLeft: 2, LowerRight: 3 },
            ];
            let _ = GradientFill(
                mdc,
                &verts,
                rects.as_ptr() as *const c_void,
                2,
                GRADIENT_FILL_RECT_H,
            );
        }
    }

    /// Background-only noise pass: tile a small premultiplied grain bitmap over the
    /// background fill/tint. Called BEFORE any text, row highlight or icon drawing.
    fn draw_noise_layer(&mut self, mdc: HDC, pw: i32, ph: i32) {
        if !self.finish.noise_active(self.acrylic) {
            return;
        }
        let ts = self.finish.noise_tile_px.clamp(32, 1024);
        let need_rebuild = self.noise_dirty
            || self.noise_tile.bmp.0.is_null()
            || self.noise_tile.w != ts
            || self.noise_tile.h != ts;
        if need_rebuild {
            if !self.noise_tile.ensure(ts, ts) {
                return;
            }
            let px = generate_noise_pixels(&self.finish, self.acrylic, ts);
            unsafe {
                std::ptr::copy_nonoverlapping(px.as_ptr(), self.noise_tile.bits as *mut u32, px.len());
            }
            self.noise_dirty = false;
        }
        let tw = self.noise_tile.w;
        let th = self.noise_tile.h;
        let mut y = 0;
        while y < ph {
            let h = (ph - y).min(th);
            let mut x = 0;
            while x < pw {
                let w = (pw - x).min(tw);
                unsafe {
                    let _ = AlphaBlend(
                        mdc,
                        x,
                        y,
                        w,
                        h,
                        self.noise_tile.dc,
                        0,
                        0,
                        w,
                        h,
                        BLENDFUNCTION {
                            BlendOp: AC_SRC_OVER as u8,
                            BlendFlags: 0,
                            SourceConstantAlpha: 255,
                            AlphaFormat: AC_SRC_ALPHA as u8,
                        },
                    );
                }
                x += tw;
            }
            y += th;
        }
    }

    /// Edge finish pass (hairline ring + top inner highlight), drawn last so later
    /// opaque input cover strips never paint over them. Neither reaches text/icons.
    fn draw_edge_finish(&mut self, mdc: HDC, pw: i32, ph: i32) {
        let scale = self.dpi / 96.0;
        let t = edge_thickness_px(self.dpi);
        let max_r = (pw.min(ph) / 2).max(0);
        let radius = px(WINDOW_CORNER_RADIUS_DIP, scale).clamp(0, max_r);
        let hc = self.finish.hairline(self.acrylic);
        if hc[3] > 0.0 {
            if pw - 2 * radius > 0 {
                let bt = t.min(ph);
                let bb = (ph - t).max(0);
                self.fill_premul_rect(mdc, RECT { left: radius, top: 0, right: pw - radius, bottom: bt }, hc);
                self.fill_premul_rect(mdc, RECT { left: radius, top: bb, right: pw - radius, bottom: ph }, hc);
            }
            if ph - 2 * radius > 0 {
                let lr = t.min(pw);
                let rr = (pw - t).max(0);
                self.fill_premul_rect(mdc, RECT { left: 0, top: radius, right: lr, bottom: ph - radius }, hc);
                self.fill_premul_rect(mdc, RECT { left: rr, top: radius, right: pw, bottom: ph - radius }, hc);
            }
            if radius > 0 && radius * 2 <= pw && radius * 2 <= ph && self.shape_buf.ensure(radius, radius) {
                let corners = [(0, 0), (pw - radius, 0), (0, ph - radius), (pw - radius, ph - radius)];
                for (cx, cy) in corners {
                    for by in 0..radius {
                        for bx in 0..radius {
                            let cov = hairline_ring_coverage(
                                (cx + bx) as f32,
                                (cy + by) as f32,
                                pw as f32,
                                ph as f32,
                                radius as f32,
                                t as f32,
                            );
                            self.shape_buf.write_px(bx, by, premul_u32(hc, cov));
                        }
                    }
                    self.shape_buf.blend_to(mdc, cx, cy, radius, radius, 255);
                }
            }
        }
        let hl = self.finish.highlight(self.acrylic);
        if hl[3] > 0.0 {
            let x0 = radius;
            let w = pw - 2 * radius;
            let y0 = t;
            if w > 0 && y0 + t <= ph && self.shape_buf.ensure(w, t) {
                let fade = self.finish.highlight_fade_ratio;
                for x in 0..w {
                    let v = premul_u32(hl, highlight_fade_factor(x as f32 + 0.5, w as f32, fade));
                    for y in 0..t {
                        self.shape_buf.write_px(x, y, v);
                    }
                }
                self.shape_buf.blend_to(mdc, x0, y0, w, t, 255);
            }
        }
    }

    pub fn render(
        &mut self,
        hwnd: HWND,
        edit: &EditBuffer,
        rows: &[ViewRow],
        show_list: bool,
        footer: &FooterView,
        icons: &HashMap<String, (Vec<u8>, u32, u32)>,
        sel_anim: Option<SelectionAnim>,
        icon_alpha: &dyn Fn(&str) -> u8,
        present: PresentParams,
    ) -> windows::core::Result<()> {
        unsafe {
            let mut cr = RECT::default();
            GetClientRect(hwnd, &mut cr)?;
            let pw = (cr.right - cr.left).max(0);
            let ph = (cr.bottom - cr.top).max(0);
            if pw == 0 || ph == 0 {
                return Ok(());
            }
            let scale = self.dpi / 96.0;
            if self.target.is_none() || self.buf_w != pw || self.buf_h != ph {
                self.target = Some(self.text.create_target(pw as u32, ph as u32, scale)?);
                self.overlay_target = None;
                self.buf_w = pw;
                self.buf_h = ph;
            }
            if self.acrylic && self.overlay_target.is_none() {
                self.overlay_target = Some(self.text.create_target(pw as u32, ph as u32, scale)?);
            }
            let target = self.target.as_ref().unwrap().clone();
            let mdc = target.GetMemoryDC();

            let bg_rgb = blend_rgb(self.colors.bg, self.colors.bg);
            let full = RECT { left: 0, top: 0, right: pw, bottom: ph };
            if self.acrylic {
                // Reset the reused render-target DIB to (0,0,0,0) before compositing this frame.
                // Without this, source-over AlphaBlend accumulates alpha every frame
                // (232 -> 253 -> 254 -> 255) and the window turns fully opaque after a few frames.
                // GDI FillRect with a black brush writes exact 0x00000000 into a 32bpp DIB.
                let clear_brush = solid_brush((0, 0, 0));
                FillRect(mdc, &full, clear_brush);
                let _ = DeleteObject(HGDIOBJ(clear_brush.0));
                let tint = self.bg_tint_rgba(bg_rgb);
                self.fill_premul_rect(mdc, full, tint);
            } else {
                let bg_brush = solid_brush(bg_rgb);
                FillRect(mdc, &full, bg_brush);
                let _ = DeleteObject(HGDIOBJ(bg_brush.0));
            }
            // Grain is composited over the background layer only (never over text/icons).
            self.draw_noise_layer(mdc, pw, ph);
            let _ = SetBkMode(mdc, TRANSPARENT);
            let _ = SetStretchBltMode(mdc, HALFTONE);

            // Input selection + text/placeholder + underline + caret, clipped horizontally.
            let (rendered, raw_range, visual_caret) = edit.rendered();
            let raw_text = String::from_utf16_lossy(&rendered);
            let raw_len = rendered.len();
            let raw_caret = visual_caret.min(raw_len);
            // Map raw UTF-16 offsets to masked display offsets so password
            // fields never render plaintext characters.
            let (rendered_text, rendered_len, caret_pos, range, sel_map): (
                String,
                usize,
                usize,
                Option<(usize, usize)>,
                Option<(usize, usize)>,
            ) = if self.input_masked {
                let mut map = Vec::with_capacity(raw_len + 1);
                let mut chars = 0usize;
                for ch in raw_text.chars() {
                    for _ in 0..ch.len_utf16() {
                        map.push(chars);
                    }
                    chars += 1;
                }
                map.push(chars);
                let masked = "•".repeat(chars);
                let m = |i: usize| map.get(i.min(raw_len)).copied().unwrap_or(chars);
                (
                    masked,
                    chars,
                    m(raw_caret),
                    raw_range.map(|(s, l)| (m(s), m(s + l) - m(s))),
                    edit.selection().map(|(a, b)| (m(a.min(raw_len)), m(b.min(raw_len)))),
                )
            } else {
                (
                    raw_text,
                    raw_len,
                    raw_caret,
                    raw_range,
                    edit.selection().filter(|_| raw_len > 0).map(|(a, b)| (a.min(raw_len), b.min(raw_len))),
                )
            };
            let widths = self.text.prefix_widths(FontId::Input, &rendered_text);
            let caret_rel_x = widths.get(caret_pos).copied().unwrap_or(0.0);
            let view_w = INPUT_RIGHT - INPUT_X;
            if caret_rel_x - self.scroll_x < 6.0 {
                self.scroll_x = (caret_rel_x - 6.0).max(0.0);
            } else if caret_rel_x - self.scroll_x > view_w - 6.0 {
                self.scroll_x = caret_rel_x - view_w + 6.0;
            }
            self.scroll_x = self.scroll_x.clamp(0.0, (widths[rendered_len] - view_w).max(0.0));
            let origin_x = INPUT_X - self.scroll_x;

            if let Some((a, b)) = sel_map.filter(|_| rendered_len > 0) {
                let a = a.min(rendered_len);
                let b = b.min(rendered_len);
                let left = (origin_x + widths[a]).clamp(INPUT_X - 3.0, INPUT_RIGHT + 3.0);
                let right = (origin_x + widths[b]).clamp(INPUT_X - 3.0, INPUT_RIGHT + 3.0);
                if right > left {
                    let sr = RECT {
                        left: px(left, scale),
                        top: px(16.0, scale),
                        right: px(right, scale),
                        bottom: px(40.0, scale),
                    };
                    if self.acrylic {
                        self.fill_premul_rect(mdc, sr, self.colors.accent_row);
                    } else {
                        let sel_brush = solid_brush(blend_over_u8(self.colors.accent_row, bg_rgb));
                        FillRect(mdc, &sr, sel_brush);
                        let _ = DeleteObject(HGDIOBJ(sel_brush.0));
                    }
                }
            }

            if rendered_len == 0 {
                let placeholder = self.placeholder.clone();
                self.draw_text_layered(
                    &target,
                    mdc,
                    pw,
                    ph,
                    FontId::Input,
                    &placeholder,
                    self.colors.muted,
                    D2D_RECT_F { left: INPUT_X, top: 12.0, right: INPUT_RIGHT, bottom: 44.0 },
                    HAlign::Left,
                    false,
                );
            } else {
                let full_w = widths[rendered_len];
                let input_rect = D2D_RECT_F { left: origin_x, top: 12.0, right: origin_x + full_w + 8.0, bottom: 44.0 };
                if self.acrylic {
                    self.draw_input_text_clipped_acrylic(mdc, pw, ph, &rendered_text, input_rect);
                } else {
                    self.draw_text(
                        &target,
                        FontId::Input,
                        &rendered_text,
                        colorref_over(self.colors.accent, bg_rgb),
                        input_rect,
                        HAlign::Left,
                        false,
                    );
                    // Cover horizontal overflow outside the input viewport; the magnifier is
                    // drawn afterwards so erasing its region and redrawing is safe.
                    let cover = solid_brush(bg_rgb);
                    let left_strip = RECT { left: 0, top: px(10.0, scale), right: px(INPUT_X - 3.0, scale), bottom: px(45.0, scale) };
                    let right_strip = RECT { left: px(INPUT_RIGHT + 3.0, scale), top: px(10.0, scale), right: pw, bottom: px(45.0, scale) };
                    FillRect(mdc, &left_strip, cover);
                    FillRect(mdc, &right_strip, cover);
                    let _ = DeleteObject(HGDIOBJ(cover.0));
                }

                if let Some((start, len)) = range {
                    let s = start.min(rendered_len);
                    let e = (start + len).min(rendered_len);
                    let ul = (origin_x + widths[s]).clamp(INPUT_X - 3.0, INPUT_RIGHT + 3.0);
                    let ur = (origin_x + widths[e]).clamp(INPUT_X - 3.0, INPUT_RIGHT + 3.0);
                    if ur > ul {
                        let h = (scale).round().max(1.0) as i32;
                        let top = px(38.5, scale);
                        let urct = RECT { left: px(ul, scale), top, right: px(ur, scale), bottom: top + h };
                        if self.acrylic {
                            self.fill_premul_rect(mdc, urct, self.colors.accent);
                        } else {
                            let ub = solid_brush(blend_over_u8(self.colors.accent, bg_rgb));
                            FillRect(mdc, &urct, ub);
                            let _ = DeleteObject(HGDIOBJ(ub.0));
                        }
                    }
                }
            }

            self.draw_magnifier_and_gradient(mdc);

            let cx_dip = origin_x + caret_rel_x;
            if cx_dip >= INPUT_X - 2.0 && cx_dip <= INPUT_RIGHT + 2.0 {
                let cw = (1.5 * scale).round().max(1.0) as i32;
                let crct = RECT {
                    left: px(cx_dip, scale),
                    top: px(17.0, scale),
                    right: px(cx_dip, scale) + cw,
                    bottom: px(39.0, scale),
                };
                if self.acrylic {
                    self.fill_premul_rect(mdc, crct, self.colors.accent);
                } else {
                    let cb = solid_brush(blend_over_u8(self.colors.accent, bg_rgb));
                    FillRect(mdc, &crct, cb);
                    let _ = DeleteObject(HGDIOBJ(cb.0));
                }
            }

            let rows_for_footer = if show_list { rows.len().max(1) } else { 0 };
            if show_list {
                for (i, r) in rows.iter().enumerate() {
                    let y = LIST_TOP + i as f32 * ROW_H;
                    if r.is_note {
                        self.draw_text_layered(
                            &target,
                            mdc,
                            pw,
                            ph,
                            FontId::Sub,
                            &r.name,
                            self.colors.muted,
                            D2D_RECT_F { left: 27.0, top: y + 10.0, right: 613.0, bottom: y + 26.0 },
                            HAlign::Left,
                            true,
                        );
                        continue;
                    }

                    let (cl, ct, cr2, cb) = row_rect(i, self.dpi);
                    let d = (16.0 * scale).round() as i32;
                    let anim = sel_anim.filter(|a| a.progress < 0.999);
                    let sel_t = if r.selected {
                        anim.map(|a| a.progress).unwrap_or(1.0)
                    } else if anim.and_then(|a| a.from) == Some(i) {
                        1.0 - anim.map(|a| a.progress).unwrap_or(1.0)
                    } else {
                        0.0
                    };
                    if sel_t > 0.001 {
                        let mut row_color = self.colors.accent_row;
                        let mut dim_color = self.colors.accent_dim;
                        if self.acrylic {
                            // Strengthen the backing layers on translucent glass so the
                            // selected row reads as a solid subject (opaque path untouched).
                            row_color = boost_alpha(row_color, ACRYLIC_ROW_FILL_BOOST);
                            dim_color = boost_alpha(dim_color, ACRYLIC_ROW_BORDER_BOOST);
                        }
                        row_color[3] *= sel_t;
                        dim_color[3] *= sel_t;
                        if self.acrylic {
                            self.draw_round_rect_premul(mdc, cl, ct, cr2 - cl, cb - ct, d, scale, Some(row_color), Some(dim_color));
                        } else {
                            let fill = solid_brush(blend_over_u8(row_color, bg_rgb));
                            let pen = pen_for(colorref_over(dim_color, bg_rgb), scale);
                            let old_pen = SelectObject(mdc, HGDIOBJ(pen.0));
                            let old_br = SelectObject(mdc, HGDIOBJ(fill.0));
                            let _ = RoundRect(mdc, cl, ct, cr2, cb, d, d);
                            SelectObject(mdc, old_pen);
                            SelectObject(mdc, old_br);
                            let _ = DeleteObject(HGDIOBJ(pen.0));
                            let _ = DeleteObject(HGDIOBJ(fill.0));
                        }
                    } else if r.hover {
                        if self.acrylic {
                            let hover = boost_alpha(self.colors.hover, ACRYLIC_HOVER_BOOST);
                            self.draw_round_rect_premul(mdc, cl, ct, cr2 - cl, cb - ct, d, scale, Some(hover), None);
                        } else {
                            let fill = solid_brush(blend_over_u8(self.colors.hover, bg_rgb));
                            let old_br = SelectObject(mdc, HGDIOBJ(fill.0));
                            let old_pen = SelectObject(mdc, GetStockObject(NULL_PEN));
                            let _ = RoundRect(mdc, cl, ct, cr2, cb, d, d);
                            SelectObject(mdc, old_pen);
                            SelectObject(mdc, old_br);
                            let _ = DeleteObject(HGDIOBJ(fill.0));
                        }
                    }

                    let idx_color = lerp_color(self.colors.muted, self.colors.accent, sel_t);
                    self.draw_text_layered(
                        &target,
                        mdc,
                        pw,
                        ph,
                        FontId::Idx,
                        &(r.idx + 1).to_string(),
                        idx_color,
                        D2D_RECT_F { left: 27.0, top: y + 10.0, right: 42.0, bottom: y + 26.0 },
                        HAlign::Center,
                        false,
                    );

                    match &r.avatar {
                        Some(AvatarSpec::Emoji(e)) => {
                            if let Some(bm) = self.bitmap_for_emoji(e) {
                                self.draw_bitmap_alpha(mdc, bm, y, 255);
                            } else {
                                self.draw_text_layered(
                                    &target,
                                    mdc,
                                    pw,
                                    ph,
                                    FontId::Emoji,
                                    e,
                                    self.colors.text,
                                    D2D_RECT_F { left: 50.0, top: y + 6.0, right: 74.0, bottom: y + 30.0 },
                                    HAlign::Center,
                                    false,
                                );
                            }
                        }
                        Some(AvatarSpec::Icon(path)) => {
                            if let Some(bm) = self.bitmap_for_icon(path, icons) {
                                self.draw_bitmap_alpha(mdc, bm, y, icon_alpha(path));
                            } else {
                                self.draw_letter_avatar(&target, mdc, &r.name, y);
                            }
                        }
                        Some(AvatarSpec::Letter(ch)) => self.draw_letter_str(&target, mdc, ch, y),
                        None => {}
                    }

                    let name_col = lerp_color(self.colors.text_head, self.colors.accent, sel_t);
                    let has_sub = r.sub.as_deref().is_some_and(|s| !s.is_empty());
                    // Single-line name centers vertically on the row (matching idx/icon); two-line stays top-half.
                    let (name_top, name_bot) = if has_sub { (y + 1.25, y + 18.75) } else { (y + 9.25, y + 26.75) };
                    if sel_t >= 0.999 {
                        if self.acrylic && self.colors.glow_color[3] > 0.001 {
                            if let Some(gt) = self.clear_overlay(pw, ph) {
                                let glow = to_colorref(blend_rgb(self.colors.glow_color, [0.0, 0.0, 0.0, 1.0]));
                                for (gx, gy) in [(-1.25f32, 0.0f32), (1.25, 0.0), (0.0, -1.25), (0.0, 1.25)] {
                                    self.draw_text(
                                        &gt,
                                        FontId::Name,
                                        &r.name,
                                        glow,
                                        D2D_RECT_F {
                                            left: 82.0 + gx,
                                            top: name_top + gy,
                                            right: 613.0 + gx,
                                            bottom: name_bot + gy,
                                        },
                                        HAlign::Left,
                                        true,
                                    );
                                }
                                self.blend_overlay(mdc, &gt, pw, ph, self.colors.glow_color[3]);
                            }
                        } else {
                            let row_bg = blend_over_u8(self.colors.accent_row, bg_rgb);
                            let glow = to_colorref(blend_over_u8(self.colors.glow_color, row_bg));
                            for (gx, gy) in [(-1.25f32, 0.0f32), (1.25, 0.0), (0.0, -1.25), (0.0, 1.25)] {
                                self.draw_text(
                                    &target,
                                    FontId::Name,
                                    &r.name,
                                    glow,
                                    D2D_RECT_F {
                                        left: 82.0 + gx,
                                        top: name_top + gy,
                                        right: 613.0 + gx,
                                        bottom: name_bot + gy,
                                    },
                                    HAlign::Left,
                                    true,
                                );
                            }
                        }
                    }
                    self.draw_text_layered(
                        &target,
                        mdc,
                        pw,
                        ph,
                        FontId::Name,
                        &r.name,
                        name_col,
                        D2D_RECT_F { left: 82.0, top: name_top, right: 613.0, bottom: name_bot },
                        HAlign::Left,
                        true,
                    );
                    if let Some(sub) = r.sub.as_deref().filter(|s| !s.is_empty()) {
                        let sub_col = if r.sub_current {
                            self.colors.accent
                        } else {
                            lerp_color(self.colors.muted, self.colors.sub_on_accent, sel_t)
                        };
                        self.draw_text_layered(
                            &target,
                            mdc,
                            pw,
                            ph,
                            FontId::Sub,
                            sub,
                            sub_col,
                            D2D_RECT_F { left: 82.0, top: y + 18.75, right: 613.0, bottom: y + 34.75 },
                            HAlign::Left,
                            true,
                        );
                    }
                }
            }

            self.draw_footer(&target, footer, rows_for_footer);
            self.draw_edge_finish(mdc, pw, ph);

            self.present_ulw(hwnd, mdc, pw, ph, present)?;
        }
        Ok(())
    }
}

/// COLORREF of the 1px window border token composited over the window background.
pub fn border_colorref(colors: &ResolvedColors) -> COLORREF {
    let bg = blend_rgb(colors.bg, colors.bg);
    to_colorref(blend_over_u8(colors.border, bg))
}

/// COLORREF of the raised-surface border token composited over `bg-raised`.
pub fn raised_border_colorref(colors: &ResolvedColors) -> COLORREF {
    let bg = blend_rgb(colors.bg_raised, colors.bg_raised);
    to_colorref(blend_over_u8(colors.border_raised, bg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn force_opaque_alpha_sets_only_alpha_byte() {
        let mut px = [0x00112233u32, 0xFF445566u32, 0x80505060u32];
        force_opaque_alpha(&mut px);
        assert_eq!(px, [0xFF112233u32, 0xFF445566u32, 0xFF505060u32]);
    }

    #[test]
    fn premul_math_invariants() {
        for &a in &[0.0f32, 0.14, 0.5, 0.8, 1.0] {
            for &cov in &[0.0f32, 0.33, 0.77, 1.0] {
                let v = premul_u32([1.0, 0.5, 0.25, a], cov);
                let alpha = (v >> 24) & 0xff;
                assert_eq!(alpha, (a * cov * 255.0).round() as u32);
                for sh in [0, 8, 16] {
                    assert!(((v >> sh) & 0xff) <= alpha, "channel exceeds alpha: {v:08x}");
                }
            }
        }
        // Fully opaque source over anything yields source.
        let s = premul_u32([0.2, 0.4, 0.6, 1.0], 1.0);
        assert_eq!(over_u32(s, 0x00112233), s);
        // Fully transparent source over dest yields dest.
        assert_eq!(over_u32(0x00000000, 0x80102030), 0x80102030);
        // 50% white over 50% white -> alpha = 255*0.75, premul channel = alpha.
        let half_white = premul_u32([1.0, 1.0, 1.0, 0.5], 1.0);
        let out = over_u32(half_white, half_white);
        let oa = (out >> 24) & 0xff;
        assert!((oa as i32 - 191).abs() <= 1);
        assert_eq!((out >> 16) & 0xff, oa);
    }

    #[test]
    fn premul_text_and_tint_on_bitmap_target() {
        // Real DirectWrite target: tint fill preserves alpha, opaque glyph interiors hit alpha=255.
        let tm = xon_core::theme::ThemeModule::new(xon_core::theme::ThemeMode::Dark);
        let colors = xon_core::theme::resolved_colors(&tm.appearance());
        let mut r = Renderer::new(HWND::default(), 96.0, "Microsoft YaHei", colors).expect("renderer");
        r.set_material_mode(true, true);
        let target = r.text.create_target(200, 60, 1.0).expect("target");
        let mdc = unsafe { target.GetMemoryDC() };
        r.fill_premul_rect(mdc, RECT { left: 0, top: 0, right: 200, bottom: 60 }, r.bg_tint_rgba((20, 30, 40)));
        let px = unsafe { read_target_bgra(&target, 200, 60) };
        let corner = px[0];
        let expected_a = (ACRYLIC_BG_ALPHA_DARK * 255.0).round() as u32;
        assert_eq!(corner >> 24, expected_a, "tint alpha preserved (got {corner:08x})");

        r.draw_text_layered(
            &target,
            mdc,
            200,
            60,
            FontId::Input,
            "国Ag8",
            [1.0, 1.0, 1.0, 1.0],
            D2D_RECT_F { left: 4.0, top: 4.0, right: 196.0, bottom: 54.0 },
            HAlign::Left,
            false,
        );
        let px = unsafe { read_target_bgra(&target, 200, 60) };
        let max_a = px.iter().map(|p| p >> 24).max().unwrap_or(0);
        assert_eq!(max_a, 255, "glyph interiors must be 100% opaque on acrylic");
        // Pixels far from any glyph (top-left corner area outside text bounds) keep tint alpha.
        let far = px[5 * 200 + 195];
        assert_eq!(far >> 24, expected_a);
    }

    #[test]
    fn acrylic_repeated_render_keeps_tint_alpha_stable() {
        use windows::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE};
        use windows::Win32::UI::Controls::MARGINS;
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, SetWindowPos, DestroyWindow, WS_EX_LAYERED, WS_POPUP, SWP_NOZORDER, SWP_SHOWWINDOW};
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED, windows::core::w!("STATIC"), windows::core::w!("xon_test"),
                WS_POPUP, 50, 50, 640, 94, None, None, None, None,
            ).unwrap();
            let _ = SetWindowPos(hwnd, None, 50, 50, 640, 94, SWP_NOZORDER | SWP_SHOWWINDOW);
            let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            DwmExtendFrameIntoClientArea(hwnd, &m).unwrap();
            let mut bt = DWMSBT_TRANSIENTWINDOW;
            DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &mut bt as *mut _ as *const core::ffi::c_void, 4).unwrap();

            let tm = xon_core::theme::ThemeModule::new(xon_core::theme::ThemeMode::Dark);
            let mut colors = xon_core::theme::resolved_colors(&tm.appearance());
            // use user's ocean bg #071018 to match repro
            colors.bg = [7.0/255.0, 16.0/255.0, 24.0/255.0, 1.0];
            let mut r = Renderer::new(hwnd, 96.0, "Microsoft YaHei", colors).expect("renderer");
            r.set_material_mode(true, true);
            r.set_finish(no_finish_tokens(ThemeMode::Dark));
            let edit = crate::edit::EditBuffer::new();
            let footer = xon_core::view::FooterView::default();
            r.render(hwnd, &edit, &[], false, &footer, &HashMap::new(), None, &|_| 255, PresentParams { window_alpha: 255, dst_pos: None }).unwrap();

            let expected_a = (ACRYLIC_BG_ALPHA_DARK * 255.0).round() as u32;
            for frame in 1..=5 {
                r.render(hwnd, &edit, &[], false, &footer, &HashMap::new(), None, &|_| 255, PresentParams { window_alpha: 255, dst_pos: None }).unwrap();
                let ulw_p0 = *(r.ulw_bits as *const u32).add(20 * 640 + 580);
                let ulw_p1 = *(r.ulw_bits as *const u32).add(47 * 640 + 320);
                assert_eq!(ulw_p0 >> 24, expected_a, "frame {frame} background alpha must stay constant (got {ulw_p0:08x})");
                assert_eq!(ulw_p1 >> 24, expected_a, "frame {frame} mid alpha must stay constant (got {ulw_p1:08x})");
                assert_eq!(ulw_p0 & 0x00ff_ffff, premul_u32([7.0/255.0, 16.0/255.0, 24.0/255.0, acrylic_bg_alpha(true, None, None)], 1.0) & 0x00ff_ffff);
            }
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn acrylic_input_render_leaves_side_strips_and_magnifier_bg_untouched() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, SetWindowPos, DestroyWindow, WS_EX_LAYERED, WS_POPUP, SWP_NOZORDER, SWP_SHOWWINDOW};
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED, windows::core::w!("STATIC"), windows::core::w!("xon_test_clip"),
                WS_POPUP, 50, 50, 640, 94, None, None, None, None,
            ).unwrap();
            let _ = SetWindowPos(hwnd, None, 50, 50, 640, 94, SWP_NOZORDER | SWP_SHOWWINDOW);

            let tm = xon_core::theme::ThemeModule::new(xon_core::theme::ThemeMode::Dark);
            let colors = xon_core::theme::resolved_colors(&tm.appearance());
            let mut r = Renderer::new(hwnd, 96.0, "Microsoft YaHei", colors).expect("renderer");
            r.set_material_mode(true, true);

            let empty = crate::edit::EditBuffer::new();
            let footer = xon_core::view::FooterView::default();
            let pp = PresentParams { window_alpha: 255, dst_pos: None };
            r.render(hwnd, &empty, &[], false, &footer, &HashMap::new(), None, &|_| 255, pp).unwrap();
            let clean_px = std::slice::from_raw_parts(r.ulw_bits as *const u32, 640 * 94).to_vec();

            // Type long text that scrolls horizontally, plus a single CJK char case.
            for s in ["的", "abcdefghijklmnoprstuvwxyz0123456789abcdefghijklmnoprstuvwxyz"] {
                let mut edit = crate::edit::EditBuffer::new();
                edit.insert_str(s);
                r.render(hwnd, &edit, &[], false, &footer, &HashMap::new(), None, &|_| 255, pp).unwrap();
                let cur = std::slice::from_raw_parts(r.ulw_bits as *const u32, 640 * 94);
                // Pixels outside the input viewport [INPUT_X-3, INPUT_RIGHT+3] in the input band
                // (y in 12..44px) must match the empty-background tint exactly — no cover strips.
                for y in [12usize, 20, 24, 30, 40] {
                    for x in [2usize, 10, 30, 36] {
                        assert_eq!(cur[y * 640 + x], clean_px[y * 640 + x], "left strip pixel ({x},{y}) changed for {s}");
                    }
                    for x in [628usize, 632, 636] {
                        assert_eq!(cur[y * 640 + x], clean_px[y * 640 + x], "right strip pixel ({x},{y}) changed for {s}");
                    }
                }
                // Text inside the viewport must render with 100% opaque glyph interiors.
                let max_a = cur[12 * 640..44 * 640]
                    .iter()
                    .filter(|p| (**p & 0x00ff_ffff) != 0 || (**p >> 24) == 255)
                    .map(|p| p >> 24)
                    .max()
                    .unwrap_or(0);
                assert_eq!(max_a, 255, "input glyphs should be opaque alpha=255 for {s}");
            }
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn acrylic_backing_boost_scales_token_alpha_without_touching_rgb() {
        // Default dark theme tokens: 0.14 / 0.35 / 0.06 map to 0.24 / 0.55 / 0.10.
        let row = boost_alpha([0.24, 1.0, 0.62, 0.14], ACRYLIC_ROW_FILL_BOOST);
        assert!((row[3] - 0.24).abs() < 1e-6, "row fill -> 0.24, got {}", row[3]);
        assert_eq!(&row[..3], &[0.24, 1.0, 0.62], "RGB must be untouched");
        let border = boost_alpha([0.24, 1.0, 0.62, 0.35], ACRYLIC_ROW_BORDER_BOOST);
        assert!((border[3] - 0.55).abs() < 1e-6, "row border -> 0.55, got {}", border[3]);
        let hover = boost_alpha([0.65, 0.74, 0.68, 0.06], ACRYLIC_HOVER_BOOST);
        assert!((hover[3] - 0.10).abs() < 1e-6, "hover -> 0.10, got {}", hover[3]);
        // Clamp protects custom themes whose token alpha is already near opaque.
        assert_eq!(boost_alpha([0.0, 0.0, 0.0, 0.9], ACRYLIC_HOVER_BOOST)[3], 1.0);
        // Opaque baseline is untouched: raw 0.14 token still packs to alpha 36.
        assert_eq!(premul_u32([0.24, 1.0, 0.62, 0.14], 1.0) >> 24, 36);
    }

    #[test]
    fn acrylic_round_rect_fill_composites_mask_alpha() {
        let tm = xon_core::theme::ThemeModule::new(xon_core::theme::ThemeMode::Dark);
        let colors = xon_core::theme::resolved_colors(&tm.appearance());
        let mut r = Renderer::new(HWND::default(), 96.0, "Microsoft YaHei", colors).expect("renderer");
        let target = r.text.create_target(80, 60, 1.0).expect("target");
        let mdc = unsafe { target.GetMemoryDC() };
        unsafe {
            let b = solid_brush((0, 0, 0));
            FillRect(mdc, &RECT { left: 0, top: 0, right: 80, bottom: 60 }, b);
            let _ = DeleteObject(HGDIOBJ(b.0));
        }
        // Acrylic selected-row fill (+ boosted 0.24 alpha) with a border on top.
        r.draw_round_rect_premul(
            mdc,
            4,
            4,
            48,
            36,
            8,
            1.0,
            Some([0.24, 1.0, 0.62, 0.24]),
            Some([0.24, 1.0, 0.62, 0.55]),
        );
        let px = unsafe { read_target_bgra(&target, 80, 60) };
        let center = px[22 * 80 + 28];
        let a = center >> 24;
        assert!((a as i32 - 61).abs() <= 1, "fill must composite ~0.24 alpha (61), got {a} ({center:08x})");
        assert_eq!(px[4 * 80 + 4] >> 24, 0, "corner outside rounded rect must stay empty");
    }

    #[test]
    fn acrylic_opacity_resolution_prefers_preview_then_config_then_theme_default() {
        assert_eq!(acrylic_bg_alpha(true, None, None), ACRYLIC_BG_ALPHA_DARK);
        assert_eq!(acrylic_bg_alpha(false, None, None), ACRYLIC_BG_ALPHA_LIGHT);
        assert_eq!(acrylic_bg_alpha(true, None, Some(0.72)), 0.72);
        assert_eq!(acrylic_bg_alpha(false, None, Some(0.72)), 0.72);
        assert_eq!(acrylic_bg_alpha(true, Some(0.88), Some(0.72)), 0.88);
        assert_eq!(acrylic_bg_alpha(false, Some(0.88), Some(0.72)), 0.88);
        // Out-of-range inputs are clamped defensively to the legal range.
        assert_eq!(acrylic_bg_alpha(true, Some(0.10), None), 0.60);
        assert_eq!(acrylic_bg_alpha(true, Some(1.50), None), 0.95);
        let tm = xon_core::theme::ThemeModule::new(xon_core::theme::ThemeMode::Dark);
        let colors = xon_core::theme::resolved_colors(&tm.appearance());
        let mut r = Renderer::new(HWND::default(), 96.0, "Microsoft YaHei", colors).expect("renderer");
        r.set_material_mode(true, true);
        r.set_acrylic_opacity(Some(0.88), Some(0.72));
        assert_eq!(r.bg_tint_rgba((20, 30, 40))[3], 0.88);
        r.set_acrylic_opacity(None, Some(0.72));
        assert_eq!(r.bg_tint_rgba((20, 30, 40))[3], 0.72);
        r.set_acrylic_opacity(None, None);
        assert_eq!(r.bg_tint_rgba((20, 30, 40))[3], ACRYLIC_BG_ALPHA_DARK);
    }

    #[test]
    fn opaque_mode_pixels_are_invariant_to_acrylic_opacity() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, SetWindowPos, DestroyWindow, WS_EX_LAYERED, WS_POPUP, SWP_NOZORDER, SWP_SHOWWINDOW};
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED, windows::core::w!("STATIC"), windows::core::w!("xon_test_opaque"),
                WS_POPUP, 50, 50, 640, 94, None, None, None, None,
            ).unwrap();
            let _ = SetWindowPos(hwnd, None, 50, 50, 640, 94, SWP_NOZORDER | SWP_SHOWWINDOW);
            let tm = xon_core::theme::ThemeModule::new(xon_core::theme::ThemeMode::Dark);
            let colors = xon_core::theme::resolved_colors(&tm.appearance());
            let mut r = Renderer::new(hwnd, 96.0, "Microsoft YaHei", colors).expect("renderer");
            r.set_material_mode(false, true);
            let edit = crate::edit::EditBuffer::new();
            let footer = xon_core::view::FooterView::default();
            let pp = PresentParams { window_alpha: 255, dst_pos: None };
            r.set_acrylic_opacity(None, Some(0.60));
            r.render(hwnd, &edit, &[], false, &footer, &HashMap::new(), None, &|_| 255, pp).unwrap();
            let base = std::slice::from_raw_parts(r.ulw_bits as *const u32, 640 * 94).to_vec();
            for (preview, config) in [(Some(0.95), Some(0.60)), (Some(0.72), None), (None, Some(0.88))] {
                r.set_acrylic_opacity(preview, config);
                r.render(hwnd, &edit, &[], false, &footer, &HashMap::new(), None, &|_| 255, pp).unwrap();
                let cur = std::slice::from_raw_parts(r.ulw_bits as *const u32, 640 * 94);
                assert_eq!(cur, base.as_slice(), "opaque pixel baseline must not depend on opacity");
            }
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn finish_helpers_fade_and_ring_symmetry() {
        // Thickness is 1 physical px at 100%/125%, scales at 150%/200%.
        assert_eq!(edge_thickness_px(96.0), 1);
        assert_eq!(edge_thickness_px(120.0), 1);
        assert_eq!(edge_thickness_px(144.0), 2);
        assert_eq!(edge_thickness_px(192.0), 2);
        let w = 600.0;
        assert!((highlight_fade_factor(w * 0.5, w, 0.28) - 1.0).abs() < 1e-6);
        assert!(highlight_fade_factor(1.0, w, 0.28) < 0.001);
        for x in [1.0f32, 20.0, 50.0, 100.0] {
            let a = highlight_fade_factor(x, w, 0.28);
            let b = highlight_fade_factor(w - x, w, 0.28);
            assert!((a - b).abs() < 1e-6, "fade must be symmetric");
        }
        assert!(highlight_fade_factor(20.0, w, 0.28) < highlight_fade_factor(50.0, w, 0.28));

        // Ring coverage is symmetric across vertical/horizontal center lines.
        let (pw, ph, r, t) = (640.0f32, 292.0f32, 8.0f32, 1.0f32);
        for &(x, y) in &[(0.0f32, 0.0f32), (2.0, 1.0), (0.0, 20.0), (3.0, 3.0), (5.0, 0.0)] {
            let c1 = hairline_ring_coverage(x, y, pw, ph, r, t);
            let c2 = hairline_ring_coverage(pw - 1.0 - x, y, pw, ph, r, t);
            let c3 = hairline_ring_coverage(x, ph - 1.0 - y, pw, ph, r, t);
            assert!((c1 - c2).abs() < 1e-6 && (c1 - c3).abs() < 1e-6, "coverage symmetry at ({x},{y})");
            assert!((0.0..=1.0).contains(&c1));
        }
        // Straight edge pixel fully covered; inner pixel outside ring is 0.
        assert_eq!(hairline_ring_coverage(100.0, 0.0, pw, ph, r, t), 1.0);
        assert_eq!(hairline_ring_coverage(100.0, 1.0, pw, ph, r, t), 0.0);
    }

    #[test]
    fn noise_tile_deterministic_premul_mean_and_no_seam() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for acrylic in [false, true] {
                let t = default_finish(mode);
                let a = generate_noise_pixels(&t, acrylic, t.noise_tile_px);
                let b = generate_noise_pixels(&t, acrylic, t.noise_tile_px);
                assert_eq!(a, b, "noise tile must be deterministic");
                let n = t.noise_tile_px as usize;
                let mut sum_alpha = 0u64;
                for p in &a {
                    let al = p >> 24;
                    sum_alpha += al as u64;
                    for sh in [0, 8, 16] {
                        assert!(((p >> sh) & 0xff) <= al, "premul channel > alpha");
                    }
                }
                let mean = sum_alpha as f32 / a.len() as f32 / 255.0;
                let expected = t.noise_light(acrylic)[3];
                assert!((mean - expected).abs() < expected * 0.08, "mean alpha {mean} vs {expected}");
                // Wrap seam mean |delta| comparable to interior neighbor mean |delta|.
                let alpha_ch = |p: u32| (p >> 24) as i32;
                let mut seam = 0i64;
                let mut inner = 0i64;
                for y in 0..n {
                    seam += (alpha_ch(a[y * n + n - 1]) - alpha_ch(a[y * n])).abs() as i64;
                    inner += (alpha_ch(a[y * n + 3]) - alpha_ch(a[y * n + 4])).abs() as i64;
                }
                let sr = seam as f32 / n as f32;
                let ir = inner as f32 / n as f32;
                assert!(sr < ir * 2.5 + 1.0, "seam delta {sr} vs interior {ir}");
            }
        }
    }

    #[test]
    fn finish_renders_hairline_highlight_and_noise_without_touching_glyphs() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SetWindowPos, WS_EX_LAYERED, WS_POPUP, SWP_NOZORDER,
        };
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED, windows::core::w!("STATIC"), windows::core::w!("xon_test_finish"),
                WS_POPUP, 50, 50, 640, 292, None, None, None, None,
            ).unwrap();
            let _ = SetWindowPos(hwnd, None, 50, 50, 640, 292, SWP_NOZORDER);

            let (pw, ph) = (640i32, 292i32);
            let read_ulw = |r: &Renderer| std::slice::from_raw_parts(r.ulw_bits as *const u32, (pw * ph) as usize).to_vec();
            let rgb = |p: u32| ((p >> 16) & 0xff) as i32 + ((p >> 8) & 0xff) as i32 + (p & 0xff) as i32;

            for (mode, dark) in [(ThemeMode::Dark, true), (ThemeMode::Light, false)] {
                for acrylic in [false, true] {
                    let app = xon_core::theme::ThemeAppearance { theme: mode, colors: Default::default() };
                    let colors = xon_core::theme::resolved_colors(&app);
                    let mut r = Renderer::new(hwnd, 96.0, "Microsoft YaHei", colors).expect("renderer");
                    r.set_material_mode(acrylic, dark);
                    let edit = crate::edit::EditBuffer::new();
                    let footer = xon_core::view::FooterView { show_list: true, ..Default::default() };
                    let rows = review_rows();
                    let pp = PresentParams { window_alpha: 255, dst_pos: None };

                    r.set_finish(no_finish_tokens(mode));
                    r.render(hwnd, &edit, &rows, true, &footer, &HashMap::new(), None, &|_| 255, pp).unwrap();
                    let off = read_ulw(&r);

                    let tokens = xon_core::finish::resolve_finish(&app);
                    // Full composition (hairline + highlight + noise).
                    r.set_finish(tokens);
                    r.render(hwnd, &edit, &rows, true, &footer, &HashMap::new(), None, &|_| 255, pp).unwrap();
                    let on = read_ulw(&r);

                    // Edge-only composition (noise off) isolates hairline/highlight from grain.
                    let mut edge_only = tokens;
                    edge_only.noise_light_alpha = 0.0;
                    edge_only.noise_light_alpha_acrylic = 0.0;
                    edge_only.noise_dark_alpha = 0.0;
                    edge_only.noise_dark_alpha_acrylic = 0.0;
                    r.set_finish(edge_only);
                    r.render(hwnd, &edit, &rows, true, &footer, &HashMap::new(), None, &|_| 255, pp).unwrap();
                    let edge = read_ulw(&r);

                    // Hairline on left straight segment (x=0, y=150): brighter dark theme, darker light theme.
                    let edge_delta = rgb(edge[150 * pw as usize]) - rgb(off[150 * pw as usize]);
                    if dark { assert!(edge_delta > 5, "dark hairline must brighten: {edge_delta}"); }
                    else { assert!(edge_delta < -5, "light hairline must darken: {edge_delta}"); }

                    // Top inner highlight: center brighter than baseline; end fades to baseline.
                    let t = edge_thickness_px(96.0) as usize;
                    let hl_mid = rgb(edge[t * pw as usize + pw as usize / 2]);
                    let hl_base = rgb(off[t * pw as usize + pw as usize / 2]);
                    let hl_end = rgb(edge[t * pw as usize + 10]);
                    let off_end = rgb(off[t * pw as usize + 10]);
                    assert!(hl_mid > hl_base, "highlight center must brighten ({hl_mid} vs {hl_base})");
                    assert!((hl_end - off_end).abs() <= 2, "highlight ends must fade to baseline ({hl_end} vs {off_end})");

                    // Background noise changes plain background pixels (y 47..50 above divider).
                    let plain_sum = |px: &[u32]| -> i32 {
                        (47..50).flat_map(|y| (200..400).map(move |x| rgb(px[y * pw as usize + x]))).sum()
                    };
                    assert_ne!(plain_sum(&on), plain_sum(&off), "noise should modify background layer");

                    // Glyph interiors on acrylic stay fully opaque; noise never overlays text.
                    if acrylic {
                        let max_a = on.iter().map(|p| p >> 24).max().unwrap_or(0);
                        assert_eq!(max_a, 255);
                        let expected_bg_a = (acrylic_bg_alpha(dark, None, None) * 255.0).round() as u32;
                        // A plain background pixel's alpha is tint alpha plus tiny noise grain (never below).
                        let bg_a = on[48 * pw as usize + 300] >> 24;
                        assert!(bg_a >= expected_bg_a && bg_a <= expected_bg_a + 12, "acrylic bg alpha {bg_a} vs tint {expected_bg_a}");
                    } else {
                        assert!(on.iter().all(|p| p >> 24 == 255), "opaque pixels must all be alpha 255");
                    }
                }
            }
            let _ = DestroyWindow(hwnd);
        }
    }

    /// Tokens with all finish alphas zeroed, for pre-finish baseline comparisons in tests.
    fn no_finish_tokens(mode: ThemeMode) -> FinishTokens {
        FinishTokens {
            hairline_alpha: 0.0,
            hairline_alpha_acrylic: 0.0,
            highlight_alpha: 0.0,
            highlight_alpha_acrylic: 0.0,
            noise_light_alpha: 0.0,
            noise_light_alpha_acrylic: 0.0,
            noise_dark_alpha: 0.0,
            noise_dark_alpha_acrylic: 0.0,
            ..default_finish(mode)
        }
    }

    /// Deterministic 5-row scene (query + subtitles + avatars + first row selected) for tests.
    fn review_rows() -> Vec<ViewRow> {
        let items = [
            ("微信", "WeChat · 社交通讯", "微"),
            ("企业微信", "WeCom · 企业办公", "企"),
            ("微信小程序开发者工具", "WeChat DevTools", "开"),
            ("微信输入法", "WeType · 输入法", "输"),
            ("微信读书", "WeRead · 阅读", "读"),
        ];
        items.iter().enumerate().map(|(i, (name, sub, ch))| ViewRow {
            idx: i,
            name: name.to_string(),
            sub: Some(sub.to_string()),
            sub_current: false,
            selected: i == 0,
            hover: false,
            avatar: Some(AvatarSpec::Letter(ch.to_string())),
            is_note: false,
            action: xon_core::view::ViewAction::None,
        }).collect()
    }

    unsafe fn read_target_bgra(target: &IDWriteBitmapRenderTarget, w: i32, h: i32) -> Vec<u32> {
        unsafe {
            let mdc = target.GetMemoryDC();
            let hbmp = HBITMAP(GetCurrentObject(mdc, OBJ_BITMAP).0);
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0 as u32;
            let mut buf = vec![0u32; (w * h) as usize];
            GetDIBits(mdc, hbmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bmi, DIB_RGB_COLORS);
            buf
        }
    }
}

fn inside_round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    if r <= 0.0 {
        return x >= 0.0 && y >= 0.0 && x <= w && y <= h;
    }
    let cx = if x < r { r } else if x > w - r { w - r } else { return y >= 0.0 && y <= h };
    let cy = if y < r { r } else if y > h - r { h - r } else { return x >= 0.0 && x <= w };
    (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r
}

/// Convert top-down RGBA into a premultiplied HBITMAP with an antialiased rounded-corner mask.
fn rgba_to_rounded_bitmap(rgba: &[u8], w: i32, h: i32, radius: f32) -> Option<HBITMAP> {
    if w <= 0 || h <= 0 || rgba.len() < (w * h * 4) as usize {
        return None;
    }
    let n = (w * h) as usize;
    let mut bgra = Vec::with_capacity(n * 4);
    let wf = w as f32;
    let hf = h as f32;
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let p = &rgba[idx..idx + 4];
            let mut cov = 0.0f32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    if inside_round_rect(px, py, wf, hf, radius) {
                        cov += 1.0;
                    }
                }
            }
            cov /= 16.0;
            let a = (p[3] as f32 * cov).round() as u32;
            bgra.push(((p[2] as u32 * a + 127) / 255) as u8);
            bgra.push(((p[1] as u32 * a + 127) / 255) as u8);
            bgra.push(((p[0] as u32 * a + 127) / 255) as u8);
            bgra.push(a as u8);
        }
    }
    bgra_to_bitmap(&bgra, w, h)
}


fn bgra_to_bitmap(bgra: &[u8], w: i32, h: i32) -> Option<HBITMAP> {
    if bgra.len() < (w * h * 4) as usize {
        return None;
    }
    unsafe {
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB.0 as u32;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, (w * h * 4) as usize);
        Some(hbmp)
    }
}
