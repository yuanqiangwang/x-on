//! Acrylic material application (DWM system backdrop) and environment fallback detection.
//!
//! Only the main window uses this module; right-click / tray menus stay opaque.

use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmFlush, DwmIsCompositionEnabled, DwmSetWindowAttribute,
    DWMWA_SYSTEMBACKDROP_TYPE, DWM_SYSTEMBACKDROP_TYPE, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows::Win32::UI::Accessibility::{HIGHCONTRASTW, HCF_HIGHCONTRASTON};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, IsWindowVisible, SystemParametersInfoW, SPI_GETHIGHCONTRAST,
    SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SM_REMOTESESSION,
};

use xon_core::config::MaterialPref;

pub const REASON_API_FAILED: &str = "backdrop_api_failed";
pub const REASON_UNSUPPORTED: &str = "backdrop_unsupported";
pub const REASON_TRANSPARENCY: &str = "transparency_disabled";
pub const REASON_HIGH_CONTRAST: &str = "high_contrast";
pub const REASON_REMOTE_SESSION: &str = "remote_session";

// SPI_GETTRANSPARENT (winuser.h 0x1024) is not exported by win32metadata.
const SPI_GETTRANSPARENT_RAW: u32 = 0x1024;

/// Map test-only override codes (`WM_TEST_MATERIAL_FALLBACK`) to reason strings.
pub fn fallback_for_test_code(code: u32) -> Option<&'static str> {
    match code {
        1 => Some(REASON_API_FAILED),
        2 => Some(REASON_UNSUPPORTED),
        3 => Some(REASON_TRANSPARENCY),
        4 => Some(REASON_HIGH_CONTRAST),
        5 => Some(REASON_REMOTE_SESSION),
        _ => None,
    }
}

/// Effective material from requested preference and detected fallback reason.
pub fn effective_material(pref: MaterialPref, reason: Option<&'static str>) -> MaterialPref {
    match pref {
        MaterialPref::Acrylic if reason.is_none() => MaterialPref::Acrylic,
        _ => MaterialPref::Opaque,
    }
}

/// Backdrop attribute sequence for enabling Acrylic depending on window visibility.
/// A hidden window just sets TRANSIENTWINDOW; a visible window toggles NONE -> TRANSIENTWINDOW
/// because DWM unmounts a layered window's backdrop visual on SW_HIDE and ignores setting
/// DWMWA_SYSTEMBACKDROP_TYPE to its already-cached value on the next ShowWindow.
fn acrylic_backdrop_sequence(visible: bool) -> [DWM_SYSTEMBACKDROP_TYPE; 2] {
    if visible {
        [DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW]
    } else {
        [DWMSBT_TRANSIENTWINDOW, DWMSBT_TRANSIENTWINDOW]
    }
}

/// Apply or remove the DWM system backdrop for the main window.
/// `force_invalid_type` (test hook only) passes an invalid attribute ID to `DwmSetWindowAttribute`
/// so the real OS API failure branch (`backdrop_api_failed`) can be exercised without mocks.
pub fn apply_backdrop(hwnd: windows::Win32::Foundation::HWND, acrylic: bool, force_invalid_type: bool) -> windows::core::Result<()> {
    unsafe {
        if acrylic {
            if force_invalid_type {
                let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
                DwmExtendFrameIntoClientArea(hwnd, &m)?;
                // Test hook: real DwmSetWindowAttribute OS failure with an unknown attribute ID.
                let bad_attr = windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(9999);
                let st = DWMSBT_TRANSIENTWINDOW;
                return DwmSetWindowAttribute(
                    hwnd,
                    bad_attr,
                    &st as *const DWM_SYSTEMBACKDROP_TYPE as *const c_void,
                    std::mem::size_of_val(&st) as u32,
                );
            }
            let visible = IsWindowVisible(hwnd).as_bool();
            let seq = acrylic_backdrop_sequence(visible);
            let set_st = |st: DWM_SYSTEMBACKDROP_TYPE| {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    &st as *const DWM_SYSTEMBACKDROP_TYPE as *const c_void,
                    std::mem::size_of_val(&st) as u32,
                )
            };
            set_st(seq[0])?;
            if visible {
                // Commit the DWMSBT_NONE removal in DWM before re-asserting TRANSIENTWINDOW.
                // Without this flush both writes can land in one composition batch and DWM
                // coalesces 3 -> 1 -> 3 into a no-op, leaving no backdrop visual mounted.
                let _ = DwmFlush();
            }
            let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            DwmExtendFrameIntoClientArea(hwnd, &m)?;
            set_st(seq[1])?;
            if visible {
                let _ = DwmFlush();
            }
            Ok(())
        } else {
            let st = DWMSBT_NONE;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &st as *const DWM_SYSTEMBACKDROP_TYPE as *const c_void,
                std::mem::size_of_val(&st) as u32,
            )?;
            let m = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: 0 };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
            Ok(())
        }
    }
}

/// Real environment fallback check for Acrylic. Priority order is deterministic.
pub fn detect_fallback_reason(want_acrylic: bool) -> Option<&'static str> {
    if !want_acrylic {
        return None;
    }
    if is_remote_session() {
        return Some(REASON_REMOTE_SESSION);
    }
    if is_high_contrast() {
        return Some(REASON_HIGH_CONTRAST);
    }
    if !transparency_enabled() {
        return Some(REASON_TRANSPARENCY);
    }
    if !dwm_supported() {
        return Some(REASON_UNSUPPORTED);
    }
    None
}

fn is_remote_session() -> bool {
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

fn is_high_contrast() -> bool {
    unsafe {
        let mut hc = HIGHCONTRASTW {
            cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let ok = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut HIGHCONTRASTW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        ok.is_ok() && (hc.dwFlags.0 & HCF_HIGHCONTRASTON.0) != 0
    }
}

fn dwm_supported() -> bool {
    unsafe { DwmIsCompositionEnabled().map(|b| b.as_bool()).unwrap_or(false) }
}

fn transparency_enabled() -> bool {
    unsafe {
        let mut enabled: u32 = 1;
        let r = SystemParametersInfoW(
            SYSTEM_PARAMETERS_INFO_ACTION(SPI_GETTRANSPARENT_RAW),
            0,
            Some(&mut enabled as *mut u32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if r.is_ok() {
            return enabled != 0;
        }
        // Fallback: HKCU Personalize\EnableTransparency (default 1 if absent).
        let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let name = wide("EnableTransparency");
        let mut hkey = HKEY(std::ptr::null_mut());
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut hkey).0 != 0 {
            return true;
        }
        let mut val: u32 = 1;
        let mut cb = 4u32;
        let rc = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            None,
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut cb),
        );
        let _ = RegCloseKey(hkey);
        rc.0 != 0 || val != 0
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_codes_and_effective_mapping_cover_all_five_reasons() {
        let reasons: Vec<&str> = (1..=5).map(|c| fallback_for_test_code(c).unwrap()).collect();
        assert_eq!(reasons, vec![
            "backdrop_api_failed",
            "backdrop_unsupported",
            "transparency_disabled",
            "high_contrast",
            "remote_session",
        ]);
        assert_eq!(fallback_for_test_code(0), None);
        assert_eq!(fallback_for_test_code(6), None);

        for r in reasons {
            assert_eq!(effective_material(MaterialPref::Acrylic, Some(r)), MaterialPref::Opaque);
            assert_eq!(effective_material(MaterialPref::Opaque, Some(r)), MaterialPref::Opaque);
        }
        assert_eq!(effective_material(MaterialPref::Acrylic, None), MaterialPref::Acrylic);
        assert_eq!(effective_material(MaterialPref::Opaque, None), MaterialPref::Opaque);
    }

    #[test]
    fn visible_backdrop_sequence_toggles_none_then_transientwindow() {
        assert_eq!(acrylic_backdrop_sequence(true), [DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW]);
        assert_eq!(acrylic_backdrop_sequence(false), [DWMSBT_TRANSIENTWINDOW, DWMSBT_TRANSIENTWINDOW]);
    }
}
