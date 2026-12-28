#![windows_subsystem = "windows"]

mod edit;
mod emoji_assets;
mod render;
mod tray;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use windows::core::{GUID, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::TextServices::{
    ITfInputProcessorProfileMgr, CLSID_TF_InputProcessorProfiles, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
    TF_PROFILETYPE_INPUTPROCESSOR, TF_PROFILETYPE_KEYBOARDLAYOUT,
};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT,
    ERROR_ALREADY_EXISTS, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, FONT_CHARSET, LOGFONTW, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmGetOpenStatus, ImmNotifyIME, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionFontW, ImmSetCompositionWindow, CANDIDATEFORM,
    COMPOSITIONFORM, CPS_CANCEL, CFS_CANDIDATEPOS, CFS_FORCE_POSITION, CS_INSERTCHAR, CS_NOMOVECARET,
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, IMN_SETCANDIDATEPOS, ISC_SHOWUICOMPOSITIONWINDOW,
    NI_COMPOSITIONSTR, HIMC, IME_COMPOSITION_STRING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_0, VK_9, VK_A, VK_BACK, VK_C, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_MENU, VK_NUMPAD0,
    VK_NUMPAD9, VK_Q, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_UP, VK_V, VK_X,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateCaret, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, IsWindowVisible,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetCaretPos, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, CREATESTRUCTW, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, HTCLIENT, HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SW_HIDE, SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_ACTIVATEAPP, WM_APP, WM_CHAR,
    WM_CLOSE, WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_HOTKEY,
    WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_NOTIFY, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCACTIVATE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_SETFOCUS, WM_SIZE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use edit::EditBuffer;
use render::{logical_height, AvatarSpec, FooterView, Renderer, RowView, CHROME_H, INPUT_RIGHT, INPUT_X, LIST_TOP, ROW_H, WIN_W};
use tray::{MenuItem, Tray};

const WINDOW_CLASS: &str = "XonNativeWindow";
const WINDOW_TITLE: &str = "xon";
const MUTEX_NAME: &str = "Local\\xon.native.win32.v2";
const HOTKEY_ID: i32 = 1;

const WM_WAKE: u32 = WM_APP + 1;
const WM_CHECK_BLUR: u32 = WM_APP + 2;
const WM_INDEX_READY: u32 = WM_APP + 3;
const WM_CFG_CHANGED: u32 = WM_APP + 4;
const WM_RESYNC_INDEX: u32 = WM_APP + 5;
const WM_ICONS_READY: u32 = WM_APP + 6;
const WM_TEST_IME_PROFILE: u32 = WM_APP + 77;

const REMOVE_PORTABLE_BASE: usize = 2000;
const MAX_ICON_TRIES: u32 = 3;

type IconQueue = Arc<(Mutex<VecDeque<(String, Option<String>, u32)>>, Condvar)>;

#[derive(Clone)]
enum RowAction {
    Launch(xon_core::AppInfo),
    Command(usize),
    Option(String),
    None,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_system_theme() -> xon_core::theme::ThemeMode {
    unsafe {
        let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let name = wide("AppsUseLightTheme");
        let mut hkey = HKEY(std::ptr::null_mut());
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut hkey).0 != 0 {
            return xon_core::theme::ThemeMode::Dark;
        }
        let mut val: u32 = 0;
        let mut cb = 4u32;
        let mut ty = 0u32;
        let rc = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut ty as *mut u32 as *mut _),
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut cb),
        );
        let _ = RegCloseKey(hkey);
        if rc.0 == 0 && val == 1 {
            xon_core::theme::ThemeMode::Light
        } else {
            xon_core::theme::ThemeMode::Dark
        }
    }
}

fn parse_accelerator(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut parts: Vec<&str> = s.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let key = parts.pop()?;
    for m in parts {
        match m.to_ascii_lowercase().as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" | "meta" | "windows" | "cmd" | "command" => mods |= MOD_WIN,
            _ => return None,
        }
    }
    let lower = key.to_ascii_lowercase();
    let vk: u32 = if lower == "space" {
        VK_SPACE.0 as u32
    } else if lower == "enter" || lower == "return" {
        VK_RETURN.0 as u32
    } else if lower == "esc" || lower == "escape" {
        VK_ESCAPE.0 as u32
    } else if lower == "tab" {
        9
    } else if lower == "backspace" {
        VK_BACK.0 as u32
    } else if lower == "up" || lower == "arrowup" {
        VK_UP.0 as u32
    } else if lower == "down" || lower == "arrowdown" {
        VK_DOWN.0 as u32
    } else if lower == "left" || lower == "arrowleft" {
        VK_LEFT.0 as u32
    } else if lower == "right" || lower == "arrowright" {
        VK_RIGHT.0 as u32
    } else if lower == "home" {
        VK_HOME.0 as u32
    } else if lower == "end" {
        VK_END.0 as u32
    } else if let Some(num) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
        111 + num
    } else if key.chars().count() == 1 {
        let ch = key.chars().next().unwrap().to_ascii_uppercase();
        if ch.is_ascii_alphanumeric() { ch as u32 } else { return None }
    } else {
        return None;
    };
    Some((mods, vk))
}

struct App {
    dir: PathBuf,
    store: xon_core::config::ConfigStore,
    cfg: xon_core::config::Config,
    icon_cache: xon_core::icon_cache::IconCache,
    matcher: xon_core::matcher::AppMatcher,
    known_paths: HashSet<String>,
    theme_module: xon_core::theme::ThemeModule,
    commands: Vec<xon_core::slash::CommandDef>,
    applied_autostart: bool,
    applied_sources: xon_core::config::SourcesConfig,

    edit: EditBuffer,
    active_cmd: Option<String>,
    browsing: bool,
    selected: i32,
    row_count: usize,
    show_list: bool,
    no_hits: bool,
    filtered: Vec<usize>,
    opt_values: Vec<String>,
    row_views: Vec<RowView>,
    row_actions: Vec<RowAction>,
    hover_row: Option<usize>,

    icon_pixels: HashMap<String, (Vec<u8>, u32, u32)>,
    icon_tries: HashMap<String, u32>,
    icon_queued: HashSet<String>,
    icon_hi_requested: HashSet<String>,
    icon_queue: IconQueue,
    icon_results: Arc<Mutex<HashMap<String, Option<(Vec<u8>, u32, u32)>>>>,
    icon_target_px: Arc<std::sync::atomic::AtomicU32>,

    pending_index: Arc<Mutex<Option<Vec<xon_core::AppInfo>>>>,
    index_req_tx: std::sync::mpsc::Sender<xon_core::config::SourcesConfig>,

    dpi: f32,
    logical_h: f32,
    renderer: Option<Renderer>,
    tray: Option<Tray>,
    modal_guard: u32,
    mouse_drag: bool,
    mouse_down_row: Option<usize>,
    pending_high: Option<u16>,
    trace_path: Option<PathBuf>,
    hotkey_registered: bool,
    visible: bool,
    last_hwnd: isize,
}

impl App {
    fn new(
        store: xon_core::config::ConfigStore,
        cfg: xon_core::config::Config,
        system_theme: xon_core::theme::ThemeMode,
        icon_queue: IconQueue,
        icon_results: Arc<Mutex<HashMap<String, Option<(Vec<u8>, u32, u32)>>>>,
        index_req_tx: std::sync::mpsc::Sender<xon_core::config::SourcesConfig>,
        dpi: f32,
    ) -> Self {
        let dir = store.dir.clone();
        let icon_cache = xon_core::icon_cache::IconCache::new(dir.clone());
        let mut theme_module = xon_core::theme::ThemeModule::new(system_theme);
        theme_module.apply_settings(Some(&cfg.theme), &cfg.colors);
        let icon_target_px = (24.0 * dpi / 96.0).round().max(16.0) as u32;
        Self {
            dir,
            store,
            applied_autostart: cfg.autostart,
            applied_sources: cfg.sources.clone(),
            cfg,
            icon_cache,
            matcher: xon_core::matcher::AppMatcher::new(),
            known_paths: HashSet::new(),
            theme_module,
            commands: xon_core::slash::build_commands(),
            edit: EditBuffer::new(),
            active_cmd: None,
            browsing: false,
            selected: 0,
            row_count: 0,
            show_list: false,
            no_hits: false,
            filtered: Vec::new(),
            opt_values: Vec::new(),
            row_views: Vec::new(),
            row_actions: Vec::new(),
            hover_row: None,
            icon_pixels: HashMap::new(),
            icon_tries: HashMap::new(),
            icon_queued: HashSet::new(),
            icon_hi_requested: HashSet::new(),
            icon_queue,
            icon_results,
            icon_target_px: Arc::new(std::sync::atomic::AtomicU32::new(icon_target_px)),
            pending_index: Arc::new(Mutex::new(None)),
            index_req_tx,
            dpi,
            logical_h: CHROME_H,
            renderer: None,
            tray: None,
            modal_guard: 0,
            mouse_drag: false,
            mouse_down_row: None,
            pending_high: None,
            trace_path: std::env::var_os("XON_IME_TRACE").map(PathBuf::from),
            hotkey_registered: false,
            visible: false,
            last_hwnd: 0,
        }
    }

    fn trace(&self, event: &str, detail: &str) {
        let Some(path) = &self.trace_path else { return };
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let text = serde_json::to_string(&self.edit.text_string()).unwrap_or_default();
            let query_json = serde_json::to_string(&self.query_string()).unwrap_or_default();
            let comp = String::from_utf16_lossy(&self.edit.comp);
            let comp_json = serde_json::to_string(&comp).unwrap_or_default();
            let mut ime_open = -1;
            if self.last_hwnd != 0 {
                unsafe {
                    let hwnd = HWND(self.last_hwnd as *mut c_void);
                    let himc = ImmGetContext(hwnd);
                    if !himc.0.is_null() {
                        ime_open = if ImmGetOpenStatus(himc).as_bool() { 1 } else { 0 };
                        let _ = ImmReleaseContext(hwnd, himc);
                    }
                }
            }
            let _ = writeln!(
                f,
                "{{\"t\":{t},\"event\":\"{}\",\"text\":{},\"query\":{},\"comp\":{},\"caret\":{},\"composing\":{},\"ime_open\":{},\"visible\":{},\"detail\":\"{}\"}}",
                json_escape(event),
                text,
                query_json,
                comp_json,
                self.edit.caret(),
                self.edit.composing,
                ime_open,
                if self.visible { 1 } else { 0 },
                json_escape(detail)
            );
        }
    }

    fn query_string(&self) -> String {
        String::from_utf16_lossy(&self.edit.rendered().0)
    }

    fn max_rows(&self) -> usize {
        self.cfg.result_rows.max(1)
    }

    fn apply_appearance(&mut self, appearance: &xon_core::theme::ThemeAppearance) {
        let colors = xon_core::theme::resolved_colors(appearance);
        if let Some(r) = self.renderer.as_mut() {
            r.set_theme(colors);
        }
    }

    fn refresh_usage(&mut self) {
        let usage = xon_core::usage::load_usage(&self.dir);
        self.matcher.set_usage_map(&usage.entries, xon_core::usage::now_ms());
    }

    fn reset_view_state(&mut self, hwnd: HWND) {
        self.edit.reset();
        self.active_cmd = None;
        self.browsing = false;
        self.selected = 0;
        self.row_count = 0;
        self.show_list = false;
        self.no_hits = false;
        self.filtered.clear();
        self.opt_values.clear();
        self.row_views.clear();
        self.row_actions.clear();
        self.hover_row = None;
        self.mouse_down_row = None;
        self.theme_module.preview(None);
        self.apply_appearance(&self.theme_module.appearance());
        let new_h = logical_height(false, 0);
        self.logical_h = new_h;
        self.resize_window(hwnd);
    }

    fn recompute(&mut self, hwnd: HWND) {
        let raw = self.query_string();
        let slash_owned: Option<String> = raw.strip_prefix('/').map(str::to_string);

        if let Some(ac) = &self.active_cmd {
            let still = slash_owned.as_deref().is_some_and(|s| s.starts_with(ac.as_str()));
            if !still {
                self.active_cmd = None;
            }
        }

        self.row_views.clear();
        self.row_actions.clear();
        self.opt_values.clear();
        self.filtered.clear();

        let max_rows = self.max_rows();
        let show_list;
        let mut no_hits = false;
        let row_count: usize;

        if let Some(sl) = &slash_owned {
            show_list = true;
            if let Some(ac_name) = self.active_cmd.clone() {
                if let Some(ci) = self.commands.iter().position(|c| c.name == ac_name) {
                    let q = &sl[ac_name.len()..];
                    let opts: Vec<xon_core::slash::CommandOption> =
                        xon_core::slash::filter_options(&self.commands[ci].options, q)
                            .into_iter()
                            .cloned()
                            .collect();
                    row_count = opts.len();
                    for (i, o) in opts.iter().enumerate() {
                        let is_cur = self.theme_module.is_option_current(&o.value);
                        let sub = if is_cur { format!("当前 · {}", o.hint) } else { o.hint.clone() };
                        self.row_views.push(RowView {
                            idx: i,
                            name: o.display_label().to_string(),
                            sub: Some(sub),
                            sub_current: is_cur,
                            selected: self.selected == i as i32,
                            hover: self.hover_row == Some(i),
                            avatar: Some(AvatarSpec::Emoji(o.emoji.clone())),
                            is_note: false,
                        });
                        self.opt_values.push(o.value.clone());
                        self.row_actions.push(RowAction::Option(o.value.clone()));
                    }
                    if row_count == 0 {
                        let labels: Vec<&str> = self.commands[ci].options.iter().map(|o| o.display_label()).collect();
                        self.push_note(&format!("无匹配 · 可选 {}", labels.join(" / ")));
                    }
                } else {
                    row_count = 0;
                    self.push_note("无此指令 · 退格查看全部指令");
                }
            } else {
                let found = xon_core::slash::filter_commands(&self.commands, sl);
                let ordered: Vec<(usize, &str, &str, &str)> = found
                    .iter()
                    .take(max_rows)
                    .filter_map(|fc| {
                        self.commands
                            .iter()
                            .enumerate()
                            .find(|(_, c)| c.name == fc.name)
                            .map(|(i, c)| (i, c.name, c.hint, c.emoji))
                    })
                    .collect();
                self.selected = if sl.is_empty() { -1 } else { self.selected.max(0) };
                row_count = ordered.len();
                for (i, (ci, name, hint, emoji)) in ordered.iter().enumerate() {
                    self.row_views.push(RowView {
                        idx: i,
                        name: format!("/{name}"),
                        sub: Some((*hint).to_string()),
                        sub_current: false,
                        selected: self.selected == i as i32,
                        hover: self.hover_row == Some(i),
                        avatar: Some(AvatarSpec::Emoji((*emoji).to_string())),
                        is_note: false,
                    });
                    self.row_actions.push(RowAction::Command(*ci));
                }
                if row_count == 0 {
                    self.push_note("无此指令 · 退格查看全部指令");
                }
            }
        } else {
            let query = raw.trim();
            self.filtered = if !query.is_empty() {
                self.matcher.search(&raw).into_iter().take(max_rows).collect()
            } else if self.browsing {
                self.matcher.frequent(max_rows)
            } else {
                Vec::new()
            };

            if self.selected < 0 || self.selected >= self.filtered.len() as i32 {
                self.selected = (self.filtered.len() as i32 - 1).max(0);
            }
            show_list = !query.is_empty() || self.browsing;
            no_hits = show_list && self.filtered.is_empty();

            // Decode cached icons before building row views so cached icons render immediately
            // instead of staying on Letter avatars until an unrelated refresh.
            self.decode_visible_cached_icons();
            for (i, &ai) in self.filtered.iter().enumerate() {
                let app = self.matcher.apps()[ai].clone();
                let avatar = if let Some(e) = xon_core::system::system_emoji(&app.launch_path) {
                    AvatarSpec::Emoji(e.to_string())
                } else if self.icon_pixels.contains_key(&app.launch_path) {
                    AvatarSpec::Icon(app.launch_path.clone())
                } else {
                    AvatarSpec::Letter(app.name.trim().chars().next().unwrap_or('?').to_uppercase().to_string())
                };
                self.row_views.push(RowView {
                    idx: i,
                    name: app.name.clone(),
                    sub: app_subtitle(&app),
                    sub_current: false,
                    selected: self.selected == i as i32,
                    hover: self.hover_row == Some(i),
                    avatar: Some(avatar),
                    is_note: false,
                });
                self.row_actions.push(RowAction::Launch(app));
            }
            if no_hits {
                let msg = if !query.is_empty() {
                    "无匹配 · 试试拼音首字母或缩短关键词"
                } else {
                    "暂无条目 · 用托盘菜单添加便携应用"
                };
                self.push_note(msg);
            }
            row_count = self.filtered.len();
        }

        self.row_count = row_count;
        self.no_hits = no_hits;
        self.show_list = show_list;

        let new_h = logical_height(show_list, self.row_views.len());
        if (new_h - self.logical_h).abs() > 0.01 {
            self.logical_h = new_h;
            self.resize_window(hwnd);
        }

        self.sync_preview();
        self.request_missing_icons();
        self.draw(hwnd);
        self.trace_view_state();
    }

    fn push_note(&mut self, text: &str) {
        self.row_views.push(RowView {
            idx: 0,
            name: text.to_string(),
            sub: None,
            sub_current: false,
            selected: false,
            hover: false,
            avatar: None,
            is_note: true,
        });
        self.row_actions.push(RowAction::None);
    }

    fn sync_preview(&mut self) {
        let choice = if self.active_cmd.is_some() && self.selected >= 0 && (self.selected as usize) < self.opt_values.len() {
            self.theme_module.choice_for_option_value(&self.opt_values[self.selected as usize])
        } else {
            None
        };
        if let Some(app) = self.theme_module.preview(choice) {
            self.apply_appearance(&app);
        }
    }

    fn set_active(&mut self, i: i32, hwnd: HWND) {
        if self.selected == i {
            return;
        }
        self.selected = i;
        for (j, rv) in self.row_views.iter_mut().enumerate() {
            if !rv.is_note {
                rv.selected = (j as i32) == i;
            }
        }
        self.sync_preview();
        self.draw(hwnd);
        self.trace_view_state();
    }

    fn trace_view_state(&self) {
        if self.trace_path.is_none() {
            return;
        }
        let names: Vec<&str> = self.row_views.iter().take(10).map(|r| r.name.as_str()).collect();
        self.trace(
            "view",
            &format!(
                "sel={} rows={} list={} cmd={} names={}",
                self.selected,
                self.row_count,
                self.show_list as u8,
                self.active_cmd.as_deref().unwrap_or(""),
                names.join("|")
            ),
        );
    }

    fn decode_visible_cached_icons(&mut self) {
        let target_px = self.icon_target_px.load(std::sync::atomic::Ordering::Relaxed).max(16);
        let mut upgrade: Vec<(String, Option<String>, u32)> = Vec::new();
        for &ai in &self.filtered {
            let app = &self.matcher.apps()[ai];
            let p = &app.launch_path;
            if xon_core::is_system_uri(p) {
                continue;
            }
            if !self.icon_pixels.contains_key(p) {
                let uri = app.icon.clone().or_else(|| self.icon_cache.lookup_disk(p));
                if let Some(uri) = &uri {
                    if let Some(pixels) = xon_core::icons::decode_png_data_uri(uri) {
                        if self.icon_pixels.len() >= 128 {
                            let drop: Vec<String> = self.icon_pixels.keys().take(32).cloned().collect();
                            for k in drop { self.icon_pixels.remove(&k); }
                        }
                        self.icon_pixels.insert(p.clone(), pixels);
                    }
                }
            }
            // Cache entries not matching exact physical slot size (legacy 32px/64px icons, or DPI
            // change) blur under GDI AlphaBlend stretch. Show them immediately as a placeholder and
            // queue one background re-extract at exact target_px, then persist back to disk cache.
            if let Some((_, w, h)) = self.icon_pixels.get(p) {
                if (*w != target_px || *h != target_px)
                    && !self.icon_hi_requested.contains(p)
                    && !self.icon_queued.contains(p)
                    && self.icon_tries.get(p).copied().unwrap_or(0) < MAX_ICON_TRIES
                {
                    self.icon_hi_requested.insert(p.clone());
                    self.icon_queued.insert(p.clone());
                    upgrade.push((p.clone(), None, target_px));
                }
            }
        }
        if !upgrade.is_empty() {
            let (lock, cvar) = &*self.icon_queue;
            let mut q = lock.lock().unwrap();
            for item in upgrade {
                q.push_back(item);
            }
            cvar.notify_all();
        }
    }

    fn request_missing_icons(&mut self) {
        let mut batch = Vec::new();
        for &ai in &self.filtered {
            let app = &self.matcher.apps()[ai];
            let p = &app.launch_path;
            if xon_core::is_system_uri(p)
                || self.icon_pixels.contains_key(p)
                || self.icon_queued.contains(p)
                || self.icon_tries.get(p).copied().unwrap_or(0) >= MAX_ICON_TRIES
            {
                continue;
            }
            self.icon_queued.insert(p.clone());
            let target = self.icon_target_px.load(std::sync::atomic::Ordering::Relaxed);
            let uri = app.icon.clone().or_else(|| self.icon_cache.lookup_disk(p));
            batch.push((p.clone(), uri, target));
        }
        if !batch.is_empty() {
            let (lock, cvar) = &*self.icon_queue;
            let mut q = lock.lock().unwrap();
            for item in batch {
                q.push_back(item);
            }
            cvar.notify_all();
        }
    }

    fn consume_icon_results(&mut self, hwnd: HWND) {
        let drained: Vec<(String, Option<(Vec<u8>, u32, u32)>)> = {
            let mut m = self.icon_results.lock().unwrap();
            m.drain().collect()
        };
        if drained.is_empty() {
            return;
        }
        for (path, res) in drained {
            self.icon_queued.remove(&path);
            match res {
                Some(pixels) => {
                    self.icon_pixels.insert(path, pixels);
                }
                None => {
                    let t = self.icon_tries.get(&path).copied().unwrap_or(0) + 1;
                    self.icon_tries.insert(path, t);
                }
            }
        }
        if self.visible {
            self.recompute(hwnd);
        }
    }

    fn request_index_rebuild(&self, _hwnd: HWND) {
        let _ = self.index_req_tx.send(self.applied_sources.clone());
    }

    fn apply_index_snapshot(&mut self, hwnd: HWND) {
        let apps = self.pending_index.lock().unwrap().take();
        if let Some(apps) = apps {
            self.icon_cache.flush_force();
            let total = apps.len();
            let store_n = apps.iter().filter(|a| xon_core::store::is_store_launch_path(&a.launch_path)).count();
            let sys_n = apps.iter().filter(|a| xon_core::is_system_uri(&a.launch_path)).count();
            self.trace("index_ready", &format!("count={total} store={store_n} system={sys_n}"));
            self.known_paths = apps.iter().map(|a| a.launch_path.clone()).collect();
            self.matcher.index(apps);
            self.refresh_usage();
            if self.visible {
                self.recompute(hwnd);
            }
        }
    }

    fn launch(&mut self, hwnd: HWND, app: &xon_core::AppInfo, as_admin: bool) {
        let path = app.launch_path.as_str();
        let store_app = xon_core::store::is_store_launch_path(path);
        let elevate = as_admin && !xon_core::is_system_uri(path) && !store_app;

        let res = if store_app {
            xon_core::store::launch(xon_core::store::strip_launch_prefix(path))
        } else if xon_core::portable::is_known_portable(&self.dir, path) {
            xon_core::portable::launch_portable(path, elevate)
        } else if elevate {
            tray::run_elevated(path)
        } else {
            tray::open_path(path)
        };

        match res {
            Ok(()) => {
                let launch_path = path.to_string();
                let known = self.known_paths.clone();
                let dir = self.dir.clone();
                if !known.is_empty() {
                    std::thread::spawn(move || {
                        xon_core::usage::record_launch(&dir, &launch_path, &known);
                    });
                }
                self.hide(hwnd);
            }
            Err(e) => {
                self.trace("launch_err", &format!("{e}"));
            }
        }
    }

    fn commit_theme(&mut self, choice: xon_core::theme::ThemeChoice, hwnd: HWND) {
        let res = self.theme_module.commit(&choice, &self.store);
        self.cfg.theme = self.theme_module.current_theme().to_string();
        self.cfg.colors = self.theme_module.committed_colors().clone();
        self.apply_appearance(&self.theme_module.appearance());
        match res {
            Ok(()) => {
                if self.active_cmd.is_some() {
                    self.recompute(hwnd);
                } else {
                    self.recompute(hwnd);
                }
            }
            Err(e) => {
                self.trace("theme_commit_err", &e.replace('"', "'"));
                self.recompute(hwnd);
            }
        }
    }

    fn activate(&mut self, i: i32, admin: bool, hwnd: HWND) {
        if i < 0 || i as usize >= self.row_count {
            return;
        }
        let Some(action) = self.row_actions.get(i as usize).cloned() else { return };
        match action {
            RowAction::Launch(a) => self.launch(hwnd, &a, admin),
            RowAction::Command(ci) => {
                let Some(cmd) = self.commands.get(ci) else { return };
                if cmd.has_options() {
                    let input = format!("/{}", cmd.name);
                    self.active_cmd = Some(cmd.name.to_string());
                    self.edit.reset();
                    self.edit.insert_str(&input);
                    self.selected = 0;
                    self.browsing = false;
                    self.recompute(hwnd);
                } else {
                    match cmd.name {
                        "light" | "dark" | "auto" => {
                            let choice = xon_core::theme::ThemeChoice::Theme(cmd.name.to_string());
                            self.commit_theme(choice, hwnd);
                        }
                        "config" => self.open_config(),
                        _ => {}
                    }
                }
            }
            RowAction::Option(value) => {
                if let Some(choice) = self.theme_module.choice_for_option_value(&value) {
                    self.commit_theme(choice, hwnd);
                }
            }
            RowAction::None => {}
        }
    }

    fn open_config(&self) {
        self.store.ensure_settings_exists();
        let p = self.store.settings_path();
        let _ = tray::open_path(&p.to_string_lossy());
    }

    fn resize_window(&self, hwnd: HWND) {
        let scale = self.dpi / 96.0;
        let pw = (WIN_W * scale).round() as i32;
        let ph = (self.logical_h * scale).round() as i32;
        unsafe {
            let _ = SetWindowPos(hwnd, None, 0, 0, pw, ph, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn draw(&mut self, hwnd: HWND) {
        if self.renderer.is_none() {
            let colors = xon_core::theme::resolved_colors(&self.theme_module.appearance());
            match Renderer::new(hwnd, self.dpi, &self.cfg.font, colors) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => self.trace("render_init_err", &format!("{e:?}")),
            }
        }
        let footer = FooterView {
            show_list: self.show_list,
            no_hits: self.no_hits,
            in_slash: self.query_string().starts_with('/'),
            active_cmd: self.active_cmd.is_some(),
            has_valid_selection: self.row_count > 0 && self.selected >= 0 && (self.selected as usize) < self.row_count,
            browsing: self.browsing,
        };
        if let Some(r) = self.renderer.as_mut() {
            if let Err(e) = r.render(hwnd, &self.edit, &self.row_views, self.show_list, &footer, &self.icon_pixels) {
                self.trace("render_err", &format!("{e:?}"));
            }
        }
    }

    fn after_edit(&mut self, hwnd: HWND, query_changed: bool, event: &str) {
        if query_changed {
            self.browsing = false;
            self.selected = 0;
            self.recompute(hwnd);
        } else {
            self.draw(hwnd);
        }
        if self.edit.composing {
            let pos = self.ime_anchor_dip();
            unsafe { update_ime_position(hwnd, pos, self.dpi); }
        }
        self.trace(event, "");
    }

    fn show(&mut self, hwnd: HWND) {
        unsafe {
            self.reset_view_state(hwnd);
            self.refresh_usage();

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            let mut dx = 0u32;
            let mut dy = 0u32;
            if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
                self.dpi = dx as f32;
            } else {
                let d = GetDpiForWindow(hwnd);
                if d > 0 { self.dpi = d as f32; }
            }
            self.icon_target_px.store((24.0 * self.dpi / 96.0).round().max(16.0) as u32, std::sync::atomic::Ordering::Relaxed);
            if let Some(r) = self.renderer.as_mut() {
                r.set_dpi(self.dpi);
                r.scroll_x = 0.0;
            }

            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                rcMonitor: RECT::default(),
                rcWork: RECT::default(),
                dwFlags: 0,
            };
            let _ = GetMonitorInfoW(hmon, &mut mi);
            let scale = self.dpi / 96.0;
            let pw = (WIN_W * scale).round() as i32;
            let ph = (self.logical_h * scale).round() as i32;
            let ww = mi.rcWork.right - mi.rcWork.left;
            let wh = mi.rcWork.bottom - mi.rcWork.top;
            let x = mi.rcWork.left + (ww - pw).max(0) / 2;
            let y = mi.rcWork.top + (wh - ph).max(0) / 2;

            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE);
            self.visible = true;
            let _ = ShowWindow(hwnd, SW_SHOW);
            force_foreground(hwnd);
            self.draw(hwnd);
            self.trace("show", &format!("dpi={} pos=({},{}) size=({},{})", self.dpi, x, y, pw, ph));
        }
    }

    fn hide(&mut self, hwnd: HWND) {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return;
            }
            if self.edit.composing {
                let himc = ImmGetContext(hwnd);
                if !himc.0.is_null() {
                    let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
                    let _ = ImmReleaseContext(hwnd, himc);
                }
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            self.visible = false;
            self.trace("hide", "");
            self.reset_view_state(hwnd);
            self.icon_pixels.clear();
            if let Some(r) = self.renderer.as_mut() {
                r.release_buffer();
                r.clear_bitmaps();
            }
        }
    }

    fn ime_anchor_dip(&self) -> (f32, f32) {
        let x = self.renderer
            .as_ref()
            .map(|r| r.caret_client_dip(&self.edit).0)
            .unwrap_or(INPUT_X);
        (x, (self.logical_h - 10.0).max(60.0))
    }

    fn after_modal(&self, hwnd: HWND) {
        if self.modal_guard == 0 && unsafe { IsWindowVisible(hwnd).as_bool() } {
            unsafe {
                if GetForegroundWindow() != hwnd {
                    let _ = PostMessageW(Some(hwnd), WM_CHECK_BLUR, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    fn show_context_menu(&mut self, hwnd: HWND, row: usize, x: i32, y: i32) {
        let Some(RowAction::Launch(app)) = self.row_actions.get(row).cloned() else { return };
        let location = reveal_path(&app.launch_path);
        let Some(location) = location else { return };
        self.set_active(row as i32, hwnd);

        let items = vec![
            MenuItem::Item(tray::CM_RUN_ADMIN, "以管理员身份运行".to_string()),
            MenuItem::Item(tray::CM_REVEAL, "打开文件所在的位置".to_string()),
        ];
        let picked = tray::show_popup_menu(hwnd, &items, x, y, &mut self.modal_guard);
        match picked {
            Some(id) if id == tray::CM_RUN_ADMIN => {
                self.launch(hwnd, &app, true);
                return;
            }
            Some(id) if id == tray::CM_REVEAL => {
                let _ = tray::reveal_in_explorer(&location);
            }
            _ => {}
        }
        self.after_modal(hwnd);
        if self.visible {
            self.draw(hwnd);
        }
    }

    fn show_tray_menu(&mut self, hwnd: HWND) {
        let m = xon_core::portable::load_manifest(&self.dir);
        let mut items = vec![MenuItem::Item(tray::TID_ADD_PORTABLE, "添加便携应用…".to_string())];
        let mut remove_paths: Vec<String> = Vec::new();
        if !m.apps.is_empty() {
            let mut sub = Vec::new();
            for (i, e) in m.apps.iter().enumerate() {
                let label = e.name.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| xon_core::portable::file_stem(&e.path));
                sub.push(MenuItem::Item(REMOVE_PORTABLE_BASE + i, label));
                remove_paths.push(e.path.clone());
            }
            items.push(MenuItem::Sub("移除便携应用".to_string(), sub));
        }
        items.push(MenuItem::Item(tray::TID_OPEN_CONFIG, "打开配置文件…".to_string()));
        items.push(MenuItem::Item(tray::TID_RESCAN, "重扫索引".to_string()));
        items.push(MenuItem::Item(tray::TID_CLEAR_USAGE, "清空使用记录".to_string()));
        items.push(MenuItem::Item(tray::TID_CLEAR_ICONS, "清除图标缓存".to_string()));
        items.push(MenuItem::Sep);
        items.push(MenuItem::Item(tray::TID_ABOUT, "关于 xon".to_string()));
        items.push(MenuItem::Item(tray::TID_QUIT, "退出".to_string()));

        let (x, y) = tray::cursor_pos_screen();
        let picked = tray::show_popup_menu(hwnd, &items, x, y, &mut self.modal_guard);
        match picked {
            Some(tray::TID_ADD_PORTABLE) => {
                if let Some(path) = tray::pick_exe_dialog(hwnd, &mut self.modal_guard) {
                    if xon_core::portable::add_portable(&self.dir, &path).unwrap_or(false) {
                        self.request_index_rebuild(hwnd);
                    }
                }
            }
            Some(tray::TID_OPEN_CONFIG) => self.open_config(),
            Some(tray::TID_RESCAN) => {
                self.icon_tries.clear();
                self.request_index_rebuild(hwnd);
            }
            Some(tray::TID_CLEAR_USAGE) => {
                let _ = xon_core::usage::clear_usage(&self.dir);
            }
            Some(tray::TID_CLEAR_ICONS) => {
                self.icon_cache.clear();
                self.icon_pixels.clear();
                self.icon_tries.clear();
                if let Some(r) = self.renderer.as_mut() {
                    r.clear_bitmaps();
                }
                self.request_index_rebuild(hwnd);
            }
            Some(tray::TID_ABOUT) => {
                tray::show_about(&mut self.modal_guard);
            }
            Some(tray::TID_QUIT) => {
                self.icon_cache.flush_force();
                unsafe { PostQuitMessage(0); }
                return;
            }
            Some(id) if id >= REMOVE_PORTABLE_BASE => {
                let idx = id - REMOVE_PORTABLE_BASE;
                if let Some(p) = remove_paths.get(idx) {
                    if xon_core::portable::remove_portable(&self.dir, p).is_ok() {
                        self.request_index_rebuild(hwnd);
                    }
                }
            }
            _ => {}
        }
        self.after_modal(hwnd);
    }

    fn handle_config_change(&mut self, hwnd: HWND) {
        let Ok(text) = std::fs::read_to_string(self.store.settings_path()) else { return };
        if self.store.is_own_write(&text) {
            self.trace("cfg_own_write", "");
            return;
        }
        let Ok(cfg) = json5::from_str::<xon_core::config::Config>(&text) else { return };

        if cfg.autostart != self.applied_autostart {
            if xon_core::autostart::apply(cfg.autostart).is_ok() {
                self.applied_autostart = cfg.autostart;
            }
        }
        let mut rebuild = false;
        if cfg.sources != self.applied_sources {
            self.applied_sources = cfg.sources.clone();
            rebuild = true;
        }

        if self.cfg.font != cfg.font {
            if let Some(r) = self.renderer.as_mut() {
                r.set_font(&cfg.font);
            }
        }
        if let Some(app) = self.theme_module.apply_settings(Some(&cfg.theme), &cfg.colors) {
            self.apply_appearance(&app);
        }

        let new_rows = if cfg.result_rows > 0 { cfg.result_rows } else { self.cfg.result_rows };
        let rows_changed = new_rows != self.cfg.result_rows;

        self.cfg = cfg;
        self.trace("cfg_reload", &format!("rows={} theme={}", self.cfg.result_rows, self.cfg.theme));
        if rebuild {
            self.request_index_rebuild(hwnd);
        }
        if rows_changed || self.visible {
            self.recompute(hwnd);
        } else {
            self.draw(hwnd);
        }
    }
}

fn app_subtitle(a: &xon_core::AppInfo) -> Option<String> {
    let fold = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect() };
    let name_f = fold(&a.name);
    let native = a
        .aliases
        .iter()
        .map(|s| s.trim())
        .find(|s| !s.is_empty() && fold(s) != name_f)
        .unwrap_or("");
    let comment = a.comment.as_deref().unwrap_or("").trim();
    if !native.is_empty() && !comment.is_empty() {
        Some(format!("{native} · {comment}"))
    } else if !native.is_empty() {
        Some(native.to_string())
    } else if !comment.is_empty() {
        Some(comment.to_string())
    } else {
        None
    }
}

fn reveal_path(launch_path: &str) -> Option<String> {
    let p = launch_path.trim();
    if p.is_empty() || xon_core::is_system_uri(p) || xon_core::is_store_path(p) {
        None
    } else {
        Some(p.to_string())
    }
}

fn json_escape(s: &str) -> String {
    serde_json::to_string(s)
        .map(|q| q[1..q.len().saturating_sub(1)].to_string())
        .unwrap_or_default()
}


/// Test-only hook (enabled solely when `XON_TEST_HOOKS` is set in process env and triggered via
/// `WM_TEST_IME_PROFILE`): activates/restores an input profile on THIS window's thread, which is
/// the only thread where TSF `ActivateProfile` takes effect. Never touches other windows' layout.
unsafe fn test_switch_ime_profile(chinese: bool) -> (bool, String) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{LoadKeyboardLayoutW, HKL, KLF_NOTELLSHELL};
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let profs: ITfInputProcessorProfileMgr = match CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) {
        Ok(p) => p,
        Err(e) => return (false, format!("co_create_err={e:?}")),
    };
    // Switch the thread's current input language first; ActivateProfile without
    // TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE fails when langid != current input language.
    let kl_name = if chinese { "00000804" } else { "00000409" };
    let mut klid: Vec<u16> = kl_name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut detail = String::new();
    if let Ok(hkl_kl) = LoadKeyboardLayoutW(PCWSTR(klid.as_mut_ptr()), KLF_NOTELLSHELL) {
        let lang = if chinese { 0x0804 } else { 0x0409 };
        let null_guid = GUID::from_u128(0); // CLSID_NULL / GUID_NULL: must be non-null pointer to REFCLSID
        match profs.ActivateProfile(TF_PROFILETYPE_KEYBOARDLAYOUT, lang, &null_guid, &null_guid, hkl_kl, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE) {
            Ok(()) => detail.push_str("kl_ok "),
            Err(e) => detail.push_str(&format!("kl_err={e:?} ")),
        }
    } else {
        detail.push_str("load_kl_failed ");
    }
    if chinese {
        // Weasel (小狼毫) TIP profile from this machine's language list; allow override via env GUIDs.
        let clsid = std::env::var("XON_TEST_IME_CLSID").ok()
            .map(|s| GUID::from_u128(parse_guid_u128(&s)))
            .unwrap_or(GUID::from_u128(0xA3F4CDED_B1E9_41EE_9CA6_7B4D0DE6CB0A));
        let profile = std::env::var("XON_TEST_IME_PROFILE").ok()
            .map(|s| GUID::from_u128(parse_guid_u128(&s)))
            .unwrap_or(GUID::from_u128(0x3D02CAB6_2B8E_4781_BA20_1C9267529467));
        let r = profs.ActivateProfile(
            TF_PROFILETYPE_INPUTPROCESSOR, 0x0804, &clsid, &profile, HKL(std::ptr::null_mut()),
            TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
        );
        detail.push_str(&format!("tip={r:?}"));
        (r.is_ok(), detail)
    } else {
        (true, detail)
    }
}

fn parse_guid_u128(s: &str) -> u128 {
    let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    u128::from_str_radix(&hex, 16).unwrap_or(0)
}

unsafe fn force_foreground(hwnd: HWND) {
    let _ = SetForegroundWindow(hwnd);
    if windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() != hwnd {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
    }
}

unsafe fn is_ime_composing(hwnd: HWND, edit: &EditBuffer) -> bool {
    if edit.composing {
        return true;
    }
    let himc = ImmGetContext(hwnd);
    if himc.0.is_null() {
        return false;
    }
    let n = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
    let _ = ImmReleaseContext(hwnd, himc);
    n > 0
}

unsafe fn read_imm_string(himc: HIMC, key: IME_COMPOSITION_STRING) -> Option<Vec<u16>> {
    let bytes = ImmGetCompositionStringW(himc, key, None, 0);
    if bytes < 0 {
        return None;
    }
    if bytes == 0 {
        return Some(Vec::new());
    }
    let units = (bytes as usize) / 2 + 2;
    let mut buf = vec![0u16; units];
    let got = ImmGetCompositionStringW(
        himc,
        key,
        Some(buf.as_mut_ptr() as *mut c_void),
        (buf.len() * 2) as u32,
    );
    if got < 0 {
        return None;
    }
    let count = ((got as usize) / 2).min(buf.len());
    buf.truncate(count);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    Some(buf)
}

unsafe fn read_cursor_chars(himc: HIMC) -> Option<usize> {
    let v = ImmGetCompositionStringW(himc, GCS_CURSORPOS, None, 0);
    if v >= 0 { Some((v & 0xffff) as usize) } else { None }
}

unsafe fn update_ime_position(hwnd: HWND, cursor: (f32, f32), dpi: f32) {
    let himc = ImmGetContext(hwnd);
    if himc.0.is_null() {
        return;
    }
    let scale = dpi / 96.0;
    let mut lf = LOGFONTW::default();
    lf.lfHeight = -(18.0 * scale).round() as i32;
    lf.lfCharSet = FONT_CHARSET(134);
    for (slot, ch) in lf.lfFaceName.iter_mut().take(31).zip("Microsoft YaHei".encode_utf16()) {
        *slot = ch;
    }
    let _ = ImmSetCompositionFontW(himc, &lf);

    let mut cr = RECT::default();
    let _ = GetClientRect(hwnd, &mut cr);
    let px = (cursor.0 * scale).round() as i32;
    let py = (cursor.1 * scale).round() as i32;
    let comp_form = COMPOSITIONFORM {
        dwStyle: CFS_FORCE_POSITION,
        ptCurrentPos: POINT { x: px, y: py },
        rcArea: cr,
    };
    let ok_comp = ImmSetCompositionWindow(himc, &comp_form);
    let cand = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_CANDIDATEPOS,
        ptCurrentPos: POINT { x: px, y: py },
        rcArea: RECT::default(),
    };
    let ok_cand = ImmSetCandidateWindow(himc, &cand);
    let _ = ImmReleaseContext(hwnd, himc);
    let _ = (ok_comp, ok_cand);
    let _ = CreateCaret(hwnd, Default::default(), 1, (-(18.0 * scale).round() as i32).max(1) as i32);
    let _ = SetCaretPos(px, py);
}

unsafe fn read_clipboard(hwnd: HWND) -> Option<String> {
    if OpenClipboard(Some(hwnd)).is_err() {
        return None;
    }
    let result = (|| {
        let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let hg = HGLOBAL(h.0);
        let ptr = GlobalLock(hg) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut out = Vec::new();
        for i in 0..65536usize {
            let u = std::ptr::read_volatile(ptr.add(i));
            if u == 0 {
                break;
            }
            out.push(u);
        }
        let _ = GlobalUnlock(hg);
        Some(String::from_utf16_lossy(&out))
    })();
    let _ = CloseClipboard();
    result
}

unsafe fn write_clipboard(hwnd: HWND, text: &str) {
    if OpenClipboard(Some(hwnd)).is_err() {
        return;
    }
    let _ = EmptyClipboard();
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * 2;
    if let Ok(hg) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
        let dst = GlobalLock(hg) as *mut u16;
        if !dst.is_null() {
            std::ptr::copy_nonoverlapping(units.as_ptr(), dst, units.len());
            let _ = GlobalUnlock(hg);
            if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(windows::Win32::Foundation::HANDLE(hg.0))).is_ok() {
                let _ = CloseClipboard();
                return;
            }
        }
        let _ = GlobalFree(Some(hg));
    }
    let _ = CloseClipboard();
}

fn mouse_dip(state: &App, lparam: LPARAM) -> (f32, f32) {
    let scale = state.dpi / 96.0;
    let lx = (lparam.0 as i16) as f32 / scale;
    let ly = ((lparam.0 >> 16) as i16) as f32 / scale;
    (lx, ly)
}

fn hit_row(state: &App, ly: f32) -> Option<usize> {
    if !state.show_list || ly < LIST_TOP {
        return None;
    }
    let r = ((ly - LIST_TOP) / ROW_H).floor().max(0.0) as usize;
    if r < state.row_actions.len() && r < state.row_count {
        Some(r)
    } else {
        None
    }
}

unsafe fn set_caret_from_mouse(hwnd: HWND, state: &mut App, lparam: LPARAM, extend: bool) {
    let (lx, ly) = mouse_dip(state, lparam);
    if ly < 56.0 {
        if let Some(r) = state.renderer.as_ref() {
            let pos = r.hit_test_input(&state.edit, lx.clamp(INPUT_X, INPUT_RIGHT), ly);
            state.edit.set_caret_rendered(pos, extend);
        }
    }
    state.draw(hwnd);
}

fn key_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

unsafe fn handle_key_down(hwnd: HWND, state: &mut App, vk: u32, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if is_ime_composing(hwnd, &state.edit) {
        return Some(DefWindowProcW(hwnd, msg, wparam, lparam));
    }

    let ctrl = key_down(VK_CONTROL.0);
    let shift = key_down(VK_SHIFT.0);
    let alt = key_down(VK_MENU.0);

    if alt && !ctrl {
        if (VK_0.0 as u32..=VK_9.0 as u32).contains(&vk) || (VK_NUMPAD0.0 as u32..=VK_NUMPAD9.0 as u32).contains(&vk) {
            let digit = if (VK_0.0 as u32..=VK_9.0 as u32).contains(&vk) {
                (vk - VK_0.0 as u32) as usize
            } else {
                (vk - VK_NUMPAD0.0 as u32) as usize
            };
            let idx = if digit == 0 { 9 } else { digit - 1 };
            if (idx as i32) < state.row_count as i32 {
                state.activate(idx as i32, false, hwnd);
            }
            return Some(LRESULT(0));
        }
        if vk == VK_RETURN.0 as u32 {
            // Alt+Enter is not a launcher binding; pass through.
            return None;
        }
    }

    if ctrl {
        if vk == VK_RETURN.0 as u32 {
            state.activate(state.selected, true, hwnd);
            return Some(LRESULT(0));
        }
        if vk == VK_A.0 as u32 {
            state.edit.select_all();
            state.draw(hwnd);
            state.trace("select_all", "");
            return Some(LRESULT(0));
        }
        if vk == VK_C.0 as u32 {
            let s = state.edit.selected_string();
            if !s.is_empty() { write_clipboard(hwnd, &s); }
            return Some(LRESULT(0));
        }
        if vk == VK_X.0 as u32 {
            let s = state.edit.selected_string();
            if !s.is_empty() {
                write_clipboard(hwnd, &s);
                state.edit.delete_selection();
                state.after_edit(hwnd, true, "cut");
            }
            return Some(LRESULT(0));
        }
        if vk == VK_V.0 as u32 {
            if let Some(text) = read_clipboard(hwnd) {
                state.edit.insert_str(&text);
                state.after_edit(hwnd, true, "paste");
            }
            return Some(LRESULT(0));
        }
        if vk == VK_Q.0 as u32 {
            state.icon_cache.flush_force();
            PostQuitMessage(0);
            return Some(LRESULT(0));
        }
        return None;
    }

    let n = state.row_count as i32;
    let handled = match vk {
        x if x == VK_UP.0 as u32 => {
            if n > 0 {
                state.set_active((state.selected - 1).rem_euclid(n), hwnd);
            }
            true
        }
        x if x == VK_DOWN.0 as u32 => {
            if n == 0 && state.query_string().trim().is_empty() {
                state.browsing = true;
                state.selected = 0;
                state.recompute(hwnd);
            } else if n > 0 {
                state.set_active((state.selected + 1).rem_euclid(n), hwnd);
            }
            true
        }
        x if x == VK_LEFT.0 as u32 => { state.edit.move_left(shift); state.draw(hwnd); true }
        x if x == VK_RIGHT.0 as u32 => { state.edit.move_right(shift); state.draw(hwnd); true }
        x if x == VK_HOME.0 as u32 => { state.edit.move_home(shift); state.draw(hwnd); true }
        x if x == VK_END.0 as u32 => { state.edit.move_end(shift); state.draw(hwnd); true }
        x if x == VK_BACK.0 as u32 => {
            let changed = state.edit.backspace();
            if changed { state.after_edit(hwnd, true, "backspace"); } else { state.draw(hwnd); }
            true
        }
        x if x == VK_DELETE.0 as u32 => {
            let changed = state.edit.delete_forward();
            if changed { state.after_edit(hwnd, true, "delete"); } else { state.draw(hwnd); }
            true
        }
        x if x == VK_INSERT.0 as u32 => {
            if shift {
                if let Some(text) = read_clipboard(hwnd) {
                    state.edit.insert_str(&text);
                    state.after_edit(hwnd, true, "paste_insert");
                }
            }
            true
        }
        x if x == VK_RETURN.0 as u32 => {
            state.activate(state.selected, shift && ctrl, hwnd);
            true
        }
        x if x == VK_ESCAPE.0 as u32 => {
            if state.active_cmd.is_some() {
                state.active_cmd = None;
                state.selected = 0;
                state.recompute(hwnd);
            } else if state.browsing {
                state.browsing = false;
                state.selected = 0;
                state.recompute(hwnd);
            } else if state.query_string().starts_with('/') {
                state.edit.reset();
                state.selected = 0;
                state.recompute(hwnd);
            } else {
                state.hide(hwnd);
            }
            true
        }
        x if x == 9 => true, // single-line input: ignore Tab
        _ => false,
    };
    if handled { Some(LRESULT(0)) } else { None }
}

unsafe fn handle_context_menu(hwnd: HWND, state: &mut App, lparam: LPARAM, from_mouse: bool) {
    let (sx, sy) = if !from_mouse {
        tray::cursor_pos_screen()
    } else {
        let (x, y) = (lparam.0 as i32, ((lparam.0 >> 16) as i32));
        (x as i16 as i32, y as i16 as i32)
    };
    let mut origin = POINT { x: 0, y: 0 };
    let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin);
    let scale = state.dpi / 96.0;
    let ly = (sy - origin.y) as f32 / scale;
    if let Some(row) = hit_row(state, ly) {
        state.show_context_menu(hwnd, row, sx, sy);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        let ptr = cs.lpCreateParams as isize;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if ptr == 0 {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *(ptr as *mut App);

    match msg {
        WM_CREATE => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            state.draw(hwnd);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_SIZE => LRESULT(0),
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        m if m == WM_TEST_IME_PROFILE && std::env::var_os("XON_TEST_HOOKS").is_some() => {
            let (ok, info) = test_switch_ime_profile(wparam.0 != 0);
            state.trace("test_ime_profile", &format!("chinese={} ok={} {}", wparam.0 != 0, ok, info));
            LRESULT(if ok { 1 } else { 0 })
        }
        WM_HOTKEY if wparam.0 as i32 == HOTKEY_ID => {
            state.trace("hotkey", "");
            if IsWindowVisible(hwnd).as_bool() {
                state.hide(hwnd);
            } else {
                state.show(hwnd);
            }
            LRESULT(0)
        }
        WM_WAKE => {
            if !IsWindowVisible(hwnd).as_bool() {
                state.show(hwnd);
            } else {
                state.reset_view_state(hwnd);
                state.refresh_usage();
                force_foreground(hwnd);
                state.draw(hwnd);
            }
            LRESULT(0)
        }
        WM_INDEX_READY => {
            state.apply_index_snapshot(hwnd);
            // In case a request arrived between thread's last check and busy=false.
            LRESULT(0)
        }
        WM_CFG_CHANGED => {
            state.handle_config_change(hwnd);
            LRESULT(0)
        }
        WM_RESYNC_INDEX => {
            state.request_index_rebuild(hwnd);
            LRESULT(0)
        }
        WM_ICONS_READY => {
            state.consume_icon_results(hwnd);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let next = read_system_theme();
            if let Some(app) = state.theme_module.set_system_theme(next) {
                state.apply_appearance(&app);
                if IsWindowVisible(hwnd).as_bool() {
                    state.draw(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE | WM_KILLFOCUS | WM_ACTIVATEAPP | WM_NCACTIVATE => {
            let inactive = if msg == WM_ACTIVATE || msg == WM_ACTIVATEAPP {
                (wparam.0 & 0xffff) as u32 == WA_INACTIVE
            } else {
                wparam.0 == 0
            };
            if inactive && IsWindowVisible(hwnd).as_bool() {
                let _ = PostMessageW(Some(hwnd), WM_CHECK_BLUR, wparam, LPARAM(0));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CHECK_BLUR => {
            if state.modal_guard == 0 && IsWindowVisible(hwnd).as_bool() {
                let fg = GetForegroundWindow();
                if fg != hwnd {
                    state.hide(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam.0 >> 16) & 0xffff) as f32;
            if new_dpi > 0.0 {
                state.dpi = new_dpi;
                state.icon_target_px.store((24.0 * new_dpi / 96.0).round().max(16.0) as u32, std::sync::atomic::Ordering::Relaxed);
                if let Some(r) = state.renderer.as_mut() { r.set_dpi(new_dpi); }
            }
            if lparam.0 != 0 {
                let r = &*(lparam.0 as *const RECT);
                let scale = state.dpi / 96.0;
                let pw = (WIN_W * scale).round() as i32;
                let ph = (state.logical_h * scale).round() as i32;
                let _ = SetWindowPos(hwnd, None, r.left, r.top, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            state.draw(hwnd);
            LRESULT(0)
        }
        WM_IME_SETCONTEXT => {
            let filtered = LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
            DefWindowProcW(hwnd, msg, wparam, filtered)
        }
        WM_IME_STARTCOMPOSITION => {
            state.edit.begin_composition();
            let pos = state.ime_anchor_dip(); update_ime_position(hwnd, pos, state.dpi);
            state.draw(hwnd);
            state.trace("ime_start", "");
            LRESULT(0)
        }
        WM_IME_COMPOSITION => {
            let flags = lparam.0 as u32;
            let himc = ImmGetContext(hwnd);
            if himc.0.is_null() {
                return LRESULT(0);
            }
            let mut query_changed = false;
            if flags == 0 {
                state.edit.cancel_composition();
                query_changed = true;
            } else {
                if flags & GCS_RESULTSTR.0 != 0 {
                    if let Some(res) = read_imm_string(himc, GCS_RESULTSTR) {
                        if !res.is_empty() {
                            state.edit.commit_result(res);
                            query_changed = true;
                        } else {
                            state.edit.cancel_composition();
                            query_changed = true;
                        }
                    }
                }
                if flags & GCS_COMPSTR.0 != 0 {
                    query_changed = true;
                    if let Some(comp) = read_imm_string(himc, GCS_COMPSTR) {
                        let prev_cursor = state.edit.comp_cursor;
                        let cursor = if flags & GCS_CURSORPOS.0 != 0 {
                            read_cursor_chars(himc)
                        } else if flags & CS_NOMOVECARET != 0 {
                            let mut c = prev_cursor;
                            while c < comp.len() && (comp[c] & 0xFC00) == 0xDC00 { c += 1; }
                            Some((0..c).filter(|&i| (comp[i] & 0xFC00) != 0xDC00).count())
                        } else {
                            None
                        };
                        state.edit.set_composition(comp, cursor);
                    }
                } else if flags & CS_INSERTCHAR != 0 && !state.edit.comp.is_empty() {
                    state.edit.set_composition_cursor_units(state.edit.comp.len());
                }
            }
            let _ = ImmReleaseContext(hwnd, himc);
            state.after_edit(hwnd, query_changed, &format!("ime_comp flags=0x{flags:x}"));
            LRESULT(0)
        }
        WM_IME_ENDCOMPOSITION => {
            state.edit.cancel_composition();
            state.after_edit(hwnd, true, "ime_end");
            LRESULT(0)
        }
        WM_IME_NOTIFY => {
            if wparam.0 as u32 == IMN_SETCANDIDATEPOS {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_IME_CHAR => LRESULT(0),
        WM_KEYDOWN => handle_key_down(hwnd, state, wparam.0 as u32, msg, wparam, lparam)
            .unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam)),
        WM_SYSKEYDOWN => {
            if is_ime_composing(hwnd, &state.edit) {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            } else if key_down(VK_MENU.0) && ((VK_0.0 as u32..=VK_9.0 as u32).contains(&(wparam.0 as u32)) || (VK_NUMPAD0.0 as u32..=VK_NUMPAD9.0 as u32).contains(&(wparam.0 as u32))) {
                handle_key_down(hwnd, state, wparam.0 as u32, msg, wparam, lparam)
                    .unwrap_or(LRESULT(0))
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_KEYUP | WM_SYSKEYUP => DefWindowProcW(hwnd, msg, wparam, lparam),
        WM_SYSCHAR => {
            if (wparam.0 & 0xffff) == 32 {
                // Alt+Space handled by WM_HOTKEY; swallow beep.
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_CHAR => {
            let code = (wparam.0 & 0xffff) as u16;
            if (0xD800..=0xDBFF).contains(&code) {
                state.pending_high = Some(code);
                return LRESULT(0);
            }
            if (0xDC00..=0xDFFF).contains(&code) {
                if let Some(hi) = state.pending_high.take() {
                    state.edit.insert_committed(&[hi, code]);
                    state.after_edit(hwnd, true, "char_surrogate");
                    return LRESULT(0);
                }
                return LRESULT(0);
            }
            state.pending_high = None;
            if code >= 32 && code != 127 {
                let mut units = [0u16; 2];
                let s = char::from_u32(code as u32).unwrap_or('\u{fffd}').encode_utf16(&mut units);
                state.edit.insert_committed(s);
                state.after_edit(hwnd, true, "wm_char");
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            let pos = state.ime_anchor_dip(); update_ime_position(hwnd, pos, state.dpi);
            state.draw(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
            let (_lx, ly) = mouse_dip(state, lparam);
            if let Some(row) = hit_row(state, ly) {
                state.mouse_down_row = Some(row);
                state.set_active(row as i32, hwnd);
            } else {
                state.mouse_down_row = None;
                if ly < 56.0 {
                    state.mouse_drag = true;
                    SetCapture(hwnd);
                    set_caret_from_mouse(hwnd, state, lparam, key_down(VK_SHIFT.0));
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.mouse_drag {
                set_caret_from_mouse(hwnd, state, lparam, true);
            } else {
                let (_lx, ly) = mouse_dip(state, lparam);
                let hover = hit_row(state, ly);
                if hover != state.hover_row {
                    state.hover_row = hover;
                    for (i, rv) in state.row_views.iter_mut().enumerate() {
                        if !rv.is_note { rv.hover = hover == Some(i); }
                    }
                }
                if let Some(row) = hover {
                    state.set_active(row as i32, hwnd);
                } else {
                    state.draw(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (_lx, ly) = mouse_dip(state, lparam);
            if state.mouse_drag {
                set_caret_from_mouse(hwnd, state, lparam, false);
            }
            state.mouse_drag = false;
            let _ = ReleaseCapture();
            if let Some(down_row) = state.mouse_down_row.take() {
                if hit_row(state, ly) == Some(down_row) {
                    state.activate(down_row as i32, false, hwnd);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            handle_context_menu(hwnd, state, lparam, true);
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            handle_context_menu(hwnd, state, lparam, false);
            LRESULT(0)
        }
        m if m == tray::WM_TRAY => {
            let ev = (lparam.0 & 0xffff) as u32;
            if ev == WM_LBUTTONDOWN || tray_is_rbutton(ev) {
                state.show_tray_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            state.hide(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            if state.hotkey_registered {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
                state.hotkey_registered = false;
            }
            if let Some(mut t) = state.tray.take() {
                t.remove();
            }
            state.icon_cache.flush_force();
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn tray_is_rbutton(ev: u32) -> bool {
    // WM_RBUTTONDOWN = 0x0204, WM_RBUTTONUP = 0x0205
    ev == 0x0204
}

fn start_index_worker(
    rx: std::sync::mpsc::Receiver<xon_core::config::SourcesConfig>,
    pending: Arc<Mutex<Option<Vec<xon_core::AppInfo>>>>,
    hwnd: HWND,
    initial: xon_core::config::SourcesConfig,
) {
    let hwnd_bits = hwnd.0 as isize;
    let dir = xon_core::config_dir();
    std::thread::spawn(move || {
        let mut next_sources = Some(initial);
        while let Some(mut sources) = next_sources.take() {
            while let Ok(s2) = rx.try_recv() {
                sources = s2;
            }
            let apps = xon_core::indexer::build_index(&dir, &sources, None);
            *pending.lock().unwrap() = Some(apps);
            unsafe {
                let h = HWND(hwnd_bits as *mut c_void);
                let _ = PostMessageW(Some(h), WM_INDEX_READY, WPARAM(0), LPARAM(0));
            }
            next_sources = rx.recv().ok();
        }
    });
}

fn run_icon_extract_helper(in_path: &std::path::Path, out_path: &std::path::Path) -> ! {
    // Initialize COM once for this short-lived process so shell image factory doesn't re-init per icon.
    let _com = xon_core::store::ComGuard::apartment();
    let jobs: Vec<(String, u32)> = std::fs::read(in_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let out: Vec<(String, Option<String>)> = jobs
        .into_iter()
        .map(|(path, target_px)| {
            let uri = xon_core::icons::extract_icon_rgba(&path, target_px)
                .and_then(|(rgba, w, h)| xon_core::icons::encode_png_data_uri(&rgba, w, h).ok());
            (path, uri)
        })
        .collect();
    let ok = serde_json::to_vec(&out)
        .ok()
        .and_then(|bytes| std::fs::write(out_path, bytes).ok())
        .is_some();
    std::process::exit(if ok { 0 } else { 1 });
}

/// Extract a batch of icons in a short-lived child process so shell icon-handler COM DLLs and
/// image caches are released when it exits instead of accumulating in the launcher. Returns
/// (decoded pixels by path, fresh PNG URIs for disk cache). Falls back in-process if helper fails.
fn extract_icons_batch_isolated(jobs: &[(String, u32)]) -> (HashMap<String, Option<(Vec<u8>, u32, u32)>>, HashMap<String, Option<String>>) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let base = std::env::temp_dir();
    let tag = format!("{}-{}", std::process::id(), nanos);
    let in_p = base.join(format!("xon-icons-in-{tag}.json"));
    let out_p = base.join(format!("xon-icons-out-{tag}.json"));

    let mut out: HashMap<String, Option<(Vec<u8>, u32, u32)>> = HashMap::new();
    let mut fresh_uris: HashMap<String, Option<String>> = HashMap::new();

    let mut helper_ok = false;
    if let Ok(exe) = std::env::current_exe() {
        if serde_json::to_vec(jobs).ok().and_then(|b| std::fs::write(&in_p, b).ok()).is_some() {
            let mut cmd = std::process::Command::new(exe);
            cmd.arg("--icon-extract-helper").arg(&in_p).arg(&out_p).creation_flags(CREATE_NO_WINDOW);
            cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            if let Ok(mut child) = cmd.spawn() {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
                let exited_ok = loop {
                    match child.try_wait() {
                        Ok(Some(s)) => break s.success(),
                        Ok(None) => {
                            if std::time::Instant::now() >= deadline {
                                let _ = child.kill();
                                let _ = child.wait();
                                break false;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                        Err(_) => break false,
                    }
                };
                if exited_ok {
                    if let Some(list) = std::fs::read(&out_p).ok().and_then(|b| serde_json::from_slice::<Vec<(String, Option<String>)>>(&b).ok()) {
                        helper_ok = true;
                        for (path, uri_opt) in list {
                            let pixels = uri_opt.as_deref().and_then(xon_core::icons::decode_png_data_uri);
                            fresh_uris.insert(path.clone(), uri_opt);
                            out.insert(path, pixels);
                        }
                    }
                }
            }
        }
    }
    let _ = std::fs::remove_file(&in_p);
    let _ = std::fs::remove_file(&out_p);

    if !helper_ok {
        // Fallback: extract in-process (still keeps exact-size crisp icons).
        for (path, target_px) in jobs {
            let res = xon_core::icons::extract_icon_rgba(path, *target_px);
            if let Some((rgba, w, h)) = &res {
                if let Ok(uri) = xon_core::icons::encode_png_data_uri(rgba, *w, *h) {
                    fresh_uris.insert(path.clone(), Some(uri));
                }
            }
            out.insert(path.clone(), res);
        }
    }
    // Guarantee an entry for every requested path so icon_queued clears and tries are bounded.
    for (path, _) in jobs {
        out.entry(path.clone()).or_insert(None);
    }
    (out, fresh_uris)
}

fn start_icon_worker(
    queue: IconQueue,
    results: Arc<Mutex<HashMap<String, Option<(Vec<u8>, u32, u32)>>>>,
    cache: xon_core::icon_cache::IconCache,
    hwnd: HWND,
) {
    let hwnd_bits = hwnd.0 as isize;
    std::thread::spawn(move || {
        loop {
            let jobs: Vec<(String, Option<String>, u32)> = {
                let (lock, cvar) = &*queue;
                let mut q = lock.lock().unwrap();
                while q.is_empty() {
                    q = cvar.wait(q).unwrap();
                }
                q.drain(..).take(32).collect()
            };
            if jobs.is_empty() {
                continue;
            }
            let mut batch_results: HashMap<String, Option<(Vec<u8>, u32, u32)>> = HashMap::new();
            let mut need_extract: Vec<(String, u32)> = Vec::new();
            for (path, data_uri, target_px) in jobs {
                if let Some(uri) = data_uri.as_deref() {
                    if let Some(pixels) = xon_core::icons::decode_png_data_uri(uri) {
                        batch_results.insert(path, Some(pixels));
                        continue;
                    }
                }
                need_extract.push((path, target_px));
            }
            if !need_extract.is_empty() {
                let (extracted, fresh_uris) = extract_icons_batch_isolated(&need_extract);
                if !fresh_uris.is_empty() {
                    cache.remember(&fresh_uris);
                    cache.flush_force();
                }
                batch_results.extend(extracted);
            }
            {
                let mut m = results.lock().unwrap();
                for (k, v) in batch_results {
                    m.insert(k, v);
                }
            }
            unsafe {
                let h = HWND(hwnd_bits as *mut c_void);
                let _ = PostMessageW(Some(h), WM_ICONS_READY, WPARAM(0), LPARAM(0));
            }
        }
    });
}

fn run_store_enum_helper(out_path: &std::path::Path) -> ! {
    let apps = xon_core::store::enumerate_store_apps();
    let ok = serde_json::to_vec(&apps)
        .ok()
        .and_then(|bytes| std::fs::write(out_path, bytes).ok())
        .is_some();
    std::process::exit(if ok { 0 } else { 1 });
}

fn enumerate_store_apps_isolated() -> Vec<xon_core::store::StoreApp> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(exe) = std::env::current_exe() else {
        return xon_core::store::enumerate_store_apps();
    };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let out = std::env::temp_dir().join(format!("xon-store-enum-{}-{}.json", std::process::id(), nanos));
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--store-enum-helper").arg(&out).creation_flags(CREATE_NO_WINDOW);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return xon_core::store::enumerate_store_apps(),
    };
    // 15s timeout guard; a hung shell handler must never stall the index worker.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let exited_ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            Err(_) => break false,
        }
    };
    let parsed = if exited_ok {
        std::fs::read(&out)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<xon_core::store::StoreApp>>(&b).ok())
    } else {
        None
    };
    let _ = std::fs::remove_file(&out);
    parsed.unwrap_or_else(|| xon_core::store::enumerate_store_apps())
}

fn main() {
    if let Some(arg) = std::env::args_os().nth(1) {
        if arg == "--store-enum-helper" {
            if let Some(out) = std::env::args_os().nth(2) {
                run_store_enum_helper(std::path::Path::new(&out));
            }
            std::process::exit(1);
        }
        if arg == "--icon-extract-helper" {
            let in_p = std::env::args_os().nth(2);
            let out_p = std::env::args_os().nth(3);
            if let (Some(i), Some(o)) = (in_p, out_p) {
                run_icon_extract_helper(std::path::Path::new(&i), std::path::Path::new(&o));
            }
            std::process::exit(1);
        }
    }
    // Run UWP Store shell enumeration in a short-lived child process so its WinRT/shell
    // DLLs and collation tables (~3.5 MB private commit) are released when it exits.
    xon_core::store::set_store_enumerator(enumerate_store_apps_isolated);

    if let Some(p) = std::env::var_os("XON_IME_TRACE") {
        let log_p = PathBuf::from(&p).with_extension("panic.log");
        std::panic::set_hook(Box::new(move |info| {
            let msg = info
                .payload()
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
                .unwrap_or("panic");
            let loc = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_default();
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_p) {
                let _ = writeln!(f, "PANIC at {loc}: {msg}\n");
            }
        }));
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class_w = wide(WINDOW_CLASS);
        let window_title = std::env::var("XON_WINDOW_TITLE").unwrap_or_else(|_| WINDOW_TITLE.to_string());
        let title_w = wide(&window_title);
        // Test-only override so automated benchmarks/tests never collide with an interactive instance.
        let mutex_name = if std::env::var_os("XON_TEST_HOOKS").is_some() {
            std::env::var("XON_MUTEX_NAME").unwrap_or_else(|_| MUTEX_NAME.to_string())
        } else {
            MUTEX_NAME.to_string()
        };
        let mutex_w = wide(&mutex_name);
        let mutex = match CreateMutexW(None, true, PCWSTR(mutex_w.as_ptr())) {
            Ok(h) => h,
            Err(_) => return,
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let existing = FindWindowW(PCWSTR(class_w.as_ptr()), PCWSTR(title_w.as_ptr()));
            if let Ok(h) = existing {
                let _ = PostMessageW(Some(h), WM_WAKE, WPARAM(0), LPARAM(0));
            }
            let _ = CloseHandle(mutex);
            return;
        }

        let hmodule = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(_) => {
                let _ = CloseHandle(mutex);
                return;
            }
        };
        let hinst = HINSTANCE(hmodule.0);
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: Default::default(),
            hCursor: cursor,
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
        };
        if RegisterClassW(&wc) == 0 {
            let _ = CloseHandle(mutex);
            return;
        }

        let dir = xon_core::config_dir();
        let store = xon_core::config::ConfigStore::new(dir.clone());
        store.ensure_settings_exists();
        let cfg = store.load();

        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut dx = 96u32;
        let mut dy = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let dpi = dx as f32;
        let scale = dpi / 96.0;
        let pw = (WIN_W * scale).round() as i32;
        let ph = (CHROME_H * scale).round() as i32;
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT::default(),
            rcWork: RECT::default(),
            dwFlags: 0,
        };
        let _ = GetMonitorInfoW(hmon, &mut mi);
        let ww = mi.rcWork.right - mi.rcWork.left;
        let wh = mi.rcWork.bottom - mi.rcWork.top;

        let system_theme = read_system_theme();
        let icon_queue: IconQueue = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
        let icon_results: Arc<Mutex<HashMap<String, Option<(Vec<u8>, u32, u32)>>>> = Arc::new(Mutex::new(HashMap::new()));
        let (index_req_tx, index_req_rx) = std::sync::mpsc::channel::<xon_core::config::SourcesConfig>();

        let mut app = Box::new(App::new(store, cfg, system_theme, icon_queue.clone(), icon_results.clone(), index_req_tx, dpi));
        let app_ptr = (&mut *app) as *mut App as *const c_void;
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            mi.rcWork.left + (ww - pw).max(0) / 2,
            mi.rcWork.top + (wh - ph).max(0) / 2,
            pw,
            ph,
            None,
            None,
            Some(hinst),
            Some(app_ptr),
        ) {
            Ok(h) => h,
            Err(_) => {
                let _ = CloseHandle(mutex);
                return;
            }
        };

        app.last_hwnd = hwnd.0 as isize;

        let pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const c_void,
            std::mem::size_of_val(&pref) as u32,
        );

        // Tray icon (tooltip carries current accelerator, restart-to-change matches config).
        app.tray = Some(Tray::new(hwnd, &format!("xon — {}", app.cfg.accelerator)));

        // Icon worker.
        start_icon_worker(icon_queue.clone(), icon_results.clone(), app.icon_cache.clone(), hwnd);

        // Index worker: serial builds, coalesces queued requests to the latest sources.
        start_index_worker(index_req_rx, app.pending_index.clone(), hwnd, app.applied_sources.clone());

        // Config file watcher        // Config file watcher -> WM_CFG_CHANGED.
        let cfg_hwnd_bits = hwnd.0 as isize;
        let _ = xon_core::watch::start_config_watch(dir.clone(), move || {
            let h = HWND(cfg_hwnd_bits as *mut c_void);
            let _ = PostMessageW(Some(h), WM_CFG_CHANGED, WPARAM(0), LPARAM(0));
        });

        // Index source watcher (start menu, portable dirs, Packages) -> WM_RESYNC_INDEX.
        let menu_roots = xon_core::indexer::start_menu_roots();
        let portable_dirs = xon_core::indexer::portable_watch_dirs(&dir);
        let idx_hwnd_bits = hwnd.0 as isize;
        let _ = xon_core::watch::start_index_watch(menu_roots, portable_dirs, move || {
            let h = HWND(idx_hwnd_bits as *mut c_void);
            let _ = PostMessageW(Some(h), WM_RESYNC_INDEX, WPARAM(0), LPARAM(0));
        });

        // Global hotkey (configurable, fallback Alt+Space).
        let (mods, vk) = parse_accelerator(&app.cfg.accelerator)
            .unwrap_or((MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32));
        if RegisterHotKey(Some(hwnd), HOTKEY_ID, mods, vk).is_ok() {
            app.hotkey_registered = true;
            app.trace("init", &format!("hwnd=0x{:x} hotkey={} registered=1", hwnd.0 as usize, app.cfg.accelerator));
        } else {
            let fallback = (MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32);
            if RegisterHotKey(Some(hwnd), HOTKEY_ID, fallback.0, fallback.1).is_ok() {
                app.hotkey_registered = true;
                app.trace("init", &format!("hwnd=0x{:x} hotkey=fallback registered=1", hwnd.0 as usize));
            } else {
                app.trace("init", &format!("hwnd=0x{:x} hotkey registered=0", hwnd.0 as usize));
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = DestroyWindow(hwnd);
        app.renderer = None;
        drop(app);
        let _ = CloseHandle(mutex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerator_parses_modifiers_and_named_keys() {
        let (m, vk) = parse_accelerator("Alt+Space").unwrap();
        assert_eq!(m, MOD_ALT | MOD_NOREPEAT);
        assert_eq!(vk, VK_SPACE.0 as u32);
        let (m, vk) = parse_accelerator("Ctrl + Shift + F12").unwrap();
        assert_eq!(m, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT);
        assert_eq!(vk, 123);
        assert_eq!(parse_accelerator("Alt+F12").unwrap().1, 123);
        assert!(parse_accelerator("Bogus+Space").is_none());
        assert!(parse_accelerator("").is_none());
    }

    #[test]
    fn subtitle_skips_duplicate_alias_and_joins_comment() {
        let mut a = xon_core::AppInfo {
            name: "控制面板".into(),
            comment: Some("系统".into()),
            launch_path: "::{x}".into(),
            target_path: "".into(),
            icon: None,
            aliases: vec!["控制 面板".into(), "Control Panel".into()],
        };
        assert_eq!(app_subtitle(&a).as_deref(), Some("Control Panel · 系统"));
        a.aliases = vec!["控制面板".into()];
        assert_eq!(app_subtitle(&a).as_deref(), Some("系统"));
        a.comment = None;
        assert_eq!(app_subtitle(&a), None);
    }

    #[test]
    fn reveal_path_filters_non_filesystem_entries() {
        assert_eq!(reveal_path(" C:\\a\\b.exe ").as_deref(), Some("C:\\a\\b.exe"));
        assert!(reveal_path("").is_none());
        assert!(reveal_path("ms-settings:display").is_none());
        assert!(reveal_path("store:Example.App").is_none());
    }
}
