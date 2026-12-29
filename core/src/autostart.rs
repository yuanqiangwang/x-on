//! Autostart registration via HKCU Run key (compatible with tauri-plugin-autostart / auto-launch).

#[cfg(windows)]
mod imp {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY, REG_SAM_FLAGS, REG_SZ,
    };

    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const STARTUP_APPROVED_KEY: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
    const VALUE_NAME: &str = "xon";
    pub const AUTOSTART_ARGS: &str = "--autostart";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open_subkey_access(sub: &str, access: REG_SAM_FLAGS) -> Result<HKEY, String> {
        unsafe {
            let mut hkey = HKEY::default();
            let wsub = wide(sub);
            let rc = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wsub.as_ptr()),
                None,
                access,
                &mut hkey,
            );
            if rc.0 != 0 {
                return Err(format!("RegOpenKeyExW failed ({})", rc.0));
            }
            Ok(hkey)
        }
    }

    fn open_subkey(sub: &str) -> Result<HKEY, String> {
        open_subkey_access(sub, KEY_SET_VALUE)
    }

    fn write_run_value(app_path: &str) -> Result<(), String> {
        let cmdline = if app_path.contains(' ') {
            format!("\"{app_path}\" {AUTOSTART_ARGS}")
        } else {
            format!("{app_path} {AUTOSTART_ARGS}")
        };
        let wcmd = wide(&cmdline);
        let name = wide(VALUE_NAME);
        let bytes: Vec<u8> = wcmd.iter().flat_map(|u| u.to_le_bytes()).collect();
        unsafe {
            let hkey = open_subkey(RUN_KEY)?;
            let rc = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&bytes));
            let _ = RegCloseKey(hkey);
            if rc.0 != 0 {
                return Err(format!("RegSetValueExW failed ({})", rc.0));
            }
        }
        Ok(())
    }

    // StartupApproved enabled state ([2, 0, ...] = enabled) like auto-launch does.
    unsafe fn write_approved_enabled(hkey: HKEY, name: PCWSTR) {
        let approved = [2u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let _ = RegSetValueExW(hkey, name, None, REG_BINARY, Some(&approved));
    }

    pub fn enable(app_path: &str) -> Result<(), String> {
        write_run_value(app_path)?;
        let name = wide(VALUE_NAME);
        if let Ok(hkey2) = open_subkey(STARTUP_APPROVED_KEY) {
            unsafe {
                write_approved_enabled(hkey2, PCWSTR(name.as_ptr()));
                let _ = RegCloseKey(hkey2);
            }
        }
        Ok(())
    }

    pub fn disable() -> Result<(), String> {
        unsafe {
            let hkey = open_subkey(RUN_KEY)?;
            let name = wide(VALUE_NAME);
            let rc = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
            let _ = RegCloseKey(hkey);
            if rc.0 != 0 && rc.0 != 2 {
                // 2 = ERROR_FILE_NOT_FOUND (already absent -> desired state).
                return Err(format!("RegDeleteValueW failed ({})", rc.0));
            }
        }
        Ok(())
    }

    fn current_exe_string() -> Result<String, String> {
        std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }

    /// Explicit in-app toggle: re-enables StartupApproved as well.
    pub fn apply(want: bool) -> Result<(), String> {
        if want {
            enable(&current_exe_string()?)
        } else {
            disable()
        }
    }

    /// Startup reconciliation: fixes the Run command path without overriding a
    /// disable choice made externally (e.g. Windows Task Manager -> Startup apps).
    pub fn reconcile(want: bool) -> Result<(), String> {
        if !want {
            return disable();
        }
        write_run_value(&current_exe_string()?)?;
        unsafe {
            let name = wide(VALUE_NAME);
            let wname = PCWSTR(name.as_ptr());
            if let Ok(hkey) =
                open_subkey_access(STARTUP_APPROVED_KEY, KEY_SET_VALUE | KEY_QUERY_VALUE)
            {
                let mut buf = [0u8; 32];
                let mut len = buf.len() as u32;
                let rc = RegQueryValueExW(
                    hkey,
                    wname,
                    None,
                    None,
                    Some(buf.as_mut_ptr()),
                    Some(&mut len),
                );
                // Only set enabled if the value does not exist yet (rc == 2 = not found).
                if rc.0 == 2 {
                    write_approved_enabled(hkey, wname);
                }
                let _ = RegCloseKey(hkey);
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
pub use imp::{apply, reconcile, AUTOSTART_ARGS};

#[cfg(not(windows))]
pub const AUTOSTART_ARGS: &str = "--autostart";
#[cfg(not(windows))]
pub fn apply(_want: bool) -> Result<(), String> {
    Ok(())
}
#[cfg(not(windows))]
pub fn reconcile(_want: bool) -> Result<(), String> {
    Ok(())
}
