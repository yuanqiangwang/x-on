//! Portable-app manifest (`apps.json`) and launching — port of `src-tauri/src/portable.rs`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::AppInfo;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PortableEntry {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PortableManifest {
    pub apps: Vec<PortableEntry>,
}

pub fn manifest_path(dir: &Path) -> PathBuf {
    dir.join("apps.json")
}

pub fn load_manifest(dir: &Path) -> PortableManifest {
    std::fs::read_to_string(manifest_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_manifest(dir: &Path, m: &PortableManifest) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(m).map_err(|e| e.to_string())?;
    std::fs::write(manifest_path(dir), text).map_err(|e| e.to_string())
}

pub fn is_known_portable(dir: &Path, path: &str) -> bool {
    load_manifest(dir).apps.iter().any(|e| e.path == path)
}

/// Append a portable exe to `apps.json` (no-op if already present). Returns true when added.
pub fn add_portable(dir: &Path, path: &str) -> Result<bool, String> {
    let mut m = load_manifest(dir);
    if m.apps.iter().any(|e| e.path == path) {
        return Ok(false);
    }
    m.apps.push(PortableEntry { path: path.to_string(), name: None });
    save_manifest(dir, &m)?;
    Ok(true)
}

pub fn remove_portable(dir: &Path, path: &str) -> Result<(), String> {
    let mut m = load_manifest(dir);
    m.apps.retain(|e| e.path != path);
    save_manifest(dir, &m)
}

pub fn file_stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

pub fn parse_portable(e: &PortableEntry) -> AppInfo {
    let name = e
        .name
        .clone()
        .or_else(|| read_exe_description(Path::new(&e.path)))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| file_stem(&e.path));

    AppInfo {
        name,
        comment: Some("便携应用".to_string()),
        launch_path: e.path.clone(),
        target_path: e.path.clone(),
        icon: None,
        aliases: Vec::new(),
    }
}

pub fn launch_portable(path: &str, as_admin: bool) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWDEFAULT;

    let exe: Vec<u16> = Path::new(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let dir: Vec<u16> = Path::new(path)
        .parent()
        .map(|p| wide_str(&p.to_string_lossy()))
        .unwrap_or_default();

    let op = wide_str(if as_admin { "runas" } else { "open" });
    let ret = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(exe.as_ptr()),
            PCWSTR::null(),
            PCWSTR(dir.as_ptr()),
            SW_SHOWDEFAULT,
        )
    };

    if (ret.0 as isize) <= 32 {
        return Err(format!("ShellExecute failed (code {})", ret.0 as isize));
    }
    Ok(())
}

pub fn read_exe_description(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut handle: u32 = 0;
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), Some(&mut handle)) };
    if size == 0 {
        return None;
    }

    let mut buf = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, buf.as_mut_ptr() as *mut std::ffi::c_void) }.is_err() {
        return None;
    }

    unsafe {
        let mut tr_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut tr_len: u32 = 0;
        let tr_sub = wide_str("\\VarFileInfo\\Translation");
        if VerQueryValueW(
            buf.as_ptr() as *const std::ffi::c_void,
            PCWSTR(tr_sub.as_ptr()),
            &mut tr_ptr,
            &mut tr_len,
        )
        .0 != 0
            && tr_len >= 4
            && !tr_ptr.is_null()
        {
            let first = *(tr_ptr as *const u32);
            let lang = first & 0xFFFF;
            let code = (first >> 16) & 0xFFFF;

            for key in ["FileDescription", "ProductName"] {
                let sub = wide_str(&format!("\\StringFileInfo\\{:04x}{:04x}\\{}", lang, code, key));
                let mut v_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                let mut v_len: u32 = 0;
                if VerQueryValueW(
                    buf.as_ptr() as *const std::ffi::c_void,
                    PCWSTR(sub.as_ptr()),
                    &mut v_ptr,
                    &mut v_len,
                )
                .0 != 0
                    && !v_ptr.is_null()
                {
                    if let Some(s) = read_wide(v_ptr as *const u16) {
                        return Some(s);
                    }
                }
            }
        }
    }
    None
}

unsafe fn read_wide(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let len = (0usize..).take_while(|&i| *ptr.add(i) != 0).count();
    if len == 0 {
        return None;
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    let s = String::from_utf16_lossy(slice).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip_and_dedup_add() {
        let dir = std::env::temp_dir().join(format!("xon-portable-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(add_portable(&dir, "C:\\foo\\bar.exe").unwrap());
        assert!(!add_portable(&dir, "C:\\foo\\bar.exe").unwrap());
        assert!(is_known_portable(&dir, "C:\\foo\\bar.exe"));
        assert_eq!(load_manifest(&dir).apps.len(), 1);
        remove_portable(&dir, "C:\\foo\\bar.exe").unwrap();
        assert!(!is_known_portable(&dir, "C:\\foo\\bar.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
