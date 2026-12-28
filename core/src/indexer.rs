//! Multi-source index builder — 1:1 port of `src-tauri/src/lib.rs` indexing policy.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::config::{ConfigStore, SourcesConfig};
use crate::icon_cache::IconCache;
use crate::portable::{load_manifest, parse_portable};
use crate::{commands, store, system, AppInfo};

const JUNK_KEYWORDS: &[&str] = &[
    // uninstallers
    "uninstall",
    "uninstaller",
    "unins",
    "remove",
    // help / readme / updater links
    "help",
    "readme",
    "update",
    "updater",
    "website",
    // documentation
    "documentation",
    "documents",
    "manual",
    "guide",
    // Chinese doc-noise phrases
    "帮助文档",
    "使用文档",
    "用户手册",
    "使用手册",
    "使用说明",
    // Chinese uninstall / help
    "卸载",
    "卸载程序",
    "卸载工具",
    "帮助",
];

const HELP_TARGET_EXTS: &[&str] = &["chm", "hlp"];

pub fn start_menu_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(p) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Some(p) = std::env::var_os("PROGRAMDATA") {
        roots.push(PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    roots
}

pub fn portable_watch_dirs(dir: &Path) -> Vec<PathBuf> {
    load_manifest(dir)
        .apps
        .iter()
        .filter_map(|e| Path::new(&e.path).parent().map(|p| p.to_path_buf()))
        .filter(|p| p.exists())
        .collect()
}

pub fn parse_lnk(path: &Path) -> AppInfo {
    let display = shell_display_name(path).unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let name = if display.is_empty() { stem.clone() } else { display.clone() };
    let aliases: Vec<String> = if !display.is_empty() && stem != display {
        vec![stem]
    } else {
        vec![]
    };

    let target_path = resolve_lnk_target(path).unwrap_or_default();

    AppInfo {
        name,
        comment: None,
        launch_path: path.to_string_lossy().to_string(),
        target_path,
        icon: None,
        aliases,
    }
}

fn shell_display_name(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_FLAGS};

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info as *mut SHFILEINFOW),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_FLAGS(0x200),
        )
    };
    if ok == 0 {
        return None;
    }
    let end = info
        .szDisplayName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDisplayName.len());
    let s = String::from_utf16_lossy(&info.szDisplayName[..end])
        .trim()
        .to_string();
    if s.is_empty() { None } else { Some(s) }
}

pub fn resolve_lnk_target(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;

    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, IPersistFile, STGM_READ, CLSCTX_INPROC_SERVER,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let guard = store::ComGuard::apartment();
    if !guard.is_ready() {
        return None;
    }
    unsafe {
        let result = (|| -> Option<String> {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let file: IPersistFile = link.cast().ok()?;
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;

            let mut buf = vec![0u16; 65536];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..end]);
            let s = s.trim();
            if s.is_empty() { None } else { Some(s.to_string()) }
        })();
        result
    }
}

fn is_help_target(target_path: &str) -> bool {
    Path::new(target_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| HELP_TARGET_EXTS.iter().any(|h| e.eq_ignore_ascii_case(h)))
}

fn is_junk(name: &str, target_path: &str) -> bool {
    let target_file = Path::new(target_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let hay = format!("{} {}", name, target_file).to_lowercase();
    JUNK_KEYWORDS.iter().any(|k| hay.contains(k))
}

pub fn link_is_valid(target: &str) -> bool {
    if target.is_empty() {
        return true;
    }
    if target.starts_with("\\\\") || target.starts_with("//") {
        return true;
    }
    let p = Path::new(target);
    if p.is_relative() {
        return true;
    }
    if !target.is_ascii() {
        return true;
    }
    p.exists()
}

fn drop_shortcut(a: &AppInfo) -> bool {
    is_help_target(&a.target_path)
        || is_junk(&a.name, &a.target_path)
        || !link_is_valid(&a.target_path)
}

pub(crate) fn index_name_key(name: &str) -> String {
    name.split_whitespace().collect::<String>().to_lowercase()
}

/// Build the complete index snapshot for the five sources.
/// `dir` is the config directory containing `apps.json` and `icon-cache.json`.
pub fn build_index(dir: &Path, sources: &SourcesConfig, cache: Option<&IconCache>) -> Vec<AppInfo> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut apps = Vec::new();

    if sources.start_menu {
        for root in start_menu_roots() {
            if !root.exists() {
                continue;
            }
            for entry in WalkDir::new(root).into_iter().filter_map(|e| e.ok()) {
                if !entry.file_type().is_file() {
                    continue;
                }
                let is_lnk = entry
                    .path()
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
                if !is_lnk {
                    continue;
                }
                let app = parse_lnk(entry.path());
                if drop_shortcut(&app) {
                    continue;
                }
                if !app.target_path.is_empty() && !seen.insert(app.target_path.clone()) {
                    continue;
                }
                apps.push(app);
            }
        }
    }

    if sources.portable {
        let mut seen_portable: HashSet<String> = HashSet::new();
        for e in &load_manifest(dir).apps {
            if !seen_portable.insert(e.path.clone()) {
                continue;
            }
            if !link_is_valid(&e.path) {
                continue;
            }
            apps.push(parse_portable(e));
        }
    }

    if sources.system {
        for f in system::builtin_system_features() {
            let uri = f.uri.to_string();
            apps.push(AppInfo {
                name: f.name.to_string(),
                comment: Some("系统".to_string()),
                launch_path: uri.clone(),
                target_path: uri,
                icon: None,
                aliases: Vec::new(),
            });
        }
    }

    if sources.store {
        let known_names: HashSet<String> = apps.iter().map(|a| index_name_key(&a.name)).collect();
        let mut store_names: HashSet<String> = HashSet::new();
        for f in store::enumerate_store_apps_dispatch() {
            if known_names.contains(&index_name_key(&f.name)) {
                continue;
            }
            if !store_names.insert(index_name_key(&f.name)) {
                continue;
            }
            let uri = format!("{}{}", store::LAUNCH_PREFIX, f.aumid);
            apps.push(AppInfo {
                name: f.name,
                comment: Some("商店应用".to_string()),
                launch_path: uri.clone(),
                target_path: uri,
                icon: None,
                aliases: Vec::new(),
            });
        }
    }

    if sources.path {
        commands::apply_commands(&mut apps);
    }

    if let Some(cache) = cache {
        cache.attach(&mut apps);
    }

    apps
}

pub fn build_index_for_store(store_cfg: &ConfigStore, cache: Option<&IconCache>) -> Vec<AppInfo> {
    let cfg = store_cfg.load();
    build_index(&store_cfg.dir, &cfg.sources, cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, target: &str) -> AppInfo {
        AppInfo {
            name: name.to_string(),
            comment: None,
            launch_path: r"C:\x\app.lnk".to_string(),
            target_path: target.to_string(),
            icon: None,
            aliases: Vec::new(),
        }
    }

    #[test]
    fn help_file_targets_are_junk() {
        for t in [
            r"C:\Program Files\App\help.chm",
            r"C:\App\readme.HLP",
            r"D:\docs\manual.Chm",
        ] {
            assert!(is_help_target(t), "should be help target: {t}");
        }
        for t in [r"C:\App\app.exe", r"C:\Windows\System32\devmgmt.msc", ""] {
            assert!(!is_help_target(t));
        }

        let chm = std::env::temp_dir().join("xon_test_abc.chm");
        std::fs::write(&chm, b"x").unwrap();
        let t = chm.to_string_lossy().to_string();
        assert!(drop_shortcut(&entry("XYZ App", &t)));
        std::fs::remove_file(&chm).ok();
    }

    #[test]
    fn link_validity_policy() {
        assert!(link_is_valid(""));
        assert!(link_is_valid(r"\\server\share\app.exe"));
        assert!(link_is_valid("%APPDATA%\\foo\\app.exe"));
        assert!(link_is_valid(r"C:\非ASCII路径\不存在的app.exe"));
        assert!(link_is_valid("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"));
        assert!(!link_is_valid(r"C:\xon-definitely-missing-dir-12345\app.exe"));
    }

    #[test]
    fn build_default_sources_from_real_start_menu() {
        let tmp = std::env::temp_dir().join(format!("xon-indexer-smoke-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let cache = IconCache::new(tmp.clone());
        let sources = SourcesConfig::default();
        let apps = build_index(&tmp, &sources, Some(&cache));
        // Start menu should have real entries on a Windows dev machine.
        assert!(!apps.is_empty(), "start menu index should not be empty");
        assert!(apps.iter().all(|a| a.launch_path.to_lowercase().ends_with(".lnk")));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
