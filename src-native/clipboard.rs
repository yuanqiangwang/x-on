//! Clipboard exclusion flags, sequence-number guard and paste-to-target.
//!
//! Every snippet payload written to the clipboard carries the official
//! Windows exclusion formats so clipboard history / cloud sync skip it:
//!   ExcludeClipboardContentFromMonitorProcessing
//!   CanIncludeInClipboardHistory = 0
//!   CanUploadToCloudClipboard = 0
//! The clipboard sequence number is returned so the WM_TIMER cleanup only
//! clears the clipboard if the content has not changed since we wrote it.

use std::ffi::c_void;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationValuePattern, UIA_EditControlTypeId,
    UIA_ValuePatternId,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_A, VK_CONTROL, VK_V,
};
use xon_core::snippets::PasteMode;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, IsWindow,
    SetForegroundWindow, GUITHREADINFO,
};

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_clipboard_retry(hwnd: HWND) -> bool {
    for _ in 0..8 {
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    false
}

unsafe fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> bool {
    let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
    let dst = GlobalLock(hg) as *mut u8;
    if dst.is_null() {
        let _ = GlobalFree(Some(hg));
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
    let _ = GlobalUnlock(hg);
    if SetClipboardData(format, Some(HANDLE(hg.0))).is_ok() {
        true
    } else {
        let _ = GlobalFree(Some(hg));
        false
    }
}

/// Write text with all official exclusion formats and return the clipboard
/// sequence number observed after the write.
pub fn write_snippet_text(hwnd: HWND, text: &str) -> Result<u32, String> {
    let f_exclude = unsafe { RegisterClipboardFormatW(PCWSTR(wide_z("ExcludeClipboardContentFromMonitorProcessing").as_ptr())) };
    let f_history = unsafe { RegisterClipboardFormatW(PCWSTR(wide_z("CanIncludeInClipboardHistory").as_ptr())) };
    let f_cloud = unsafe { RegisterClipboardFormatW(PCWSTR(wide_z("CanUploadToCloudClipboard").as_ptr())) };
    if f_exclude == 0 || f_history == 0 || f_cloud == 0 {
        return Err("无法注册剪贴板排除格式".to_string());
    }
    if !open_clipboard_retry(hwnd) {
        return Err("无法打开剪贴板".to_string());
    }
    let mut ok = unsafe { EmptyClipboard() }.is_ok();
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_ne_bytes()).collect();
    if ok {
        ok = unsafe { set_clipboard_bytes(CF_UNICODETEXT.0 as u32, &bytes) };
    }
    if ok {
        let one = 1u32.to_ne_bytes();
        let zero = 0u32.to_ne_bytes();
        ok = unsafe { set_clipboard_bytes(f_exclude, &one) }
            && unsafe { set_clipboard_bytes(f_history, &zero) }
            && unsafe { set_clipboard_bytes(f_cloud, &zero) };
    }
    unsafe {
        let _ = CloseClipboard();
    }
    if !ok {
        return Err("写入剪贴板失败".to_string());
    }
    Ok(unsafe { GetClipboardSequenceNumber() })
}

/// Clear the clipboard only if its sequence number still matches the write we
/// performed 30 seconds ago (user copied something else in between -> keep it).
pub fn clear_if_sequence_matches(hwnd: HWND, expected_seq: u32) -> bool {
    unsafe {
        if GetClipboardSequenceNumber() != expected_seq {
            return false;
        }
        if !open_clipboard_retry(hwnd) {
            return false;
        }
        let ok = EmptyClipboard().is_ok();
        let _ = CloseClipboard();
        ok
    }
}

/// Read CF_UNICODETEXT (used for clipboard spikes/tests only).
#[allow(dead_code)]
pub fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if !open_clipboard_retry(hwnd) {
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
}

/// Hardware-level integrity RID of a process (Medium=8192, High=12288, ...).
fn process_integrity_rid(pid: u32) -> Option<u32> {
    unsafe {
        let own = pid == std::process::id();
        let process = if own {
            GetCurrentProcess()
        } else {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?
        };
        let mut token = HANDLE::default();
        let res = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        if !own {
            let _ = CloseHandle(process);
        }
        res.ok()?;
        let mut needed = 0u32;
        let _ = GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed);
        if needed == 0 {
            let _ = CloseHandle(token);
            return None;
        }
        let mut buf = vec![0u8; needed as usize];
        let res = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr() as *mut c_void),
            needed,
            &mut needed,
        );
        let _ = CloseHandle(token);
        res.ok()?;
        let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sid = label.Label.Sid;
        if sid.0.is_null() {
            return None;
        }
        let count = *GetSidSubAuthorityCount(sid) as u32;
        if count == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, count - 1))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PasteTarget {
    pub hwnd: isize,
    pub pid: u32,
    /// Target runs at a higher integrity level than xon (UIPI blocks
    /// synthetic input) or its integrity could not be verified.
    pub elevated_block: bool,
}

/// Capture the foreground window before xon is shown.
pub fn capture_paste_target(own_hwnd: HWND) -> Option<PasteTarget> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == own_hwnd {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let own_il = process_integrity_rid(std::process::id());
        let target_il = process_integrity_rid(pid);
        let elevated_block = match (own_il, target_il) {
            (Some(a), Some(b)) => b > a,
            _ => true,
        };
        Some(PasteTarget { hwnd: fg.0 as isize, pid, elevated_block })
    }
}

fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Key sequence injected by `send_paste`: Ctrl+V for append, Ctrl+A then Ctrl+V
/// (Ctrl held throughout) for replace.
fn paste_inputs(mode: PasteMode) -> Vec<INPUT> {
    let mut inputs = Vec::with_capacity(6);
    inputs.push(key_input(VK_CONTROL, false));
    if mode == PasteMode::Replace {
        inputs.push(key_input(VK_A, false));
        inputs.push(key_input(VK_A, true));
    }
    inputs.push(key_input(VK_V, false));
    inputs.push(key_input(VK_V, true));
    inputs.push(key_input(VK_CONTROL, true));
    inputs
}

/// Outcome of a paste injection; `actual` may differ from the requested mode when
/// replace was downgraded to plain Ctrl+V because no text input was focused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteOutcome {
    pub sent: u32,
    pub actual: PasteMode,
    pub downgraded: bool,
}

/// UIA summary of the currently focused element (only what the rule needs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiaFocusInfo {
    pub pid: i32,
    pub control_type: i32,
    pub has_value_pattern: bool,
    pub value_read_only: bool,
}

/// Native window classes whose focused child is a real text-edit control.
fn is_native_edit_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c == "edit" || c.starts_with("richedit") || c.starts_with("scintilla")
}

/// Pure decision for whether it is safe to send Ctrl+A before Ctrl+V.
///
/// - Native caret / native edit control class -> text input, Ctrl+A selects text.
/// - Otherwise (browsers render their own caret, so `hwndCaret` is 0) require a
///   UIA `Edit` control belonging to the target process with a writable
///   `ValuePattern`. Dropdown-only `ComboBox`, `Text`/`ListItem` items in Explorer,
///   and web-page `Document` roots do not match, so file lists are never selected.
fn is_text_input_focus(has_caret: bool, edit_class: bool, uia: Option<&UiaFocusInfo>, target_pid: u32) -> bool {
    if has_caret || edit_class {
        return true;
    }
    match uia {
        Some(u) => {
            u.pid == target_pid as i32
                && u.control_type == UIA_EditControlTypeId.0
                && u.has_value_pattern
                && !u.value_read_only
        }
        None => false,
    }
}

fn class_name_of(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// UIA cross-process queries can block if the target hangs; run them on a
/// short-lived worker thread with a timeout so the UI thread never stalls.
fn query_uia_focus(target_hwnd: HWND, timeout_ms: u64) -> Option<UiaFocusInfo> {
    let (tx, rx) = std::sync::mpsc::channel();
    let raw = target_hwnd.0 as usize;
    std::thread::spawn(move || {
        let hwnd = HWND(raw as *mut c_void);
        let info = unsafe { uia_focus_info(hwnd) };
        let _ = tx.send(info);
    });
    rx.recv_timeout(Duration::from_millis(timeout_ms)).ok().flatten()
}

unsafe fn uia_focus_info(target_hwnd: HWND) -> Option<UiaFocusInfo> {
    if GetForegroundWindow() != target_hwnd {
        return None;
    }
    let inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
    let result = (|| {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let el = uia.GetFocusedElement().ok()?;
        let pid = el.CurrentProcessId().ok()?;
        let control_type = el.CurrentControlType().ok()?.0;
        if GetForegroundWindow() != target_hwnd {
            return None;
        }
        let vp = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId);
        let (has_value_pattern, value_read_only) = match vp {
            Ok(p) => (true, p.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true)),
            Err(_) => (false, true),
        };
        Some(UiaFocusInfo { pid, control_type, has_value_pattern, value_read_only })
    })();
    if inited {
        CoUninitialize();
    }
    result
}

fn has_text_focus_now(hwnd: HWND, target_pid: u32) -> bool {
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if tid == 0 || pid != target_pid {
        return false;
    }
    let mut gti = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_err() {
        return false;
    }
    let has_caret = !gti.hwndCaret.0.is_null();
    let edit_class = is_native_edit_class(&class_name_of(gti.hwndFocus));
    if has_caret || edit_class {
        return is_text_input_focus(has_caret, edit_class, None, target_pid);
    }
    let uia = query_uia_focus(hwnd, 150);
    is_text_input_focus(false, false, uia.as_ref(), target_pid)
}

/// Restore focus to the captured target, verify it actually became foreground,
/// then send one paste sequence in a single SendInput call: Ctrl+V for append,
/// Ctrl+A followed by Ctrl+V for `PasteMode::Replace`. Replace is downgraded to
/// plain Ctrl+V when the focused control is not a text input (e.g. a folder file
/// list), so Ctrl+A never selects all files. Never sends keys when focus or
/// integrity checks fail.
pub fn send_paste(target: PasteTarget, mode: PasteMode) -> Result<PasteOutcome, String> {
    if target.elevated_block {
        return Err("目标窗口权限更高（UIPI），已保留剪贴板".to_string());
    }
    let hwnd = HWND(target.hwnd as *mut c_void);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return Err("目标窗口已关闭，已保留剪贴板".to_string());
        }
        let _ = SetForegroundWindow(hwnd);
        let mut confirmed = false;
        for _ in 0..10 {
            if GetForegroundWindow() == hwnd {
                confirmed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if !confirmed {
            return Err("未能确认目标窗口焦点，已保留剪贴板".to_string());
        }
        let mut actual = mode;
        let mut downgraded = false;
        if mode == PasteMode::Replace && !has_text_focus_now(hwnd, target.pid) {
            actual = PasteMode::Append;
            downgraded = true;
        }
        if GetForegroundWindow() != hwnd {
            return Err("焦点在粘贴前发生变化，已保留剪贴板".to_string());
        }
        let inputs = paste_inputs(actual);
        let expected = inputs.len();
        let sent = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        if sent as usize == expected {
            Ok(PasteOutcome { sent, actual, downgraded })
        } else {
            Err(format!("SendInput 仅插入 {sent}/{expected} 个事件，已保留剪贴板"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrity_rid_of_self_is_available() {
        let rid = process_integrity_rid(std::process::id()).expect("own integrity level");
        assert!(rid >= 0x1000, "rid=0x{rid:x}");
    }

    #[test]
    fn elevated_or_dead_target_degrades_before_sending_input() {
        // Higher-integrity (UIPI) target: must return an error, never send keys.
        for mode in [PasteMode::Append, PasteMode::Replace] {
            let err = send_paste(PasteTarget { hwnd: 0, pid: 0, elevated_block: true }, mode).unwrap_err();
            assert!(err.contains("UIPI") && err.contains("保留剪贴板"), "{err}");
            // Non-elevated but already-closed target also degrades before SendInput.
            let err = send_paste(PasteTarget { hwnd: 0, pid: 0, elevated_block: false }, mode).unwrap_err();
            assert!(err.contains("目标窗口已关闭"), "{err}");
        }
    }

    #[test]
    fn paste_input_count_matches_mode() {
        assert_eq!(paste_inputs(PasteMode::Append).len(), 4);
        assert_eq!(paste_inputs(PasteMode::Replace).len(), 6);
    }

    fn uia_edit(pid: i32, read_only: bool) -> UiaFocusInfo {
        UiaFocusInfo { pid, control_type: UIA_EditControlTypeId.0, has_value_pattern: true, value_read_only: read_only }
    }

    #[test]
    fn text_focus_rule_allows_caret_and_editable_edit_but_not_file_lists() {
        let pid = 4242u32;
        // Native edit with caret (incl. Chrome-with-caret never happens, native Edit does).
        assert!(is_text_input_focus(true, false, None, pid));
        assert!(is_text_input_focus(false, true, None, pid));
        assert!(is_native_edit_class("Edit") && is_native_edit_class("RichEdit50W"));
        assert!(!is_native_edit_class("DirectUIHWND") && !is_native_edit_class("Chrome_WidgetWin_1"));

        // Browser / Electron text field (no native caret, UIA Edit + writable ValuePattern).
        assert!(is_text_input_focus(false, false, Some(&uia_edit(4242, false)), pid));
        // Read-only text field: don't Ctrl+A (its text can't be replaced anyway).
        assert!(!is_text_input_focus(false, false, Some(&uia_edit(4242, true)), pid));
        // Element belonging to another process (focus jumped away) is rejected.
        assert!(!is_text_input_focus(false, false, Some(&uia_edit(9999, false)), pid));

        // Explorer file list ("此文件夹为空。" Text item with ValuePattern, or ListItem): no Ctrl+A.
        for ct in [50020, 50007, 50008, 50033] {
            let info = UiaFocusInfo { pid: 4242, control_type: ct, has_value_pattern: true, value_read_only: false };
            assert!(!is_text_input_focus(false, false, Some(&info), pid), "controlType {ct} must not select-all");
        }
        // Non-editable ComboBox (50003) dropdown list: no Ctrl+A.
        let combo = UiaFocusInfo { pid: 4242, control_type: 50003, has_value_pattern: true, value_read_only: false };
        assert!(!is_text_input_focus(false, false, Some(&combo), pid));
        // UIA timed out / failed -> conservative append, never select-all.
        assert!(!is_text_input_focus(false, false, None, pid));
    }

    fn read_format_dword(hwnd: HWND, name: &str) -> Option<u32> {
        unsafe {
            let fmt = RegisterClipboardFormatW(PCWSTR(wide_z(name).as_ptr()));
            if fmt == 0 || !open_clipboard_retry(hwnd) {
                return None;
            }
            let mut out = None;
            if let Ok(h) = GetClipboardData(fmt) {
                let ptr = GlobalLock(HGLOBAL(h.0)) as *const u32;
                if !ptr.is_null() {
                    out = Some(std::ptr::read_volatile(ptr));
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                }
            }
            let _ = CloseClipboard();
            out
        }
    }

    /// Manual spike only (touches the real clipboard): run with
    /// `cargo test --bin xon clipboard_spike -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn clipboard_spike_exclusion_and_clear() {
        let hwnd = HWND(std::ptr::null_mut());
        let prev = read_clipboard_text(hwnd);
        let seq = write_snippet_text(hwnd, "clip-spike-secret").unwrap();
        assert_eq!(read_clipboard_text(hwnd).as_deref(), Some("clip-spike-secret"));
        assert_eq!(unsafe { GetClipboardSequenceNumber() }, seq);
        // Exclusion formats are present with the documented values.
        assert!(read_format_dword(hwnd, "ExcludeClipboardContentFromMonitorProcessing").is_some());
        assert_eq!(read_format_dword(hwnd, "CanIncludeInClipboardHistory"), Some(0));
        assert_eq!(read_format_dword(hwnd, "CanUploadToCloudClipboard"), Some(0));
        // Another write (simulating the user copying something else) changes the
        // sequence number, so a stale cleanup must NOT clear the new content.
        let seq2 = write_snippet_text(hwnd, "user-copied-other").unwrap();
        assert_ne!(seq, seq2);
        assert!(!clear_if_sequence_matches(hwnd, seq));
        assert_eq!(read_clipboard_text(hwnd).as_deref(), Some("user-copied-other"));
        // Matching sequence clears and changes the sequence again.
        assert!(clear_if_sequence_matches(hwnd, seq2));
        assert!(read_clipboard_text(hwnd).is_none());
        assert!(!clear_if_sequence_matches(hwnd, seq2));
        if let Some(t) = prev {
            let _ = write_snippet_text(hwnd, &t);
        }
    }
}
