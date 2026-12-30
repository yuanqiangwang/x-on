//! Native system tray, popup menus, dialogs and shell helpers (Tauri-free).

use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::UI::Controls::{
    TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOG_FLAGS, TDCBF_OK_BUTTON,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_USE_HICON_MAIN,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OPENFILENAMEW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_PATHMUSTEXIST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, SHGetFileInfoW, SHFILEINFOW, SHGFI_FLAGS, NIF_ICON,
    NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIIF_INFO, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, DestroyIcon, GetCursorInfo, LoadCursorW, LoadIconW,
    MessageBoxW, PostMessageW, SetCursor, SetForegroundWindow, ShowCursor,
    TrackPopupMenu, CURSOR_SHOWING, CURSORINFO, HMENU, IDC_ARROW, IDI_APPLICATION, MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_OK, MB_YESNO, IDYES, MF_POPUP, MF_SEPARATOR, MF_STRING, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_NULL,
};

pub const WM_TRAY: u32 = 0x8000 + 0x42; // WM_APP + 0x42

pub const CM_RUN_ADMIN: usize = 101;
pub const CM_REVEAL: usize = 102;
pub const CM_SNIP_COPY: usize = 201;
pub const CM_SNIP_GENERATE: usize = 202;
pub const CM_SNIP_OPEN_ADDRESS: usize = 204;
pub const CM_SNIP_EDIT: usize = 205;
pub const CM_SNIP_DELETE: usize = 206;
pub const CM_SNIP_RENAME: usize = 207;
pub const CM_SNIP_NEW_CHILD: usize = 208;
pub const CM_SNIP_PASTE_DEFAULT: usize = 209;
pub const CM_SNIP_PASTE_APPEND: usize = 210;
pub const CM_SNIP_PASTE_REPLACE: usize = 211;

pub const TID_ADD_PORTABLE: usize = 1001;
pub const TID_OPEN_CONFIG: usize = 1002;
pub const TID_RESCAN: usize = 1003;
pub const TID_CLEAR_USAGE: usize = 1004;
pub const TID_CLEAR_ICONS: usize = 1005;
pub const TID_ABOUT: usize = 1006;
pub const TID_QUIT: usize = 1007;
pub const TID_IMPORT_SNIPPETS: usize = 1008;
pub const TID_NEW_SNIPPET: usize = 1009;

pub enum MenuItem {
    Item(usize, String),
    Sep,
    Sub(String, Vec<MenuItem>),
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn ensure_cursor_ready() {
    unsafe {
        let _ = ReleaseCapture();
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut ci).is_ok() && (ci.flags.0 & CURSOR_SHOWING.0) == 0 {
            ShowCursor(true);
        }
        if let Ok(cur) = LoadCursorW(None, IDC_ARROW) {
            SetCursor(Some(cur));
        }
    }
}

pub fn load_exe_hicon() -> Option<(windows::Win32::UI::WindowsAndMessaging::HICON, bool)> {
    unsafe {
        if let Ok(exe) = std::env::current_exe() {
            let wide_exe: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let mut sfi: SHFILEINFOW = std::mem::zeroed();
            let got = SHGetFileInfoW(
                PCWSTR(wide_exe.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut sfi),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_FLAGS(0x110), // SHGFI_ICON | SHGFI_LARGEICON
            );
            if got != 0 && !sfi.hIcon.0.is_null() {
                return Some((sfi.hIcon, true));
            }
        }
        if let Ok(sys) = LoadIconW(None, IDI_APPLICATION) {
            return Some((sys, false));
        }
        None
    }
}

pub struct Tray {
    hwnd: HWND,
    icon: windows::Win32::UI::WindowsAndMessaging::HICON,
    own_icon: bool,
}

impl Tray {
    pub fn new(hwnd: HWND, tip: &str) -> Self {
        let (icon, own_icon) = load_exe_hicon().unwrap_or((windows::Win32::UI::WindowsAndMessaging::HICON(std::ptr::null_mut()), false));
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon,
            ..Default::default()
        };
        let tip_w = wide(tip);
        let n = tip_w.len().min(127);
        nid.szTip[..n].copy_from_slice(&tip_w[..n]);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        Self { hwnd, icon, own_icon }
    }

    pub fn remove(&mut self) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        if self.own_icon && !self.icon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

unsafe fn append_menu_items(hmenu: HMENU, items: &[MenuItem]) {
    for item in items {
        match item {
            MenuItem::Item(id, label) => {
                let w = wide(label);
                let _ = AppendMenuW(hmenu, MF_STRING, *id, PCWSTR(w.as_ptr()));
            }
            MenuItem::Sep => {
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            MenuItem::Sub(label, sub) => {
                if let Ok(submenu) = CreatePopupMenu() {
                    append_menu_items(submenu, sub);
                    let w = wide(label);
                    let _ = AppendMenuW(hmenu, MF_POPUP, submenu.0 as usize, PCWSTR(w.as_ptr()));
                }
            }
        }
    }
}

/// Build and synchronously show a popup menu. `modal_guard` suppresses blur-hide while open.
pub fn show_popup_menu(hwnd: HWND, items: &[MenuItem], x: i32, y: i32, modal_guard: &mut u32) -> Option<usize> {
    unsafe {
        let Ok(hmenu) = CreatePopupMenu() else { return None };
        append_menu_items(hmenu, items);

        *modal_guard += 1;
        ensure_cursor_ready();
        let _ = SetForegroundWindow(hwnd);
        let ret = TrackPopupMenu(
            hmenu,
            TPM_RETURNCMD | TPM_LEFTALIGN | TPM_RIGHTBUTTON,
            x,
            y,
            None,
            hwnd,
            None,
        );
        *modal_guard = modal_guard.saturating_sub(1);
        ensure_cursor_ready();
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));

        let _ = DestroyMenu(hmenu);
        if ret.0 > 0 { Some(ret.0 as usize) } else { None }
    }
}

pub fn pick_exe_dialog(owner: HWND, modal_guard: &mut u32) -> Option<String> {
    unsafe {
        let mut filter: Vec<u16> = Vec::new();
        filter.extend("可执行文件 (*.exe)".encode_utf16());
        filter.push(0);
        filter.extend("*.exe".encode_utf16());
        filter.push(0);
        filter.push(0);
        let title = wide("添加便携应用");

        let mut buf = vec![0u16; 32768];
        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner,
            lpstrFilter: PCWSTR(filter.as_ptr()),
            lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrTitle: PCWSTR(title.as_ptr()),
            Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY,
            ..Default::default()
        };
        *modal_guard += 1;
        let ok = GetOpenFileNameW(&mut ofn).as_bool();
        *modal_guard = modal_guard.saturating_sub(1);
        if !ok {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]);
        if s.is_empty() { None } else { Some(s) }
    }
}


pub fn show_balloon(hwnd: HWND, title: &str, msg: &str) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    let t: Vec<u16> = title.encode_utf16().take(63).collect();
    nid.szInfoTitle[..t.len()].copy_from_slice(&t);
    let m: Vec<u16> = msg.encode_utf16().take(255).collect();
    nid.szInfo[..m.len()].copy_from_slice(&m);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

pub fn confirm_yes_no(title: &str, msg: &str) -> bool {
    let t = wide(title);
    let m = wide(msg);
    unsafe {
        MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_YESNO | MB_ICONQUESTION) == IDYES
    }
}

pub fn pick_json_dialog(owner: HWND, modal_guard: &mut u32) -> Option<String> {
    unsafe {
        let mut filter: Vec<u16> = Vec::new();
        filter.extend("片段导入模板 (*.json)".encode_utf16());
        filter.push(0);
        filter.extend("*.json".encode_utf16());
        filter.push(0);
        filter.extend("所有文件 (*.*)".encode_utf16());
        filter.push(0);
        filter.extend("*.*".encode_utf16());
        filter.push(0);
        filter.push(0);
        let title = wide("导入片段模板");
        let mut buf = vec![0u16; 32768];
        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner,
            lpstrFilter: PCWSTR(filter.as_ptr()),
            lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrTitle: PCWSTR(title.as_ptr()),
            Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY,
            ..Default::default()
        };
        *modal_guard += 1;
        let ok = GetOpenFileNameW(&mut ofn).as_bool();
        *modal_guard = modal_guard.saturating_sub(1);
        if !ok {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]);
        if s.is_empty() { None } else { Some(s) }
    }
}

pub fn show_about(modal_guard: &mut u32) {
    let version = env!("CARGO_PKG_VERSION");
    let authors = env!("CARGO_PKG_AUTHORS");
    *modal_guard += 1;
    unsafe {
        let mut hicon_opt = load_exe_hicon().map(|(h, _)| h);
        let title = wide("关于 xon");
        let main = wide(&format!("xon {version}"));
        let content = wide(&format!("作者：{authors}"));
        let mut dlg: TASKDIALOGCONFIG = std::mem::zeroed();
        dlg.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
        dlg.hwndParent = HWND(std::ptr::null_mut());
        dlg.dwFlags = TASKDIALOG_FLAGS(TDF_USE_HICON_MAIN.0 | TDF_ALLOW_DIALOG_CANCELLATION.0);
        dlg.dwCommonButtons = TDCBF_OK_BUTTON;
        dlg.pszWindowTitle = PCWSTR(title.as_ptr());
        if let Some(h) = hicon_opt {
            dlg.Anonymous1.hMainIcon = h;
        } else {
            dlg.dwFlags = TASKDIALOG_FLAGS(TDF_ALLOW_DIALOG_CANCELLATION.0);
        }
        dlg.pszMainInstruction = PCWSTR(main.as_ptr());
        dlg.pszContent = PCWSTR(content.as_ptr());

        let mut button = 0i32;
        let shown = TaskDialogIndirect(&dlg, Some(&mut button), None, None);
        if let Some(h) = hicon_opt.take() {
            let _ = DestroyIcon(h);
        }
        if shown.is_err() {
            let body = wide(&format!("xon {version}\n\n作者：{authors}"));
            let _ = MessageBoxW(None, PCWSTR(body.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONINFORMATION);
        }
    }
    *modal_guard = modal_guard.saturating_sub(1);
}

pub fn open_path(path: &str) -> Result<(), String> {
    unsafe {
        let file: Vec<u16> = Path::new(path).as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let verb = wide("open");
        let ret = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWDEFAULT,
        );
        if (ret.0 as isize) > 32 { Ok(()) } else { Err(format!("ShellExecute open failed (code {})", ret.0 as isize)) }
    }
}

pub fn run_elevated(path: &str) -> Result<(), String> {
    unsafe {
        let file: Vec<u16> = Path::new(path).as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let verb = wide("runas");
        let ret = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWDEFAULT,
        );
        if (ret.0 as isize) > 32 { Ok(()) } else { Err(format!("ShellExecute runas failed (code {})", ret.0 as isize)) }
    }
}

pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
    std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", path))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn cursor_pos_screen() -> (i32, i32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}
