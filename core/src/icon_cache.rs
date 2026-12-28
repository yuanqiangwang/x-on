//! Disk icon cache — port of `src-tauri/src/icon_cache.rs` decoupled from `AppHandle`.
//!
//! Disk format is unchanged (`icon-cache.json`, `version: 1`) so the Tauri build and
//! native build can read the same cache files without migration.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::{is_system_uri, store, AppInfo};

const CACHE_FILE: &str = "icon-cache.json";
const TEMP_FILE: &str = "icon-cache.json.tmp";
const FORMAT_VERSION: u32 = 1;
const FLUSH_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Entry {
    stamp: String,
    uri: String,
}

#[derive(Serialize, Deserialize)]
struct FileFormat {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: HashMap<String, Entry>,
}

#[derive(Serialize)]
struct FileFormatRef<'a> {
    version: u32,
    entries: &'a HashMap<String, Entry>,
}

#[derive(Default)]
struct Disk {
    entries: HashMap<String, Entry>,
    dirty: bool,
    last_flush: Option<Instant>,
}

#[derive(Clone)]
pub struct IconCache {
    dir: PathBuf,
    map: Arc<Mutex<HashMap<String, Option<String>>>>,
    disk: Arc<Mutex<Disk>>,
    loaded: Arc<AtomicBool>,
}

impl Default for IconCache {
    fn default() -> Self {
        Self::new(crate::config_dir())
    }
}

impl IconCache {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            map: Arc::new(Mutex::new(HashMap::new())),
            disk: Arc::new(Mutex::new(Disk::default())),
            loaded: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn attach(&self, apps: &mut [AppInfo]) {
        self.ensure_loaded();

        let keep: HashSet<String> = apps.iter().map(|a| key(&a.launch_path)).collect();
        {
            let mut disk = self.disk.lock().unwrap();

            for a in apps.iter_mut() {
                if a.icon.is_some() || is_system_uri(&a.launch_path) {
                    continue;
                }
                if let Some(uri) = pick(&disk.entries, &a.launch_path) {
                    a.icon = Some(uri);
                }
            }

            if !keep.is_empty() {
                let before = disk.entries.len();
                disk.entries.retain(|k, _| keep.contains(k));
                if disk.entries.len() != before {
                    disk.dirty = true;
                }
            }
        }

        self.flush();
    }

    pub fn memory_hits(&self, paths: &[String]) -> (HashMap<String, Option<String>>, Vec<String>) {
        let mut hits = HashMap::new();
        let mut missing = Vec::new();
        let guard = self.map.lock().unwrap();
        for p in paths {
            match guard.get(p) {
                Some(v) => {
                    hits.insert(p.clone(), v.clone());
                }
                None => missing.push(p.clone()),
            }
        }
        (hits, missing)
    }

    pub fn lookup_disk(&self, path: &str) -> Option<String> {
        self.ensure_loaded();
        let disk = self.disk.lock().unwrap();
        pick(&disk.entries, path)
    }

    pub fn remember(&self, got: &HashMap<String, Option<String>>) {
        if let Ok(mut map) = self.map.lock() {
            for (k, v) in got {
                map.insert(k.clone(), v.clone());
            }
        }
        let mut disk = self.disk.lock().unwrap();
        for (k, v) in got {
            if let Some(uri) = v {
                disk.entries.insert(
                    key(k),
                    Entry {
                        stamp: stamp(k),
                        uri: uri.clone(),
                    },
                );
                disk.dirty = true;
            }
        }
    }

    pub fn flush(&self) {
        let text = {
            let mut disk = self.disk.lock().unwrap();
            if !disk.dirty {
                return;
            }
            if let Some(t) = disk.last_flush {
                if t.elapsed() < FLUSH_INTERVAL {
                    return;
                }
            }
            let Ok(text) = serde_json::to_string(&FileFormatRef {
                version: FORMAT_VERSION,
                entries: &disk.entries,
            }) else {
                return;
            };
            disk.dirty = false;
            disk.last_flush = Some(Instant::now());
            text
        };
        write_dir(&self.dir, &text);
    }

    /// Flush unconditionally (ignoring throttle), used before process exit or explicit sync.
    pub fn flush_force(&self) {
        let text = {
            let mut disk = self.disk.lock().unwrap();
            if !disk.dirty {
                return;
            }
            let Ok(text) = serde_json::to_string(&FileFormatRef {
                version: FORMAT_VERSION,
                entries: &disk.entries,
            }) else {
                return;
            };
            disk.dirty = false;
            disk.last_flush = Some(Instant::now());
            text
        };
        write_dir(&self.dir, &text);
    }

    pub fn clear(&self) {
        if let Ok(mut map) = self.map.lock() {
            map.clear();
        }
        {
            let mut disk = self.disk.lock().unwrap();
            disk.entries.clear();
            disk.dirty = false;
            disk.last_flush = Some(Instant::now());
        }
        let text = serde_json::to_string(&FileFormat {
            version: FORMAT_VERSION,
            entries: HashMap::new(),
        })
        .unwrap_or_default();
        write_dir(&self.dir, &text);
    }

    pub fn ensure_loaded(&self) {
        if self.loaded.load(Ordering::Acquire) {
            return;
        }
        let mut disk = self.disk.lock().unwrap();
        if self.loaded.load(Ordering::Acquire) {
            return;
        }
        disk.entries = read_dir(&self.dir);
        self.loaded.store(true, Ordering::Release);
    }
}

fn key(launch_path: &str) -> String {
    launch_path.to_lowercase()
}

fn pick(entries: &HashMap<String, Entry>, launch_path: &str) -> Option<String> {
    let entry = entries.get(&key(launch_path))?;
    (entry.stamp == stamp(launch_path)).then(|| entry.uri.clone())
}

fn stamp(launch_path: &str) -> String {
    if store::is_store_launch_path(launch_path) || is_system_uri(launch_path) {
        return String::new();
    }
    file_stamp(Path::new(launch_path))
}

fn file_stamp(path: &Path) -> String {
    use std::time::UNIX_EPOCH;

    let Ok(meta) = std::fs::metadata(path) else {
        return "-".to_string();
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{mtime}|{}", meta.len())
}

fn read_dir(dir: &Path) -> HashMap<String, Entry> {
    let Ok(text) = std::fs::read_to_string(dir.join(CACHE_FILE)) else {
        return HashMap::new();
    };
    let Ok(file) = serde_json::from_str::<FileFormat>(&text) else {
        return HashMap::new();
    };
    if file.version != FORMAT_VERSION {
        return HashMap::new();
    }
    file.entries
}

fn write_dir(dir: &Path, text: &str) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = dir.join(TEMP_FILE);
    if std::fs::write(&tmp, text).is_err() {
        return;
    }
    if std::fs::rename(&tmp, dir.join(CACHE_FILE)).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xon-iconcache-test-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, bytes: &[u8]) {
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(bytes).unwrap();
        f.sync_all().unwrap();
    }

    fn entry(stamp: &str, uri: &str) -> Entry {
        Entry { stamp: stamp.to_string(), uri: uri.to_string() }
    }

    #[test]
    fn key_is_case_insensitive() {
        assert_eq!(key("C:\\Users\\A\\App.LNK"), key("c:\\users\\a\\app.lnk"));
    }

    #[test]
    fn stamp_of_non_file_launch_paths_is_empty() {
        assert_eq!(stamp("store:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), "");
        assert_eq!(stamp("ms-settings:display"), "");
        assert_eq!(stamp("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), "");
    }

    #[test]
    fn stamp_of_missing_file_is_dash() {
        let missing = std::env::temp_dir().join("xon-definitely-not-here-9f3a.lnk");
        assert_eq!(stamp(&missing.to_string_lossy()), "-");
    }

    #[test]
    fn stamp_changes_when_the_source_file_changes() {
        let dir = temp_dir("stamp");
        let file = dir.join("a.exe");
        write(&file, b"one");
        let p = file.to_string_lossy().to_string();
        let first = stamp(&p);
        assert_ne!(first, "-");

        write(&file, b"a-much-longer-payload");
        assert_ne!(stamp(&p), first);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pick_requires_a_matching_stamp() {
        let dir = temp_dir("pick");
        let file = dir.join("b.exe");
        write(&file, b"payload");
        let p = file.to_string_lossy().to_string();
        let fresh = stamp(&p);

        let mut entries = HashMap::new();
        entries.insert(key(&p), entry(&fresh, "data:image/png;base64,FRESH"));
        assert_eq!(pick(&entries, &p).as_deref(), Some("data:image/png;base64,FRESH"));
        assert!(pick(&entries, &p.to_uppercase()).is_some());

        entries.insert(key(&p), entry("0|0", "data:image/png;base64,STALE"));
        assert_eq!(pick(&entries, &p), None);
        assert_eq!(pick(&entries, "C:\\nope\\nope.exe"), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_roundtrip() {
        let dir = temp_dir("roundtrip");
        let mut entries = HashMap::new();
        entries.insert(
            "c:\\a\\b.lnk".to_string(),
            entry("123|456", "data:image/png;base64,QUJD"),
        );
        let text = serde_json::to_string(&FileFormat { version: FORMAT_VERSION, entries }).unwrap();
        write_dir(&dir, &text);

        let back = read_dir(&dir);
        assert_eq!(back.len(), 1);
        let e = back.get("c:\\a\\b.lnk").expect("key preserved");
        assert_eq!(e.stamp, "123|456");
        assert_eq!(e.uri, "data:image/png;base64,QUJD");
        assert!(!dir.join(TEMP_FILE).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_mismatch_discards_everything() {
        let dir = temp_dir("version");
        let text = r#"{"version":0,"entries":{"a":{"stamp":"","uri":"x"}}}"#;
        write_dir(&dir, text);
        assert!(read_dir(&dir).is_empty());

        write_dir(&dir, "{not json");
        assert!(read_dir(&dir).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
