//! Direct2D + DirectWrite custom renderer for the native prototype.

use windows::core::{PCWSTR, BOOL};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Brush, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
    IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_HIT_TEST_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT_FAR, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows_numerics::Vector2;

use crate::edit::EditBuffer;

pub const WIN_W: f32 = 640.0;
pub const CHROME_H: f32 = 94.0;
pub const ROW_H: f32 = 38.0;
pub const GAP: f32 = 8.0;
pub const INPUT_X: f32 = 42.0;
pub const INPUT_RIGHT: f32 = WIN_W - 18.0;
pub const LIST_TOP: f32 = 61.0;

pub fn logical_height(show_list: bool, visible_rows: usize) -> f32 {
    CHROME_H + if show_list {
        GAP + visible_rows.max(1) as f32 * ROW_H
    } else {
        0.0
    }
}

fn color(hex: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a,
    }
}

struct Palette {
    bg: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    text_head: D2D1_COLOR_F,
    muted: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
    accent_row: D2D1_COLOR_F,
    accent_dim: D2D1_COLOR_F,
    border: D2D1_COLOR_F,
}

impl Palette {
    fn dark() -> Self {
        Self {
            bg: color(0x05060a, 1.0),
            text: color(0xa7bdae, 1.0),
            text_head: color(0xe6f2ea, 1.0),
            muted: color(0x6d8075, 1.0),
            accent: color(0x3dff9e, 1.0),
            accent_row: color(0x3dff9e, 0.14),
            accent_dim: color(0x3dff9e, 0.35),
            border: color(0xa7bdae, 0.14),
        }
    }

    fn light() -> Self {
        Self {
            bg: color(0xf2f5f1, 1.0),
            text: color(0x3a4b40, 1.0),
            text_head: color(0x14201a, 1.0),
            muted: color(0x5b6b60, 1.0),
            accent: color(0x056a3b, 1.0),
            accent_row: color(0x056a3b, 0.14),
            accent_dim: color(0x056a3b, 0.35),
            border: color(0x3a4b40, 0.14),
        }
    }
}

struct Brushes {
    text: ID2D1SolidColorBrush,
    text_head: ID2D1SolidColorBrush,
    muted: ID2D1SolidColorBrush,
    accent: ID2D1SolidColorBrush,
    accent_row: ID2D1SolidColorBrush,
    accent_dim: ID2D1SolidColorBrush,
    border: ID2D1SolidColorBrush,
}

pub struct Renderer {
    dwrite: IDWriteFactory,
    rt: ID2D1HwndRenderTarget,
    brushes: Brushes,
    fmt_input: IDWriteTextFormat,
    fmt_name: IDWriteTextFormat,
    fmt_sub: IDWriteTextFormat,
    fmt_right: IDWriteTextFormat,
    fmt_footer: IDWriteTextFormat,
    pal: Palette,
    dpi: f32,
    pixel_w: u32,
    pixel_h: u32,
    pub scroll_x: f32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn make_format(
    dwrite: &IDWriteFactory,
    family: &[u16],
    size: f32,
    far: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    let locale = wide("zh-CN");
    let fmt = unsafe {
        dwrite.CreateTextFormat(
            PCWSTR(family.as_ptr()),
            None::<&IDWriteFontCollection>,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(locale.as_ptr()),
        )
    }?;
    unsafe {
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        fmt.SetParagraphAlignment(if far {
            DWRITE_PARAGRAPH_ALIGNMENT_FAR
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        })?;
    }
    Ok(fmt)
}

fn brush(
    rt: &ID2D1HwndRenderTarget,
    c: D2D1_COLOR_F,
) -> windows::core::Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&c, None) }
}

fn rr(left: f32, top: f32, right: f32, bottom: f32, radius: f32) -> windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
    windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left, top, right, bottom },
        radiusX: radius,
        radiusY: radius,
    }
}

impl Renderer {
    pub fn new(hwnd: HWND, dpi: f32, font_name: &str, light: bool) -> windows::core::Result<Self> {
        unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(windows::Win32::Graphics::Direct2D::D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: dpi,
                dpiY: dpi,
                usage: Default::default(),
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let mut cr = RECT::default();
            let _ = GetClientRect(hwnd, &mut cr);
            let hwprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: (cr.right - cr.left).max(1) as u32,
                    height: (cr.bottom - cr.top).max(1) as u32,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = d2d.CreateHwndRenderTarget(&props, &hwprops)?;
            rt.SetDpi(dpi, dpi);

            let family = wide(if font_name.trim().is_empty() {
                "Microsoft YaHei"
            } else {
                font_name
            });
            let fmt_input = make_format(&dwrite, &family, 18.0, false)?;
            let fmt_name = make_format(&dwrite, &family, 14.0, false)?;
            let fmt_sub = make_format(&dwrite, &family, 11.0, false)?;
            let fmt_right = make_format(&dwrite, &family, 11.0, true)?;
            let fmt_footer = make_format(&dwrite, &family, 12.0, false)?;
            let pal = if light { Palette::light() } else { Palette::dark() };
            let brushes = Brushes {
                text: brush(&rt, pal.text)?,
                text_head: brush(&rt, pal.text_head)?,
                muted: brush(&rt, pal.muted)?,
                accent: brush(&rt, pal.accent)?,
                accent_row: brush(&rt, pal.accent_row)?,
                accent_dim: brush(&rt, pal.accent_dim)?,
                border: brush(&rt, pal.border)?,
            };
            Ok(Self {
                dwrite,
                rt,
                brushes,
                fmt_input,
                fmt_name,
                fmt_sub,
                fmt_right,
                fmt_footer,
                pal,
                dpi,
                pixel_w: hwprops.pixelSize.width,
                pixel_h: hwprops.pixelSize.height,
                scroll_x: 0.0,
            })
        }
    }

    pub fn set_dpi(&mut self, dpi: f32) {
        self.dpi = dpi;
        unsafe { self.rt.SetDpi(dpi, dpi) };
    }

    fn input_layout(
        &self,
        edit: &EditBuffer,
    ) -> windows::core::Result<(IDWriteTextLayout, usize, f32, f32)> {
        let (rendered, range, visual_caret) = edit.rendered();
        let placeholder = wide("搜索应用…");
        let layout = unsafe {
            if rendered.is_empty() {
                self.dwrite.CreateTextLayout(&placeholder, &self.fmt_input, 100000.0, 40.0)?
            } else {
                let l = self.dwrite.CreateTextLayout(&rendered, &self.fmt_input, 100000.0, 40.0)?;
                if let Some((start, len)) = range {
                    if len > 0 {
                        let _ = l.SetUnderline(
                            true,
                            DWRITE_TEXT_RANGE {
                                startPosition: start as u32,
                                length: len as u32,
                            },
                        );
                    }
                }
                l
            }
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        let height = unsafe {
            let _ = layout.GetMetrics(&mut m);
            m.height
        };
        let origin_y = 12.0 + ((32.0 - height).max(0.0) * 0.5);
        let pos = if rendered.is_empty() { 0 } else { visual_caret.min(rendered.len()) };
        Ok((layout, rendered.len(), pos as f32, origin_y))
    }

    fn pos_x(&self, layout: &IDWriteTextLayout, pos: usize, origin_y: f32) -> f32 {
        let mut x = 0.0f32;
        let mut y = origin_y;
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = layout.HitTestTextPosition(pos as u32, false, &mut x, &mut y, &mut m);
        }
        x
    }

    pub fn caret_client_dip(&self, edit: &EditBuffer) -> (f32, f32) {
        if let Ok((layout, _, visual_caret, _)) = self.input_layout(edit) {
            let x = INPUT_X - self.scroll_x + self.pos_x(&layout, visual_caret as usize, 0.0);
            return (x.clamp(20.0, WIN_W - 24.0), 48.0);
        }
        (INPUT_X, 48.0)
    }

    pub fn hit_test_input(&self, edit: &EditBuffer, x_dip: f32, y_dip: f32) -> usize {
        if let Ok((layout, len, _, origin_y)) = self.input_layout(edit) {
            let mut trailing = BOOL(0);
            let mut inside = BOOL(0);
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            unsafe {
                let _ = layout.HitTestPoint(
                    x_dip - INPUT_X + self.scroll_x,
                    y_dip - origin_y,
                    &mut trailing,
                    &mut inside,
                    &mut m,
                );
            }
            let pos = m.textPosition as usize;
            let end = if trailing.as_bool() {
                pos + m.length as usize
            } else {
                pos
            };
            return end.min(len);
        }
        0
    }

    pub fn render(
        &mut self,
        hwnd: HWND,
        edit: &EditBuffer,
        rows: &[(String, String)],
        selected: usize,
        show_list: bool,
    ) -> windows::core::Result<()> {
        unsafe {
            let mut cr = RECT::default();
            GetClientRect(hwnd, &mut cr)?;
            let pw = (cr.right - cr.left).max(0) as u32;
            let ph = (cr.bottom - cr.top).max(0) as u32;
            if pw == 0 || ph == 0 {
                return Ok(());
            }
            if pw != self.pixel_w || ph != self.pixel_h {
                self.rt.Resize(&D2D_SIZE_U { width: pw, height: ph })?;
                self.pixel_w = pw;
                self.pixel_h = ph;
            }

            let (layout, rendered_len, visual_caret, origin_y) = self.input_layout(edit)?;
            let caret_rel_x = self.pos_x(&layout, visual_caret as usize, origin_y);
            let view_w = INPUT_RIGHT - INPUT_X;
            if caret_rel_x - self.scroll_x < 6.0 {
                self.scroll_x = (caret_rel_x - 6.0).max(0.0);
            } else if caret_rel_x - self.scroll_x > view_w - 6.0 {
                self.scroll_x = caret_rel_x - view_w + 6.0;
            }
            let mut tm = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut tm);
            self.scroll_x = self.scroll_x.clamp(0.0, (tm.widthIncludingTrailingWhitespace - view_w).max(0.0));
            let origin_x = INPUT_X - self.scroll_x;

            self.rt.BeginDraw();
            self.rt.Clear(Some(&self.pal.bg));

            // Magnifier icon (same geometric motif as the Tauri version).
            let icon_c = windows_numerics::Vector2 { X: 25.0, Y: 27.0 };
            let icon = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                point: icon_c,
                radiusX: 6.5,
                radiusY: 6.5,
            };
            let _ = self.rt.DrawEllipse(&icon, &self.brushes.muted, 1.6, None);
            let _ = self.rt.DrawLine(
                Vector2 { X: 29.6, Y: 31.6 },
                Vector2 { X: 33.2, Y: 35.2 },
                &self.brushes.muted,
                1.6,
                None,
            );

            // Search row bottom hairline.
            let _ = self.rt.DrawLine(
                Vector2 { X: 16.0, Y: 52.5 },
                Vector2 { X: WIN_W - 16.0, Y: 52.5 },
                &self.brushes.border,
                1.0,
                None,
            );

            // Input selection + text + caret, clipped horizontally.
            let clip = D2D_RECT_F {
                left: INPUT_X - 3.0,
                top: 10.0,
                right: INPUT_RIGHT + 3.0,
                bottom: 45.0,
            };
            let _ = self.rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            if rendered_len > 0 {
                if let Some((a, b)) = edit.selection() {
                    let xa = origin_x + self.pos_x(&layout, a, origin_y);
                    let xb = origin_x + self.pos_x(&layout, b, origin_y);
                    let sel_rect = rr(xa, 15.0, xb, 40.0, 3.0);
                    let _ = self.rt.FillRoundedRectangle(&sel_rect, &self.brushes.accent_row);
                }
            }
            let brush_for_text: &ID2D1Brush = if rendered_len == 0 {
                &self.brushes.muted
            } else {
                &self.brushes.accent
            };
            let _ = self.rt.DrawTextLayout(
                Vector2 { X: origin_x, Y: origin_y },
                &layout,
                brush_for_text,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            let cx = origin_x + caret_rel_x;
            let _ = self.rt.DrawLine(
                Vector2 { X: cx, Y: 17.0 },
                Vector2 { X: cx, Y: 39.0 },
                &self.brushes.accent,
                1.5,
                None,
            );
            let _ = self.rt.PopAxisAlignedClip();

            let rows_for_footer = if show_list { rows.len().max(1) } else { 0 };
            if show_list {
                if rows.is_empty() {
                    let empty_text = wide("没有匹配的假数据（第二步接入真实索引）");
                    if let Ok(l) = self.dwrite.CreateTextLayout(&empty_text, &self.fmt_sub, 600.0, 38.0) {
                        let _ = self.rt.DrawTextLayout(
                            Vector2 { X: 28.0, Y: LIST_TOP + 9.0 },
                            &l,
                            &self.brushes.muted,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                } else {
                    for (i, (name, comment)) in rows.iter().enumerate() {
                        let y = LIST_TOP + i as f32 * ROW_H;
                        let card = rr(18.0, y, WIN_W - 18.0, y + 36.0, 8.0);
                        if i == selected {
                            let _ = self.rt.FillRoundedRectangle(&card, &self.brushes.accent_row);
                            let _ = self.rt.DrawRoundedRectangle(&card, &self.brushes.accent_dim, 1.0, None);
                        }
                        let badge = rr(28.0, y + 6.0, 52.0, y + 30.0, 5.0);
                        let _ = self.rt.FillRoundedRectangle(&badge, &self.brushes.accent_row);
                        let initial: Vec<u16> = name.chars().next().unwrap_or('·').to_string().encode_utf16().collect();
                        if let Ok(l) = self.dwrite.CreateTextLayout(&initial, &self.fmt_sub, 24.0, 24.0) {
                            // Center glyph visually in the 24x24 icon tile.
                            let mut m = DWRITE_TEXT_METRICS::default();
                            let _ = l.GetMetrics(&mut m);
                            let ox = 28.0 + (24.0 - m.width) * 0.5;
                            let _ = self.rt.DrawTextLayout(
                                Vector2 { X: ox, Y: y + 6.0 + (24.0 - m.height) * 0.5 },
                                &l,
                                &self.brushes.accent,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                        }

                        let name_u: Vec<u16> = name.encode_utf16().collect();
                        if let Ok(l) = self.dwrite.CreateTextLayout(&name_u, &self.fmt_name, 430.0, 20.0) {
                            let _ = self.rt.DrawTextLayout(
                                Vector2 { X: 62.0, Y: y + 1.0 },
                                &l,
                                &self.brushes.text_head,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                        }
                        let comment_u: Vec<u16> = comment.encode_utf16().collect();
                        if let Ok(l) = self.dwrite.CreateTextLayout(&comment_u, &self.fmt_sub, 430.0, 16.0) {
                            let _ = self.rt.DrawTextLayout(
                                Vector2 { X: 62.0, Y: y + 19.0 },
                                &l,
                                &self.brushes.muted,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                        }
                        let tag: Vec<u16> = if i < 9 {
                            format!("Alt+{}", i + 1).encode_utf16().collect()
                        } else if i == 9 {
                            "Alt+0".encode_utf16().collect()
                        } else {
                            Vec::new()
                        };
                        if !tag.is_empty() {
                            if let Ok(l) = self.dwrite.CreateTextLayout(&tag, &self.fmt_right, 92.0, 20.0) {
                                let _ = self.rt.DrawTextLayout(
                                    Vector2 { X: WIN_W - 118.0, Y: y + 10.0 },
                                    &l,
                                    &self.brushes.muted,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                );
                            }
                        }
                    }
                }
            }

            let footer_text_y = if show_list {
                78.0 + rows_for_footer as f32 * ROW_H
            } else {
                64.0
            };
            if show_list {
                let line_y = footer_text_y - 8.0;
                let _ = self.rt.DrawLine(
                    Vector2 { X: 16.0, Y: line_y },
                    Vector2 { X: WIN_W - 16.0, Y: line_y },
                    &self.brushes.border,
                    1.0,
                    None,
                );
            }
            let footer: Vec<u16> = if show_list {
                "↑↓ 选择   ↵ 启动   Ctrl+↵ 管理员 · Alt+序号 速启   Esc 隐藏   （原型假数据）"
            } else {
                "↓ 常用   支持中文输入法合成   Esc 隐藏   Ctrl+Q 退出原型"
            }
            .encode_utf16()
            .collect();
            if let Ok(l) = self.dwrite.CreateTextLayout(&footer, &self.fmt_footer, 608.0, 20.0) {
                let _ = self.rt.DrawTextLayout(
                    Vector2 { X: 16.0, Y: footer_text_y },
                    &l,
                    &self.brushes.text,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            self.rt.EndDraw(None, None)?;
        }
        Ok(())
    }
}
