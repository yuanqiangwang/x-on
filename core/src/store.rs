//! Microsoft Store / UWP apps — port of `src-tauri/src/store.rs` (Tauri-free).

use std::ptr;

pub const LAUNCH_PREFIX: &str = "store:";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct StoreApp {
    pub name: String,
    pub aumid: String,
}

type StoreEnumFn = std::sync::Arc<dyn Fn() -> Vec<StoreApp> + Send + Sync>;
static STORE_ENUM_FN: std::sync::OnceLock<StoreEnumFn> = std::sync::OnceLock::new();

/// Optional custom enumerator (used by the native binary to run UWP enumeration in a
/// short-lived child process so shell/StateRepository DLLs don't stay mapped in the launcher).
pub fn set_store_enumerator<F: Fn() -> Vec<StoreApp> + Send + Sync + 'static>(f: F) {
    let _ = STORE_ENUM_FN.set(std::sync::Arc::new(f));
}

pub fn enumerate_store_apps_dispatch() -> Vec<StoreApp> {
    if let Some(f) = STORE_ENUM_FN.get() {
        f()
    } else {
        enumerate_store_apps()
    }
}

pub fn is_store_launch_path(path: &str) -> bool {
    path.starts_with(LAUNCH_PREFIX)
}

pub fn strip_launch_prefix(path: &str) -> &str {
    path.strip_prefix(LAUNCH_PREFIX).unwrap_or(path)
}

fn aumid_looks_like_path(aumid: &str) -> bool {
    let lower = aumid.to_ascii_lowercase();
    lower.contains('\\') || lower.contains('/') || lower.ends_with(".exe") || lower.ends_with(".lnk")
}

/// RAII guard for COM initialization owned by the current scope.
pub struct ComGuard {
    owned: bool,
    ready: bool,
}

impl ComGuard {
    pub fn apartment() -> Self {
        unsafe {
            use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let ready = hr.is_ok() || hr.0 == 0x8001_0106u32 as i32;
            let owned = hr == windows::core::HRESULT(0);
            Self { owned, ready }
        }
    }
    pub fn is_ready(&self) -> bool {
        self.ready
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.owned {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

pub fn enumerate_store_apps() -> Vec<StoreApp> {
    use std::collections::BTreeSet;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToBSTR;
    use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, BHID_PropertyStore, IEnumShellItems, IShellItem,
        SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY,
    };

    const APP_USER_MODEL_FMTID: windows::core::GUID =
        windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3);
    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY =
        PROPERTYKEY { fmtid: APP_USER_MODEL_FMTID, pid: 5 };
    const PKEY_APP_USER_MODEL_PACKAGE_FAMILY_NAME: PROPERTYKEY =
        PROPERTYKEY { fmtid: APP_USER_MODEL_FMTID, pid: 17 };

    let guard = ComGuard::apartment();
    if !guard.is_ready() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    unsafe {
        let root_wide: Vec<u16> = "shell:AppsFolder"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let folder: IShellItem =
            match SHCreateItemFromParsingName(PCWSTR(root_wide.as_ptr()), Option::<&IBindCtx>::None) {
                Ok(folder) => folder,
                Err(_) => return out,
            };

        let enumerator: IEnumShellItems =
            match folder.BindToHandler(Option::<&IBindCtx>::None, &BHID_EnumItems) {
                Ok(e) => e,
                Err(_) => return out,
            };

        let props = |item: &IShellItem| -> (Option<String>, Option<String>) {
            let Ok(ps): Result<IPropertyStore, _> =
                item.BindToHandler(Option::<&IBindCtx>::None, &BHID_PropertyStore)
            else {
                return (None, None);
            };
            let get = |key: &PROPERTYKEY| -> Option<String> {
                let Ok(pv) = ps.GetValue(key as *const PROPERTYKEY) else { return None };
                let Ok(bstr) = PropVariantToBSTR(&pv) else { return None };
                if bstr.is_empty() {
                    return None;
                }
                let s = String::from_utf16_lossy(&bstr);
                if s.is_empty() { None } else { Some(s) }
            };
            (
                get(&PKEY_APP_USER_MODEL_ID),
                get(&PKEY_APP_USER_MODEL_PACKAGE_FAMILY_NAME),
            )
        };

        loop {
            let mut one: Option<IShellItem> = None;
            let mut fetched: u32 = 0;
            if enumerator
                .Next(std::slice::from_mut(&mut one), Some(&mut fetched))
                .is_err()
            {
                break;
            }
            if fetched == 0 {
                break;
            }
            let Some(item) = one else { continue };

            let Some(name) = (|| {
                let Ok(pwstr) = item.GetDisplayName(SIGDN_NORMALDISPLAY) else {
                    return None;
                };
                let name = pwstr.to_string().ok();
                CoTaskMemFree(Some(pwstr.0.cast()));
                name
            })() else {
                continue;
            };

            let (aumid, package_family) = props(&item);
            let Some(aumid) = aumid else { continue };
            if aumid_looks_like_path(&aumid) {
                continue;
            }
            if package_family.is_none() {
                continue;
            }
            let name = name.trim();
            if name.is_empty() || !seen.insert(aumid.clone()) {
                continue;
            }
            out.push(StoreApp { name: name.to_string(), aumid });
        }
    }

    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn launch(aumid: &str) -> Result<(), String> {
    use windows::core::{IUnknown, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::Shell::{
        AO_NONE, ApplicationActivationManager, IApplicationActivationManager,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let guard = ComGuard::apartment();
    if !guard.is_ready() {
        return Err("COM unavailable on this thread".to_string());
    }

    let aumid_wide: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let activated = CoCreateInstance::<_, IApplicationActivationManager>(
            &ApplicationActivationManager,
            Option::<&IUnknown>::None,
            CLSCTX_LOCAL_SERVER,
        )
        .and_then(|mgr| {
            mgr.ActivateApplication(PCWSTR(aumid_wide.as_ptr()), PCWSTR::null(), AO_NONE)
        })
        .map(|_pid| ());
        if activated.is_ok() {
            return Ok(());
        }

        let shell_path = format!("shell:AppsFolder\\{aumid}");
        let path_wide: Vec<u16> = shell_path.encode_utf16().chain(std::iter::once(0)).collect();
        let ret = ShellExecuteW(
            None,
            PCWSTR::null(),
            PCWSTR(path_wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if (ret.0 as isize) > 32 {
            Ok(())
        } else {
            Err(format!(
                "failed to launch store app {aumid} (code {})",
                ret.0 as isize
            ))
        }
    }
}

/// Resolve `shell:AppsFolder\<AUMID>` to an `HICON` (caller must `DestroyIcon` or pass to hicon conversion).
pub fn hicon_for_aumid(aumid: &str) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{ILFree, SHGetFileInfoW, SHParseDisplayName, SHFILEINFOW};

    let guard = ComGuard::apartment();
    if !guard.is_ready() {
        return None;
    }
    unsafe {
        let shell_path = format!("shell:AppsFolder\\{aumid}");
        let wide: Vec<u16> = shell_path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut pidl: *mut ITEMIDLIST = ptr::null_mut();
        let resolved = SHParseDisplayName(
            PCWSTR(wide.as_ptr()),
            Option::<&windows::Win32::System::Com::IBindCtx>::None,
            &mut pidl,
            0,
            None,
        );
        if resolved.is_err() || pidl.is_null() {
            return None;
        }
        let mut info: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            PCWSTR(pidl as *const u16),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info as *mut SHFILEINFOW),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            windows::Win32::UI::Shell::SHGFI_FLAGS(0x108), // SHGFI_ICON | SHGFI_PIDL
        );
        ILFree(Some(pidl));
        if ok == 0 || info.hIcon.0.is_null() {
            return None;
        }
        Some(info.hIcon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_apps_roundtrip() {
        let apps = enumerate_store_apps();
        assert!(apps.iter().all(|a| !aumid_looks_like_path(&a.aumid)));
        assert!(apps.iter().all(|a| a.aumid.contains('!')));
        if let Some(first) = apps.first() {
            let launch = format!("{LAUNCH_PREFIX}{}", first.aumid);
            assert!(is_store_launch_path(&launch));
            assert_eq!(strip_launch_prefix(&launch), first.aumid);
        }
    }
}
