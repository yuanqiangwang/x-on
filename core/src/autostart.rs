//! Autostart registration via HKCU Run key (compatible with tauri-plugin-autostart / auto-launch).

#[cfg(windows)]
mod imp {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_BINARY, REG_SZ,
    };

    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const STARTUP_APPROVED_KEY: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
    const VALUE_NAME: &str = "xon";
    pub const AUTOSTART_ARGS: &str = "--autostart";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open_subkey(sub: &str) -> Result<HKEY, String> {
        unsafe {
            let mut hkey = HKEY::default();
            let wsub = wide(sub);
            let rc = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wsub.as_ptr()),
                None,
                KEY_SET_VALUE,
                &mut hkey,
            );
            if rc.0 != 0 {
                return Err(format!("RegOpenKeyExW failed ({})", rc.0));
            }
            Ok(hkey)
        }
    }

    pub fn enable(app_path: &str) -> Result<(), String> {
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
            // StartupApproved enabled state ([2, 0, ...] = enabled) like auto-launch does.
            if let Ok(hkey2) = open_subkey(STARTUP_APPROVED_KEY) {
                let approved = [2u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                let _ = RegSetValueExW(hkey2, PCWSTR(name.as_ptr()), None, REG_BINARY, Some(&approved));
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

    pub fn apply(want: bool) -> Result<(), String> {
        if want {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            enable(&exe.to_string_lossy())
        } else {
            disable()
        }
    }
}

#[cfg(windows)]
pub use imp::{apply, AUTOSTART_ARGS};

#[cfg(not(windows))]
pub const AUTOSTART_ARGS: &str = "--autostart";
#[cfg(not(windows))]
pub fn apply(_want: bool) -> Result<(), String> {
    Ok(())
}
