//! Self-drawn context menu in its own frameless popup window.
//!
//! Reuses the main window's token set (bg-raised / border-raised / accent-faint /
//! text / accent, 12px menu type) and DirectWrite text. Runs a nested modal message
//! loop while open, closes on focus loss, supports keyboard navigation, and flips
//! near monitor work-area edges.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::DirectWrite::IDWriteBitmapRenderTarget;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, EndPaint, FillRect, GetMonitorInfoW, GetStockObject, MonitorFromPoint,
    SelectObject, DeleteObject, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, NULL_PEN,
    PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetForegroundWindow,
    GetMessageW, GetWindowLongPtrW, IsWindow, LoadCursorW, RegisterClassW, SetForegroundWindow, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, CREATESTRUCTW, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    HTCLIENT, IDC_ARROW, MSG, SW_SHOW, WNDCLASSW,
    WM_ACTIVATE, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use xon_core::theme::ResolvedColors;

use crate::render::{blend_over_u8, blend_rgb, raised_border_colorref, solid_brush, to_colorref};
use crate::text::{FontId, HAlign, TextSystem};

const MENU_CLASS: &str = "XonNativeContextMenu";
const MENU_PAD: f32 = 5.0; // border 1 + container padding 4
const ITEM_H: f32 = 26.0; // padding 4+4 + line-height 18
const ITEM_PAD_X: f32 = 12.0;
const MENU_RADIUS: f32 = 8.0;

static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

/// Menu box size in DIP: min-width 176, border 2 + padding 8 + item padding 24.
pub fn menu_box_dip(max_text_w: f32, item_count: usize) -> (f32, f32) {
    let w = (max_text_w + 34.0).max(176.0);
    let h = 10.0 + item_count as f32 * ITEM_H;
    (w, h)
}

/// Place the menu at `anchor`, flipping left/up when it would overflow the work area.
pub fn place_menu(anchor: (i32, i32), w: i32, h: i32, work: (i32, i32, i32, i32), margin: i32) -> (i32, i32) {
    let (left, top, right, bottom) = work;
    let mut x = anchor.0;
    let mut y = anchor.1;
    if x + w > right - margin {
        x = anchor.0 - w;
    }
    if x < left + margin {
        x = left + margin;
    }
    if y + h > bottom - margin {
        y = anchor.1 - h;
    }
    if y < top + margin {
        y = top + margin;
    }
    (x, y)
}

struct MenuState {
    owner: HWND,
    items: Vec<(usize, String)>,
    selected: Option<usize>,
    result: Option<usize>,
    w_dip: f32,
    scale: f32,
    colors: ResolvedColors,
    text: TextSystem,
    target: Option<IDWriteBitmapRenderTarget>,
}

impl MenuState {
    fn item_at(&self, x_px: i32, y_px: i32) -> Option<usize> {
        let xd = x_px as f32 / self.scale;
        let yd = y_px as f32 / self.scale;
        if xd < MENU_PAD || xd > self.w_dip - MENU_PAD {
            return None;
        }
        let rel = yd - MENU_PAD;
        if rel < 0.0 {
            return None;
        }
        let i = (rel / ITEM_H).floor() as usize;
        if i < self.items.len() {
            Some(i)
        } else {
            None
        }
    }

    fn paint(&mut self, hwnd: HWND) {
        unsafe {
            let mut cr = RECT::default();
            if GetClientRect(hwnd, &mut cr).is_err() {
                return;
            }
            let pw = (cr.right - cr.left).max(1);
            let ph = (cr.bottom - cr.top).max(1);
            if self.target.is_none() {
                if let Ok(t) = self.text.create_target(pw as u32, ph as u32, self.scale) {
                    self.target = Some(t);
                }
            }
            let Some(target) = self.target.as_ref().cloned() else { return };
            let mdc = target.GetMemoryDC();
            let bg_rgb = blend_rgb(self.colors.bg_raised, self.colors.bg_raised);
            let bg = solid_brush(bg_rgb);
            let full = RECT { left: 0, top: 0, right: pw, bottom: ph };
            FillRect(mdc, &full, bg);
            let _ = DeleteObject(HGDIOBJ(bg.0));

            let d = (MENU_RADIUS * 2.0 * self.scale).round() as i32;
            let item_left = ((MENU_PAD) * self.scale).round() as i32;
            let item_right = ((self.w_dip - MENU_PAD) * self.scale).round() as i32;
            let text_color = to_colorref(blend_over_u8(self.colors.text, bg_rgb));
            let accent_color = to_colorref(blend_over_u8(self.colors.accent, bg_rgb));
            let hover_bg = solid_brush(blend_over_u8(self.colors.accent_faint, bg_rgb));
            let null_pen = GetStockObject(NULL_PEN);

            for (i, (_, label)) in self.items.iter().enumerate() {
                let item_top_dip = MENU_PAD + i as f32 * ITEM_H;
                let item_top = (item_top_dip * self.scale).round() as i32;
                let item_bottom = ((item_top_dip + ITEM_H) * self.scale).round() as i32;
                let active = self.selected == Some(i);
                if active {
                    let old_pen = SelectObject(mdc, HGDIOBJ(null_pen.0));
                    let old_br = SelectObject(mdc, HGDIOBJ(hover_bg.0));
                    let _ = windows::Win32::Graphics::Gdi::RoundRect(mdc, item_left, item_top, item_right, item_bottom, d, d);
                    SelectObject(mdc, old_br);
                    SelectObject(mdc, old_pen);
                }
                self.text.draw(
                    &target,
                    FontId::Menu,
                    label,
                    if active { accent_color } else { text_color },
                    (
                        item_left as f32 / self.scale + ITEM_PAD_X,
                        item_top_dip + 4.0,
                        item_right as f32 / self.scale - ITEM_PAD_X,
                        item_top_dip + 4.0 + 18.0,
                    ),
                    HAlign::Left,
                    false,
                );
            }
            let _ = DeleteObject(HGDIOBJ(hover_bg.0));

            let hdc = windows::Win32::Graphics::Gdi::GetDC(Some(hwnd));
            if !hdc.0.is_null() {
                let _ = BitBlt(hdc, 0, 0, pw, ph, Some(mdc), 0, 0, SRCCOPY);
                let _ = windows::Win32::Graphics::Gdi::ReleaseDC(Some(hwnd), hdc);
            }
        }
    }

    fn close(&mut self, hwnd: HWND) {
        unsafe {
            if IsWindow(Some(hwnd)).as_bool() {
                let was_fg = GetForegroundWindow() == hwnd;
                let _ = DestroyWindow(hwnd);
                if was_fg {
                    let _ = SetForegroundWindow(self.owner);
                }
            }
        }
    }
}

unsafe extern "system" fn menu_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if ptr == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *(ptr as *mut MenuState);
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            state.paint(hwnd);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let hit = state.item_at(x, y);
            if hit != state.selected {
                state.selected = hit;
                state.paint(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            if let Some(i) = state.item_at(x, y) {
                state.result = Some(state.items[i].0);
                state.close(hwnd);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let n = state.items.len();
            match wparam.0 as u16 {
                vk if vk == VK_DOWN.0 => {
                    if n > 0 {
                        state.selected = Some(match state.selected {
                            None => 0,
                            Some(i) => (i + 1) % n,
                        });
                        state.paint(hwnd);
                    }
                }
                vk if vk == VK_UP.0 => {
                    if n > 0 {
                        state.selected = Some(match state.selected {
                            None => n - 1,
                            Some(i) => (i + n - 1) % n,
                        });
                        state.paint(hwnd);
                    }
                }
                vk if vk == VK_RETURN.0 => {
                    if let Some(i) = state.selected.and_then(|i| state.items.get(i)) {
                        state.result = Some(i.0);
                        state.close(hwnd);
                    }
                }
                vk if vk == VK_ESCAPE.0 => state.close(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xffff) as u32 == 0 {
                state.close(hwnd);
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            // Focus left the menu window entirely.
            state.close(hwnd);
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_CLOSE => {
            state.close(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn ensure_class() -> windows::core::Result<HINSTANCE> {
    unsafe {
        let hmodule = GetModuleHandleW(None)?;
        if !CLASS_REGISTERED.load(Ordering::Acquire) {
            let class_w: Vec<u16> = MENU_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                lpfnWndProc: Some(menu_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: HINSTANCE(hmodule.0),
                hIcon: Default::default(),
                hCursor: cursor,
                hbrBackground: Default::default(),
                lpszMenuName: PCWSTR::null(),
                lpszClassName: PCWSTR(class_w.as_ptr()),
            };
            if RegisterClassW(&wc) == 0 {
                // Class may already exist from another call; proceed.
            }
            CLASS_REGISTERED.store(true, Ordering::Release);
        }
        Ok(HINSTANCE(hmodule.0))
    }
}

/// Show the context menu modally and return the chosen item id.
pub fn show_menu(
    owner: HWND,
    anchor: (i32, i32),
    items: &[(usize, String)],
    colors: ResolvedColors,
    font_name: &str,
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let text = TextSystem::new(font_name).ok()?;
    let max_w = items
        .iter()
        .map(|(_, label)| text.measure_width(FontId::Menu, label))
        .fold(0.0f32, f32::max);
    let (w_dip, h_dip) = menu_box_dip(max_w, items.len());

    unsafe {
        let hinst = ensure_class().ok()?;
        let hmon = MonitorFromPoint(POINT { x: anchor.0, y: anchor.1 }, MONITOR_DEFAULTTONEAREST);
        let mut dx = 96u32;
        let mut dy = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let dpi = crate::forced_dpi().unwrap_or(if dx > 0 { dx as f32 } else { 96.0 });
        let scale = dpi / 96.0;
        let w_px = (w_dip * scale).round().max(1.0) as i32;
        let h_px = (h_dip * scale).round().max(1.0) as i32;
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT::default(),
            rcWork: RECT::default(),
            dwFlags: 0,
        };
        let _ = GetMonitorInfoW(hmon, &mut mi);
        let work = (mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom);
        let (x, y) = place_menu(anchor, w_px, h_px, work, (4.0 * scale).round() as i32);

        let state = Box::into_raw(Box::new(MenuState {
            owner,
            items: items.to_vec(),
            selected: Some(0),
            result: None,
            w_dip,
            scale,
            colors,
            text,
            target: None,
        }));

        let class_w: Vec<u16> = MENU_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
        let title_w: Vec<u16> = "xon-menu".encode_utf16().chain(std::iter::once(0)).collect();
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            x,
            y,
            w_px,
            h_px,
            Some(owner),
            None,
            Some(hinst),
            Some(state as *const c_void),
        ) {
            Ok(h) => h,
            Err(_) => {
                drop(Box::from_raw(state));
                return None;
            }
        };

        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const c_void,
            std::mem::size_of_val(&pref) as u32,
        );
        let border = raised_border_colorref(&colors);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const c_void,
            std::mem::size_of_val(&border) as u32,
        );

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));

        let mut msg = MSG::default();
        loop {
            if !IsWindow(Some(hwnd)).as_bool() {
                break;
            }
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
        if GetForegroundWindow().0.is_null() {
            let _ = SetForegroundWindow(owner);
        }
        let result = (*state).result;
        drop(Box::from_raw(state));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_size_honors_min_width_and_item_height() {
        let (w, h) = menu_box_dip(80.0, 2);
        assert_eq!(w, 176.0);
        assert_eq!(h, 62.0);
        let (w, h) = menu_box_dip(200.0, 3);
        assert_eq!(w, 234.0);
        assert_eq!(h, 88.0);
    }

    #[test]
    fn place_menu_flips_at_edges() {
        let work = (0, 0, 1920, 1040);
        assert_eq!(place_menu((100, 100), 176, 62, work, 4), (100, 100));
        assert_eq!(place_menu((1900, 100), 176, 62, work, 4), (1724, 100));
        assert_eq!(place_menu((100, 1020), 176, 62, work, 4), (100, 958));
        assert_eq!(place_menu((1900, 1020), 176, 62, work, 4), (1724, 958));
        // High-DPI scaled menu + multi-monitor negative work area.
        let work2 = (-1920, 0, 0, 1040);
        assert_eq!(place_menu((-10, 10), 220, 78, work2, 5), (-230, 10));
    }
}
