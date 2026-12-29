//! Launcher configuration (`settings.json`, JSON5 with comments) — port of Tauri's config layer.
//!
//! Preserves field-level text patching so user comments and formatting survive
//! `set_theme` / `set_palette`, and records `own_write` so the file watcher can
//! drop self-triggered notifications.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

pub const DEFAULT_ACCELERATOR: &str = "Alt+Space";
pub const DEFAULT_MATERIAL: &str = "opaque";

/// Window material preference (`opaque` | `acrylic`). Stored as text in settings.json
/// so unknown future values never fail JSON parsing; runtime interpretation falls back
/// to `Opaque` for anything unrecognized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialPref {
    Opaque,
    Acrylic,
}

impl MaterialPref {
    pub fn as_str(self) -> &'static str {
        match self {
            MaterialPref::Opaque => "opaque",
            MaterialPref::Acrylic => "acrylic",
        }
    }

    /// Parse config text: case-insensitive, surrounding whitespace ignored, invalid -> Opaque.
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "acrylic" => MaterialPref::Acrylic,
            _ => MaterialPref::Opaque,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SourcesConfig {
    pub start_menu: bool,
    pub portable: bool,
    pub system: bool,
    pub store: bool,
    pub path: bool,
}

impl Default for SourcesConfig {
    fn default() -> Self {
        SourcesConfig {
            start_menu: true,
            portable: false,
            system: false,
            store: false,
            path: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default = "Config::default_accelerator")]
    pub accelerator: String,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub font: String,
    #[serde(default = "Config::default_result_rows")]
    pub result_rows: usize,
    #[serde(default)]
    pub sources: SourcesConfig,
    #[serde(default = "Config::default_theme")]
    pub theme: String,
    #[serde(default = "Config::default_material")]
    pub material: String,
    #[serde(default)]
    pub colors: HashMap<String, String>,
}

impl Config {
    fn default_accelerator() -> String {
        DEFAULT_ACCELERATOR.to_string()
    }
    fn default_result_rows() -> usize {
        6
    }
    fn default_theme() -> String {
        "auto".to_string()
    }
    fn default_material() -> String {
        DEFAULT_MATERIAL.to_string()
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            accelerator: DEFAULT_ACCELERATOR.to_string(),
            autostart: false,
            font: String::new(),
            result_rows: 6,
            sources: SourcesConfig::default(),
            theme: "auto".to_string(),
            material: DEFAULT_MATERIAL.to_string(),
            colors: HashMap::new(),
        }
    }
}

pub const DEFAULT_SETTINGS_TEMPLATE: &str = r#"{
  // 全局唤醒快捷键，改后需重启生效（只在启动时注册）
  "accelerator": "Alt+Space",
  // 开机自启：改后立即生效（写入/删除系统自启项）
  "autostart": false,
  // 界面字体：系统已安装字体名，改后立即生效；留空 = 系统默认字体
  "font": "",
  // 列表最大候选行数：改后立即生效（窗口高度随之自适应）
  "resultRows": 6,
  // 索引数据源：true = 启用，false = 关闭；改后立即生效（自动重建索引）
  // 默认只开「开始菜单快捷方式」，其余四类按需开启
  //   startMenu 开始菜单快捷方式 / portable 便携应用(apps.json)
  //   system 系统功能(ms-settings 等) / store 商店应用 / path PATH 命令
  "sources": {
    "startMenu": true,
    "portable": false,
    "system": false,
    "store": false,
    "path": false
  },
  // 主题：auto = 跟随 Windows 的浅色/深色；也可固定为 light 或 dark。改后立即生效
  "theme": "auto",
  // 窗口材质：opaque = 不透明（默认）；acrylic = 半透明毛玻璃（仅主窗口，右键菜单保持不透明）。改后立即生效
  "material": "opaque",
  // 自定义配色：令牌名 → 任意 CSS 颜色，留空/缺省 = 用当前主题的默认值。改后立即生效
  // 也可在启动器里输入 /theme，从内置配色预设一键套用（会写满下面这些项）
  // 全部 17 项互相独立：改一项不会带动其他项，要整套换色就逐项给
  // 基础：bg / bg-raised / text / text-head / muted / accent
  // 强调族：accent-dim / accent-faint / accent-row / accent-zero / border-raised
  // 中性族：hover / border / sub-on-accent
  // 阴影/辉光：glow-color / shadow-1 / shadow-2
  "colors": {}
}"#;

pub struct ConfigStore {
    pub dir: PathBuf,
    own_write: Mutex<Option<String>>,
}

impl ConfigStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, own_write: Mutex::new(None) }
    }

    pub fn settings_path(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    pub fn is_own_write(&self, text: &str) -> bool {
        self.own_write.lock().unwrap().as_deref() == Some(text)
    }

    pub fn persist_settings(&self, text: &str) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        *self.own_write.lock().unwrap() = Some(text.to_string());
        std::fs::write(self.settings_path(), text).map_err(|e| e.to_string())
    }

    pub fn save_config(&self, cfg: &Config) -> Result<(), String> {
        let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
        self.persist_settings(&text)
    }

    pub fn write_default_template(&self) -> Result<(), String> {
        self.persist_settings(DEFAULT_SETTINGS_TEMPLATE)
    }

    pub fn ensure_settings_exists(&self) {
        let _ = std::fs::create_dir_all(&self.dir);
        if !self.settings_path().exists() {
            let _ = self.write_default_template();
        }
    }

    pub fn load(&self) -> Config {
        load_config_from(&self.dir, self)
    }

    pub fn patch_settings(&self, key: &str, value: &str) -> Result<Config, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let original = std::fs::read_to_string(self.settings_path()).unwrap_or_default();
        let source = if original.trim().is_empty() {
            DEFAULT_SETTINGS_TEMPLATE
        } else {
            original.as_str()
        };
        let text = replace_top_level_field(source, key, value);
        self.persist_settings(&text)?;
        json5::from_str::<Config>(&text).map_err(|e| e.to_string())
    }

    pub fn set_theme(&self, theme: &str) -> Result<Config, String> {
        let value = theme.trim().to_ascii_lowercase();
        if !matches!(value.as_str(), "auto" | "light" | "dark") {
            return Err(format!("未知主题：{theme}（可用：auto / light / dark）"));
        }
        self.patch_settings("theme", &format!("\"{value}\""))
    }

    pub fn set_material(&self, material: &str) -> Result<Config, String> {
        let value = material.trim().to_ascii_lowercase();
        if !matches!(value.as_str(), "opaque" | "acrylic") {
            return Err(format!("未知材质：{material}（可用：opaque / acrylic）"));
        }
        self.patch_settings("material", &format!("\"{value}\""))
    }

    pub fn set_palette(&self, theme: &str, colors: &HashMap<String, String>) -> Result<Config, String> {
        let value = theme.trim().to_ascii_lowercase();
        if !matches!(value.as_str(), "auto" | "light" | "dark") {
            return Err(format!("未知主题：{theme}（可用：auto / light / dark）"));
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let original = std::fs::read_to_string(self.settings_path()).unwrap_or_default();
        let source = if original.trim().is_empty() {
            DEFAULT_SETTINGS_TEMPLATE
        } else {
            original.as_str()
        };
        let text = replace_top_level_field(source, "theme", &format!("\"{value}\""));
        let text = replace_top_level_field(&text, "colors", &format_colors(colors));
        self.persist_settings(&text)?;
        json5::from_str::<Config>(&text).map_err(|e| e.to_string())
    }
}

pub fn load_config_from(dir: &Path, store: &ConfigStore) -> Config {
    let mut cfg = Config::default();
    if std::fs::create_dir_all(dir).is_err() {
        return cfg;
    }

    let settings = dir.join("settings.json");
    if let Ok(text) = std::fs::read_to_string(&settings) {
        if let Ok(parsed) = json5::from_str::<Config>(&text) {
            cfg = parsed;
        }
        return cfg;
    }

    let legacy = dir.join("config.json");
    if let Ok(text) = std::fs::read_to_string(&legacy) {
        if let Ok(parsed) = json5::from_str::<Config>(&text) {
            cfg = parsed;
        }
        let _ = store.save_config(&cfg);
        let _ = std::fs::remove_file(&legacy);
    }
    cfg
}

fn skip_ws_comments(source: &str, mut i: usize) -> usize {
    let bytes = source.as_bytes();
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        return i;
    }
}

fn trim_trailing_ws(bytes: &[u8], start: usize, mut end: usize) -> usize {
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    end
}

fn scan_value_end(source: &str, start: usize) -> usize {
    let bytes = source.as_bytes();
    let first = skip_ws_comments(source, start);
    let compound = bytes.get(first).is_some_and(|b| *b == b'{' || *b == b'[');
    let mut i = first;
    let mut depth = 0i32;
    let mut in_string: Option<u8> = None;
    let mut escaped = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == quote {
                in_string = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => {
                in_string = Some(b);
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                if compound {
                    in_line_comment = true;
                    i += 2;
                } else {
                    break;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                if compound {
                    in_block_comment = true;
                    i += 2;
                } else {
                    break;
                }
            }
            b'{' | b'[' if compound => {
                depth += 1;
                i += 1;
            }
            b'}' | b']' if compound => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    break;
                }
            }
            b',' | b'}' | b']' | b'\n' if !compound => break,
            _ => i += 1,
        }
    }
    trim_trailing_ws(bytes, first, i)
}

fn indent_value(value: &str, indent: &str) -> String {
    if !value.contains('\n') {
        return value.to_string();
    }
    let extra = indent.len().saturating_sub(2);
    if extra == 0 {
        return value.to_string();
    }
    let pad = " ".repeat(extra);
    let mut out = String::with_capacity(value.len() + extra * value.lines().count());
    for (i, line) in value.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(&pad);
        }
        out.push_str(line);
    }
    out
}

pub fn replace_top_level_field(source: &str, key: &str, value: &str) -> String {
    let needle = format!("\"{key}\"");
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let body = line.trim_end_matches(|c: char| c == '\n' || c == '\r');
        let trimmed = body.trim_start();
        if trimmed.starts_with("//") || !trimmed.starts_with(&needle) {
            continue;
        }
        let rest_trimmed = trimmed[needle.len()..].trim_start();
        if !rest_trimmed.starts_with(':') {
            continue;
        }
        let indent = &body[..body.len() - trimmed.len()];
        let colon_offset = body.len() - rest_trimmed.len();
        let value_start = skip_ws_comments(source, line_start + colon_offset + 1);
        let value_end = scan_value_end(source, value_start);
        let value = indent_value(value, indent);
        let mut out = String::with_capacity(source.len() + value.len());
        out.push_str(&source[..value_start]);
        out.push_str(&value);
        out.push_str(&source[value_end..]);
        if !out.ends_with('\n') {
            out.push('\n');
        }
        return out;
    }

    let Some(pos) = source.rfind('}') else {
        return source.to_string();
    };
    let value = indent_value(value, "  ");
    let mut head = source[..pos].trim_end().to_string();
    if !head.ends_with('{') && !head.ends_with(',') {
        head.push(',');
    }
    head.push('\n');
    head.push_str("  ");
    head.push_str(&needle);
    head.push_str(": ");
    head.push_str(&value);
    head.push('\n');
    head.push_str(&source[pos..]);
    if !head.ends_with('\n') {
        head.push('\n');
    }
    head
}

pub fn format_colors(colors: &HashMap<String, String>) -> String {
    let mut entries: Vec<_> = colors.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    if entries.is_empty() {
        return "{}".to_string();
    }
    let mut out = String::from("{");
    for (i, (key, value)) in entries.iter().enumerate() {
        out.push('\n');
        out.push_str("    ");
        out.push_str(&serde_json::to_string(key).expect("string key"));
        out.push_str(": ");
        out.push_str(&serde_json::to_string(value).expect("string value"));
        if i + 1 < entries.len() {
            out.push(',');
        }
    }
    out.push_str("\n  }");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_field_keeps_comments_and_siblings() {
        let src = "{\n  // 主题：auto = 跟随 Windows；也可固定为 light 或 dark。改后立即生效\n  \"theme\": \"auto\",\n  \"resultRows\": 6\n}";
        let out = replace_top_level_field(src, "theme", "\"dark\"");
        assert!(out.contains("\"theme\": \"dark\","), "{out}");
        assert!(out.contains("// 主题：auto = 跟随 Windows"), "{out}");
        assert!(out.contains("\"resultRows\": 6"), "{out}");
        assert_eq!(out.matches("\"theme\":").count(), 1);
    }

    #[test]
    fn replace_field_preserves_missing_comma() {
        let out = replace_top_level_field("{\n  \"theme\": \"auto\"\n}", "theme", "\"light\"");
        assert_eq!(out, "{\n  \"theme\": \"light\"\n}\n");
    }

    #[test]
    fn replace_field_inserts_when_absent() {
        let out = replace_top_level_field("{\n  \"resultRows\": 6\n}", "theme", "\"dark\"");
        assert!(out.contains("\"theme\": \"dark\""));
        let parsed: serde_json::Value = json5::from_str(&out).unwrap();
        assert_eq!(parsed["theme"], "dark");
        assert_eq!(parsed["resultRows"], 6);
    }

    #[test]
    fn replace_field_handles_multiline_object() {
        let src = "{\n  \"theme\": \"dark\",\n  \"colors\": {\n    \"bg\": \"#000000\",\n    \"accent\": \"#00ff00\"\n  },\n  \"resultRows\": 6\n}";
        let out = replace_top_level_field(src, "colors", "{\n    \"bg\": \"#111111\"\n  }");
        let parsed: serde_json::Value = json5::from_str(&out).unwrap();
        assert_eq!(parsed["colors"]["bg"], "#111111");
        assert!(parsed["colors"]["accent"].is_null());
        assert!(out.contains("\"theme\": \"dark\","));
        assert!(out.contains("\"resultRows\": 6"));
    }

    #[test]
    fn sources_default_only_start_menu() {
        let cfg: Config = json5::from_str("{}").unwrap();
        assert_eq!(cfg.sources, SourcesConfig::default());
        let cfg: Config = json5::from_str(r#"{"sources":{"store":true,"startMenu":false}}"#).unwrap();
        assert!(!cfg.sources.start_menu);
        assert!(cfg.sources.store);
        assert!(!cfg.sources.portable);
        assert!(!cfg.sources.system);
        assert!(!cfg.sources.path);
    }

    #[test]
    fn default_template_parses_with_default_sources() {
        let cfg: Config = json5::from_str(DEFAULT_SETTINGS_TEMPLATE).unwrap();
        assert_eq!(cfg.sources, SourcesConfig::default());
        assert_eq!(cfg.result_rows, 6);
        assert_eq!(cfg.material, "opaque");
        assert!(DEFAULT_SETTINGS_TEMPLATE.contains("窗口材质"));
    }

    #[test]
    fn material_defaults_invalid_fallback_and_set_material_keeps_comments() {
        let missing: Config = json5::from_str("{}").unwrap();
        assert_eq!(missing.material, "opaque");
        assert_eq!(MaterialPref::parse(&missing.material), MaterialPref::Opaque);

        let illegal: Config = json5::from_str(r#"{"material": "mica"}"#).unwrap();
        assert_eq!(illegal.material, "mica"); // raw text preserved in struct
        assert_eq!(MaterialPref::parse(&illegal.material), MaterialPref::Opaque); // effective fallback opaque
        assert_eq!(MaterialPref::parse(" Acrylic "), MaterialPref::Acrylic);
        assert_eq!(MaterialPref::parse("opaque"), MaterialPref::Opaque);

        let dir = std::env::temp_dir().join(format!("xon-material-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = ConfigStore::new(dir.clone());
        store.write_default_template().unwrap();
        let updated = store.set_material("acrylic").unwrap();
        assert_eq!(updated.material, "acrylic");
        let text = std::fs::read_to_string(store.settings_path()).unwrap();
        assert!(store.is_own_write(&text));
        assert!(text.contains("// 窗口材质"), "template comment must survive set_material: {text}");
        assert!(text.contains("\"material\": \"acrylic\""), "{text}");
        assert_eq!(json5::from_str::<Config>(&text).unwrap().material, "acrylic");

        assert!(store.set_material("mica").is_err());
        let back = store.set_material("opaque").unwrap();
        assert_eq!(back.material, "opaque");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_colors_roundtrips() {
        let mut colors = HashMap::new();
        colors.insert("bg".to_string(), "#000000".to_string());
        colors.insert("accent".to_string(), "#ff0000".to_string());
        let text = format_colors(&colors);
        let parsed: serde_json::Value = json5::from_str(&text).unwrap();
        assert_eq!(parsed["bg"], "#000000");
        assert_eq!(parsed["accent"], "#ff0000");
        assert_eq!(text, format_colors(&colors));
    }

    #[test]
    fn store_patch_and_own_write_and_legacy_migration() {
        let dir = std::env::temp_dir().join(format!("xon-cfg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Legacy config.json migration
        std::fs::write(dir.join("config.json"), "{ \"theme\": \"dark\", \"resultRows\": 9 }").unwrap();
        let store = ConfigStore::new(dir.clone());
        let cfg = store.load();
        assert_eq!(cfg.theme, "dark");
        assert_eq!(cfg.result_rows, 9);
        assert!(!dir.join("config.json").exists());
        assert!(dir.join("settings.json").exists());

        let updated = store.set_theme("light").unwrap();
        assert_eq!(updated.theme, "light");
        let written = std::fs::read_to_string(store.settings_path()).unwrap();
        assert!(store.is_own_write(&written));

        store.set_palette("dark", &updated.colors).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
