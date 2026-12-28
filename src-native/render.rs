//! Pure GDI custom renderer aligned with the Tauri version's CSS geometry.
//!
//! Uses an offscreen 32-bit DIB for double buffering, ClearType `HFONT` text, and
//! `AlphaBlend` (msimg32) for premultiplied icon and pre-rendered color-emoji bitmaps.
//! Avoiding Direct2D's internal software glyph/surface pools saves ~4 MB of private
//! commit for an always-on launcher that is hidden most of the time.

use std::collections::HashMap;
use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    AlphaBlend, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextExW, Ellipse, ExtTextOutW, FillRect, GetStockObject,
    GetTextExtentExPointW, GetTextExtentPoint32W, GradientFill, LineTo, MoveToEx, RoundRect,
    SelectObject, SetBkMode, SetStretchBltMode, SetTextAlign, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER,
    BI_RGB, BITMAPINFO, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, ETO_CLIPPED, FONT_CHARSET, FW_BOLD, FW_NORMAL, GRADIENT_FILL_RECT_H, GRADIENT_RECT,
    HBITMAP, HBRUSH, HDC, HGDIOBJ, HFONT, HPEN, HALFTONE, NULL_BRUSH, NULL_PEN, OUT_DEFAULT_PRECIS,
    PS_SOLID, SRCCOPY, TA_BASELINE, TEXT_ALIGN_OPTIONS, TRANSPARENT, TRIVERTEX,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

use crate::edit::{floor_boundary, EditBuffer};

pub const WIN_W: f32 = 640.0;
pub const CHROME_H: f32 = 94.0;
pub const ROW_H: f32 = 38.0;
pub const GAP: f32 = 8.0;
pub const INPUT_X: f32 = 40.0;
pub const INPUT_RIGHT: f32 = WIN_W - 16.0;
pub const LIST_TOP: f32 = 61.0;

// Token indices into THEME_COLOR_KEYS (verified order in core::theme).
const C_BG: usize = 0;
const C_TEXT: usize = 2;
const C_TEXT_HEAD: usize = 3;
const C_MUTED: usize = 4;
const C_ACCENT: usize = 5;
const C_ACCENT_DIM: usize = 6;
const C_ACCENT_ROW: usize = 8;
const C_ACCENT_ZERO: usize = 9;
const C_HOVER: usize = 11;
const C_BORDER: usize = 12;
const C_SUB_ON_ACCENT: usize = 13;

pub fn logical_height(show_list: bool, visible_rows: usize) -> f32 {
    CHROME_H + if show_list {
        GAP + visible_rows.max(1) as f32 * ROW_H
    } else {
        0.0
    }
}

#[derive(Clone, Debug)]
pub enum AvatarSpec {
    Emoji(String),
    Icon(String),
    Letter(String),
}

#[derive(Clone, Debug)]
pub struct RowView {
    pub idx: usize,
    pub name: String,
    pub sub: Option<String>,
    pub sub_current: bool,
    pub selected: bool,
    pub hover: bool,
    pub avatar: Option<AvatarSpec>,
    pub is_note: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct FooterView {
    pub show_list: bool,
    pub no_hits: bool,
    pub in_slash: bool,
    pub active_cmd: bool,
    pub has_valid_selection: bool,
    pub browsing: bool,
}

struct Fonts {
    input: HFONT,
    name: HFONT,
    sub: HFONT,
    idx: HFONT,
    footer: HFONT,
    footer_key: HFONT,
    emoji_text: HFONT,
    letter: HFONT,
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for h in [
                self.input, self.name, self.sub, self.idx, self.footer, self.footer_key,
                self.emoji_text, self.letter,
            ] {
                if !h.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(h.0));
                }
            }
        }
    }
}

pub struct Renderer {
    fonts: Fonts,
    font_name: String,
    colors: [[f32; 4]; 17],
    dpi: f32,
    pub scroll_x: f32,
    scratch_dc: HDC,
    bmp_dc: HDC,
    buf_dc: HDC,
    buf_bmp: HBITMAP,
    placeholder_bmp: HBITMAP,
    buf_w: i32,
    buf_h: i32,
    bitmaps: HashMap<String, (HBITMAP, i32, i32)>,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            self.release_buffer();
            self.clear_bitmaps();
            for dc in [self.buf_dc, self.scratch_dc, self.bmp_dc] {
                if !dc.0.is_null() {
                    let _ = DeleteDC(dc);
                }
            }
            if !self.placeholder_bmp.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.placeholder_bmp.0));
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn make_font(family: &str, size_dip: f32, bold: bool, dpi: f32, charset: FONT_CHARSET) -> HFONT {
    let h = -(size_dip * dpi / 96.0).round().max(1.0) as i32;
    let face = wide(family);
    unsafe {
        CreateFontW(
            h,
            0,
            0,
            0,
            if bold { FW_BOLD.0 as i32 } else { FW_NORMAL.0 as i32 },
            0,
            0,
            0,
            charset,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

fn build_fonts(family: &str, dpi: f32) -> Fonts {
    Fonts {
        input: make_font(family, 18.0, false, dpi, DEFAULT_CHARSET),
        name: make_font(family, 14.0, false, dpi, DEFAULT_CHARSET),
        sub: make_font(family, 12.0, false, dpi, DEFAULT_CHARSET),
        idx: make_font(family, 12.0, false, dpi, DEFAULT_CHARSET),
        footer: make_font(family, 12.0, false, dpi, DEFAULT_CHARSET),
        footer_key: make_font("Segoe UI Symbol", 12.0, false, dpi, DEFAULT_CHARSET),
        emoji_text: make_font("Segoe UI Emoji", 20.0, false, dpi, DEFAULT_CHARSET),
        letter: make_font(family, 13.0, true, dpi, DEFAULT_CHARSET),
    }
}

/// Alpha-blend a theme color (`0..1` channels + alpha) over an opaque background.
fn blend_rgb(c: [f32; 4], bg: [f32; 4]) -> (u8, u8, u8) {
    let a = c[3].clamp(0.0, 1.0);
    let ch = |f: f32, b: f32| ((f * a + b * (1.0 - a)).clamp(0.0, 1.0) * 255.0).round() as u8;
    (ch(c[0], bg[0]), ch(c[1], bg[1]), ch(c[2], bg[2]))
}

fn to_colorref(rgb: (u8, u8, u8)) -> COLORREF {
    COLORREF(rgb.0 as u32 | ((rgb.1 as u32) << 8) | ((rgb.2 as u32) << 16))
}

fn colorref_for(c: [f32; 4], bg: [f32; 4]) -> COLORREF {
    to_colorref(blend_rgb(c, bg))
}

fn blend_over_u8(c: [f32; 4], bg: (u8, u8, u8)) -> (u8, u8, u8) {
    let a = c[3].clamp(0.0, 1.0);
    let ch = |f: f32, b: u8| ((f * a * 255.0) + (b as f32) * (1.0 - a)).clamp(0.0, 255.0).round() as u8;
    (ch(c[0], bg.0), ch(c[1], bg.1), ch(c[2], bg.2))
}

fn colorref_over(c: [f32; 4], bg: (u8, u8, u8)) -> COLORREF {
    to_colorref(blend_over_u8(c, bg))
}

fn solid_brush(rgb: (u8, u8, u8)) -> HBRUSH {
    unsafe { CreateSolidBrush(to_colorref(rgb)) }
}

fn pen_for(color: COLORREF, width_px: f32) -> HPEN {
    unsafe { CreatePen(PS_SOLID, (width_px.round() as i32).max(1), color) }
}

fn px(v: f32, scale: f32) -> i32 {
    (v * scale).round() as i32
}

fn px_rect(r: D2D_RECT_F, scale: f32) -> RECT {
    RECT {
        left: px(r.left, scale),
        top: px(r.top, scale),
        right: px(r.right, scale),
        bottom: px(r.bottom, scale),
    }
}

impl Renderer {
    pub fn new(
        _hwnd: HWND,
        dpi: f32,
        font_name: &str,
        colors: [[f32; 4]; 17],
    ) -> windows::core::Result<Self> {
        let family = if font_name.trim().is_empty() { "Microsoft YaHei" } else { font_name.trim() };
        unsafe {
            let buf_dc = CreateCompatibleDC(None);
            let placeholder_bmp = CreateCompatibleBitmap(buf_dc, 1, 1);
            Ok(Self {
                fonts: build_fonts(family, dpi),
                font_name: family.to_string(),
                colors,
                dpi,
                scroll_x: 0.0,
                scratch_dc: CreateCompatibleDC(None),
                bmp_dc: CreateCompatibleDC(None),
                buf_dc,
                buf_bmp: HBITMAP(std::ptr::null_mut()),
                placeholder_bmp,
                buf_w: 0,
                buf_h: 0,
                bitmaps: HashMap::new(),
            })
        }
    }

    pub fn set_dpi(&mut self, dpi: f32) {
        if (self.dpi - dpi).abs() > 0.01 {
            self.dpi = dpi;
            self.fonts = build_fonts(&self.font_name, self.dpi);
            self.clear_bitmaps();
        }
    }

    pub fn set_theme(&mut self, colors: [[f32; 4]; 17]) {
        self.colors = colors;
    }

    pub fn set_font(&mut self, font_name: &str) {
        if self.font_name != font_name {
            let family = if font_name.trim().is_empty() { "Microsoft YaHei" } else { font_name.trim() };
            self.font_name = family.to_string();
            self.fonts = build_fonts(family, self.dpi);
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

    /// Release the offscreen DIB while the window is hidden to keep idle commit low.
    pub fn release_buffer(&mut self) {
        unsafe {
            if !self.buf_bmp.0.is_null() {
                // Deselect before DeleteObject: deleting a bitmap still selected into a DC fails
                // and leaks the entire multi-MB DIB section on every hide.
                if !self.placeholder_bmp.0.is_null() {
                    SelectObject(self.buf_dc, HGDIOBJ(self.placeholder_bmp.0));
                }
                let _ = DeleteObject(HGDIOBJ(self.buf_bmp.0));
                self.buf_bmp = HBITMAP(std::ptr::null_mut());
                self.buf_w = 0;
                self.buf_h = 0;
            }
        }
    }

    fn draw_text_rect(
        &self,
        mdc: HDC,
        s: &[u16],
        font: HFONT,
        color: COLORREF,
        rect: D2D_RECT_F,
        flags: DRAW_TEXT_FORMAT,
    ) {
        if s.is_empty() {
            return;
        }
        let scale = self.dpi / 96.0;
        let mut r = px_rect(rect, scale);
        let mut u = s.to_vec();
        unsafe {
            // DrawTextExW mispositions/clips under TA_BASELINE; DT_VCENTER needs TA_TOP.
            let old_align = SetTextAlign(mdc, TEXT_ALIGN_OPTIONS(0)); // TA_TOP
            let old_font = SelectObject(mdc, HGDIOBJ(font.0));
            let old_color = SetTextColor(mdc, color);
            let _ = DrawTextExW(mdc, &mut u, &mut r, flags, None);
            SetTextColor(mdc, old_color);
            SelectObject(mdc, old_font);
            SetTextAlign(mdc, TEXT_ALIGN_OPTIONS(old_align));
        }
    }

    fn measure_text_dip(&self, font: HFONT, s: &[u16]) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        unsafe {
            let old_font = SelectObject(self.scratch_dc, HGDIOBJ(font.0));
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(self.scratch_dc, s, &mut sz);
            SelectObject(self.scratch_dc, old_font);
            sz.cx as f32 / (self.dpi / 96.0)
        }
    }

    /// Cumulative prefix widths (in DIP) for each UTF-16 code unit offset of `rendered`.
    fn prefix_widths(&self, rendered: &[u16]) -> Vec<f32> {
        let n = rendered.len();
        let mut out = vec![0.0f32; n + 1];
        if n == 0 {
            return out;
        }
        let mut alp = vec![0i32; n];
        unsafe {
            let old_font = SelectObject(self.scratch_dc, HGDIOBJ(self.fonts.input.0));
            let mut sz = SIZE::default();
            let _ = GetTextExtentExPointW(
                self.scratch_dc,
                PCWSTR(rendered.as_ptr()),
                n as i32,
                n as i32,
                None,
                Some(alp.as_mut_ptr()),
                &mut sz,
            );
            SelectObject(self.scratch_dc, old_font);
        }
        let scale = self.dpi / 96.0;
        for (i, v) in alp.into_iter().enumerate() {
            out[i + 1] = v as f32 / scale;
        }
        out
    }

    pub fn caret_client_dip(&self, edit: &EditBuffer) -> (f32, f32) {
        let (rendered, _, visual_caret) = edit.rendered();
        let widths = self.prefix_widths(&rendered);
        let pos = visual_caret.min(widths.len().saturating_sub(1));
        let x = INPUT_X - self.scroll_x + widths[pos];
        (x.clamp(20.0, WIN_W - 24.0), 48.0)
    }

    pub fn hit_test_input(&self, edit: &EditBuffer, x_dip: f32, _y_dip: f32) -> usize {
        let (rendered, _, _) = edit.rendered();
        let widths = self.prefix_widths(&rendered);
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

    fn draw_footer(&self, mdc: HDC, f: &FooterView, rows_count: usize) {
        let mut groups: Vec<Vec<(&str, bool)>> = Vec::new();
        if !f.show_list {
            groups.push(vec![("↓", true), (" 常用", false)]);
            groups.push(vec![("/", true), (" 指令", false)]);
        } else if !f.no_hits {
            groups.push(vec![("↑↓", true), (" 选择", false)]);
            if f.has_valid_selection {
                let verb = if f.in_slash {
                    if f.active_cmd { " 应用" } else { " 确认" }
                } else {
                    " 启动"
                };
                groups.push(vec![("↵", true), (verb, false)]);
            }
            if !f.in_slash {
                groups.push(vec![
                    ("Ctrl+↵", true),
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

        let mut prepared: Vec<Vec<(Vec<u16>, bool, f32, HFONT)>> = Vec::new();
        let mut total_w = 0.0f32;
        for g in &groups {
            let mut runs = Vec::new();
            let mut gw = 0.0f32;
            for (txt, key) in g {
                let u = wide(txt);
                let font = if *key { self.fonts.footer_key } else { self.fonts.footer };
                let w = self.measure_text_dip(font, &u);
                gw += w;
                runs.push((u, *key, w, font));
            }
            total_w += gw;
            prepared.push(runs);
        }
        total_w += 12.0 * groups.len().saturating_sub(1) as f32;
        let mut x = ((WIN_W - total_w) * 0.5).max(16.0);
        let footer_text_y = if f.show_list {
            78.0 + (rows_count.max(1) as f32) * ROW_H
        } else {
            70.0
        };
        let c_key = colorref_for(self.colors[C_ACCENT], self.colors[C_BG]);
        let c_lbl = colorref_for(self.colors[C_MUTED], self.colors[C_BG]);
        unsafe {
            let old_font = SelectObject(mdc, HGDIOBJ(self.fonts.footer.0));
            let old_align = SetTextAlign(mdc, TA_BASELINE);
            for runs in &prepared {
                let mut rx = x;
                for (u, is_key, rw, font) in runs {
                    // DrawTextExW performs font fallback for symbols like ↵ (ExtTextOutW does not).
                    self.draw_text_rect(
                        mdc,
                        u,
                        *font,
                        if *is_key { c_key } else { c_lbl },
                        D2D_RECT_F {
                            left: rx,
                            top: footer_text_y - 2.0,
                            right: rx + *rw + 4.0,
                            bottom: footer_text_y + 22.0,
                        },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    rx += *rw;
                }
                x += runs.iter().map(|r| r.2).sum::<f32>() + 12.0;
            }
            SetTextAlign(mdc, TEXT_ALIGN_OPTIONS(old_align));
            SelectObject(mdc, old_font);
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
        let hbmp = rgba_to_bitmap(rgba, *w as i32, *h as i32)?;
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

    fn draw_bitmap_alpha(&self, mdc: HDC, bm: (HBITMAP, i32, i32), y_dip: f32) {
        let scale = self.dpi / 96.0;
        let (hbmp, sw, sh) = bm;
        unsafe {
            let prev = SelectObject(self.bmp_dc, HGDIOBJ(hbmp.0));
            let _ = AlphaBlend(
                mdc,
                px(50.0, scale),
                px(y_dip + 6.0, scale),
                px(24.0, scale),
                px(24.0, scale),
                self.bmp_dc,
                0,
                0,
                sw,
                sh,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
            );
            SelectObject(self.bmp_dc, prev);
        }
    }

    fn draw_letter_str(&self, mdc: HDC, s: &str, y: f32) {
        let scale = self.dpi / 96.0;
        let border_col = colorref_for(self.colors[C_BORDER], self.colors[C_BG]);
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
        self.draw_text_rect(
            mdc,
            &wide(s),
            self.fonts.letter,
            colorref_for(self.colors[C_ACCENT], self.colors[C_BG]),
            D2D_RECT_F { left: 50.0, top: y + 6.0, right: 74.0, bottom: y + 30.0 },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }

    fn draw_letter_avatar(&self, mdc: HDC, name: &str, y: f32) {
        let ch = name.trim().chars().next().unwrap_or('?').to_uppercase().to_string();
        self.draw_letter_str(mdc, &ch, y);
    }

    fn draw_magnifier_and_gradient(&self, mdc: HDC) {
        let scale = self.dpi / 96.0;
        let muted = colorref_for(self.colors[C_MUTED], self.colors[C_BG]);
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
            let l0 = px(16.0, scale);
            let t0 = px(52.0, scale);
            let x_mid = l0 + ((px(WIN_W - 16.0, scale) - l0) as f32 * 0.72).round() as i32;
            let r2 = px(WIN_W - 16.0, scale);
            let b2 = px(53.0, scale);
            let c_start = blend_rgb(self.colors[C_ACCENT_DIM], self.colors[C_BG]);
            let c_end = blend_rgb(self.colors[C_ACCENT_ZERO], self.colors[C_BG]);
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

    pub fn render(
        &mut self,
        hwnd: HWND,
        edit: &EditBuffer,
        rows: &[RowView],
        show_list: bool,
        footer: &FooterView,
        icons: &HashMap<String, (Vec<u8>, u32, u32)>,
    ) -> windows::core::Result<()> {
        unsafe {
            let mut cr = RECT::default();
            GetClientRect(hwnd, &mut cr)?;
            let pw = (cr.right - cr.left).max(0);
            let ph = (cr.bottom - cr.top).max(0);
            if pw == 0 || ph == 0 {
                return Ok(());
            }

            if pw != self.buf_w || ph != self.buf_h || self.buf_bmp.0.is_null() {
                let mut bmi = BITMAPINFO::default();
                bmi.bmiHeader.biSize = std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
                bmi.bmiHeader.biWidth = pw;
                bmi.bmiHeader.biHeight = -ph;
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB.0 as u32;
                let mut bits: *mut c_void = std::ptr::null_mut();
                let hbmp = CreateDIBSection(Some(self.buf_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
                SelectObject(self.buf_dc, HGDIOBJ(hbmp.0));
                if !self.buf_bmp.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(self.buf_bmp.0));
                }
                self.buf_bmp = hbmp;
                self.buf_w = pw;
                self.buf_h = ph;
            }

            let mdc = self.buf_dc;
            let scale = self.dpi / 96.0;
            let bg_rgb = blend_rgb(self.colors[C_BG], self.colors[C_BG]);
            let bg_brush = solid_brush(bg_rgb);
            let full = RECT { left: 0, top: 0, right: pw, bottom: ph };
            FillRect(mdc, &full, bg_brush);
            let _ = DeleteObject(HGDIOBJ(bg_brush.0));
            let _ = SetBkMode(mdc, TRANSPARENT);
            let _ = SetStretchBltMode(mdc, HALFTONE);

            self.draw_magnifier_and_gradient(mdc);

            // Input selection + text/placeholder + underline + caret, clipped horizontally.
            let (rendered, range, visual_caret) = edit.rendered();
            let widths = self.prefix_widths(&rendered);
            let rendered_len = rendered.len();
            let caret_pos = visual_caret.min(rendered_len);
            let caret_rel_x = widths[caret_pos];
            let view_w = INPUT_RIGHT - INPUT_X;
            if caret_rel_x - self.scroll_x < 6.0 {
                self.scroll_x = (caret_rel_x - 6.0).max(0.0);
            } else if caret_rel_x - self.scroll_x > view_w - 6.0 {
                self.scroll_x = caret_rel_x - view_w + 6.0;
            }
            self.scroll_x = self.scroll_x.clamp(0.0, (widths[rendered_len] - view_w).max(0.0));
            let origin_x = INPUT_X - self.scroll_x;

            if let Some((a, b)) = edit.selection().filter(|_| rendered_len > 0) {
                let a = a.min(rendered_len);
                let b = b.min(rendered_len);
                let left = (origin_x + widths[a]).clamp(INPUT_X - 3.0, INPUT_RIGHT + 3.0);
                let right = (origin_x + widths[b]).clamp(INPUT_X - 3.0, INPUT_RIGHT + 3.0);
                if right > left {
                    let sel_brush = solid_brush(blend_over_u8(self.colors[C_ACCENT_ROW], bg_rgb));
                    let sr = RECT {
                        left: px(left, scale),
                        top: px(16.0, scale),
                        right: px(right, scale),
                        bottom: px(40.0, scale),
                    };
                    FillRect(mdc, &sr, sel_brush);
                    let _ = DeleteObject(HGDIOBJ(sel_brush.0));
                }
            }

            if rendered_len == 0 {
                self.draw_text_rect(
                    mdc,
                    &wide("搜索应用…"),
                    self.fonts.input,
                    colorref_over(self.colors[C_MUTED], bg_rgb),
                    D2D_RECT_F { left: INPUT_X, top: 12.0, right: INPUT_RIGHT, bottom: 44.0 },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            } else {
                let txt_color = colorref_over(self.colors[C_ACCENT], bg_rgb);
                let old_font = SelectObject(mdc, HGDIOBJ(self.fonts.input.0));
                let old_color = SetTextColor(mdc, txt_color);
                let old_align = SetTextAlign(mdc, TA_BASELINE);
                let clip = px_rect(
                    D2D_RECT_F { left: INPUT_X - 3.0, top: 10.0, right: INPUT_RIGHT + 3.0, bottom: 45.0 },
                    scale,
                );
                let _ = ExtTextOutW(
                    mdc,
                    px(origin_x, scale),
                    px(35.5, scale),
                    ETO_CLIPPED,
                    Some(&clip),
                    PCWSTR(rendered.as_ptr()),
                    rendered_len as u32,
                    None,
                );
                SetTextAlign(mdc, TEXT_ALIGN_OPTIONS(old_align));
                SetTextColor(mdc, old_color);
                SelectObject(mdc, old_font);

                if let Some((start, len)) = range {
                    let s = start.min(rendered_len);
                    let e = (start + len).min(rendered_len);
                    let ul = (origin_x + widths[s]).clamp(INPUT_X - 3.0, INPUT_RIGHT + 3.0);
                    let ur = (origin_x + widths[e]).clamp(INPUT_X - 3.0, INPUT_RIGHT + 3.0);
                    if ur > ul {
                        let ub = solid_brush(blend_over_u8(self.colors[C_ACCENT], bg_rgb));
                        let h = (scale).round().max(1.0) as i32;
                        let top = px(38.5, scale);
                        let urct = RECT { left: px(ul, scale), top, right: px(ur, scale), bottom: top + h };
                        FillRect(mdc, &urct, ub);
                        let _ = DeleteObject(HGDIOBJ(ub.0));
                    }
                }
            }

            let cx_dip = origin_x + caret_rel_x;
            if cx_dip >= INPUT_X - 2.0 && cx_dip <= INPUT_RIGHT + 2.0 {
                let cb = solid_brush(blend_over_u8(self.colors[C_ACCENT], bg_rgb));
                let cw = (1.5 * scale).round().max(1.0) as i32;
                let crct = RECT {
                    left: px(cx_dip, scale),
                    top: px(17.0, scale),
                    right: px(cx_dip, scale) + cw,
                    bottom: px(39.0, scale),
                };
                FillRect(mdc, &crct, cb);
                let _ = DeleteObject(HGDIOBJ(cb.0));
            }

            let rows_for_footer = if show_list { rows.len().max(1) } else { 0 };
            if show_list {
                for (i, r) in rows.iter().enumerate() {
                    let y = LIST_TOP + i as f32 * ROW_H;
                    if r.is_note {
                        self.draw_text_rect(
                            mdc,
                            &wide(&r.name),
                            self.fonts.sub,
                            colorref_over(self.colors[C_MUTED], bg_rgb),
                            D2D_RECT_F { left: 27.0, top: y + 10.0, right: 613.0, bottom: y + 26.0 },
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                        );
                        continue;
                    }

                    let (cl, ct, cr2, cb) = (18.0, y, WIN_W - 18.0, y + 36.0);
                    let d = (16.0 * scale).round() as i32;
                    if r.selected {
                        let fill = solid_brush(blend_over_u8(self.colors[C_ACCENT_ROW], bg_rgb));
                        let pen = pen_for(colorref_over(self.colors[C_ACCENT_DIM], bg_rgb), scale);
                        let old_pen = SelectObject(mdc, HGDIOBJ(pen.0));
                        let old_br = SelectObject(mdc, HGDIOBJ(fill.0));
                        let _ = RoundRect(mdc, px(cl, scale), px(ct, scale), px(cr2, scale), px(cb, scale), d, d);
                        SelectObject(mdc, old_pen);
                        SelectObject(mdc, old_br);
                        let _ = DeleteObject(HGDIOBJ(pen.0));
                        let _ = DeleteObject(HGDIOBJ(fill.0));
                    } else if r.hover {
                        let fill = solid_brush(blend_over_u8(self.colors[C_HOVER], bg_rgb));
                        let old_br = SelectObject(mdc, HGDIOBJ(fill.0));
                        let old_pen = SelectObject(mdc, GetStockObject(NULL_PEN));
                        let _ = RoundRect(mdc, px(cl, scale), px(ct, scale), px(cr2, scale), px(cb, scale), d, d);
                        SelectObject(mdc, old_pen);
                        SelectObject(mdc, old_br);
                        let _ = DeleteObject(HGDIOBJ(fill.0));
                    }

                    self.draw_text_rect(
                        mdc,
                        &wide(&(r.idx + 1).to_string()),
                        self.fonts.idx,
                        colorref_over(if r.selected { self.colors[C_ACCENT] } else { self.colors[C_MUTED] }, bg_rgb),
                        D2D_RECT_F { left: 27.0, top: y + 10.0, right: 42.0, bottom: y + 26.0 },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );

                    match &r.avatar {
                        Some(AvatarSpec::Emoji(e)) => {
                            if let Some(bm) = self.bitmap_for_emoji(e) {
                                self.draw_bitmap_alpha(mdc, bm, y);
                            } else {
                                self.draw_text_rect(
                                    mdc,
                                    &wide(e),
                                    self.fonts.emoji_text,
                                    colorref_over(self.colors[C_TEXT], bg_rgb),
                                    D2D_RECT_F { left: 50.0, top: y + 6.0, right: 74.0, bottom: y + 30.0 },
                                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                                );
                            }
                        }
                        Some(AvatarSpec::Icon(path)) => {
                            if let Some(bm) = self.bitmap_for_icon(path, icons) {
                                self.draw_bitmap_alpha(mdc, bm, y);
                            } else {
                                self.draw_letter_avatar(mdc, &r.name, y);
                            }
                        }
                        Some(AvatarSpec::Letter(ch)) => self.draw_letter_str(mdc, ch, y),
                        None => {}
                    }

                    let name_col = if r.selected { self.colors[C_ACCENT] } else { self.colors[C_TEXT_HEAD] };
                    self.draw_text_rect(
                        mdc,
                        &wide(&r.name),
                        self.fonts.name,
                        colorref_over(name_col, bg_rgb),
                        D2D_RECT_F { left: 82.0, top: y + 1.25, right: 613.0, bottom: y + 18.75 },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                    if let Some(sub) = r.sub.as_deref().filter(|s| !s.is_empty()) {
                        let sub_col = if r.sub_current {
                            self.colors[C_ACCENT]
                        } else if r.selected {
                            self.colors[C_SUB_ON_ACCENT]
                        } else {
                            self.colors[C_MUTED]
                        };
                        self.draw_text_rect(
                            mdc,
                            &wide(sub),
                            self.fonts.sub,
                            colorref_over(sub_col, bg_rgb),
                            D2D_RECT_F { left: 82.0, top: y + 18.75, right: 613.0, bottom: y + 34.75 },
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                        );
                    }
                }
            }

            self.draw_footer(mdc, footer, rows_for_footer);

            let hdc = windows::Win32::Graphics::Gdi::GetDC(Some(hwnd));
            if !hdc.0.is_null() {
                let _ = BitBlt(hdc, 0, 0, pw, ph, Some(mdc), 0, 0, SRCCOPY);
                let _ = windows::Win32::Graphics::Gdi::ReleaseDC(Some(hwnd), hdc);
            }
        }
        Ok(())
    }
}

fn rgba_to_bitmap(rgba: &[u8], w: i32, h: i32) -> Option<HBITMAP> {
    if w <= 0 || h <= 0 || rgba.len() < (w * h * 4) as usize {
        return None;
    }
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for p in rgba.chunks_exact(4) {
        let a = p[3] as u32;
        bgra.push(((p[2] as u32 * a + 127) / 255) as u8);
        bgra.push(((p[1] as u32 * a + 127) / 255) as u8);
        bgra.push(((p[0] as u32 * a + 127) / 255) as u8);
        bgra.push(p[3]);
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
