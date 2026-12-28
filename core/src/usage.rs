//! Frecency persistence — `usage.json` (atomic temp-file + rename writes).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_ENTRIES: usize = 200;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageEntry {
    pub count: u32,
    pub last_used: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UsageStore {
    #[serde(default)]
    pub entries: HashMap<String, UsageEntry>,
}

pub fn usage_path(dir: &Path) -> PathBuf {
    dir.join("usage.json")
}

pub fn load_usage(dir: &Path) -> UsageStore {
    std::fs::read_to_string(usage_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_usage(dir: &Path, store: &UsageStore) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    let path = usage_path(dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn record_launch(dir: &Path, path: &str, known: &HashSet<String>) -> UsageStore {
    let mut store = load_usage(dir);
    let now = now_ms();

    let entry = store.entries.entry(path.to_string()).or_insert(UsageEntry {
        count: 0,
        last_used: now,
    });
    entry.count = entry.count.saturating_add(1);
    entry.last_used = now;

    store.entries.retain(|k, _| known.contains(k));

    if store.entries.len() > MAX_ENTRIES {
        let mut ranked: Vec<(String, u32, i64)> = store
            .entries
            .iter()
            .map(|(k, v)| (k.clone(), v.count, v.last_used))
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
        let keep: HashSet<String> = ranked.into_iter().take(MAX_ENTRIES).map(|(k, _, _)| k).collect();
        store.entries.retain(|k, _| keep.contains(k));
    }

    let _ = save_usage(dir, &store);
    store
}

pub fn clear_usage(dir: &Path) -> Result<(), String> {
    let path = usage_path(dir);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_drops_entries_no_longer_in_index() {
        let dir = std::env::temp_dir().join(format!("xon-usage-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut initial = UsageStore::default();
        initial.entries.insert("a".into(), UsageEntry { count: 3, last_used: 1 });
        initial.entries.insert("gone".into(), UsageEntry { count: 9, last_used: 2 });
        save_usage(&dir, &initial).unwrap();

        let known: HashSet<String> = ["a".to_string()].into_iter().collect();
        let after = record_launch(&dir, "a", &known);
        assert!(after.entries.contains_key("a"));
        assert!(!after.entries.contains_key("gone"));
        assert_eq!(after.entries["a"].count, 4);
        assert!(!dir.join("usage.json.tmp").exists());

        clear_usage(&dir).unwrap();
        assert!(load_usage(&dir).entries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
