//! Filesystem watchers (notify 6) for `settings.json` and index sources.
//!
//! Both spawn dedicated background threads that never touch UI state directly;
//! callers pass a closure (typically `PostMessageW(hwnd, WM_...)`) to be invoked.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

/// Watch the config directory non-recursively; fire `on_change` when an event touches `settings.json`.
/// The watcher is kept alive on its thread for the process lifetime.
pub fn start_config_watch<F>(dir: PathBuf, on_change: F) -> notify::Result<()>
where
    F: Fn() + Send + 'static,
{
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&dir);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let mut watcher = match RecommendedWatcher::new(
            move |res: notify::Result<notify::Event>| {
                let Ok(ev) = res else { return };
                if ev.paths.iter().any(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().eq_ignore_ascii_case("settings.json"))
                        .unwrap_or(false)
                }) {
                    let _ = tx.send(());
                }
            },
            notify::Config::default(),
        ) {
            Ok(w) => w,
            Err(_) => return,
        };
        if watcher.watch(&dir, RecursiveMode::NonRecursive).is_err() {
            return;
        }
        while rx.recv().is_ok() {
            on_change();
        }
        drop(watcher);
    });
    Ok(())
}

pub fn start_index_watch<F>(
    menu_roots: Vec<PathBuf>,
    portable_dirs: Vec<PathBuf>,
    on_change: F,
) -> notify::Result<()>
where
    F: Fn() + Send + 'static,
{
    std::thread::spawn(move || {
        let existing_menu: HashSet<PathBuf> = menu_roots.into_iter().filter(|r| r.exists()).collect();
        let existing_portable: HashSet<PathBuf> = portable_dirs.into_iter().filter(|p| p.exists()).collect();

        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let dirs_for_cb: HashSet<PathBuf> = existing_portable
            .iter()
            .chain(existing_menu.iter())
            .cloned()
            .collect();

        let mut watcher: Box<dyn Watcher + Send> = match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            let relevant = ev.paths.iter().any(|p| {
                if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
                    return true;
                }
                p.parent().is_some_and(|parent| dirs_for_cb.contains(parent))
            });
            if relevant {
                let _ = tx.send(());
            }
        }) {
            Ok(w) => Box::new(w),
            Err(_) => return,
        };

        let mut dirs: HashSet<PathBuf> = HashSet::new();
        for root in &existing_menu {
            if watcher.watch(root, RecursiveMode::Recursive).is_ok() {
                dirs.insert(root.clone());
            }
        }
        for d in &existing_portable {
            if existing_menu.contains(d) {
                continue;
            }
            if watcher.watch(d, RecursiveMode::NonRecursive).is_ok() {
                dirs.insert(d.clone());
            }
        }
        if let Some(packages_root) = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("Packages"))
            .filter(|p| p.exists())
        {
            if watcher.watch(&packages_root, RecursiveMode::NonRecursive).is_ok() {
                dirs.insert(packages_root);
            }
        }
        drop(dirs);

        // Debounce bursts into one rebuild after 400 ms of quiet.
        let quiet = Duration::from_millis(400);
        while rx.recv().is_ok() {
            while rx.recv_timeout(quiet).is_ok() {}
            on_change();
        }
        drop(watcher);
    });
    Ok(())
}

/// Convert portable manifest paths into parent directories that exist.
pub fn portable_watch_dirs(manifest_apps: &[(String, Option<String>)]) -> Vec<PathBuf> {
    manifest_apps
        .iter()
        .filter_map(|(p, _)| Path::new(p).parent().map(|d| d.to_path_buf()))
        .filter(|p| p.exists())
        .collect()
}
