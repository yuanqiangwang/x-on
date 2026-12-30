//! xon core: pure launcher logic (config, pinyin, matcher, usage, themes, index sources).
//!
//! This crate is Tauri-free. Configuration files (`settings.json`, `apps.json`,
//! `usage.json`, `icon-cache.json`) live in the same directory and use the exact
//! same schema as the Tauri build, so old data works without migration.

pub mod autostart;
pub mod commands;
pub mod config;
pub mod finish;
pub mod icon_cache;
pub mod icons;
pub mod indexer;
pub mod layout;
pub mod matcher;
pub mod palettes;
pub mod pinyin;
pub mod portable;
pub mod slash;
pub mod snippets;
pub mod store;
pub mod system;
pub mod theme;
pub mod usage;
pub mod view;
pub mod watch;

use serde::{Deserialize, Serialize};

/// An entry in the launcher index — identical field names and serde casing to Tauri's `AppInfo`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub launch_path: String,
    pub target_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

/// Default per-app config directory: `%APPDATA%\com.xon.launcher`.
/// `XON_CONFIG_DIR` overrides it for tests / isolated runs so user data is never touched.
pub fn config_dir() -> std::path::PathBuf {
    if let Some(d) = std::env::var_os("XON_CONFIG_DIR") {
        return std::path::PathBuf::from(d);
    }
    if let Some(d) = std::env::var_os("APPDATA") {
        return std::path::PathBuf::from(d).join("com.xon.launcher");
    }
    std::path::PathBuf::from("com.xon.launcher")
}

pub fn is_system_uri(path: &str) -> bool {
    path.starts_with("ms-settings:") || path.starts_with("::{")
}

pub fn is_store_path(path: &str) -> bool {
    path.starts_with("store:")
}
