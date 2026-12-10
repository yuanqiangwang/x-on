mod commands;
mod icon_cache;
mod icons;
mod portable;
mod store;
mod system;
mod usage;

use icon_cache::IconCache;
use portable::{file_stem, launch_portable, load_manifest, parse_portable, save_manifest, PortableEntry};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_opener::OpenerExt;
use walkdir::WalkDir;

const DEFAULT_ACCELERATOR: &str = "Alt+Space";

/// Marks a shortcut as scan noise — uninstallers, help/readme links, updaters.
/// Matched case-insensitively against the shortcut's visible name (`file_stem`)
/// and its resolved target's *file name* only (so a legit app under a folder
/// literally named "update" still survives). Keep this list lean: over-broad
/// entries could drop real apps.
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
    // documentation — English standalone doc links (safe: no real product is
    // named "…documentation"/"…manual"/"…guide")
    "documentation",
    "documents",
    "manual",
    "guide",
    // Chinese doc-noise as *phrases*, deliberately NOT the bare 文档 — that word
    // is part of real apps (腾讯文档 / 金山文档 / 石墨文档) and would drop them.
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

/// The mutable, in-memory app index. Scanned once at startup and cached here.
#[derive(Default)]
struct Index {
    apps: Mutex<Vec<AppInfo>>,
}

impl Index {
    /// Replace the whole index atomically. The index is always a complete
    /// snapshot — never a partial one — so every rebuild funnels through here.
    fn reload(&self, apps: Vec<AppInfo>) {
        *self.apps.lock().unwrap() = apps;
    }
}

/// The tray icon, held so we can swap its menu (the portable submenu changes) via
/// `set_menu` instead of building a second icon.
#[derive(Default)]
struct TrayHandle(Mutex<Option<TrayIcon<tauri::Wry>>>);

/// Tracks the last settings.json text this process wrote itself, so the file
/// watcher can skip the notification caused by our own write (avoiding a
/// write→read→write loop when we persist config on behalf of a tray action).
#[derive(Default)]
struct ConfigWatcher {
    own_write: Mutex<Option<String>>,
}

/// Last autostart value we pushed to the OS, so the file watcher only re-applies
/// when the config actually changed (avoiding redundant enable/disable per save).
#[derive(Default)]
struct AppliedAutostart(Mutex<Option<bool>>);

/// The index filesystem watcher. Held in state (not a bare local) so it lives for
/// the process lifetime, and so the watcher callback can tell whether a change is
/// relevant without re-reading the manifest. `dirs` is the set of folders watched.
#[derive(Default)]
struct IndexWatcher {
    watcher: Mutex<Option<Box<dyn notify::Watcher + Send>>>,
    dirs: Mutex<HashSet<PathBuf>>,
}

/// An entry in the launcher index — a single launchable app.
///
/// `launch_path` is the `.lnk` itself (what we hand to the OS to launch).
/// `target_path` is the shortcut's resolved target, used to deduplicate apps
/// that share a program. `icon` is a base64 PNG data URI, filled lazily by the
/// frontend via the `get_app_icons` command.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub launch_path: String,
    pub target_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// 额外的检索名（如系统工具的英文原生名 "Control Panel"）：参与匹配，前端在列表里
    /// 把它作为副标题显示（中文显示名下补一行原生名）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

/// Launcher settings, read from the app config dir on startup.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(default = "Config::default_accelerator")]
    accelerator: String,
    /// Whether to register the app to launch at login. Off by default; the user
    /// opts in from the tray menu so the app never silently self-starts.
    #[serde(default)]
    autostart: bool,
    /// UI font family, mirroring VS Code's editor.fontFamily: a system font name
    /// the user types into settings.json. Empty means the system default.
    #[serde(default)]
    font: String,
    /// Max results shown in the launcher list; the window height follows it.
    /// Default 6.
    #[serde(default = "Config::default_result_rows")]
    result_rows: usize,
    /// 主题：`"auto"`（默认，跟随 Windows 应用模式）/ `"light"` / `"dark"`。
    /// 后端不解释这个值——解析与落地全在前端（`main.ts::applyTheme`），这里只当
    /// 配置搬运工，顺带把 `settings.json` 的改动热推给窗口。
    #[serde(default = "Config::default_theme")]
    theme: String,
    /// 自定义配色：令牌名 → 任意 CSS 颜色，覆盖当前主题的同名值。
    /// 全部 17 个配色令牌都可覆盖（清单见 DEFAULT_SETTINGS_TEMPLATE），彼此独立、
    /// 不做任何推导。这里只搬运、不校验——合法键名与取值都在前端
    /// （`main.ts::applyColors`），后端插一脚只会多一处需要同步的名单。
    #[serde(default)]
    colors: HashMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            accelerator: DEFAULT_ACCELERATOR.to_string(),
            autostart: false,
            font: String::new(),
            result_rows: Config::default_result_rows(),
            theme: Config::default_theme(),
            colors: HashMap::new(),
        }
    }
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
}

fn load_config(app: &AppHandle) -> Config {
    let mut cfg = Config::default();
    let Some(dir) = app.path().app_config_dir().ok() else {
        return cfg;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return cfg;
    }

    // Preferred: the current settings.json.
    let settings = dir.join("settings.json");
    if let Ok(text) = std::fs::read_to_string(&settings) {
        // JSONC: allow // comments so the user can annotate fields for themselves.
        if let Ok(parsed) = json5::from_str::<Config>(&text) {
            cfg = parsed;
        }
        return cfg;
    }

    // One-time migration from the legacy config.json: read it, write it under the
    // new name, then drop the old file so we never re-read it.
    let legacy = dir.join("config.json");
    if let Ok(text) = std::fs::read_to_string(&legacy) {
        if let Ok(parsed) = json5::from_str::<Config>(&text) {
            cfg = parsed;
        }
        let _ = save_config(app, &cfg);
        let _ = std::fs::remove_file(&legacy);
    }

    cfg
}

/// Persist the launcher config back to `settings.json` in the app config dir.
/// Records the written text so the notifications it triggers on itself are
/// recognized as own-writes and dropped (see `apply_settings`).
/// Write `text` to settings.json and record it as our own write, so the watchdog
/// skips the notification it causes. Every writer funnels through here so the
/// "did we cause this change" bookkeeping lives in one place.
fn persist_settings(app: &AppHandle, text: &str) -> Result<(), String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("settings.json");
    if let Some(state) = app.try_state::<ConfigWatcher>() {
        *state.own_write.lock().unwrap() = Some(text.to_string());
    }
    std::fs::write(&file, text).map_err(|e| e.to_string())
}

fn save_config(app: &AppHandle, cfg: &Config) -> Result<(), String> {
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    persist_settings(app, &text)
}

/// settings.json 的初始模板（VS Code 风格 JSONC）。带注释是刻意的 —— 「哪些字段改后需
/// 重启、哪些立即生效」只有这里说了，它是这个文件唯一的文档。抽成常量是因为
/// `patch_settings` 在文件缺失时也要拿它当底稿。
const DEFAULT_SETTINGS_TEMPLATE: &str = r#"{
  // 全局唤醒快捷键，改后需重启生效（只在启动时注册）
  "accelerator": "Alt+Space",
  // 开机自启：改后立即生效（写入/删除系统自启项）
  "autostart": false,
  // 界面字体：系统已安装字体名，改后立即生效；留空 = 系统默认字体
  "font": "",
  // 列表最大候选行数：改后立即生效（窗口高度随之自适应）
  "resultRows": 6,
  // 主题：auto = 跟随 Windows 的浅色/深色；也可固定为 light 或 dark。改后立即生效
  "theme": "auto",
  // 自定义配色：令牌名 → 任意 CSS 颜色，留空/缺省 = 用当前主题的默认值。改后立即生效
  // 也可在启动器里输入 /theme，从内置配色预设一键套用（会写满下面这些项）
  // 全部 17 项互相独立：改一项不会带动其他项，要整套换色就逐项给
  // 基础：bg / bg-raised / text / text-head / muted / accent
  // 强调族：accent-dim / accent-faint / accent-row / accent-zero / border-raised
  // 中性族：hover / border / sub-on-accent
  // 阴影/辉光：glow-color / shadow-1 / shadow-2
  "colors": {}
}"#;

/// Write the initial settings.json with explanatory comments (VS Code-style JSONC)
/// so a first-time user sees what each field means and which needs a restart.
fn write_default_settings_template(app: &AppHandle) -> Result<(), String> {
    persist_settings(app, DEFAULT_SETTINGS_TEMPLATE)
}

/// 跳过空白与注释，返回下一个有效字符的字节位置（JSON5）。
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

/// 从 `start` 起扫完一个值，返回结束位置（不含尾逗号与尾随空白）。
///
/// 必须能跨行：用户会把 `colors` 写成多行对象，旧实现只替换第一行，会把文件写坏。
/// 字符串里的括号、注释里的逗号都不能打断扫描。
fn scan_value_end(source: &str, start: usize) -> usize {
    let bytes = source.as_bytes();
    let first = skip_ws_comments(source, start);
    let compound = bytes
        .get(first)
        .is_some_and(|b| *b == b'{' || *b == b'[');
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

/// 把按「顶层键缩进 2 空格」格式化的多行值，平移到实际缩进。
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

/// 逐行替换顶层字段的值，**其余文本一个字节都不动**（注释、缩进、字段顺序全保留）。
///
/// 只认「忽略缩进后以 `"key"` 开头」的行，所以注释行永远不会被误伤 —— 模板里的注释恰好
/// 也会提到字段名（如 `// 主题：auto = …`），不跳过 `//` 就可能改错行。
/// 值的扫描跨行进行（见 `scan_value_end`）：`colors` 这类对象字段无论是单行还是多行，
/// 都会整块替换，不会留下旧对象的尾巴。
/// 找不到该字段（用户自己删过）时插到最后一个 `}` 之前；JSON5 允许尾随逗号，不必纠结。
fn replace_top_level_field(source: &str, key: &str, value: &str) -> String {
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
    // 字段不存在：插到最后一个 `}` 之前，保持它是一个合法（JSON5）对象。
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

/// 改 settings.json 里的一个顶层字段，并把改完的结果读回来。
///
/// 为什么不用 `save_config`：它走 `serde_json::to_string_pretty`，会把文件里的注释全部
/// 抹掉 —— 而 `DEFAULT_SETTINGS_TEMPLATE` 写下的那批注释（哪些改后需重启、哪些立即生效）
/// 是这个文件唯一的文档。字段级替换只动目标行，模板注释与用户自己的批注都留着。
///
/// 返回最新 `Config` 是必须的：`persist_settings` 记了 own_write，`apply_settings` 会因此
/// 跳过这次通知（防回环），所以 `settings-changed` **不会**发出来 —— 调用方得拿这个返回值
/// 自己应用，等事件是等不到的。
fn patch_settings(app: &AppHandle, key: &str, value: &str) -> Result<Config, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("settings.json");
    let original = std::fs::read_to_string(&file).unwrap_or_default();
    let source = if original.trim().is_empty() {
        DEFAULT_SETTINGS_TEMPLATE
    } else {
        original.as_str()
    };
    let text = replace_top_level_field(source, key, value);
    persist_settings(app, &text)?;
    json5::from_str::<Config>(&text).map_err(|e| e.to_string())
}

/// The two start-menu roots we crawl: per-user and shared.
fn start_menu_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(p) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Some(p) = std::env::var_os("PROGRAMDATA") {
        roots.push(PathBuf::from(p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    roots
}

/// Parse a `.lnk` into an `AppInfo`. Broken shortcuts resolve to no target —
/// we still index them so the app is launchable from its `.lnk`.
fn parse_lnk(path: &Path) -> AppInfo {
    // 显示名用 shell 本地化名（"控制面板"），原生英文文件名（"Control Panel"）作别名，
    // 这样中文「控制面板」和英文「control panel」都能检索命中。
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

/// Windows 上取一个 shell 项的本地化显示名（`SHGFI_DISPLAYNAME`）。对 .lnk 会解析其
/// 指向目标的本地化名——这正是开始菜单扫描要用它而非 file_stem 的原因（系统工具的
/// 英文文件名 vs 中文显示名）。失败/空时返回 `None`，调用方回退 `file_stem`。
#[cfg(windows)]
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
            SHGFI_FLAGS(0x200), // SHGFI_DISPLAYNAME：本地化显示名，不产生图标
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

#[cfg(not(windows))]
fn shell_display_name(_path: &Path) -> Option<String> {
    None
}

/// 用 Shell 解析一个 `.lnk` 的目标路径 —— 「打开文件所在的位置」与按目标去重都依赖它。
///
/// 为什么不用 `lnk` crate：它只读 `LINK_INFO` 结构，而大量开始菜单快捷方式把目标放在
/// `LINK_TARGET_ID_LIST` 里（钉钉、文件资源管理器…），`lnk` 只能返回空；且它按
/// WINDOWS-1252 解码中文路径会解成乱码。Shell 的 `IShellLinkW::GetPath` 两条路都走，
/// 并回传真正的 Unicode 路径（含中文/非 ASCII 也正确）。
///
/// 解析失败返回 `None`：没有文件目标的 shell 命名空间项（如「控制面板」`::{CLSID}`）
/// 本就无路径可定位，调用方回退到 `.lnk` 自身。
///
/// COM 公寓：复用调用线程已有的公寓，只 `CoUninitialize` 自己开的那个（与 store.rs /
/// icons.rs 同）。`resolve_lnk_target` 会在索引重建时对每个 `.lnk` 各调一次。
#[cfg(windows)]
fn resolve_lnk_target(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;

    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // RPC_E_CHANGED_MODE (0x80010106)：线程已有别的公寓模型，它照样能服务 COM。
        let ready = hr.is_ok() || hr.0 == 0x8001_0106u32 as i32;
        if !ready {
            return None;
        }
        let owned = hr == windows::core::HRESULT(0);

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

            // 65536 u16 (128 KiB) 上堆，长路径也够。pfd 传 null：只需要路径本身。
            // flags = 0 → 由 Shell 展开环境变量，得到可直接定位的真实路径。
            let mut buf = vec![0u16; 65536];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..end]);
            let s = s.trim();
            if s.is_empty() { None } else { Some(s.to_string()) }
        })();

        if owned {
            CoUninitialize();
        }
        result
    }
}

#[cfg(not(windows))]
fn resolve_lnk_target(_path: &Path) -> Option<String> {
    None
}

/// 帮助文件扩展名：指向它们的快捷方式只是文档入口（`.chm` 编译帮助、`.hlp` 旧式
/// WinHelp），不是可启动的应用。开始菜单里这类快捷方式常以产品名命名（不含
/// JUNK_KEYWORDS 里的 doc 关键词），靠关键字拦不住，只能按解析出的目标扩展名判。
const HELP_TARGET_EXTS: &[&str] = &["chm", "hlp"];

/// 目标是指向帮助文件的快捷方式（按扩展名判，见 `HELP_TARGET_EXTS`）。
fn is_help_target(target_path: &str) -> bool {
    Path::new(target_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| HELP_TARGET_EXTS.iter().any(|h| e.eq_ignore_ascii_case(h)))
}

/// True when a shortcut looks like noise (uninstaller / help / updater). Checks
/// the shortcut name and the target's file name so we never match on a folder in
/// the path (e.g. "C:\...\update\app.exe" stays).
fn is_junk(name: &str, target_path: &str) -> bool {
    let target_file = std::path::Path::new(target_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let hay = format!("{} {}", name, target_file).to_lowercase();
    JUNK_KEYWORDS.iter().any(|k| hay.contains(k))
}

/// True when a shortcut's target still looks like a live local resource.
/// "Invalid" means the target parses to a *local absolute path* that no longer
/// exists on disk. Deliberately NOT dropped (return true):
///   - empty target (Shell 解析失败) — the .lnk may still launch;
///   - UNC / network-share paths (\\server\share, //server/share) — a local
///     existence check would be slow and flaky (offline == falsely missing);
///   - relative / no-drive paths (incl. %ENV%) — Shell expands these;
///   - shell-namespace items (::{CLSID}) — exist only in the Shell namespace.
fn link_is_valid(target: &str) -> bool {
    if target.is_empty() {
        return true;
    }
    // UNC / network, or the extended-length prefix \\?\ (local but no drive):
    // treat as unresolvable-here → keep. (starts_with("\\\\") covers "\\?\C:\")
    if target.starts_with("\\\\") || target.starts_with("//") {
        return true;
    }
    let p = Path::new(target);
    // No drive/root (relative, or %ENV%\…) → Shell resolves it → keep.
    if p.is_relative() {
        return true;
    }
    // 本地绝对路径：含非 ASCII（真实中文/日文等路径）时宽容保留 —— 这类路径的存在性
    // 判断偶有环境差异，一律放过，避免误杀装在非 ASCII 路径下的应用（如 微信开发者工具）。
    // 纯 ASCII 目标仍做存在性校验，及时清掉已卸载的条目。
    if !target.is_ascii() {
        return true;
    }
    p.exists()
}

/// True when a Start-Menu shortcut should not be indexed: help-file targets, install/
/// uninstall noise, or a local target that no longer exists (宽松：网络 / 解析失败 /
/// 相对路径保留，见 link_is_valid). One named place for the drop policy of an entry.
fn drop_shortcut(a: &AppInfo) -> bool {
    is_help_target(&a.target_path)
        || is_junk(&a.name, &a.target_path)
        || !link_is_valid(&a.target_path)
}

/// 名字去重的规范化键：忽略大小写与所有空白。同一程序在开始菜单（`.lnk` 的 shell
/// 显示名）和 AppsFolder 里的显示名可能只差一个空格或大小写，比原文会漏过去重。
fn index_name_key(name: &str) -> String {
    name.split_whitespace().collect::<String>().to_lowercase()
}

fn build_index(app: &AppHandle) -> Vec<AppInfo> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut apps = Vec::new();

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
            // Drop shortcuts that are install/uninstall noise, or whose local
            // target no longer exists (see drop_shortcut).
            if drop_shortcut(&app) {
                continue;
            }
            // Dedupe by resolved target: keep the first shortcut for a program.
            if !app.target_path.is_empty() && !seen.insert(app.target_path.clone()) {
                continue;
            }
            apps.push(app);
        }
    }

    // Portable apps (user-specified exes): independent entries, NOT deduped against
    // Start-Menu apps. Only deduped among themselves by path.
    let mut seen_portable: HashSet<String> = HashSet::new();
    for e in &load_manifest(app).apps {
        if !seen_portable.insert(e.path.clone()) {
            continue;
        }
        // 便携 .exe 已被删除 → 不呈现。只拦索引、不改 manifest，用户仍能
        // 在托盘「移除便携应用」里看到并主动摘除。
        if !link_is_valid(&e.path) {
            continue;
        }
        apps.push(parse_portable(e));
    }

    // 系统功能：内置的「系统设置」URI 入口，作为索引的第三类固定数据源。不建子系统，
    // 只 append；启动走现有 open_path（ShellExecuteW），图标走现有首字母兜底，去重用
    // uri 自身（`ms-settings:` / `::{CLSID}` 与文件路径天然不同，不会撞开始菜单去重）。
    for f in crate::system::builtin_system_features() {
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

    // Microsoft Store（打包 / UWP）应用：第四类数据源。商店应用不会往开始菜单目录丢
    // `.lnk`（磁贴由 Shell 依据 Appx 注册生成），只爬 `.lnk` 就会漏掉它们。这里枚举
    // `shell:AppsFolder`，只保留带 PackageFamilyName 的项（打包注册的标记），
    // launch_path 形如 `store:<AUMID>`。其 key 与前三类的文件路径 / URI 天然不同，
    // 不会撞去重；启动不支持提权，见 launch_app。
    //
    // 名字兜底去重：少量打包应用同时也在开始菜单留了 `.lnk`（Python、Outlook、
    // Microsoft Store…），只按 key 去重抓不到它们——同名两行会在列表里重复出现。这里
    // 以「开始菜单/便携/系统」已收录的名字为准，跳过同名的商店行。
    let known_names: HashSet<String> = apps.iter().map(|a| index_name_key(&a.name)).collect();
    let mut store_names: HashSet<String> = HashSet::new();
    for f in crate::store::enumerate_store_apps() {
        if known_names.contains(&index_name_key(&f.name)) {
            continue;
        }
        if !store_names.insert(index_name_key(&f.name)) {
            continue;
        }
        let uri = format!("{}{}", crate::store::LAUNCH_PREFIX, f.aumid);
        apps.push(AppInfo {
            name: f.name,
            comment: Some("商店应用".to_string()),
            launch_path: uri.clone(),
            target_path: uri,
            icon: None,
            aliases: Vec::new(),
        });
    }

    // PATH 命令：第五类数据源，必须放在最后 —— 它先按名字找前四类已有的条目，
    // 命中就只补英文别名（不新增行，`calc` 因此命中的是 Store 的「计算器」），
    // 未命中才追加新条目。顺序反了会退化成"每条命令都多一行"。见 commands.rs。
    crate::commands::apply_commands(&mut apps);

    // 图标：磁盘缓存里仍然新鲜的那部分直接挂到行上，随 `scan_apps` 一起下发 ——
    // 前端首帧渲染就有图标，不必等一次 IPC + 回包后的整表重绘。没命中的保持 `None`，
    // 仍走 `get_app_icons` 的异步提取（首次运行、新装应用、图标刚变过）。
    if let Some(cache) = app.try_state::<IconCache>() {
        cache.attach(app, &mut apps);
    }

    apps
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

    /// 指向 `.chm` / `.hlp` 帮助文档的快捷方式要按扩展名识别为噪音（大小写不敏感），
    /// 正常可执行目标不能误伤。
    #[test]
    fn help_file_targets_are_junk() {
        for t in [
            r"C:\Program Files\App\help.chm",
            r"C:\App\readme.HLP",
            r"D:\docs\manual.Chm",
        ] {
            assert!(is_help_target(t), "应识别为帮助文件: {t}");
        }
        for t in [r"C:\App\app.exe", r"C:\Windows\System32\devmgmt.msc", ""] {
            assert!(!is_help_target(t), "不应识别为帮助文件: {t}");
        }

        // 端到端：一个真实存在、名字/target 都不含其他 JUNK 关键词的 .chm 会被
        // drop_shortcut 丢弃 —— 证明扩展名过滤确实接进了丢弃策略。
        let chm = std::env::temp_dir().join("xon_test_abc.chm");
        std::fs::write(&chm, b"x").unwrap();
        let t = chm.to_string_lossy().to_string();
        assert!(drop_shortcut(&entry("XYZ App", &t)));
        std::fs::remove_file(&chm).ok();
    }

    /// 字段级替换只动目标行：注释、其它字段、缩进全部原样保留 —— 这正是它存在的理由
    /// （`save_config` 那条路会把注释全抹掉）。
    #[test]
    fn replace_field_keeps_comments_and_siblings() {
        let src = r#"{
  // 主题：auto = 跟随 Windows；也可固定为 light 或 dark。改后立即生效
  "theme": "auto",
  "resultRows": 6
}"#;
        let out = replace_top_level_field(src, "theme", "\"dark\"");
        assert!(out.contains(r#""theme": "dark","#), "值应被替换：{out}");
        assert!(out.contains("// 主题：auto = 跟随 Windows"), "注释必须保留：{out}");
        assert!(out.contains("\"resultRows\": 6"), "其它字段不能动：{out}");
        // 注释行里出现的字段名不能被误当成赋值行（模板注释恰好会提字段名）。
        assert_eq!(out.matches("\"theme\":").count(), 1, "只应有一处赋值：{out}");
    }

    /// 原字段没有逗号时不能硬加（会把文件写坏）。
    #[test]
    fn replace_field_preserves_missing_comma() {
        let out = replace_top_level_field("{\n  \"theme\": \"auto\"\n}", "theme", "\"light\"");
        assert_eq!(out, "{\n  \"theme\": \"light\"\n}\n");
    }

    /// 字段被用户删掉时插到最后一个 `}` 之前，且结果仍是合法 JSON5。
    #[test]
    fn replace_field_inserts_when_absent() {
        let out = replace_top_level_field("{\n  \"resultRows\": 6\n}", "theme", "\"dark\"");
        assert!(out.contains("\"theme\": \"dark\""), "应插入新字段：{out}");
        let parsed: serde_json::Value = json5::from_str(&out).expect("插完仍应是合法 JSON5");
        assert_eq!(parsed["theme"], "dark");
        assert_eq!(parsed["resultRows"], 6);
    }

    /// 多行对象必须整块替换：只换第一行会把旧对象的尾巴留在文件里。
    #[test]
    fn replace_field_handles_multiline_object() {
        let src = r##"{
  "theme": "dark",
  "colors": {
    "bg": "#000000",
    "accent": "#00ff00"
  },
  "resultRows": 6
}"##;
        let out = replace_top_level_field(src, "colors", "{\n    \"bg\": \"#111111\"\n  }");
        let parsed: serde_json::Value = json5::from_str(&out).expect("替换后仍应是合法 JSON5");
        assert_eq!(parsed["colors"]["bg"], "#111111");
        assert!(parsed["colors"]["accent"].is_null(), "旧键应被整块移除：{out}");
        assert!(out.contains("\"theme\": \"dark\","));
        assert!(out.contains("\"resultRows\": 6"), "后续字段必须保留：{out}");
    }

    /// `set_palette` 的文本变换组合：先换 theme，再把多行 colors 整块换掉。
    #[test]
    fn palette_write_updates_theme_and_colors() {
        let src = r##"{
  // 配色
  "theme": "auto",
  "colors": {
    "bg": "#000000",
    "accent": "#00ff00"
  },
  "resultRows": 6
}"##;
        let mut colors = HashMap::new();
        colors.insert("bg".to_string(), "#111111".to_string());
        let text = replace_top_level_field(src, "theme", "\"dark\"");
        let text = replace_top_level_field(&text, "colors", &format_colors(&colors));
        let parsed: serde_json::Value = json5::from_str(&text).expect("两次替换后仍应合法");
        assert_eq!(parsed["theme"], "dark");
        assert_eq!(parsed["colors"]["bg"], "#111111");
        assert!(parsed["colors"]["accent"].is_null());
        assert_eq!(parsed["resultRows"], 6);
        assert!(text.contains("// 配色"), "注释必须保留：{text}");
    }

    /// 配色序列化：多行、可解析、键序稳定。
    #[test]
    fn format_colors_roundtrips() {
        let mut colors = HashMap::new();
        colors.insert("bg".to_string(), "#000000".to_string());
        colors.insert("accent".to_string(), "#ff0000".to_string());
        let text = format_colors(&colors);
        let parsed: serde_json::Value = json5::from_str(&text).expect("配色应是合法 JSON5");
        assert_eq!(parsed["bg"], "#000000");
        assert_eq!(parsed["accent"], "#ff0000");
        // 再序列化一次，文本应完全一致（HashMap 的随机顺序已被排序抹平）。
        assert_eq!(text, format_colors(&colors));
    }
}

fn toggle_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
    } else {
        let _ = window.show();
        // Best-effort focus: `set_focus` is often enough with `alwaysOnTop`.
        let _ = window.set_focus();
        // Tell the frontend to clear + refocus the input.
        let _ = window.emit("wake", ());
    }
}

fn register_shortcut(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let cfg = load_config(app);
    let toggle = cfg
        .accelerator
        .parse::<Shortcut>()
        .unwrap_or_else(|_| DEFAULT_ACCELERATOR.parse().expect("valid default"));

    // The handler needs its own copy since `register` consumes `toggle`.
    let handler_key = toggle.clone();
    app.plugin(
        tauri_plugin_global_shortcut::Builder::new()
            .with_handler(move |app, shortcut, event| {
                if shortcut == &handler_key && event.state() == ShortcutState::Pressed {
                    toggle_window(app);
                }
            })
            .build(),
    )?;

    app.global_shortcut().register(toggle)?;
    Ok(())
}

fn build_tray(app: &tauri::App) -> tauri::Result<TrayIcon<tauri::Wry>> {
    let menu = build_tray_menu(app.handle())?;

    // Windows 的托盘默认**不带**悬停提示（`NOTIFYICONDATA.szTip` 留空就什么都不显示），
    // 所以鼠标停上去只有一个孤零零的图标，和别的应用不一样。带上当前快捷键：悬停即可
    // 想起怎么唤起，比只写名字有用。accelerator 改后需重启才生效，与它在这里的取值时机一致。
    let tooltip = format!("xon — {}", load_config(app.handle()).accelerator);

    let mut tray = TrayIconBuilder::new();
    if let Some(icon) = app.default_window_icon().cloned() {
        tray = tray.icon(icon);
    }
    let built = tray
        .tooltip(tooltip)
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| {
            let id = event.id().as_ref().to_string();
            match id.as_str() {
                "add-portable" => add_portable(app),
                "open-config" => open_config(app),
                "rescan" => {
                    let handle = app.clone();
                    std::thread::spawn(move || rebuild_index(&handle));
                }
                "clear-usage" => clear_usage(app),
                "clear-icons" => clear_icon_cache(app),
                "about" => show_about(app),
                "quit" => app.exit(0),
                _ => {
                    if let Some(path) = id.strip_prefix("remove-portable:") {
                        remove_portable(app, path);
                    }
                }
            }
        })
        // 鼠标状态复位，分两次（菜单弹出前 / 弹出后）：
        //   1. 弹出前清掉残留的鼠标捕获：WebView2 在拖选/拖拽时会 SetCapture，窗口随后
        //      hide 若没释放，鼠标移动仍被投递给隐藏窗口，菜单收不到移动消息；
        //   2. 弹出后再补一次：实测"指针只在菜单上看不见、滑出菜单就恢复"——说明隐藏
        //      发生在菜单显示之后（ShowCursor(false) 留下的负计数，或 SetCursor(NULL)），
        //      所以只在弹出前修一次会被它覆盖。ShowCursor 的计数与线程相关，因此这一步
        //      必须回到主线程执行，才能和隐藏方平衡回来。
        // 两步都幂等：ShowCursor 只在检测到确实处于隐藏态时才补回，不会让计数漂移。
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left | MouseButton::Right,
                button_state: MouseButtonState::Down,
                ..
            } = event
            {
                ensure_cursor_ready();

                // 菜单由这次点击同步弹出，延后一点再补，才落在"显示之后"。
                let handle = tray.app_handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    let _ = handle.run_on_main_thread(ensure_cursor_ready);
                });
            }
        })
        .build(app)?;

    Ok(built)
}

/// 复位本线程的鼠标状态：释放可能残留的捕获，并保证光标处于可见、非空状态。
/// 托盘菜单弹出前调用（见 `build_tray`）；任何一步失败都无所谓——纯兜底。
#[cfg(windows)]
fn ensure_cursor_ready() {
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorInfo, LoadCursorW, SetCursor, ShowCursor, CURSORINFO, CURSOR_SHOWING, IDC_ARROW,
    };

    unsafe {
        let _ = ReleaseCapture();

        let mut info: CURSORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut info).is_ok() {
            // 计数为负时光标整体不绘制，只有 ShowCursor(true) 能补回来——这正好是
            // "菜单上看不见指针"的症状。只在确实处于隐藏态时才补，避免计数失衡。
            if info.flags.0 & CURSOR_SHOWING.0 == 0 {
                eprintln!("xon: cursor display counter was negative; restoring");
                ShowCursor(true);
            }
            // 有些宿主会留下 NULL 线程光标，在下次 WM_SETCURSOR 之前表现为"没有指针"。
            if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
                SetCursor(arrow);
            }
        }
    }
}

#[cfg(not(windows))]
fn ensure_cursor_ready() {}

/// Regenerate the tray menu, with the current portable list as a remove submenu.
fn build_tray_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let add = MenuItem::with_id(app, "add-portable", "添加便携应用…", true, None::<&str>)?;
    let open_config_item =
        MenuItem::with_id(app, "open-config", "打开配置文件…", true, None::<&str>)?;
    let rescan = MenuItem::with_id(app, "rescan", "重扫索引", true, None::<&str>)?;
    // 使用记录的复位出口（ADR 0002 第 6 条）。
    let clear_usage_item =
        MenuItem::with_id(app, "clear-usage", "清空使用记录", true, None::<&str>)?;
    // 图标缓存的手动失效出口，见 icon_cache.rs 顶部关于失效判据的取舍。
    let clear_icons_item =
        MenuItem::with_id(app, "clear-icons", "清除图标缓存", true, None::<&str>)?;
    let about = MenuItem::with_id(app, "about", "关于 xon", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    // 分隔线：把「关于 / 退出」与前几个索引操作分开（Windows 惯例）。
    let separator = PredefinedMenuItem::separator(app)?;

    let menu = Menu::new(app)?;
    menu.append_items(&[&add])?;

    let m = load_manifest(app);
    if !m.apps.is_empty() {
        let mut remove: Vec<MenuItem<tauri::Wry>> = Vec::new();
        for e in &m.apps {
            let id = format!("remove-portable:{}", e.path);
            let label = e.name.clone().unwrap_or_else(|| file_stem(&e.path));
            remove.push(MenuItem::with_id(app, id, label, true, None::<&str>)?);
        }
        let refs: Vec<&dyn IsMenuItem<tauri::Wry>> =
            remove.iter().map(|x| &*x as &dyn IsMenuItem<tauri::Wry>).collect();
        let sub = Submenu::with_items(app, "移除便携应用", true, &refs)?;
        menu.append_items(&[&sub])?;
    }

    menu.append_items(&[
        &open_config_item,
        &rescan,
        &clear_usage_item,
        &clear_icons_item,
        &separator,
        &about,
        &quit,
    ])?;
    Ok(menu)
}

const ABOUT_TITLE: &str = "关于 xon";

/// Tray action: 关于对话框。只放版本与作者——都取 Cargo 的元数据，不手写，免得和
/// 二进制漂移（版本还是 package.json / Cargo.toml / tauri.conf.json 三处之一）。
///
/// Windows 上走 TaskDialog：dialog 插件底层是原生 MessageBox，而它的 `kind` 不是
/// Option、默认就是 Info——那个蓝色 i 图标换不掉，MessageBox 也不接受自定义图标。
/// TaskDialog 可以传任意 HICON，于是把应用自身的图标作为主图标。
fn show_about(app: &AppHandle) {
    let version = env!("CARGO_PKG_VERSION");
    let authors = env!("CARGO_PKG_AUTHORS");

    #[cfg(windows)]
    if show_about_task_dialog(version, authors) {
        return;
    }

    // 回退（非 Windows，或 TaskDialog 不可用）：插件的 MessageBox，仍是 i 图标。
    let body = format!("xon {version}\n\n作者：{authors}");
    app.dialog()
        .message(body)
        .title(ABOUT_TITLE)
        .kind(MessageDialogKind::Info)
        .show(|_| {});
}

/// 用 TaskDialog 显示关于框，主图标取当前 exe 的图标（与资源管理器/任务栏里看到的
/// 一致）。需要 comctl32 v6；不可用（或取图标失败）时返回 false，调用方回退。
#[cfg(windows)]
fn show_about_task_dialog(version: &str, authors: &str) -> bool {
    use std::os::windows::ffi::OsStrExt;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::UI::Controls::{
        TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOG_FLAGS, TDCBF_OK_BUTTON,
        TDF_ALLOW_DIALOG_CANCELLATION, TDF_USE_HICON_MAIN,
    };
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_FLAGS};
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    unsafe {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let exe_wide: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut sfi: SHFILEINFOW = std::mem::zeroed();
        let got = SHGetFileInfoW(
            PCWSTR(exe_wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut sfi as *mut SHFILEINFOW),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_FLAGS(0x110), // SHGFI_ICON | SHGFI_LARGEICON（与 icons.rs 同）
        );
        if got == 0 || sfi.hIcon.0.is_null() {
            return false;
        }
        let hicon = sfi.hIcon;

        let title: Vec<u16> = ABOUT_TITLE.encode_utf16().chain(std::iter::once(0)).collect();
        let main: Vec<u16> = format!("xon {version}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let content: Vec<u16> = format!("作者：{authors}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let mut dlg: TASKDIALOGCONFIG = std::mem::zeroed();
        dlg.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
        dlg.hwndParent = HWND(std::ptr::null_mut()); // 无主窗口：主窗口是隐藏的
        dlg.dwFlags = TASKDIALOG_FLAGS(TDF_USE_HICON_MAIN.0 | TDF_ALLOW_DIALOG_CANCELLATION.0);
        dlg.dwCommonButtons = TDCBF_OK_BUTTON;
        dlg.pszWindowTitle = PCWSTR(title.as_ptr());
        dlg.Anonymous1.hMainIcon = hicon;
        dlg.pszMainInstruction = PCWSTR(main.as_ptr());
        dlg.pszContent = PCWSTR(content.as_ptr());

        let mut button = 0i32;
        let shown = TaskDialogIndirect(&dlg, Some(&mut button), None, None);
        let _ = DestroyIcon(hicon);
        shown.is_ok()
    }
}

/// Swap the current tray menu for a freshly-built one, without creating a second
/// tray icon. No-op if the tray isn't stored (e.g. before setup finished).
fn refresh_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_tray_menu(app)?;
    if let Some(state) = app.try_state::<TrayHandle>() {
        if let Some(tray) = state.0.lock().unwrap().as_ref() {
            tray.set_menu(Some(menu))?;
        }
    }
    Ok(())
}

/// Rebuild the in-memory index from disk, then tell the frontend to reload.
/// The single owner of "rebuild + notify": the tray rescan, the Start-Menu /
/// portable watcher and portable add/remove all funnel through here.
fn rebuild_index(app: &AppHandle) {
    let apps = build_index(app);
    if let Some(state) = app.try_state::<Index>() {
        state.reload(apps);
    }
    let _ = app.emit("index-updated", ());
}

/// Rebuild the index + tray submenu, then tell the frontend to reload. Called
/// after any portable add/remove (the manifest already hit disk).
fn refresh_after_change(app: &AppHandle) {
    rebuild_index(app);
    let _ = refresh_tray(app);
}

/// Tray action: pick a `.exe`, append it to the manifest, and refresh.
fn add_portable(app: &AppHandle) {
    let handle = app.clone();
    app.dialog()
        .file()
        .add_filter("executable", &["exe"])
        .pick_file(move |file| {
            let Some(file) = file else { return; };
            let Ok(path) = file.into_path() else { return; };
            let path_str = path.to_string_lossy().to_string();
            let mut m = load_manifest(&handle);
            if m.apps.iter().any(|e| e.path == path_str) {
                return;
            }
            m.apps.push(PortableEntry { path: path_str.clone(), name: None });
            if save_manifest(&handle, &m).is_ok() {
                refresh_after_change(&handle);
            }
        });
}

/// Tray action: drop a portable by path (from the remove submenu id) and refresh.
fn remove_portable(app: &AppHandle, path: &str) {
    let mut m = load_manifest(app);
    m.apps.retain(|e| e.path != path);
    if save_manifest(app, &m).is_ok() {
        refresh_after_change(app);
    }
}

/// Tray action: open settings.json in the default editor. Ensures the file exists
/// (writing the current config) so the user always sees something to edit.
fn open_config(app: &AppHandle) {
    let Some(dir) = app.path().app_config_dir().ok() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("settings.json");
    if !file.exists() {
        let _ = write_default_settings_template(app);
    }
    if let Err(e) = app.opener().open_path(file.to_string_lossy().as_ref(), None::<&str>) {
        eprintln!("open config failed: {e}");
    }
}

/// Tray action: 清空使用记录（ADR 0002 第 6 条的复位出口）。删掉 `usage.json` 即可 ——
/// 前端在下次唤起时拉到空记录，权重自然归零，排序回到纯名称打分。
fn clear_usage(app: &AppHandle) {
    if let Err(e) = usage::clear_usage(app) {
        eprintln!("clear usage failed: {e}");
    }
}

/// Tray action: 清掉图标磁盘缓存并重建索引。
///
/// 兜底出口。`icon_cache` 的失效判据只看 `launchPath` 的 mtime + size，所以
/// 「exe 原地升级、`.lnk` 不动」时图标会陈旧 —— 那种情况没有可靠的自动判据（要拿
/// target 的 stat 就得让索引构建和 IPC 两侧算出完全一致的指纹，代价见模块注释）。
///
/// 必须跟着 `rebuild_index`：当前 `Index` 快照里的行已经带着旧图标，只清缓存文件
/// 前端是看不到变化的。
fn clear_icon_cache(app: &AppHandle) {
    if let Some(cache) = app.try_state::<IconCache>() {
        cache.clear(app);
    }
    let handle = app.clone();
    std::thread::spawn(move || rebuild_index(&handle));
}

/// Read settings.json and forward the fresh config to the frontend — unless it is
/// one of our own writes, which the watcher then drops to avoid a self-trigger
/// loop (a tray action persists config, which rewrites the watched file).
fn apply_settings(app: &AppHandle) {
    let Some(dir) = app.path().app_config_dir().ok() else {
        return;
    };
    let file = dir.join("settings.json");
    let Ok(text) = std::fs::read_to_string(&file) else {
        return;
    };

    if let Some(state) = app.try_state::<ConfigWatcher>() {
        let own = state.own_write.lock().unwrap();
        if own.as_deref() == Some(text.as_str()) {
            return;
        }
    }

    let Ok(cfg) = json5::from_str::<Config>(&text) else {
        return;
    };

    apply_autostart(app, cfg.autostart);
    let _ = app.emit("settings-changed", cfg);
}

/// Bring the OS autostart registration in line with the config value, only when it
/// actually changed. Backed by an `AppliedAutostart` state set at startup, so the
/// file watcher doesn't re-apply the same value on every save.
fn apply_autostart(app: &AppHandle, want: bool) {
    use tauri_plugin_autostart::ManagerExt;

    let Some(state) = app.try_state::<AppliedAutostart>() else {
        return;
    };
    let applied = *state.0.lock().unwrap();
    if applied == Some(want) {
        return;
    }

    let result = if want {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    if let Err(e) = result {
        eprintln!("autostart apply failed: {e}");
        return;
    }
    *state.0.lock().unwrap() = Some(want);
}

/// Watch settings.json so `font` edits apply live. Runs on a dedicated thread;
/// never returns. The watcher is kept alive by the parking loop below.
fn watch_config(app: &AppHandle) -> notify::Result<()> {
    use notify::{RecursiveMode, Watcher};

    let Some(dir) = app.path().app_config_dir().ok() else {
        return Ok(());
    };
    let _ = std::fs::create_dir_all(&dir);
    let settings = dir.join("settings.json");
    if !settings.exists() {
        // Seed a commented settings.json so the user has a file to edit and the
        // watch target exists. (Own write; the watcher drops it.)
        let _ = write_default_settings_template(app);
    }

    let handle = app.clone();
    let mut watcher =
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return; };
            let targets_settings = event
                .paths
                .iter()
                .any(|p| p.to_string_lossy().ends_with("settings.json"));
            if targets_settings {
                apply_settings(&handle);
            }
        })?;
    watcher.watch(&dir, RecursiveMode::NonRecursive)?;

    // Park forever: dropping the watcher would stop notifications. `park` blocks
    // this thread without spinning; the OS reaps it on process exit.
    std::thread::park();
    Ok(())
}

/// Watch the Start-Menu roots so shortcuts that installers/uninstallers add or
/// remove refresh the index automatically — no manual rescan or restart. Runs
/// forever on its own thread; kept alive by the parking loop below.
/// True when a change to `paths` should rebuild the index: a `.lnk` (start-menu
/// install/uninstall) or anything inside a portable exe's own folder. A portable
/// parent is watched non-recursively, precisely so we catch the exe being deleted
/// or renamed.
fn index_change_relevant(app: &AppHandle, paths: &[PathBuf]) -> bool {
    if paths.iter().any(|p| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
    }) {
        return true;
    }
    let Some(state) = app.try_state::<IndexWatcher>() else {
        return false;
    };
    let dirs = state.dirs.lock().unwrap();
    paths
        .iter()
        .any(|p| p.parent().is_some_and(|parent| dirs.contains(parent)))
}

/// Collapse a stream of notifications into a single `fire` callback after a quiet
/// window — installers write a batch of `.lnk` files in a burst, so we wait for the
/// stream to go quiet before rescanning once per install, not per file. Feed events
/// through the returned sender; `run` on its own thread.
struct Debouncer<F: Fn()> {
    rx: std::sync::mpsc::Receiver<()>,
    quiet: std::time::Duration,
    fire: F,
}

impl<F: Fn()> Debouncer<F> {
    fn run(self) {
        while self.rx.recv().is_ok() {
            while self.rx.recv_timeout(self.quiet).is_ok() {}
            (self.fire)();
        }
    }
}

/// Watch the Start-Menu roots (recursive) plus every registered portable exe's
/// folder (non-recursive), so installs/uninstalls and portable exe-deletions all
/// refresh the index live. Portable folders are watched from startup (the manifest
/// below), not extended while running — that would pin a directory the user has
/// just added and may want to delete.
fn watch_index_changes(app: &AppHandle) -> notify::Result<()> {
    use notify::RecursiveMode;

    let menu_roots: HashSet<PathBuf> =
        start_menu_roots().into_iter().filter(|r| r.exists()).collect();
    let portable_dirs: HashSet<PathBuf> = load_manifest(app)
        .apps
        .iter()
        .filter_map(|e| Path::new(&e.path).parent().map(|p| p.to_path_buf()))
        .filter(|p| p.exists())
        .collect();

    // The watcher reports into a channel; a debounce thread drains it and
    // rebuilds once per burst. Each consumer gets its own AppHandle clone.
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let watcher_handle = app.clone();
    let mut watcher: Box<dyn notify::Watcher + Send> = Box::new(
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return; };
            if index_change_relevant(&watcher_handle, &event.paths) {
                let _ = tx.send(());
            }
        })?,
    );

    let mut dirs: HashSet<PathBuf> = HashSet::new();
    for root in &menu_roots {
        watcher.watch(root, RecursiveMode::Recursive)?;
        dirs.insert(root.clone());
    }
    for d in &portable_dirs {
        if menu_roots.contains(d) {
            continue; // already watched recursively
        }
        watcher.watch(d, RecursiveMode::NonRecursive)?;
        dirs.insert(d.clone());
    }
    // Per-user packaged-app data: installing/uninstalling a Store app creates or
    // removes a folder here (one per package family). Watching the root
    // non-recursively picks those up so a Store install/uninstall refreshes the
    // index live — the real `%ProgramFiles%\WindowsApps` install dir is not watchable
    // without elevation.
    let packages_root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("Packages"))
        .filter(|p| p.exists());
    if let Some(packages_root) = packages_root {
        watcher.watch(&packages_root, RecursiveMode::NonRecursive)?;
        dirs.insert(packages_root);
    }

    // Keep the watcher (and its dir set) for the process lifetime; the callback
    // reads `dirs` to decide whether a change is relevant.
    if let Some(state) = app.try_state::<IndexWatcher>() {
        *state.watcher.lock().unwrap() = Some(watcher);
        *state.dirs.lock().unwrap() = dirs;
    }

    // Debounce: an installer writes a batch of .lnk files in a burst. The
    // Debouncer collapses them into one rebuild after a quiet window.
    let debouncer = Debouncer {
        rx,
        quiet: std::time::Duration::from_millis(400),
        fire: {
            let handle = app.clone();
            move || rebuild_index(&handle)
        },
    };
    std::thread::spawn(move || debouncer.run());

    // Watcher lives in state (app-lifetime), so this thread may return.
    Ok(())
}

/// Extend the index watcher into a portable exe's folder so removing the exe hides
/// it. Idempotent: no-op when that folder is already watched (including when it IS
/// a start-menu root, which is already recursive).
/// Current launcher config; the frontend reads `font` (and peers) at load and
/// again on every settings-changed event.
#[tauri::command]
fn get_config(app: AppHandle) -> Config {
    load_config(&app)
}

/// `/theme` `/light` `/dark` `/auto` 的写回出口。
///
/// 取值在 Rust 侧收窄，而不是只信前端：指令是以字符串进来的，这里拦一道，写进文件的值
/// 就一定是后端认的三种之一。返回最新 `Config` —— 前端必须拿它自己 apply（理由见
/// `patch_settings` 的注释：own_write 会抑制 `settings-changed`）。
#[tauri::command]
fn set_theme(app: AppHandle, theme: String) -> Result<Config, String> {
    let value = theme.trim().to_ascii_lowercase();
    if !matches!(value.as_str(), "auto" | "light" | "dark") {
        return Err(format!("未知主题：{theme}（可用：auto / light / dark）"));
    }
    patch_settings(&app, "theme", &format!("\"{value}\""))
}

/// 把配色映射序列化成 settings.json 里的多行对象（相对顶层键缩进 2 空格）。
/// 按 key 排序保证同一套配置反复写入时文本稳定（HashMap 顺序是随机的）。
/// 空映射写成 `{}`，与模板的初始值一致。
fn format_colors(colors: &HashMap<String, String>) -> String {
    let mut entries: Vec<_> = colors.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    if entries.is_empty() {
        return "{}".to_string();
    }
    let mut out = String::from("{");
    for (i, (key, value)) in entries.iter().enumerate() {
        out.push('\n');
        out.push_str("    ");
        out.push_str(&serde_json::to_string(key).expect("字符串键必然可序列化"));
        out.push_str(": ");
        out.push_str(&serde_json::to_string(value).expect("字符串值必然可序列化"));
        if i + 1 < entries.len() {
            out.push(',');
        }
    }
    out.push_str("\n  }");
    out
}

/// `/theme` 配色预设的写回出口：一次写入 `theme` + 整套 `colors`。
///
/// 为什么一次写：分两次会先落盘"新配色 + 旧主题"，原生 color-scheme 会闪一下；
/// 而且 `persist_settings` 的 own_write 记账也会被踩两次。返回最新 `Config` ——
/// 前端必须拿它自己 apply（理由见 `patch_settings`：own_write 会抑制事件）。
#[tauri::command]
fn set_palette(
    app: AppHandle,
    theme: String,
    colors: HashMap<String, String>,
) -> Result<Config, String> {
    let value = theme.trim().to_ascii_lowercase();
    if !matches!(value.as_str(), "auto" | "light" | "dark") {
        return Err(format!("未知主题：{theme}（可用：auto / light / dark）"));
    }
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("settings.json");
    let original = std::fs::read_to_string(&file).unwrap_or_default();
    let source = if original.trim().is_empty() {
        DEFAULT_SETTINGS_TEMPLATE
    } else {
        original.as_str()
    };
    let text = replace_top_level_field(source, "theme", &format!("\"{value}\""));
    let text = replace_top_level_field(&text, "colors", &format_colors(&colors));
    persist_settings(&app, &text)?;
    json5::from_str::<Config>(&text).map_err(|e| e.to_string())
}

/// `/config` 的出口。复用托盘「打开配置文件…」那一套：确保文件存在 → 系统默认程序打开。
#[tauri::command]
fn open_settings(app: AppHandle) {
    open_config(&app);
}

/// 主题/配色变化时同步原生窗口背景色。
///
/// 窗口是不透明的（ADR 0001），`resize` 时新露出的区域先由窗口背景刷子画一帧；
/// 颜色不对就会在每次高度自适应时闪一条底边。`backgroundColor` 在 `tauri.conf.json`
/// 里只能写死一个值，而主题与自定义配色都是运行时可变的，只能由前端把**算完之后**
/// 的 `--bg` 传过来——所以入参是颜色本身，不是主题名（主题名已经推导不出底色了）。
///
/// 入参 `#rgb` / `#rrggbb` / `#rrggbbaa`（`Color` 自带 `FromStr`）。解析失败就静默
/// 忽略：宁可窗口底色保持上一个有效值，也不要把它涂成用户没指定的颜色。
#[tauri::command]
fn set_window_background(window: tauri::WebviewWindow, color: String) {
    if let Ok(color) = color.parse::<tauri::window::Color>() {
        let _ = window.set_background_color(Some(color));
    }
}

/// 全量使用记录快照（`launchPath -> { count, lastUsed }`）。只读不改：把计数换算成
/// 排序权重是**排序策略**，住在前端的 `matcher.ts`（ADR 0002 第 5 条），后端不做。
#[tauri::command]
fn get_usage(app: AppHandle) -> HashMap<String, usage::UsageEntry> {
    usage::load_usage(&app).entries
}

#[tauri::command]
fn scan_apps(state: State<Index>) -> Vec<AppInfo> {
    state.apps.lock().map(|g| g.clone()).unwrap_or_default()
}

#[tauri::command]
fn rescan(app: AppHandle, state: State<Index>) -> Vec<AppInfo> {
    let apps = build_index(&app);
    state.reload(apps.clone());
    apps
}

/// True for the built-in system entries (`ms-settings:` URIs and shell CLSIDs).
/// They aren't files on disk, so they can't be elevated — `as_admin` is ignored
/// for them rather than surfacing a UAC prompt that can never work.
fn is_system_uri(path: &str) -> bool {
    path.starts_with("ms-settings:") || path.starts_with("::{")
}

/// Launch an index entry, optionally elevated ("以管理员身份运行").
///
/// Elevation goes through `ShellExecuteW`'s `runas` verb — the `opener` plugin
/// only does a plain `open`, and whether a UAC prompt appears is the OS's call.
/// A `.lnk` keeps its own args/working dir (we pass no `lpDirectory`); a portable
/// exe keeps its cwd rule either way (see `portable::launch_portable`).
#[tauri::command]
fn launch_app(app: AppHandle, app_path: String, as_admin: bool) -> Result<(), String> {
    let store_app = store::is_store_launch_path(&app_path);
    // Store (UWP) apps cannot run elevated — a "run as admin" request is silently
    // ignored rather than surfacing a UAC prompt that can never succeed. System URIs
    // behave the same way.
    let elevate = as_admin && !is_system_uri(&app_path) && !store_app;

    // Which kind of entry this is is decided by the launch path's *semantics*: a
    // `store:` prefix activates by AUMID, everything else goes through the portable
    // manifest check (not a suffix test), so a `.lnk` still launches as a shortcut.
    if store_app {
        store::launch(store::strip_launch_prefix(&app_path))?;
    } else if portable::is_known_portable(&app, &app_path) {
        launch_portable(&app_path, elevate)?;
    } else if elevate {
        run_elevated(&app_path)?;
    } else if let Err(e) = app.opener().open_path(app_path.as_str(), None::<&str>) {
        return Err(e.to_string());
    }

    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }

    // 记一次使用（ADR 0002 第 2/5 条）：只在启动**成功之后**，且在后台线程写盘 ——
    // 用户可见的路径（按键 → 候选 → 启动）上不做任何 IO。索引还没就绪时直接跳过，
    // 否则 `record_launch` 的清理会把整份记录误当成"已不在索引里"而删空。
    {
        let handle = app.clone();
        let recorded = app_path.clone();
        std::thread::spawn(move || {
            let Some(state) = handle.try_state::<Index>() else {
                return;
            };
            let known: HashSet<String> = match state.apps.lock() {
                Ok(guard) => guard.iter().map(|a| a.launch_path.clone()).collect(),
                Err(_) => return,
            };
            if known.is_empty() {
                return;
            }
            usage::record_launch(&handle, &recorded, &known);
        });
    }

    Ok(())
}

/// Launch any shell item (a `.lnk`, an `.exe`, …) elevated, via `ShellExecuteW`
/// with the `runas` verb. `lpDirectory` is left null so the shortcut's own working
/// directory wins; portables are handled separately because they need their own.
#[cfg(windows)]
fn run_elevated(path: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HINSTANCE, HWND};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWDEFAULT;

    let file: Vec<u16> = std::path::Path::new(path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let verb: Vec<u16> = "runas".encode_utf16().chain(std::iter::once(0)).collect();

    // ShellExecute returns an HINSTANCE; > 32 means success, <= 32 is an error
    // code (e.g. 1223 when the user dismisses the UAC prompt).
    let ret: HINSTANCE = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(std::ptr::null()),
            PCWSTR(std::ptr::null()),
            SW_SHOWDEFAULT,
        )
    };
    if (ret.0 as isize) <= 32 {
        return Err(format!("ShellExecute runas failed (code {})", ret.0 as isize));
    }
    Ok(())
}

#[cfg(not(windows))]
fn run_elevated(_path: &str) -> Result<(), String> {
    Ok(())
}

/// Reveal a file in Explorer with the item selected — the shell's own
/// "打开文件所在的位置".
#[tauri::command]
fn reveal_in_explorer(path: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        // Explorer 不按标准 argv 解析命令行：`/select,<路径>` 必须整体是**一个 token**，
        // 且路径含空格时只给路径本身加引号（`/select,"C:\Program Files\…"`）。若用 `.arg()`，
        // Rust 会把整个 token 包成一对引号（`"/select,C:\Program Files\…"`），Explorer 认不出
        // `/select,` 开关，就退回打开默认的「文档」目录 —— 这正是曾经"打开所在位置不对"的根因。
        // 所以用 `raw_arg` 自己拼命令行（它只补分隔空格、不再转义）。路径不可能含 `"`，
        // 直接加引号即可。
        std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", path))
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

/// Batch-fetch app icons for a set of launch paths, as base64 PNG data URIs.
///
/// Two-tier: the in-memory map answers repeats within one process, the on-disk
/// cache (`icon_cache`) answers repeats across restarts. Only a true miss —
/// first run, a newly installed app, or an entry whose source file changed —
/// actually pays for shell + GDI + PNG + base64.
///
/// One IPC round-trip per render instead of one per row. Extraction runs on a
/// blocking thread so the UI thread stays responsive.
#[tauri::command]
async fn get_app_icons(
    app: AppHandle,
    state: State<'_, IconCache>,
    paths: Vec<String>,
) -> Result<HashMap<String, Option<String>>, String> {
    let cache = state.inner().clone();
    cache.ensure_loaded(&app);

    // Split into cache hits (fast, sync) and misses (resolve off-thread).
    let (mut out, missing) = cache.memory_hits(&paths);

    if !missing.is_empty() {
        let handle = app.clone();
        let fresh = tauri::async_runtime::spawn_blocking(move || {
            let mut got: HashMap<String, Option<String>> = HashMap::new();

            // 第二跳：磁盘。冷启动时几乎全在这里命中 —— 这才是「重启后第一次也
            // 有图标」的收益点；`build_index` 的 `attach` 通常已经抢先填过一遍，
            // 走到这里说明那是索引构建之后才出现的新条目。
            let mut extract: Vec<String> = Vec::new();
            for p in missing {
                match cache.lookup_disk(&p) {
                    Some(uri) => {
                        got.insert(p, Some(uri));
                    }
                    None => extract.push(p),
                }
            }

            // 第三跳：真的去提取。只有成功才进缓存 —— 失败留给前端的重试预算，
            // 见 `MAX_ICON_TRIES`。
            for p in &extract {
                // `store:` entries have no file: resolve the AUMID to a Shell
                // PIDL first (see store.rs), then reuse the PNG pipeline.
                let res = if store::is_store_launch_path(p) {
                    store::icon_data_uri(store::strip_launch_prefix(p))
                } else {
                    icons::icon_data_uri(p)
                };
                if let Ok(v) = res {
                    got.insert(p.clone(), v);
                }
            }

            cache.remember(&got);
            cache.flush(&handle);
            got
        })
        .await
        .map_err(|e| e.to_string())?;
        out.extend(fresh);
    }

    Ok(out)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Second launch focuses the existing window instead of double-registering
        // the global shortcut.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .manage(Index::default())
        .manage(IconCache::default())
        .manage(ConfigWatcher::default())
        .manage(AppliedAutostart::default())
        .manage(IndexWatcher::default())
        .invoke_handler(tauri::generate_handler![
            scan_apps,
            rescan,
            launch_app,
            reveal_in_explorer,
            get_app_icons,
            get_config,
            set_theme,
            set_palette,
            open_settings,
            set_window_background,
            get_usage
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            register_shortcut(&handle)?;

            let tray = build_tray(app)?;
            app.manage(TrayHandle(Mutex::new(Some(tray))));

            #[cfg(desktop)]
            {
                use tauri_plugin_autostart::ManagerExt;
                let cfg = load_config(&handle);
                if cfg.autostart {
                    let _ = handle.autolaunch().enable();
                } else {
                    // 清理此前无条件 enable 可能留下的注册表项，保证默认关真正生效。
                    if handle.autolaunch().is_enabled().unwrap_or(false) {
                        let _ = handle.autolaunch().disable();
                    }
                }
                if let Some(state) = handle.try_state::<AppliedAutostart>() {
                    *state.0.lock().unwrap() = Some(cfg.autostart);
                }
            }

            // Watch settings.json so a `font` edit applies live, without restart.
            std::thread::spawn({
                let handle = handle.clone();
                move || {
                    let _ = watch_config(&handle);
                }
            });

            // Watch Start-Menu + portable folders so installs/removes refresh
            // the index live.
            std::thread::spawn({
                let handle = handle.clone();
                move || {
                    let _ = watch_index_changes(&handle);
                }
            });

            // Async initial scan so first activation is instant.
            std::thread::spawn(move || {
                let apps = build_index(&handle);
                if let Some(state) = handle.try_state::<Index>() {
                    state.reload(apps);
                }
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running x-on");
}
