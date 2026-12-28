#![windows_subsystem = "windows"]

mod edit;
mod render;

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT,
    ERROR_ALREADY_EXISTS,
};
use windows::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::{
    MonitorFromPoint, GetMonitorInfoW, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, LOGFONTW,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT, FONT_CHARSET};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, SetProcessDpiAwarenessContext, MDT_EFFECTIVE_DPI,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmGetOpenStatus, ImmNotifyIME, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionFontW, ImmSetCompositionWindow, CANDIDATEFORM,
    COMPOSITIONFORM, CPS_CANCEL, CFS_CANDIDATEPOS, CFS_FORCE_POSITION, CS_INSERTCHAR, CS_NOMOVECARET,
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, IMN_SETCANDIDATEPOS, ISC_SHOWUICOMPOSITIONWINDOW,
    NI_COMPOSITIONSTR, HIMC, IME_COMPOSITION_STRING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_0, VK_9, VK_A, VK_BACK, VK_C, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_MENU,
    VK_NUMPAD0, VK_NUMPAD9, VK_Q, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_UP, VK_V, VK_X,
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, HOT_KEY_MODIFIERS,
    RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateCaret, CreateWindowExW, DefWindowProcW, SetCaretPos, DestroyWindow, DispatchMessageW,
    FindWindowW, GetClientRect, GetForegroundWindow, GetMessageW, GetWindowLongPtrW,
    IsWindowVisible, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    CREATESTRUCTW, GWLP_USERDATA, HTCLIENT, HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SW_HIDE, SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CLOSE, WM_CREATE,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_HOTKEY, WM_IME_CHAR, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_NOTIFY, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
    WM_KEYUP, WM_KILLFOCUS, WM_ACTIVATEAPP, WM_NCACTIVATE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_NCDESTROY,
    WM_NCHITTEST, WM_PAINT, WM_SETFOCUS, WM_SIZE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{CS_HREDRAW, CS_VREDRAW};

use edit::EditBuffer;
use render::{
    logical_height, Renderer, CHROME_H, INPUT_RIGHT, INPUT_X, LIST_TOP, ROW_H, WIN_W,
};

const WINDOW_CLASS: &str = "XonNativeWindow";
const WINDOW_TITLE: &str = "xon";
const MUTEX_NAME: &str = "Local\\xon.native.win32.prototype.v1";
const HOTKEY_ID: i32 = 1;
const WM_WAKE: u32 = WM_APP + 1;
const WM_CHECK_BLUR: u32 = WM_APP + 2;

const FAKE_APPS: &[(&str, &str, &str)] = &[
    ("Google Chrome", "浏览器 · 假数据", "chrome google"),
    ("Visual Studio Code", "代码编辑器 · 假数据", "code vscode"),
    ("Docker Desktop", "容器环境 · 假数据", "docker dd"),
    ("钉钉", "即时通讯 · DingTalk", "dingtalk dd"),
    ("微信", "即时通讯 · WeChat", "wechat wx"),
    ("QQ", "即时通讯 · 假数据", "qq"),
    ("记事本", "系统工具 · Notepad", "notepad bj"),
    ("计算器", "系统工具 · Calculator", "calc jsq"),
    ("任务管理器", "系统工具 · Task Manager", "taskmgr rwglq"),
    ("Windows Terminal", "终端 · 假数据", "terminal wt"),
    ("网易云音乐", "音乐 · CloudMusic", "music wyy"),
    ("设置", "Windows 设置 · ms-settings", "settings sz"),
];

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrototypeConfig {
    #[serde(default = "default_accelerator")]
    accelerator: String,
    #[serde(default)]
    font: String,
    #[serde(default = "default_result_rows")]
    result_rows: usize,
    #[serde(default = "default_theme")]
    theme: String,
}

fn default_accelerator() -> String { "Alt+Space".to_string() }
fn default_result_rows() -> usize { 6 }
fn default_theme() -> String { "dark".to_string() }

impl Default for PrototypeConfig {
    fn default() -> Self {
        Self {
            accelerator: default_accelerator(),
            font: String::new(),
            result_rows: default_result_rows(),
            theme: default_theme(),
        }
    }
}

/// Read-only loader compatible with settings.json (JSON5 comments + camelCase).
/// Prototype never writes into `%APPDATA%\\com.xon.launcher`.
fn load_config() -> PrototypeConfig {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return PrototypeConfig::default();
    };
    let dir = PathBuf::from(appdata).join("com.xon.launcher");
    for name in ["settings.json", "config.json"] {
        if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
            if let Ok(cfg) = json5::from_str::<PrototypeConfig>(&text) {
                return cfg;
            }
        }
    }
    PrototypeConfig::default()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn parse_accelerator(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut parts: Vec<&str> = s.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let key = parts.pop()?;
    for m in parts {
        match m.to_ascii_lowercase().as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" | "meta" | "windows" | "cmd" | "command" => mods |= MOD_WIN,
            _ => return None,
        }
    }
    let lower = key.to_ascii_lowercase();
    let vk: u32 = if lower == "space" {
        VK_SPACE.0 as u32
    } else if lower == "enter" || lower == "return" {
        VK_RETURN.0 as u32
    } else if lower == "esc" || lower == "escape" {
        VK_ESCAPE.0 as u32
    } else if lower == "tab" {
        9
    } else if lower == "backspace" {
        VK_BACK.0 as u32
    } else if lower == "up" || lower == "arrowup" {
        VK_UP.0 as u32
    } else if lower == "down" || lower == "arrowdown" {
        VK_DOWN.0 as u32
    } else if lower == "left" || lower == "arrowleft" {
        VK_LEFT.0 as u32
    } else if lower == "right" || lower == "arrowright" {
        VK_RIGHT.0 as u32
    } else if lower == "home" {
        VK_HOME.0 as u32
    } else if lower == "end" {
        VK_END.0 as u32
    } else if let Some(num) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
        111 + num
    } else if key.chars().count() == 1 {
        let ch = key.chars().next().unwrap().to_ascii_uppercase();
        if ch.is_ascii_alphanumeric() {
            ch as u32
        } else {
            return None;
        }
    } else {
        return None;
    };
    Some((mods, vk))
}

struct App {
    cfg: PrototypeConfig,
    edit: EditBuffer,
    rows: Vec<(String, String)>,
    selected: usize,
    browsing: bool,
    dpi: f32,
    logical_h: f32,
    renderer: Option<Renderer>,
    mouse_drag: bool,
    pending_high: Option<u16>,
    trace_path: Option<PathBuf>,
    hotkey_registered: bool,
    visible: bool,
    last_hwnd: isize,
}

impl App {
    fn new(cfg: PrototypeConfig, dpi: f32) -> Self {
        Self {
            cfg,
            edit: EditBuffer::new(),
            rows: Vec::new(),
            selected: 0,
            browsing: false,
            dpi,
            logical_h: CHROME_H,
            renderer: None,
            mouse_drag: false,
            pending_high: None,
            trace_path: std::env::var_os("XON_IME_TRACE").map(PathBuf::from),
            hotkey_registered: false,
            visible: false,
            last_hwnd: 0,
        }
    }

    fn trace(&self, event: &str, detail: &str) {
        let Some(path) = &self.trace_path else { return };
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let text = serde_json::to_string(&self.edit.text_string()).unwrap_or_default();
            let comp = String::from_utf16_lossy(&self.edit.comp);
            let comp_json = serde_json::to_string(&comp).unwrap_or_default();
            let mut ime_open = -1;
            if self.last_hwnd != 0 {
                unsafe {
                    let hwnd = HWND(self.last_hwnd as *mut c_void);
                    let himc = ImmGetContext(hwnd);
                    if !himc.0.is_null() {
                        ime_open = if ImmGetOpenStatus(himc).as_bool() { 1 } else { 0 };
                        let _ = ImmReleaseContext(hwnd, himc);
                    }
                }
            }
            let _ = writeln!(
                f,
                "{{\"t\":{t},\"event\":\"{}\",\"text\":{},\"comp\":{},\"caret\":{},\"composing\":{},\"ime_open\":{},\"visible\":{},\"detail\":\"{}\"}}",
                json_escape(event),
                text,
                comp_json,
                self.edit.caret(),
                self.edit.composing,
                ime_open,
                if self.visible { 1 } else { 0 },
                json_escape(detail)
            );
        }
    }


    /// Visible input query (committed text plus in-progress composition string),
    /// matching Tauri's `<input>` behavior where results update during composition.
    fn query_string(&self) -> String {
        String::from_utf16_lossy(&self.edit.rendered().0)
    }

    fn show_list(&self) -> bool {
        self.browsing || !self.query_string().trim().is_empty()
    }

    fn recompute(&mut self, hwnd: HWND) {
        self.rows.clear();
        let show = self.show_list();
        if show {
            let q = self.query_string().trim().to_lowercase();
            let max_rows = self.cfg.result_rows.clamp(1, 20);
            for (i, (name, comment, alias)) in FAKE_APPS.iter().enumerate() {
                let hit = q.is_empty()
                    || name.to_lowercase().contains(&q)
                    || alias.contains(&q)
                    || comment.to_lowercase().contains(&q);
                if hit {
                    self.rows.push(((*name).to_string(), format!("{} · {}", comment, i + 1)));
                    if self.rows.len() >= max_rows {
                        break;
                    }
                }
            }
            if self.selected >= self.rows.len().max(1) {
                self.selected = 0;
            }
        } else {
            self.selected = 0;
        }
        let new_h = logical_height(show, self.rows.len());
        if (new_h - self.logical_h).abs() > 0.01 {
            self.logical_h = new_h;
            self.resize_window(hwnd);
        }
    }

    fn resize_window(&self, hwnd: HWND) {
        let scale = self.dpi / 96.0;
        let pw = (WIN_W * scale).round() as i32;
        let ph = (self.logical_h * scale).round() as i32;
        unsafe {
            let _ = SetWindowPos(hwnd, None, 0, 0, pw, ph, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn draw(&mut self, hwnd: HWND) {
        if self.renderer.is_none() {
            let is_light = self.cfg.theme.eq_ignore_ascii_case("light");
            if let Ok(r) = Renderer::new(hwnd, self.dpi, &self.cfg.font, is_light) {
                self.renderer = Some(r);
            }
        }
        let show_list = self.show_list();
        if let Some(r) = self.renderer.as_mut() {
            let _ = r.render(hwnd, &self.edit, &self.rows, self.selected, show_list);
        }
    }

    fn after_edit(&mut self, hwnd: HWND, query_changed: bool, event: &str) {
        if query_changed {
            self.browsing = false;
            self.selected = 0;
            self.recompute(hwnd);
        }
        self.draw(hwnd);
        if self.edit.composing {
            let pos = self.ime_anchor_dip(); unsafe { update_ime_position(hwnd, pos, self.dpi); }
        }
        self.trace(event, "");
    }

    fn show(&mut self, hwnd: HWND) {
        unsafe {
            self.edit.reset();
            self.rows.clear();
            self.selected = 0;
            self.browsing = false;
            self.logical_h = CHROME_H;

            let mut pt = POINT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            let mut dx = 0u32;
            let mut dy = 0u32;
            if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
                self.dpi = dx as f32;
            } else {
                let d = GetDpiForWindow(hwnd);
                if d > 0 { self.dpi = d as f32; }
            }
            if let Some(r) = self.renderer.as_mut() {
                r.set_dpi(self.dpi);
                r.scroll_x = 0.0;
            }

            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                rcMonitor: RECT::default(),
                rcWork: RECT::default(),
                dwFlags: 0,
            };
            let _ = GetMonitorInfoW(hmon, &mut mi);
            let scale = self.dpi / 96.0;
            let pw = (WIN_W * scale).round() as i32;
            let ph = (self.logical_h * scale).round() as i32;
            let ww = mi.rcWork.right - mi.rcWork.left;
            let wh = mi.rcWork.bottom - mi.rcWork.top;
            let x = mi.rcWork.left + (ww - pw).max(0) / 2;
            let y = mi.rcWork.top + (wh - ph).max(0) / 2;

            // Position while hidden (no WM_ERASEBKGND white flash), reveal, focus, draw once.
            // IME font/window positioning is deferred to WM_IME_STARTCOMPOSITION so the
            // wake critical path never blocks on synchronous IME IPC.
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE);
            self.visible = true;
            let _ = ShowWindow(hwnd, SW_SHOW);
            force_foreground(hwnd);
            self.draw(hwnd);
            self.trace("show", &format!("dpi={} pos=({},{}) size=({},{})", self.dpi, x, y, pw, ph));
        }
    }

    fn hide(&mut self, hwnd: HWND) {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return;
            }
            if self.edit.composing {
                let himc = ImmGetContext(hwnd);
                if !himc.0.is_null() {
                    let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                    let _ = ImmReleaseContext(hwnd, himc);
                }
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            self.visible = false;
            self.trace("hide", "");
            self.edit.reset();
            self.rows.clear();
            self.browsing = false;
            self.selected = 0;
            self.logical_h = CHROME_H;
            self.mouse_drag = false;
            self.pending_high = None;
        }
    }

    fn ime_anchor_dip(&self) -> (f32, f32) {
        // Anchor near the bottom edge of our own topmost window (IME places the candidate
        // bar ~26 DIP below this point), so the candidate bar lands just below our bottom
        // border without overlapping us or jumping away from the input.
        let x = self.renderer
            .as_ref()
            .map(|r| r.caret_client_dip(&self.edit).0)
            .unwrap_or(INPUT_X);
        (x, (self.logical_h - 10.0).max(60.0))
    }

    fn activate_fake(&mut self, hwnd: HWND, admin: bool) {
        let name = self.rows.get(self.selected).map(|r| r.0.clone()).unwrap_or_default();
        self.trace(if admin { "launch_admin_fake" } else { "launch_fake" }, &name);
        self.hide(hwnd);
    }
}

fn json_escape(s: &str) -> String {
    serde_json::to_string(s)
        .map(|q| q[1..q.len().saturating_sub(1)].to_string())
        .unwrap_or_default()
}

unsafe fn force_foreground(hwnd: HWND) {
    // A WM_HOTKEY-triggered window already has foreground activation rights; avoid
    // AttachThreadInput, which can corrupt per-thread active/focus bookkeeping on detach
    // and suppress subsequent WM_ACTIVATE/WM_KILLFOCUS notifications.
    let _ = SetForegroundWindow(hwnd);
    if windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() != hwnd {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
    }
}

unsafe fn is_ime_composing(hwnd: HWND, edit: &EditBuffer) -> bool {
    if edit.composing {
        return true;
    }
    let himc = ImmGetContext(hwnd);
    if himc.0.is_null() {
        return false;
    }
    let n = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
    let _ = ImmReleaseContext(hwnd, himc);
    n > 0
}

unsafe fn read_imm_string(himc: HIMC, key: IME_COMPOSITION_STRING) -> Option<Vec<u16>> {
    let bytes = ImmGetCompositionStringW(himc, key, None, 0);
    if bytes < 0 {
        return None;
    }
    if bytes == 0 {
        return Some(Vec::new());
    }
    let units = (bytes as usize) / 2 + 2;
    let mut buf = vec![0u16; units];
    let got = ImmGetCompositionStringW(
        himc,
        key,
        Some(buf.as_mut_ptr() as *mut c_void),
        (buf.len() * 2) as u32,
    );
    if got < 0 {
        return None;
    }
    let count = ((got as usize) / 2).min(buf.len());
    buf.truncate(count);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    Some(buf)
}

unsafe fn read_cursor_chars(himc: HIMC) -> Option<usize> {
    let v = ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0);
    if v >= 0 { Some((v & 0xffff) as usize) } else { None }
}

unsafe fn update_ime_position(hwnd: HWND, cursor: (f32, f32), dpi: f32) {
    let himc = ImmGetContext(hwnd);
    if himc.0.is_null() {
        return;
    }
    let scale = dpi / 96.0;
    let mut lf = LOGFONTW::default();
    lf.lfHeight = -(18.0 * scale).round() as i32;
    lf.lfCharSet = FONT_CHARSET(134); // GB2312_CHARSET
    for (slot, ch) in lf.lfFaceName.iter_mut().take(31).zip("Microsoft YaHei".encode_utf16()) {
        *slot = ch;
    }
    let _ = ImmSetCompositionFontW(himc, &lf);

    let mut cr = RECT::default();
    let _ = GetClientRect(hwnd, &mut cr);
    let px = (cursor.0 * scale).round() as i32;
    let py = (cursor.1 * scale).round() as i32;
    let comp_form = COMPOSITIONFORM {
        dwStyle: CFS_FORCE_POSITION,
        ptCurrentPos: POINT { x: px, y: py },
        rcArea: cr,
    };
    let ok_comp = ImmSetCompositionWindow(himc, &comp_form);
    let cand = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_CANDIDATEPOS,
        ptCurrentPos: POINT { x: px, y: py },
        rcArea: RECT::default(),
    };
    let ok_cand = ImmSetCandidateWindow(himc, &cand);
    let _ = ImmReleaseContext(hwnd, himc);
    let _ = (ok_comp, ok_cand);
    // Keep a hidden system caret position as fallback for IME paths that query GetCaretPos().
    let _ = CreateCaret(hwnd, Default::default(), 1, (-(18.0 * scale).round() as i32).max(1) as i32);
    let _ = SetCaretPos(px, py);
}

unsafe fn read_clipboard(hwnd: HWND) -> Option<String> {
    if OpenClipboard(Some(hwnd)).is_err() {
        return None;
    }
    let result = (|| {
        let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let hg = HGLOBAL(h.0);
        let ptr = GlobalLock(hg) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut out = Vec::new();
        for i in 0..65536usize {
            let u = std::ptr::read_volatile(ptr.add(i));
            if u == 0 {
                break;
            }
            out.push(u);
        }
        let _ = GlobalUnlock(hg);
        Some(String::from_utf16_lossy(&out))
    })();
    let _ = CloseClipboard();
    result
}

unsafe fn write_clipboard(hwnd: HWND, text: &str) {
    if OpenClipboard(Some(hwnd)).is_err() {
        return;
    }
    let _ = EmptyClipboard();
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * 2;
    if let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
        let dst = GlobalLock(hg) as *mut u16;
        if !dst.is_null() {
            std::ptr::copy_nonoverlapping(units.as_ptr(), dst, units.len());
            let _ = GlobalUnlock(hg);
            if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(windows::Win32::Foundation::HANDLE(hg.0))).is_ok() {
                let _ = CloseClipboard();
                return;
            }
        }
        let _ = GlobalFree(Some(hg));
    }
    let _ = CloseClipboard();
}

unsafe fn set_caret_from_mouse(hwnd: HWND, state: &mut App, lparam: LPARAM, extend: bool) {
    let scale = state.dpi / 96.0;
    let lx = (lparam.0 as i16) as f32 / scale;
    let ly = ((lparam.0 >> 16) as i16) as f32 / scale;
    if ly < 56.0 {
        if let Some(r) = state.renderer.as_ref() {
            let pos = r.hit_test_input(&state.edit, lx.clamp(INPUT_X, INPUT_RIGHT), ly);
            state.edit.set_caret_rendered(pos, extend);
        }
    } else if state.show_list() && ly >= LIST_TOP {
        let row = ((ly - LIST_TOP) / ROW_H).floor().max(0.0) as usize;
        if row < state.rows.len() {
            state.selected = row;
        }
    }
    state.draw(hwnd);
}

fn key_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

unsafe fn handle_key_down(hwnd: HWND, state: &mut App, vk: u32, msg: u32, wparam: windows::Win32::Foundation::WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if is_ime_composing(hwnd, &state.edit) {
        // Candidate navigation, Space/number selection, Enter/Esc/Backspace belong to the IME.
        return Some(DefWindowProcW(hwnd, msg, wparam, lparam));
    }

    let ctrl = key_down(VK_CONTROL.0);
    let shift = key_down(VK_SHIFT.0);
    let alt = key_down(VK_MENU.0);
    let vk_key = windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk as u16);

    if alt {
        if (VK_0.0 as u32..=VK_9.0 as u32).contains(&vk) || (VK_NUMPAD0.0 as u32..=VK_NUMPAD9.0 as u32).contains(&vk) {
            let digit = if (VK_0.0 as u32..=VK_9.0 as u32).contains(&vk) {
                (vk - VK_0.0 as u32) as usize
            } else {
                (vk - VK_NUMPAD0.0 as u32) as usize
            };
            let idx = if digit == 0 { 9 } else { digit - 1 };
            if state.show_list() && idx < state.rows.len() {
                state.selected = idx;
                state.activate_fake(hwnd, false);
            }
            return Some(LRESULT(0));
        }
        return None; // Let DefWindowProc handle Alt+F4 etc.
    }

    if ctrl {
        if vk == VK_A.0 as u32 {
            state.edit.select_all();
            state.draw(hwnd);
            state.trace("select_all", "");
            return Some(LRESULT(0));
        }
        if vk == VK_C.0 as u32 {
            let s = state.edit.selected_string();
            if !s.is_empty() { write_clipboard(hwnd, &s); }
            return Some(LRESULT(0));
        }
        if vk == VK_X.0 as u32 {
            let s = state.edit.selected_string();
            if !s.is_empty() {
                write_clipboard(hwnd, &s);
                state.edit.delete_selection();
                state.after_edit(hwnd, true, "cut");
            }
            return Some(LRESULT(0));
        }
        if vk == VK_V.0 as u32 {
            if let Some(text) = read_clipboard(hwnd) {
                state.edit.insert_str(&text);
                state.after_edit(hwnd, true, "paste");
            }
            return Some(LRESULT(0));
        }
        if vk == VK_Q.0 as u32 {
            PostQuitMessage(0);
            return Some(LRESULT(0));
        }
        if vk == VK_RETURN.0 as u32 {
            if state.show_list() && !state.rows.is_empty() {
                state.activate_fake(hwnd, true);
            }
            return Some(LRESULT(0));
        }
        return None; // Other Ctrl combos (e.g. Ctrl+Space IME switch) pass to system/IME.
    }

    let handled = match vk_key.0 {
        x if x == VK_UP.0 => {
            if state.show_list() && !state.rows.is_empty() {
                state.selected = if state.selected == 0 { state.rows.len() - 1 } else { state.selected - 1 };
            } else {
                state.browsing = true;
                state.recompute(hwnd);
            }
            state.draw(hwnd);
            state.trace("nav_up", &format!("selected={}", state.selected));
            true
        }
        x if x == VK_DOWN.0 => {
            if state.show_list() && !state.rows.is_empty() {
                state.selected = (state.selected + 1) % state.rows.len();
            } else {
                state.browsing = true;
                state.recompute(hwnd);
            }
            state.draw(hwnd);
            state.trace("nav_down", &format!("selected={}", state.selected));
            true
        }
        x if x == VK_LEFT.0 => { state.edit.move_left(shift); state.draw(hwnd); true }
        x if x == VK_RIGHT.0 => { state.edit.move_right(shift); state.draw(hwnd); true }
        x if x == VK_HOME.0 => { state.edit.move_home(shift); state.draw(hwnd); true }
        x if x == VK_END.0 => { state.edit.move_end(shift); state.draw(hwnd); true }
        x if x == VK_BACK.0 => {
            let changed = state.edit.backspace();
            if changed { state.after_edit(hwnd, true, "backspace"); }
            true
        }
        x if x == VK_DELETE.0 => {
            let changed = state.edit.delete_forward();
            if changed { state.after_edit(hwnd, true, "delete"); }
            true
        }
        x if x == VK_INSERT.0 => {
            if shift {
                if let Some(text) = read_clipboard(hwnd) {
                    state.edit.insert_str(&text);
                    state.after_edit(hwnd, true, "paste_insert");
                }
            }
            true
        }
        x if x == VK_RETURN.0 => {
            if state.show_list() && !state.rows.is_empty() {
                state.activate_fake(hwnd, false);
            }
            true
        }
        x if x == VK_ESCAPE.0 => {
            state.hide(hwnd);
            true
        }
        x if x == 9 => true, // single-line input: ignore Tab
        _ => false,
    };
    if handled { Some(LRESULT(0)) } else { None }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        let ptr = cs.lpCreateParams as isize;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if ptr == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *(ptr as *mut App);

    match msg {
        WM_CREATE => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1), // D2D paints full opaque client; never erase background.
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            state.draw(hwnd);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => LRESULT(0), // Repaint comes via WM_PAINT; avoid redundant draws during SetWindowPos.
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_HOTKEY if wparam.0 as i32 == HOTKEY_ID => {
            state.trace("hotkey", "");
            if IsWindowVisible(hwnd).as_bool() {
                state.hide(hwnd);
            } else {
                state.show(hwnd);
            }
            LRESULT(0)
        }
        WM_WAKE => {
            if !IsWindowVisible(hwnd).as_bool() {
                state.show(hwnd);
            }
            LRESULT(0)
        }
        WM_ACTIVATE | WM_KILLFOCUS | WM_ACTIVATEAPP | WM_NCACTIVATE => {
            let inactive = if msg == WM_ACTIVATE || msg == WM_ACTIVATEAPP {
                (wparam.0 & 0xffff) as u32 == WA_INACTIVE
            } else {
                wparam.0 == 0
            };
            if inactive && IsWindowVisible(hwnd).as_bool() {
                let _ = PostMessageW(Some(hwnd), WM_CHECK_BLUR, wparam, LPARAM(0));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CHECK_BLUR => {
            if IsWindowVisible(hwnd).as_bool() {
                let fg = GetForegroundWindow();
                if fg != hwnd {
                    state.hide(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam.0 >> 16) & 0xffff) as f32;
            if new_dpi > 0.0 {
                state.dpi = new_dpi;
                if let Some(r) = state.renderer.as_mut() { r.set_dpi(new_dpi); }
            }
            if lparam.0 != 0 {
                let r = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            state.draw(hwnd);
            LRESULT(0)
        }
        WM_IME_SETCONTEXT => {
            // Suppress the default composition window; candidate windows stay enabled.
            let filtered = LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
            DefWindowProcW(hwnd, msg, wparam, filtered)
        }
        WM_IME_STARTCOMPOSITION => {
            state.edit.begin_composition();
            let pos = state.ime_anchor_dip(); update_ime_position(hwnd, pos, state.dpi);
            state.draw(hwnd);
            state.trace("ime_start", "");
            LRESULT(0)
        }
        WM_IME_COMPOSITION => {
            let flags = lparam.0 as u32;
            let himc = ImmGetContext(hwnd);
            if himc.0.is_null() {
                return LRESULT(0);
            }
            let mut query_changed = false;
            if flags == 0 {
                state.edit.cancel_composition();
                query_changed = true;
            } else {
                if flags & GCS_RESULTSTR.0 != 0 {
                    if let Some(res) = read_imm_string(himc, GCS_RESULTSTR) {
                        if !res.is_empty() {
                            state.edit.commit_result(res);
                            query_changed = true;
                        } else {
                            state.edit.cancel_composition();
                            query_changed = true;
                        }
                    }
                }
                if flags & GCS_COMPSTR.0 != 0 {
                    query_changed = true;
                    if let Some(comp) = read_imm_string(himc, GCS_COMPSTR) {
                        let prev_cursor = state.edit.comp_cursor;
                        let cursor = if flags & GCS_CURSORPOS.0 != 0 {
                            read_cursor_chars(himc)
                        } else if flags & CS_NOMOVECARET != 0 {
                            let mut c = prev_cursor;
                            while c < comp.len() && (comp[c] & 0xFC00) == 0xDC00 { c += 1; }
                            Some((0..c).filter(|&i| (comp[i] & 0xFC00) != 0xDC00).count())
                        } else {
                            None
                        };
                        state.edit.set_composition(comp, cursor);
                    }
                } else if flags & CS_INSERTCHAR != 0 && !state.edit.comp.is_empty() {
                    state.edit.set_composition_cursor_units(state.edit.comp.len());
                }
            }
            let _ = ImmReleaseContext(hwnd, himc);
            state.after_edit(hwnd, query_changed, &format!("ime_comp flags=0x{flags:x}"));
            LRESULT(0)
        }
        WM_IME_ENDCOMPOSITION => {
            state.edit.cancel_composition();
            state.after_edit(hwnd, true, "ime_end");
            LRESULT(0)
        }
        WM_IME_NOTIFY => {
            if wparam.0 as u32 == IMN_SETCANDIDATEPOS {
                // Do not call ImmSetCandidateWindow here (would re-emit this notify).
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_IME_CHAR => LRESULT(0), // Committed via GCS_RESULTSTR; never double-insert.
        WM_KEYDOWN => handle_key_down(hwnd, state, wparam.0 as u32, msg, wparam, lparam)
            .unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam)),
        WM_SYSKEYDOWN => {
            if is_ime_composing(hwnd, &state.edit) {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            } else if key_down(VK_MENU.0) && (VK_0.0 as u32..=VK_9.0 as u32).contains(&(wparam.0 as u32)) {
                handle_key_down(hwnd, state, wparam.0 as u32, msg, wparam, lparam)
                    .unwrap_or(LRESULT(0))
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_KEYUP | WM_SYSKEYUP => DefWindowProcW(hwnd, msg, wparam, lparam),
        WM_SYSCHAR => DefWindowProcW(hwnd, msg, wparam, lparam),
        WM_CHAR => {
            let code = (wparam.0 & 0xffff) as u16;
            if (0xD800..=0xDBFF).contains(&code) {
                state.pending_high = Some(code);
                return LRESULT(0);
            }
            if (0xDC00..=0xDFFF).contains(&code) {
                if let Some(hi) = state.pending_high.take() {
                    state.edit.insert_committed(&[hi, code]);
                    state.after_edit(hwnd, true, "char_surrogate");
                    return LRESULT(0);
                }
                return LRESULT(0);
            }
            state.pending_high = None;
            if code >= 32 && code != 127 {
                let mut units = [0u16; 2];
                let s = char::from_u32(code as u32).unwrap_or('\u{fffd}').encode_utf16(&mut units);
                state.edit.insert_committed(s);
                state.after_edit(hwnd, true, "wm_char");
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            let pos = state.ime_anchor_dip(); update_ime_position(hwnd, pos, state.dpi);
            state.draw(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
            state.mouse_drag = true;
            SetCapture(hwnd);
            set_caret_from_mouse(hwnd, state, lparam, key_down(VK_SHIFT.0));
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.mouse_drag {
                set_caret_from_mouse(hwnd, state, lparam, true);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if state.mouse_drag {
                set_caret_from_mouse(hwnd, state, lparam, false);
            }
            state.mouse_drag = false;
            let _ = ReleaseCapture();
            LRESULT(0)
        }
        WM_CLOSE => {
            state.hide(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            if state.hotkey_registered {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
                state.hotkey_registered = false;
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class_w = wide(WINDOW_CLASS);
        let mutex_w = wide(MUTEX_NAME);
        let mutex = match CreateMutexW(None, true, PCWSTR(mutex_w.as_ptr())) {
            Ok(h) => h,
            Err(_) => return,
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let existing = FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR(wide(WINDOW_TITLE).as_ptr()));
            if let Ok(h) = existing {
                let _ = PostMessageW(Some(h), WM_WAKE, windows::Win32::Foundation::WPARAM(0), LPARAM(0));
            }
            let _ = CloseHandle(mutex);
            return;
        }

        let hmodule = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(_) => {
                let _ = CloseHandle(mutex);
                return;
            }
        };
        let hinst = HINSTANCE(hmodule.0);
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: Default::default(),
            hCursor: cursor,
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
        };
        if RegisterClassW(&wc) == 0 {
            let _ = CloseHandle(mutex);
            return;
        }

        let cfg = load_config();
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut dx = 96u32;
        let mut dy = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let dpi = dx as f32;
        let scale = dpi / 96.0;
        let pw = (WIN_W * scale).round() as i32;
        let ph = (CHROME_H * scale).round() as i32;
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT::default(),
            rcWork: RECT::default(),
            dwFlags: 0,
        };
        let _ = GetMonitorInfoW(hmon, &mut mi);
        let ww = mi.rcWork.right - mi.rcWork.left;
        let wh = mi.rcWork.bottom - mi.rcWork.top;

        let mut app = Box::new(App::new(cfg, dpi));
        let app_ptr = (&mut *app) as *mut App as *const c_void;
        let title_w = wide(WINDOW_TITLE);
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            mi.rcWork.left + (ww - pw).max(0) / 2,
            mi.rcWork.top + (wh - ph).max(0) / 2,
            pw,
            ph,
            None,
            None,
            Some(hinst),
            Some(app_ptr),
        ) {
            Ok(h) => h,
            Err(_) => {
                let _ = CloseHandle(mutex);
                return;
            }
        };

        app.last_hwnd = hwnd.0 as isize;

        // Rounded corners (Win11) and subtle shadow without transparent blur.
        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const c_void,
            std::mem::size_of_val(&pref) as u32,
        );
        let margins = MARGINS { cxLeftWidth: 1, cxRightWidth: 1, cyTopHeight: 1, cyBottomHeight: 1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        let (mods, vk) = parse_accelerator(&app.cfg.accelerator)
            .unwrap_or((MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32));
        if RegisterHotKey(Some(hwnd), HOTKEY_ID, mods, vk).is_ok() {
            app.hotkey_registered = true;
            app.trace("init", &format!("hwnd=0x{:x} hotkey={} registered=1", hwnd.0 as usize, app.cfg.accelerator));
        } else {
            let fallback = (MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32);
            if RegisterHotKey(Some(hwnd), HOTKEY_ID, fallback.0, fallback.1).is_ok() {
                app.hotkey_registered = true;
                app.trace("init", &format!("hwnd=0x{:x} hotkey=fallback registered=1", hwnd.0 as usize));
            } else {
                app.trace("init", &format!("hwnd=0x{:x} hotkey registered=0", hwnd.0 as usize));
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = DestroyWindow(hwnd);
        app.renderer = None;
        drop(app);
        let _ = CloseHandle(mutex);
    }
}
