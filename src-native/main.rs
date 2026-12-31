#![windows_subsystem = "windows"]

mod clipboard;
mod dpapi;
mod edit;
mod emoji_assets;
mod material;
mod menu;
mod render;
mod snipform;
mod text;
mod tray;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;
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
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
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
    ImmSetCompositionFontW, ImmSetCompositionWindow, COMPOSITIONFORM,
    CPS_CANCEL, CFS_POINT, CS_INSERTCHAR, CS_NOMOVECARET,
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, ISC_SHOWUICOMPOSITIONWINDOW,
    NI_COMPOSITIONSTR, HIMC, IME_COMPOSITION_STRING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_0, VK_9, VK_A, VK_BACK, VK_C, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_MENU, VK_NUMPAD0,
    VK_N, VK_NUMPAD9, VK_Q, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_UP, VK_V, VK_X,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateCaret, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW,
    GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, IsWindowVisible,
    KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetCaretPos, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    CREATESTRUCTW, CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HTCLIENT, HWND_TOPMOST, IDC_ARROW,
    MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_HIDE, SW_SHOW, WA_INACTIVE,
    WM_TIMER, WS_EX_LAYERED, WM_ACTIVATE, WM_ACTIVATEAPP, WM_APP, WM_CHAR,
    WM_CLOSE, WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_HOTKEY,
    WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_NOTIFY, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCACTIVATE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_SETFOCUS, WM_SIZE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use edit::EditBuffer;
use xon_core::config::{MaterialPref, ACRYLIC_OPACITY_MAX, ACRYLIC_OPACITY_MIN, ACRYLIC_OPACITY_STEP};
use xon_core::layout::{self, logical_height, CHROME_H, INPUT_RIGHT, INPUT_X};
use xon_core::slash::CommandAction;
use xon_core::snippets::breadcrumb;
use xon_core::snippets::generator::zeroize_string;
use xon_core::snippets::import::ImportValue;
use xon_core::snippets::model::{is_allowed_address, Node, NodeKind, PasteMode, MAX_DEPTH};
use xon_core::snippets::search::SnippetFilter;
use xon_core::snippets::session::{resolve_restore, RestoreState, RESTORE_TTL_MS};
use xon_core::snippets::{reload_library, Book, JsonSnippetStorage, PlainSecret, ReloadOutcome};
use xon_core::view::{derive_view, SnippetContext, SnippetRef, ViewAction as RowAction, ViewParams, ViewState};
use snipform::{FormField, FormMode, FormSaveOutcome, FormState};
use render::Renderer;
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
const WM_TEST_MATERIAL_FALLBACK: u32 = WM_APP + 78;
const WM_TEST_FORM_NEW: u32 = WM_APP + 79;
const WM_TEST_FORM_EDIT_SELECTED: u32 = WM_APP + 80;
const WM_TEST_TRAY_MENU: u32 = WM_APP + 81;
const WM_TEST_RESTORE_SELECTED: u32 = WM_APP + 82;
const WM_TEST_RESCAN: u32 = WM_APP + 83;

const REMOVE_PORTABLE_BASE: usize = 2000;
const MAX_ICON_TRIES: u32 = 3;

const TIMER_SHOW: usize = 11;
const TIMER_SEL: usize = 12;
const TIMER_ICON: usize = 13;
const TIMER_CLIP_CLEAR: usize = 14;
const DEFAULT_CLIP_CLEAR_MS: u32 = 30_000;
const ICON_ANIM_MS: f32 = 120.0;
const SHOW_ANIM_MS: f32 = 100.0;
const SHOW_RISE_DIP: f32 = 4.0;
const SEL_ANIM_MS: f32 = 120.0;

/// Test-only DPI override (honored only when `XON_TEST_HOOKS=1`) so the
/// 100%/125%/150%/200% layouts can be verified on a single-DPI machine.
pub(crate) fn forced_dpi() -> Option<f32> {
    if std::env::var_os("XON_TEST_HOOKS").is_some() {
        std::env::var("XON_TEST_DPI").ok().and_then(|v| v.parse::<f32>().ok()).filter(|d| *d >= 48.0)
    } else {
        None
    }
}

type IconQueue = Arc<(Mutex<VecDeque<(String, Option<String>, u32)>>, Condvar)>;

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

/// CSS `cubic-bezier(0.2, 0, 0, 1)` evaluated at progress `x`.
fn scale_of(dpi: f32) -> f32 {
    dpi / 96.0
}

fn ease_out(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let mid = (lo + hi) * 0.5;
        let cx = 3.0 * (1.0 - mid) * (1.0 - mid) * mid * 0.2 + mid * mid * mid;
        if cx < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let t = (lo + hi) * 0.5;
    3.0 * (1.0 - t) * t * t + t * t * t
}

struct ShowAnim {
    start: Instant,
    x: i32,
    y: i32,
}

struct SelAnim {
    from: Option<usize>,
    start: Instant,
}

/// Snippet-library half of a manual "重建索引" run, reported together with the
/// app-index counts once the background rebuild lands.
#[derive(Clone, Debug)]
enum SnippetReloadNote {
    Disabled,
    Editing,
    Reloaded { top_level: usize, total: usize, skipped: usize },
    Failed { reason: String, had_old: bool },
}

/// Transient in-window notice (note rows at the bottom of the list). Used for
/// the manual rescan report because Windows can suppress tray balloons (e.g.
/// Do Not Disturb), which would otherwise leave the result silent.
#[derive(Clone, Debug)]
struct Notice {
    lines: Vec<String>,
}

fn notice_lines(msg: &str) -> Vec<String> {
    const MAX_CHARS: usize = 38;
    let mut out = Vec::new();
    for seg in msg.split('；') {
        let seg = seg.trim();
        if seg.is_empty() {
            continue;
        }
        let chars: Vec<char> = seg.chars().collect();
        for chunk in chars.chunks(MAX_CHARS) {
            out.push(chunk.iter().collect());
        }
    }
    out
}

fn format_rescan_report(total: usize, added: usize, removed: usize, note: &SnippetReloadNote) -> String {
    match note {
        SnippetReloadNote::Disabled => {
            format!("索引已重建：应用共 {total} 个（新增 {added}，移除 {removed}）")
        }
        SnippetReloadNote::Editing => {
            format!("索引已重建：应用共 {total} 个（新增 {added}，移除 {removed}）；片段库编辑中，未重载")
        }
        SnippetReloadNote::Reloaded { top_level, total: nodes, skipped } => {
            let mut msg = format!(
                "索引已重建：应用共 {total} 个（新增 {added}，移除 {removed}）；片段库已重载：{top_level} 个顶层节点 / {nodes} 个节点"
            );
            if *skipped > 0 {
                msg.push_str(&format!("（跳过 {skipped} 个无效节点）"));
            }
            msg
        }
        SnippetReloadNote::Failed { reason, had_old } => {
            let app = format!("应用索引已重建（共 {total} 个，新增 {added}，移除 {removed}）");
            if *had_old {
                format!("{app}；片段库加载失败，已保留旧数据：{reason}")
            } else {
                format!("{app}；片段库加载失败：{reason}")
            }
        }
    }
}

struct App {
    dir: PathBuf,
    store: xon_core::config::ConfigStore,
    cfg: xon_core::config::Config,
    icon_cache: xon_core::icon_cache::IconCache,
    matcher: xon_core::matcher::AppMatcher,
    known_paths: HashSet<String>,
    /// `target_path` set of the last applied app-index snapshot (for rescan diff).
    index_targets: HashSet<String>,
    /// Snippet half of an in-flight manual rescan; consumed by `apply_index_snapshot`.
    pending_rescan: Option<SnippetReloadNote>,
    /// In-window notice rows shown until the next query edit or hide.
    notice: Option<Notice>,
    theme_module: xon_core::theme::ThemeModule,
    commands: Vec<xon_core::slash::CommandDef>,
    applied_autostart: bool,
    applied_sources: xon_core::config::SourcesConfig,

    edit: EditBuffer,
    view: ViewState,
    browsing: bool,
    selected: i32,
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
    window_alpha: u8,
    preview_material: Option<MaterialPref>,
    applied_material: MaterialPref,
    applied_fallback_reason: Option<&'static str>,
    /// Committed Acrylic opacity from settings.json (`None` = auto theme default).
    committed_opacity: Option<f32>,
    /// Live ←/→ preview opacity while the Acrylic row is selected (never written to disk).
    preview_opacity: Option<f32>,
    applied_opacity: f32,
    test_fallback_code: u32,
    show_anim: Option<ShowAnim>,
    sel_anim: Option<SelAnim>,
    last_cursor: Option<(i32, i32)>,
    icon_fade: HashMap<String, Instant>,

    // Snippet library (loaded only when settings.json enables snippets_enabled).
    snippet_book: Option<Book>,
    snip_path: Vec<String>,
    snip_filter: SnippetFilter,
    snip_restore: Option<RestoreState>,
    form: Option<FormState>,
    form_return_query: String,
    paste_target: Option<clipboard::PasteTarget>,
    clip_seq: Option<u32>,
    pending_balloon_shown: bool,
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
        let committed_opacity = cfg.acrylic_opacity_valid();
        let icon_target_px = layout::icon_px(dpi);
        Self {
            dir,
            store,
            applied_autostart: cfg.autostart,
            applied_sources: cfg.sources.clone(),
            cfg,
            icon_cache,
            matcher: xon_core::matcher::AppMatcher::new(),
            known_paths: HashSet::new(),
            index_targets: HashSet::new(),
            pending_rescan: None,
            notice: None,
            theme_module,
            commands: xon_core::slash::build_commands(),
            edit: EditBuffer::new(),
            view: ViewState::default(),
            browsing: false,
            selected: 0,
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
            window_alpha: 255,
            preview_material: None,
            applied_material: MaterialPref::Opaque,
            applied_fallback_reason: None,
            committed_opacity,
            preview_opacity: None,
            applied_opacity: 0.0,
            test_fallback_code: 0,
            show_anim: None,
            sel_anim: None,
            last_cursor: None,
            icon_fade: HashMap::new(),
            snippet_book: None,
            snip_path: Vec::new(),
            snip_filter: SnippetFilter::All,
            snip_restore: None,
            form: None,
            form_return_query: String::new(),
            paste_target: None,
            clip_seq: None,
            pending_balloon_shown: false,
        }
    }

    // ------------------------------------------------------------------
    // Snippet library (zero path when snippets_enabled = false)
    // ------------------------------------------------------------------

    fn init_snippets(&mut self) {
        if self.snippet_book.is_some() {
            return;
        }
        let storage = JsonSnippetStorage::new(&self.dir);
        let sealer = dpapi::DpapiSealer;
        let (book, report) = Book::load(&storage, &sealer);
        if report.migration_failed {
            let e = report.fatal.as_deref().unwrap_or("v1 迁移失败");
            self.trace("snippet_migrate_v1_failed", &e.replace('"', "'"));
            self.notify_user("xon", &format!("片段库 v1 迁移失败（已禁用片段库，旧文件未改动）：{e}"));
            return;
        }
        if report.migrated_v1 {
            let summary = report.migration.as_ref().map(|m| m.summary()).unwrap_or_default();
            match storage.save_after_v1_migration(&book.to_doc()) {
                Ok(()) => {
                    self.trace("snippet_migrate_v1", &format!("ok=1 {summary}"));
                    self.notify_user(
                        "xon",
                        &format!("已从 v1 迁移片段库：{summary}。旧文件保留为 snippets.v1.bak.json"),
                    );
                }
                Err(e) => {
                    self.trace("snippet_migrate_v1_failed", &format!("save_err={}", e.replace('"', "'")));
                    self.notify_user("xon", &format!("片段库 v1 迁移保存失败（旧文件未改动，已禁用片段库）：{e}"));
                    return;
                }
            }
        }
        if let Some(err) = &report.unsupported {
            self.trace("snippet_load_unsupported", &err.replace('"', "'"));
            self.notify_user("xon", err);
            return;
        }
        let count = book.index.entries.len();
        let pending = book.pending_count();
        let errors = report.errors.len();
        let key_err = report.key_error.is_some() as u8;
        let fatal = report.fatal.is_some() as u8;
        self.trace(
            "snippet_load",
            &format!(
                "enabled=1 nodes={count} skipped={} errors={errors} fatal={fatal} key_error={key_err} pending={pending}",
                report.skipped
            ),
        );
        if let Some(err) = report.errors.first() {
            self.trace("snippet_load_skipped", &format!("count={errors} first={}", err.replace('"', "'")));
        }
        if let Some(err) = report.key_error.as_ref().or(report.fatal.as_ref()) {
            self.trace("snippet_load_warn", &err.replace('"', "'"));
            if report.fatal.is_some() {
                self.notify_user("xon", err);
            }
        }
        self.snippet_book = Some(book);
    }

    fn disable_snippets(&mut self) {
        if self.form.take().is_some() {
            self.edit.reset();
        }
        self.snippet_book = None;
        self.snip_path.clear();
        self.snip_filter = SnippetFilter::All;
        self.snip_restore = None;
        self.paste_target = None;
    }

    /// Manual snippet reload triggered by tray「重建索引」. Never runs while a
    /// form is open (edits / pending-password actions live in that form), so the
    /// user's in-progress state is not clobbered; the report says so instead.
    fn reload_snippets_manual(&mut self, hwnd: HWND) -> SnippetReloadNote {
        if !self.cfg.snippets_enabled {
            return SnippetReloadNote::Disabled;
        }
        if self.form.is_some() {
            self.trace("snippet_reload", "ok=0 skipped=editing");
            return SnippetReloadNote::Editing;
        }
        let storage = JsonSnippetStorage::new(&self.dir);
        let sealer = dpapi::DpapiSealer;
        match reload_library(true, &mut self.snippet_book, &storage, &sealer) {
            ReloadOutcome::Disabled => SnippetReloadNote::Disabled,
            ReloadOutcome::Reloaded { top_level, total, skipped } => {
                if let Some(book) = self.snippet_book.as_ref() {
                    if book.branch_at(&self.snip_path).is_none() {
                        self.snip_path.clear();
                        self.snip_filter = SnippetFilter::All;
                        self.selected = 0;
                    }
                    let restore_ok = self
                        .snip_restore
                        .as_ref()
                        .is_some_and(|st| book.branch_at(&st.path).is_some_and(|b| !b.children.is_empty()));
                    if !restore_ok {
                        self.snip_restore = None;
                    }
                }
                self.trace(
                    "snippet_reload",
                    &format!("ok=1 top_level={top_level} nodes={total} skipped={skipped}"),
                );
                if self.visible {
                    self.recompute(hwnd);
                }
                SnippetReloadNote::Reloaded { top_level, total, skipped }
            }
            ReloadOutcome::Failed { reason, had_old } => {
                self.trace(
                    "snippet_reload",
                    &format!("ok=0 had_old={} reason={}", had_old as u8, reason.replace('"', "'")),
                );
                SnippetReloadNote::Failed { reason, had_old }
            }
        }
    }

    fn ensure_snippet_key(book: &mut Book) -> Result<(), String> {
        if book.has_history_key() {
            return Ok(());
        }
        let key = dpapi::random_key_32()?;
        let sealer = dpapi::DpapiSealer;
        let mut once = Some(key);
        book.ensure_history_key(&sealer, &mut || once.take().unwrap_or([0u8; 32]))
    }

    fn clip_clear_ms() -> u32 {
        if std::env::var_os("XON_TEST_HOOKS").is_some() {
            if let Ok(v) = std::env::var("XON_CLIP_CLEAR_MS") {
                if let Ok(ms) = v.parse::<u32>() {
                    if ms >= 50 {
                        return ms;
                    }
                }
            }
        }
        DEFAULT_CLIP_CLEAR_MS
    }

    fn notify_user(&self, title: &str, msg: &str) {
        self.trace("notify", &format!("title={} msg={}", title.replace('"', "'"), msg.replace('"', "'")));
        if self.last_hwnd != 0 {
            tray::show_balloon(HWND(self.last_hwnd as *mut c_void), title, msg);
        }
    }

    fn write_snippet_clipboard(&mut self, hwnd: HWND, text: &str) -> Result<u32, String> {
        let seq = clipboard::write_snippet_text(hwnd, text)?;
        self.clip_seq = Some(seq);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_CLIP_CLEAR);
            SetTimer(Some(hwnd), TIMER_CLIP_CLEAR, Self::clip_clear_ms(), None);
        }
        Ok(seq)
    }

    fn snippet_secret(&self, path: &[String], pending: bool) -> Result<PlainSecret, String> {
        let book = self.snippet_book.as_ref().ok_or_else(|| "片段库未启用".to_string())?;
        let sealer = dpapi::DpapiSealer;
        if pending {
            book.decrypt_pending(path, &sealer)
        } else {
            book.decrypt_value(path, &sealer)
        }
    }

    fn record_snippet_use(&mut self, path: &[String]) {
        let dir = self.dir.clone();
        let err = {
            let Some(book) = self.snippet_book.as_mut() else { return };
            book.record_use(path, xon_core::usage::now_ms());
            book.save(&JsonSnippetStorage::new(&dir)).err()
        };
        if let Some(e) = err {
            self.trace("snippet_save_err", &e.replace('"', "'"));
        }
    }

    /// Write value to clipboard with exclusion flags; optionally paste into the
    /// previously captured foreground window. Returns true when clipboard write
    /// succeeded (even if paste degraded to manual Ctrl+V).
    fn deliver_snippet_value(
        &mut self,
        hwnd: HWND,
        text: &str,
        input_mode: bool,
        hide_after_copy: bool,
        diag: &str,
        paste_mode: PasteMode,
    ) -> bool {
        if let Err(e) = self.write_snippet_clipboard(hwnd, text) {
            self.trace("snippet_clip_err", &e.replace('"', "'"));
            self.notify_user("xon", &format!("写入剪贴板失败：{e}"));
            return false;
        }
        if !input_mode {
            self.trace("snippet_copy", &format!("kind={diag}"));
            if hide_after_copy {
                self.hide(hwnd);
            }
            return true;
        }
        let target = self.paste_target.take();
        self.hide(hwnd);
        match target {
            Some(t) => match clipboard::send_paste(t, paste_mode) {
                Ok(sent) => {
                    self.trace(
                        "snippet_paste",
                        &format!(
                            "kind={diag} mode={} target_pid={} sent={}",
                            paste_mode.as_str(),
                            t.pid,
                            sent
                        ),
                    );
                    true
                }
                Err(e) => {
                    self.trace(
                        "snippet_paste_fallback",
                        &format!("kind={diag} mode={} reason={}", paste_mode.as_str(), e.replace('"', "'")),
                    );
                    tray::show_balloon(
                        hwnd,
                        "xon",
                        &format!("已复制到剪贴板，{}。请手动 Ctrl+V", e),
                    );
                    true
                }
            },
            None => {
                self.trace(
                    "snippet_paste_fallback",
                    &format!("kind={diag} mode={} reason=no_target", paste_mode.as_str()),
                );
                tray::show_balloon(hwnd, "xon", "已复制到剪贴板，未找到目标窗口，请手动 Ctrl+V");
                true
            }
        }
    }

    fn snippet_enter_action(&mut self, hwnd: HWND, sref: &SnippetRef) {
        match sref.kind {
            NodeKind::Branch => self.enter_snippet_branch(hwnd, sref.path.clone()),
            NodeKind::Normal | NodeKind::Secret => self.snippet_paste_action(hwnd, &sref.path, sref.kind, false),
        }
    }

    fn enter_snippet_branch(&mut self, hwnd: HWND, path: Vec<String>) {
        if self.snippet_book.as_ref().is_none_or(|b| b.branch_at(&path).is_none()) {
            self.recompute(hwnd);
            return;
        }
        let scope_filter = xon_core::view::parse_snippet_scope(&self.query_string()).map(|(f, _)| f);
        let next_filter = scope_filter.unwrap_or_else(|| {
            if self.snip_path.is_empty() { SnippetFilter::All } else { self.snip_filter }
        });
        self.snip_path = path;
        self.snip_filter = next_filter;
        self.snip_restore = None;
        self.edit.reset();
        self.browsing = false;
        self.selected = 0;
        self.hover_row = None;
        self.recompute(hwnd);
    }

    fn snippet_paste_action(&mut self, hwnd: HWND, path: &[String], kind: NodeKind, ctrl: bool) {
        let (text, diag) = match kind {
            NodeKind::Normal => {
                let Some(v) = self.snippet_book.as_ref().and_then(|b| b.normal_value(path)) else {
                    self.notify_user("xon", "片段不存在");
                    return;
                };
                (v.to_string(), "normal")
            }
            NodeKind::Secret => match self.snippet_secret(path, false) {
                Ok(sec) => match sec.as_str() {
                    Ok(t) => (t.to_string(), "secret"),
                    Err(e) => {
                        self.notify_user("xon", &e);
                        return;
                    }
                },
                Err(e) => {
                    self.notify_user("xon", &format!("敏感条目不可用：{e}"));
                    return;
                }
            },
            NodeKind::Branch => return,
        };
        let paste_mode = PasteMode::for_enter(self.cfg.snippet_paste_mode(), ctrl);
        if self.deliver_snippet_value(hwnd, &text, true, false, diag, paste_mode) {
            self.record_snippet_use(path);
            if !path.is_empty() {
                let parent = &path[..path.len() - 1];
                let key = &path[path.len() - 1];
                self.snip_restore = Some(RestoreState::record(parent, key, xon_core::usage::now_ms()));
            }
        }
    }

    fn snippet_copy_action(&mut self, hwnd: HWND, path: &[String], kind: NodeKind, hide_after: bool) {
        let (text, diag) = match kind {
            NodeKind::Normal => {
                let Some(v) = self.snippet_book.as_ref().and_then(|b| b.normal_value(path)) else {
                    self.notify_user("xon", "片段不存在");
                    return;
                };
                (v.to_string(), "copy_normal")
            }
            NodeKind::Secret => match self.snippet_secret(path, false) {
                Ok(sec) => match sec.as_str() {
                    Ok(t) => (t.to_string(), "copy_secret"),
                    Err(e) => {
                        self.notify_user("xon", &e);
                        return;
                    }
                },
                Err(e) => {
                    self.notify_user("xon", &format!("敏感条目不可用：{e}"));
                    return;
                }
            },
            NodeKind::Branch => return,
        };
        if self.deliver_snippet_value(hwnd, &text, false, hide_after, diag, PasteMode::Append) {
            self.record_snippet_use(path);
        }
    }

    fn snippet_open_address(&mut self, hwnd: HWND, path: &[String]) {
        let Some(addr) = self
            .snippet_book
            .as_ref()
            .and_then(|b| b.normal_value(path))
            .map(|v| v.trim().to_string())
        else {
            return;
        };
        if !is_allowed_address(&addr) {
            self.trace("snippet_open_addr_blocked", "reason=whitelist");
            self.notify_user("xon", "地址不在白名单（仅支持 http/https）");
            return;
        }
        match tray::open_path(&addr) {
            Ok(()) => self.trace("snippet_open_addr", "opened=1"),
            Err(e) => {
                self.trace("snippet_open_addr_err", &e.replace('"', "'"));
                self.notify_user("xon", &format!("打开地址失败：{e}"));
            }
        }
        let _ = hwnd;
    }

    fn snippet_generate_new_password(&mut self, hwnd: HWND, path: &[String]) {
        self.open_form_edit_leaf(hwnd, path);
        if self.form.is_some() {
            self.generate_pending(hwnd);
        }
    }

    fn form_touches_mode(mode: &FormMode, path: &[String]) -> bool {
        match mode {
            FormMode::New { parent } | FormMode::NewBranch { parent } | FormMode::Rename { parent, .. } => {
                parent.starts_with(path)
            }
            FormMode::EditLeaf { path: p } => p.starts_with(path),
        }
    }

    fn snippet_delete(&mut self, hwnd: HWND, path: &[String]) {
        let Some(node) = self.snippet_book.as_ref().and_then(|b| b.node_at(path)) else { return };
        let name = path.last().cloned().unwrap_or_default();
        let descendants = node.descendant_count();
        let msg = if node.is_branch() && descendants > 0 {
            format!("确定删除分支「{name}」及其下 {descendants} 个子节点？此操作不可恢复。")
        } else {
            format!("确定删除「{name}」？此操作不可恢复。")
        };
        if !tray::confirm_yes_no("删除片段", &msg) {
            return;
        }
        let dir = self.dir.clone();
        let (info, err) = {
            let Some(book) = self.snippet_book.as_mut() else { return };
            match book.delete_node(path) {
                Ok(info) => {
                    let err = book.save(&JsonSnippetStorage::new(&dir)).err();
                    (Some(info), err)
                }
                Err(e) => (None, Some(e)),
            }
        };
        if let Some(e) = err {
            self.notify_user("xon", &format!("删除失败：{e}"));
            return;
        }
        if self.form.as_ref().is_some_and(|f| Self::form_touches_mode(&f.mode, path)) {
            self.form = None;
            self.edit.reset();
        }
        if self.snip_path.starts_with(path) {
            let keep = path.len().saturating_sub(1);
            self.snip_path.truncate(keep);
            self.selected = 0;
        }
        self.trace(
            "snippet_delete",
            &format!(
                "removed_nodes={} removed_sensitive={}",
                info.as_ref().map(|i| i.removed_nodes).unwrap_or(0),
                info.as_ref().map(|i| i.removed_sensitive).unwrap_or(0)
            ),
        );
        self.recompute(hwnd);
    }

    fn selected_row_action(&self) -> Option<RowAction> {
        if self.selected < 0 {
            return None;
        }
        self.view.rows.get(self.selected as usize).map(|r| r.action.clone())
    }

    // ------------------------- editor form ----------------------------

    /// Rebuild the form view model (rows/footer/selection) without resizing or
    /// drawing. Returns the target logical height. Does not touch the top edit
    /// buffer while a field is being edited.
    fn build_form_view(&mut self) -> f32 {
        let Some(form0) = self.form.as_mut() else { return self.logical_h };
        let display_rows = form0.rows();
        if form0.active >= display_rows.len() {
            form0.active = display_rows.len().saturating_sub(1);
        }
        let active = form0.active;
        let editing = form0.editing;
        let status = form0.status.clone();
        let header = match &form0.mode {
            FormMode::New { parent } => {
                if parent.is_empty() {
                    "新建键值 · 根层".to_string()
                } else {
                    format!("新建键值 · {}", breadcrumb(parent))
                }
            }
            FormMode::NewBranch { parent } => {
                if parent.is_empty() {
                    "新建分支 · 根层".to_string()
                } else {
                    format!("新建分支 · {}", breadcrumb(parent))
                }
            }
            FormMode::Rename { parent, old_key } => {
                let mut full = parent.clone();
                full.push(old_key.clone());
                format!("重命名 · {}", breadcrumb(&full))
            }
            FormMode::EditLeaf { path } => format!("编辑 · {}", breadcrumb(path)),
        };
        let mut rows: Vec<xon_core::view::ViewRow> = Vec::with_capacity(display_rows.len() + 1);
        let editing_field = form0.editing_field;
        for (i, fr) in display_rows.iter().enumerate() {
            let row_editing = editing && editing_field == Some(fr.field);
            rows.push(xon_core::view::ViewRow {
                idx: i,
                name: fr.label.clone(),
                sub: Some(fr.value.clone()),
                sub_current: row_editing,
                selected: i == active,
                hover: false,
                avatar: Some(xon_core::view::AvatarSpec::Emoji(fr.emoji.to_string())),
                is_note: false,
                action: RowAction::None,
            });
        }
        let count = display_rows.len();
        let editing_label = editing_field.and_then(|f| {
            display_rows.iter().find(|r| r.field == f).map(|r| r.label.clone())
        });
        let note = status.filter(|s| !s.is_empty()).unwrap_or_else(|| match editing_label {
            Some(label) => format!("正在编辑「{label}」 · 回车提交，Esc 取消"),
            None => "已提交的更改自动保存".to_string(),
        });
        rows.push(xon_core::view::ViewRow {
            idx: 0,
            name: note,
            sub: None,
            sub_current: false,
            selected: false,
            hover: false,
            avatar: None,
            is_note: true,
            action: RowAction::None,
        });
        if !editing {
            self.edit.reset();
            self.edit.insert_str(&header);
        }
        let target_height = logical_height(true, rows.len());
        self.view = ViewState {
            rows,
            row_count: count,
            show_list: true,
            no_hits: false,
            filtered: Vec::new(),
            selected: active as i32,
            active_cmd: None,
            footer: xon_core::view::FooterView {
                show_list: true,
                no_hits: false,
                in_slash: false,
                active_cmd: false,
                has_valid_selection: count > 0,
                browsing: false,
                acrylic_adjust: false,
                snippet_selected: false,
                snippet_leaf_selected: false,
                snippet_enter_replace: false,
                form_mode: true,
                form_editing: editing,
            },
            target_height,
            preview_target: None,
            empty_note: None,
        };
        self.selected = active as i32;
        target_height
    }

    fn refresh_form_view(&mut self, hwnd: HWND) {
        if self.form.is_none() {
            return;
        }
        let target_height = self.build_form_view();
        if (target_height - self.logical_h).abs() > 0.01 {
            self.logical_h = target_height;
            self.resize_window(hwnd);
            if let Some(r) = self.renderer.as_mut() {
                r.scroll_x = 0.0;
            }
        }
        self.draw(hwnd);
    }

    fn set_form_status(&mut self, msg: &str) {
        if let Some(f) = self.form.as_mut() {
            f.status = Some(msg.to_string());
        }
    }

    /// Put the uncommitted field draft back into the top input after the window
    /// was hidden and shown again while a field edit was still active. Drafts
    /// live only in memory and are never written until committed with Enter.
    fn restore_form_edit_buffer(&mut self) {
        let Some(f) = self.form.as_ref() else { return };
        if !f.editing {
            return;
        }
        let Some(field) = f.editing_field else { return };
        let text = match &f.edit_draft {
            Some(d) => d.clone(),
            None if f.is_secret && field == FormField::Value => f.value_input.clone(),
            None => f.field_text(field),
        };
        self.edit.reset();
        if !text.is_empty() {
            self.edit.insert_str(&text);
        }
    }

    /// Persist committed form state at a save point. Field typing stays in the
    /// edit buffer; `hint` carries the field that was just committed so
    /// validation reasons are reported in-form.
    fn form_autosave(&mut self, hwnd: HWND, hint: Option<FormField>) -> FormSaveOutcome {
        let Some(mode_name) = self.form.as_ref().map(|f| match &f.mode {
            FormMode::New { .. } => "new",
            FormMode::NewBranch { .. } => "new_branch",
            FormMode::Rename { .. } => "rename",
            FormMode::EditLeaf { .. } => "edit",
        }) else {
            return FormSaveOutcome::Noop;
        };
        let created_branch_path = self.form.as_ref().and_then(|f| match &f.mode {
            FormMode::NewBranch { parent } => {
                let key = f.key.trim();
                if key.is_empty() {
                    None
                } else {
                    let mut p = parent.clone();
                    p.push(key.to_string());
                    Some(p)
                }
            }
            _ => None,
        });
        let dir = self.dir.clone();
        let outcome = {
            let Some(form) = self.form.as_ref() else { return FormSaveOutcome::Noop };
            let Some(book) = self.snippet_book.as_mut() else { return FormSaveOutcome::Noop };
            let key_err = if book.has_history_key() { None } else { Self::ensure_snippet_key(book).err() };
            match key_err {
                Some(e) => FormSaveOutcome::Failed(format!("保存失败：{e}")),
                None => {
                    let storage = JsonSnippetStorage::new(&dir);
                    let sealer = dpapi::DpapiSealer;
                    let now = xon_core::usage::now_ms();
                    let mut dummy = || [0u8; 32];
                    form.save(book, &sealer, now, &storage, &mut dummy, hint)
                }
            }
        };
        match &outcome {
            FormSaveOutcome::Saved { mode_changed, next_mode, clear_secret_input } => {
                let trace_mode = if *mode_changed && mode_name != "new_branch" { "new" } else { mode_name };
                if let Some(f) = self.form.as_mut() {
                    if let Some(m) = next_mode {
                        f.mode = m.clone();
                        f.active = 0;
                    }
                    if *clear_secret_input {
                        f.clear_value_input();
                        f.has_pending = false;
                    }
                    f.status = None;
                }
                self.trace("snippet_save", &format!("ok=1 auto=1 mode={trace_mode}"));
                if *mode_changed {
                    if let Some(path) = created_branch_path {
                        if self.snippet_book.as_ref().is_some_and(|b| b.branch_at(&path).is_some()) {
                            // Branch created: close the form and enter it directly so
                            // the user can keep adding children with Ctrl+N.
                            self.form = None;
                            self.edit.reset();
                            self.form_return_query.clear();
                            self.trace("snippet_branch_created", &format!("depth={} auto=1", path.len()));
                            self.enter_snippet_branch(hwnd, path);
                        }
                    }
                }
            }
            FormSaveOutcome::Invalid(msg) => {
                self.trace("snippet_form_invalid", &format!("mode={mode_name} msg={}", msg.replace('"', "'")));
                self.set_form_status(msg);
            }
            FormSaveOutcome::Failed(msg) => {
                self.trace("snippet_save", &format!("ok=0 auto=1 mode={mode_name} err={}", msg.replace('"', "'")));
                self.set_form_status(msg);
            }
            FormSaveOutcome::Noop => {}
        }
        outcome
    }

    /// Flush and drop a currently open form before opening another one.
    /// Returns false when the flush could not be written; the form then stays
    /// open with its error message so the user can retry.
    fn flush_open_form(&mut self, hwnd: HWND) -> bool {
        if self.form.is_none() {
            return true;
        }
        let outcome = self.form_autosave(hwnd, None);
        if matches!(outcome, FormSaveOutcome::Failed(_)) {
            self.refresh_form_view(hwnd);
            return false;
        }
        self.form = None;
        true
    }

    fn open_form_edit_leaf(&mut self, hwnd: HWND, path: &[String]) {
        if self.snippet_book.is_none() {
            self.notify_user("xon", "片段库未启用");
            return;
        }
        if !self.flush_open_form(hwnd) {
            return;
        }
        let info = {
            let Some(book) = self.snippet_book.as_ref() else { return };
            let Some(node) = book.node_at(path) else {
                self.notify_user("xon", "片段不存在");
                return;
            };
            let key = path.last().cloned().unwrap_or_default();
            match node {
                Node::Leaf(l) => Some((key, false, Some(l.value.clone()), false, xon_core::snippets::PasswordPolicy::default())),
                Node::Secret(s) => Some((key, true, None, s.pending_enc.is_some(), s.policy.clone())),
                Node::Branch(_) => None,
            }
        };
        let Some((key, is_secret, value, has_pending, policy)) = info else {
            self.notify_user("xon", "分支没有可编辑的值");
            return;
        };
        self.form_return_query = self.query_string();
        self.form = Some(FormState::edit_leaf(path.to_vec(), &key, is_secret, value.as_deref(), has_pending, policy));
        self.edit.reset();
        self.trace("snippet_form_open", "mode=edit_leaf");
        self.refresh_form_view(hwnd);
    }

    fn open_form_new(&mut self, hwnd: HWND, parent: Vec<String>) {
        if self.snippet_book.is_none() {
            self.notify_user("xon", "片段库未启用");
            return;
        }
        if !self.flush_open_form(hwnd) {
            return;
        }
        if self.snippet_book.as_ref().and_then(|b| b.branch_at(&parent)).is_none() {
            self.notify_user("xon", "当前分支不存在");
            return;
        }
        if parent.len() + 1 > MAX_DEPTH {
            self.notify_user("xon", &format!("超过最大深度 {MAX_DEPTH} 层"));
            return;
        }
        self.form_return_query = self.query_string();
        self.form = Some(FormState::new(parent));
        self.edit.reset();
        self.trace("snippet_form_open", "mode=new");
        self.refresh_form_view(hwnd);
    }

    fn open_form_new_branch(&mut self, hwnd: HWND, parent: Vec<String>) {
        if self.snippet_book.is_none() {
            self.notify_user("xon", "片段库未启用");
            return;
        }
        if !self.flush_open_form(hwnd) {
            return;
        }
        if self.snippet_book.as_ref().and_then(|b| b.branch_at(&parent)).is_none() {
            self.notify_user("xon", "当前分支不存在");
            return;
        }
        if parent.len() + 1 > MAX_DEPTH {
            self.notify_user("xon", &format!("超过最大深度 {MAX_DEPTH} 层"));
            return;
        }
        self.form_return_query = self.query_string();
        self.form = Some(FormState::new_branch(parent));
        self.edit.reset();
        self.trace("snippet_form_open", "mode=new_branch");
        self.refresh_form_view(hwnd);
    }

    fn open_form_rename(&mut self, hwnd: HWND, parent: Vec<String>, old_key: &str) {
        if self.snippet_book.is_none() {
            self.notify_user("xon", "片段库未启用");
            return;
        }
        if !self.flush_open_form(hwnd) {
            return;
        }
        if self.snippet_book.as_ref().and_then(|b| b.branch_at(&parent)).is_none() {
            self.notify_user("xon", "父分支不存在");
            return;
        }
        self.form_return_query = self.query_string();
        self.form = Some(FormState::rename(parent, old_key));
        self.edit.reset();
        self.trace("snippet_form_open", "mode=rename");
        self.refresh_form_view(hwnd);
    }

    fn close_form(&mut self, hwnd: HWND) {
        if self.form.is_none() {
            return;
        }
        // A close request discards any uncommitted field draft.
        if let Some(f) = self.form.as_mut() {
            f.editing = false;
            f.editing_field = None;
            f.clear_edit_draft();
        }
        self.edit.reset();
        let outcome = self.form_autosave(hwnd, None);
        if matches!(outcome, FormSaveOutcome::Failed(_)) {
            // Keep the form (and the user's committed inputs) open so the write
            // can be retried; the failure message is already in the status row.
            self.trace("snippet_form_close", "blocked=1");
            self.refresh_form_view(hwnd);
            return;
        }
        if self.form.is_none() {
            // Branch creation already closed the form and entered the new branch.
            return;
        }
        self.form = None;
        let q = std::mem::take(&mut self.form_return_query);
        self.selected = 0;
        self.browsing = false;
        if !q.is_empty() {
            self.edit.insert_str(&q);
        }
        self.trace("snippet_form_close", "");
        self.recompute(hwnd);
    }

    fn begin_form_edit(&mut self, hwnd: HWND, field: FormField) {
        let (text, secret_field) = {
            let Some(form) = self.form.as_mut() else { return };
            form.editing = true;
            form.editing_field = Some(field);
            form.clear_edit_draft();
            let secret_field = form.is_secret && field == FormField::Value;
            // A secret draft kept from a failed write resumes from memory;
            // otherwise secret fields always start empty (old plaintext is never prefilled).
            let text = if secret_field { form.value_input.clone() } else { form.field_text(field) };
            (text, secret_field)
        };
        self.edit.reset();
        if !text.is_empty() {
            self.edit.insert_str(&text);
        }
        if secret_field {
            self.trace("snippet_form_edit", "field=secret redacted=1");
        } else {
            self.trace("snippet_form_edit", &format!("field={field:?}"));
        }
        self.refresh_form_view(hwnd);
    }

    fn form_edit_changed(&mut self, hwnd: HWND) {
        self.draw(hwnd);
    }

    fn commit_form_edit(&mut self, hwnd: HWND) {
        let Some(field) = self.form.as_ref().and_then(|f| f.editing_field) else { return };
        let text = self.edit.text_string();
        self.edit.reset();
        if let Some(f) = self.form.as_mut() {
            f.apply_field_text(field, text);
            f.editing = false;
            f.editing_field = None;
            f.clear_edit_draft();
        }
        let _ = self.form_autosave(hwnd, Some(field));
        self.trace("snippet_form_commit", &format!("field={field:?}"));
        self.refresh_form_view(hwnd);
    }

    /// Esc while editing cancels that field: the uncommitted draft is dropped
    /// without touching the stored value (secret ciphertext stays as it was).
    fn cancel_form_edit(&mut self, hwnd: HWND) {
        let field = self.form.as_ref().and_then(|f| f.editing_field);
        self.edit.reset();
        if let Some(f) = self.form.as_mut() {
            f.editing = false;
            f.editing_field = None;
            f.clear_edit_draft();
        }
        self.trace(
            "snippet_form_cancel",
            &format!("field={}", field.map(|f| format!("{f:?}")).unwrap_or_else(|| "-".to_string())),
        );
        self.refresh_form_view(hwnd);
    }

    unsafe fn handle_form_key(&mut self, hwnd: HWND, vk: u32, ctrl: bool, shift: bool) -> LRESULT {
        let editing = self.form.as_ref().is_some_and(|f| f.editing);
        if editing {
            if vk == VK_RETURN.0 as u32 {
                self.commit_form_edit(hwnd);
                return LRESULT(0);
            }
            if vk == VK_ESCAPE.0 as u32 {
                self.cancel_form_edit(hwnd);
                return LRESULT(0);
            }
            if ctrl {
                match vk {
                    x if x == VK_A.0 as u32 => {
                        self.edit.select_all();
                        self.draw(hwnd);
                    }
                    x if x == VK_V.0 as u32 => {
                        if let Some(text) = read_clipboard(hwnd) {
                            self.edit.insert_str(&text);
                            self.form_edit_changed(hwnd);
                        }
                    }
                    x if x == VK_C.0 as u32 => {
                        let s = self.edit.selected_string();
                        let secret = self.form.as_ref().is_some_and(|f| f.is_secret_input());
                        if !s.is_empty() && !secret {
                            let _ = self.write_snippet_clipboard(hwnd, &s);
                            self.draw(hwnd);
                        }
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            match vk {
                x if x == VK_BACK.0 as u32 => { self.edit.backspace(); self.form_edit_changed(hwnd); }
                x if x == VK_DELETE.0 as u32 => { self.edit.delete_forward(); self.form_edit_changed(hwnd); }
                x if x == VK_LEFT.0 as u32 => { self.edit.move_left(shift); self.draw(hwnd); }
                x if x == VK_RIGHT.0 as u32 => { self.edit.move_right(shift); self.draw(hwnd); }
                x if x == VK_HOME.0 as u32 => { self.edit.move_home(shift); self.draw(hwnd); }
                x if x == VK_END.0 as u32 => { self.edit.move_end(shift); self.draw(hwnd); }
                _ => {}
            }
            return LRESULT(0);
        }
        match vk {
            x if x == VK_UP.0 as u32 => {
                let n = self.form.as_ref().map(|f| f.rows().len()).unwrap_or(0);
                if n > 0 {
                    let a = self.form.as_ref().unwrap().active.min(n - 1);
                    self.form.as_mut().unwrap().active = (a + n - 1) % n;
                    self.refresh_form_view(hwnd);
                }
            }
            x if x == VK_DOWN.0 as u32 => {
                let n = self.form.as_ref().map(|f| f.rows().len()).unwrap_or(0);
                if n > 0 {
                    let a = self.form.as_ref().unwrap().active.min(n - 1);
                    self.form.as_mut().unwrap().active = (a + 1) % n;
                    self.refresh_form_view(hwnd);
                }
            }
            x if x == VK_RETURN.0 as u32 => {
                if let Some(field) = self.form.as_ref().and_then(|f| {
                    let rows = f.rows();
                    rows.get(f.active.min(rows.len().saturating_sub(1))).map(|r| r.field)
                }) {
                    self.activate_form_row(hwnd, field);
                }
            }
            x if x == VK_ESCAPE.0 as u32 => self.close_form(hwnd),
            _ => {}
        }
        LRESULT(0)
    }

    fn activate_form_row(&mut self, hwnd: HWND, field: FormField) {
        match field {
            FormField::Kind => {
                if let Some(f) = self.form.as_mut() {
                    f.toggle_kind();
                }
                // Type toggle is a save point: valid New inputs create the leaf,
                // incomplete ones stay silent (toggle already cleared the value).
                let _ = self.form_autosave(hwnd, None);
                self.refresh_form_view(hwnd);
            }
            FormField::Exclude => {
                if let Some(f) = self.form.as_mut() {
                    f.policy.exclude_ambiguous = !f.policy.exclude_ambiguous;
                    f.status = None;
                }
                let _ = self.form_autosave(hwnd, None);
                self.refresh_form_view(hwnd);
            }
            FormField::Generate => self.generate_pending(hwnd),
            FormField::CopyPending => self.copy_pending_password(hwnd),
            FormField::ConfirmPending => self.confirm_pending_password(hwnd),
            FormField::CancelPending => self.cancel_pending_password(hwnd),
            FormField::Close => self.close_form(hwnd),
            f if f.editable() => self.begin_form_edit(hwnd, f),
            _ => {}
        }
    }

    fn form_edit_path(&self) -> Option<Vec<String>> {
        self.form.as_ref().and_then(|f| match &f.mode {
            FormMode::EditLeaf { path } => Some(path.clone()),
            _ => None,
        })
    }

    fn generate_pending(&mut self, hwnd: HWND) {
        let Some(f) = self.form.as_ref() else { return };
        if !f.is_secret {
            self.set_form_status("只有敏感叶可生成密码");
            self.refresh_form_view(hwnd);
            return;
        }
        let needs_save = !matches!(&f.mode, FormMode::EditLeaf { .. });
        if needs_save {
            let outcome = self.form_autosave(hwnd, None);
            if matches!(outcome, FormSaveOutcome::Failed(_)) {
                self.refresh_form_view(hwnd);
                return;
            }
            if !matches!(self.form.as_ref().map(|f| &f.mode), Some(FormMode::EditLeaf { .. })) {
                if self.form.as_ref().is_some_and(|f| f.status.is_none()) {
                    self.set_form_status("请先输入键名与敏感值并回车创建，再生成新密码");
                }
                self.refresh_form_view(hwnd);
                return;
            }
        }
        let Some(path) = self.form_edit_path() else { return };
        if let Some(f) = self.form.as_mut() {
            f.clear_value_input();
        }
        let policy = match self.form.as_ref() {
            Some(f) => f.policy.normalized(),
            None => return,
        };
        let dir = self.dir.clone();
        let now = xon_core::usage::now_ms();
        let sealer = dpapi::DpapiSealer;
        let mut rng = dpapi::OsRng;
        let gen_res: Result<PlainSecret, String> = {
            let Some(book) = self.snippet_book.as_mut() else { return };
            (|| -> Result<PlainSecret, String> {
                Self::ensure_snippet_key(book)?;
                let (pw, _fp) = book.generate_for(&path, &policy, &sealer, &mut rng)?;
                let mut dummy = || [0u8; 32];
                book.begin_pending(&path, &pw, &sealer, now, &mut dummy)?;
                book.set_secret_policy(&path, &policy)?;
                book.save(&JsonSnippetStorage::new(&dir))?;
                Ok(pw)
            })()
        };
        match gen_res {
            Ok(pw) => {
                let clip_res = match pw.as_str() {
                    Ok(t) => self.write_snippet_clipboard(hwnd, t),
                    Err(e) => Err(e.to_string()),
                };
                let status = match &clip_res {
                    Ok(_) => "新密码已生成并作为待确认保存，已复制到剪贴板（30 秒后清空）；请在目标系统改密后回来确认".to_string(),
                    Err(e) => format!("新密码已生成并待确认，但复制到剪贴板失败：{e}"),
                };
                if let Some(f) = self.form.as_mut() {
                    f.has_pending = true;
                    f.status = Some(status);
                }
                self.trace("snippet_generate_pending", &format!("ok=1 copied={}", clip_res.is_ok() as u8));
                self.refresh_form_view(hwnd);
            }
            Err(e) => {
                self.trace("snippet_generate_pending", "ok=0");
                self.set_form_status(&format!("生成失败：{e}"));
                self.refresh_form_view(hwnd);
            }
        }
    }

    fn copy_pending_password(&mut self, hwnd: HWND) {
        let Some(path) = self.form_edit_path() else { return };
        let status = match self.snippet_secret(&path, true) {
            Ok(sec) => match sec.as_str() {
                Ok(t) => match self.write_snippet_clipboard(hwnd, t) {
                    Ok(_) => "待确认密码已重新复制到剪贴板（30 秒后自动清空）".to_string(),
                    Err(e) => format!("复制失败：{e}"),
                },
                Err(e) => format!("复制失败：{e}"),
            },
            Err(e) => format!("复制失败：{e}"),
        };
        self.trace("snippet_copy_pending", &format!("ok={}", status.starts_with("待确认") as u8));
        self.set_form_status(&status);
        self.refresh_form_view(hwnd);
    }

    fn confirm_pending_password(&mut self, hwnd: HWND) {
        let Some(path) = self.form_edit_path() else { return };
        let dir = self.dir.clone();
        let now = xon_core::usage::now_ms();
        let sealer = dpapi::DpapiSealer;
        let res: Result<(), String> = {
            let Some(book) = self.snippet_book.as_mut() else { return };
            let mut dummy = || [0u8; 32];
            book.confirm_pending(&path, &sealer, now, &mut dummy)
                .and_then(|_| book.save(&JsonSnippetStorage::new(&dir)))
        };
        match res {
            Ok(()) => {
                if let Some(f) = self.form.as_mut() {
                    f.has_pending = false;
                    f.status = Some("已确认改密成功：新密码生效，修改时间已更新".to_string());
                }
                self.trace("snippet_confirm_pending", "ok=1");
            }
            Err(e) => {
                self.trace("snippet_confirm_pending", "ok=0");
                self.set_form_status(&format!("确认失败：{e}"));
            }
        }
        self.refresh_form_view(hwnd);
    }

    fn cancel_pending_password(&mut self, hwnd: HWND) {
        let Some(path) = self.form_edit_path() else { return };
        let dir = self.dir.clone();
        let res: Result<(), String> = {
            let Some(book) = self.snippet_book.as_mut() else { return };
            book.cancel_pending(&path);
            book.save(&JsonSnippetStorage::new(&dir))
        };
        match res {
            Ok(()) => {
                if let Some(f) = self.form.as_mut() {
                    f.has_pending = false;
                    f.status = Some("已放弃待确认密码，旧密码保持不变".to_string());
                }
                self.trace("snippet_cancel_pending", "ok=1");
            }
            Err(e) => {
                self.trace("snippet_cancel_pending", "ok=0");
                self.set_form_status(&format!("放弃失败：{e}"));
            }
        }
        self.refresh_form_view(hwnd);
    }

    fn show_snippet_context_menu(&mut self, hwnd: HWND, row: usize, sref: &SnippetRef, x: i32, y: i32) {
        let path = sref.path.clone();
        let kind = sref.kind;
        let Some(book) = self.snippet_book.as_ref() else { return };
        let is_branch = kind == NodeKind::Branch;
        let is_secret = kind == NodeKind::Secret;
        let address_ok = kind == NodeKind::Normal
            && book.normal_value(&path).is_some_and(|v| is_allowed_address(v.trim()));
        self.set_active(row as i32, hwnd);
        let mut items: Vec<(usize, String)> = Vec::new();
        if !is_branch {
            items.push((tray::CM_SNIP_COPY, "复制".to_string()));
        }
        if address_ok {
            items.push((tray::CM_SNIP_OPEN_ADDRESS, "打开地址".to_string()));
        }
        if is_secret {
            items.push((tray::CM_SNIP_GENERATE, "生成新密码".to_string()));
        }
        if is_branch {
            items.push((tray::CM_SNIP_NEW_CHILD, "在此新建键值".to_string()));
            items.push((tray::CM_SNIP_NEW_BRANCH_CHILD, "在此新建分支".to_string()));
        } else {
            items.push((tray::CM_SNIP_EDIT, "编辑".to_string()));
        }
        items.push((tray::CM_SNIP_NEW_BRANCH_SIBLING, "新建同级分支".to_string()));
        items.push((tray::CM_SNIP_RENAME, "重命名".to_string()));
        items.push((tray::CM_SNIP_DELETE, "删除".to_string()));
        let colors = xon_core::theme::resolved_colors(&self.theme_module.appearance());
        self.modal_guard += 1;
        let picked = menu::show_menu(hwnd, (x, y), &items, colors, &self.cfg.font);
        self.modal_guard = self.modal_guard.saturating_sub(1);
        match picked {
            Some(tray::CM_SNIP_COPY) => self.snippet_copy_action(hwnd, &path, kind, false),
            Some(tray::CM_SNIP_GENERATE) => self.snippet_generate_new_password(hwnd, &path),
            Some(tray::CM_SNIP_OPEN_ADDRESS) => self.snippet_open_address(hwnd, &path),
            Some(tray::CM_SNIP_NEW_CHILD) => self.open_form_new(hwnd, path.clone()),
            Some(tray::CM_SNIP_NEW_BRANCH_CHILD) => self.open_form_new_branch(hwnd, path.clone()),
            Some(tray::CM_SNIP_NEW_BRANCH_SIBLING) => {
                let parent = path[..path.len().saturating_sub(1)].to_vec();
                self.open_form_new_branch(hwnd, parent);
            }
            Some(tray::CM_SNIP_EDIT) => self.open_form_edit_leaf(hwnd, &path),
            Some(tray::CM_SNIP_RENAME) => {
                if let Some(old_key) = path.last().cloned() {
                    let parent = path[..path.len() - 1].to_vec();
                    self.open_form_rename(hwnd, parent, &old_key);
                }
            }
            Some(tray::CM_SNIP_DELETE) => self.snippet_delete(hwnd, &path),
            _ => {}
        }
        self.after_modal(hwnd);
        if self.visible {
            self.draw(hwnd);
        }
    }

    fn import_snippets(&mut self, hwnd: HWND) {
        if self.snippet_book.is_none() {
            self.notify_user("xon", "片段库未启用（先在 settings.json 设置 snippets_enabled: true）");
            return;
        }
        let Some(path) = tray::pick_json_dialog(hwnd, &mut self.modal_guard) else { return };
        self.after_modal(hwnd);
        let mut text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => {
                self.notify_user("xon", "无法读取导入文件");
                return;
            }
        };
        let parsed = xon_core::snippets::import::parse_import(&text);
        zeroize_string(&mut text);
        let plan = match parsed {
            Ok(p) => p,
            Err(e) => {
                self.notify_user("xon", &format!("导入解析失败：{e}"));
                return;
            }
        };
        let preview = {
            let book = self.snippet_book.as_ref().unwrap();
            xon_core::snippets::import::preview_import(book, &plan)
        };
        let msg = format!(
            "将导入 {} 条（新增 {}、更新 {}），跳过 {} 条坏数据或路径冲突。\n同路径更新，新路径新增，分支递归合并。\n\n继续导入？",
            preview.total, preview.added, preview.updated, preview.skipped
        );
        if !tray::confirm_yes_no("导入片段模板", &msg) {
            return;
        }
        let now = xon_core::usage::now_ms();
        let sealer = dpapi::DpapiSealer;
        let dir = self.dir.clone();
        let has_secret = plan.ops.iter().any(|o| matches!(&o.value, ImportValue::Secret(_)));
        if has_secret {
            let key_res = {
                let book = self.snippet_book.as_mut().unwrap();
                Self::ensure_snippet_key(book)
            };
            if let Err(e) = key_res {
                self.notify_user("xon", &format!("导入失败：{e}"));
                return;
            }
        }
        let res = {
            let book = self.snippet_book.as_mut().unwrap();
            let mut dummy = || [0u8; 32];
            xon_core::snippets::import::apply_import(book, plan, &sealer, now, &mut dummy)
                .and_then(|summary| book.save(&JsonSnippetStorage::new(&dir)).map(|_| summary))
        };
        match res {
            Ok(summary) => {
                self.trace(
                    "snippet_import",
                    &format!(
                        "total={} added={} updated={} skipped={}",
                        summary.total, summary.added, summary.updated, summary.skipped
                    ),
                );
                self.notify_user(
                    "xon",
                    &format!(
                        "导入完成：新增 {}、更新 {}、跳过 {}。程序不保留明文副本，请删除导入文件。",
                        summary.added, summary.updated, summary.skipped
                    ),
                );
                if self.visible {
                    self.recompute(hwnd);
                }
            }
            Err(e) => {
                self.trace("snippet_import", "ok=0");
                self.notify_user("xon", &format!("导入失败：{e}"));
            }
        }
    }

    fn trace(&self, event: &str, detail: &str) {
        let Some(path) = &self.trace_path else { return };
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let redact = self.form.as_ref().is_some_and(|f| f.is_secret_input());
            let text = if redact {
                "\"***\"".to_string()
            } else {
                serde_json::to_string(&self.edit.text_string()).unwrap_or_default()
            };
            let query_json = if redact {
                "\"***\"".to_string()
            } else {
                serde_json::to_string(&self.query_string()).unwrap_or_default()
            };
            let comp = String::from_utf16_lossy(&self.edit.comp);
            let comp_json = if redact {
                "\"***\"".to_string()
            } else {
                serde_json::to_string(&comp).unwrap_or_default()
            };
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
        if self.last_hwnd != 0 {
            let c = render::border_colorref(&colors);
            let dark: i32 = if appearance.theme == xon_core::theme::ThemeMode::Dark { 1 } else { 0 };
            unsafe {
                let hwnd = HWND(self.last_hwnd as *mut c_void);
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_BORDER_COLOR,
                    &c as *const _ as *const c_void,
                    std::mem::size_of_val(&c) as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark as *const _ as *const c_void,
                    std::mem::size_of_val(&dark) as u32,
                );
            }
        }
        if let Some(r) = self.renderer.as_mut() {
            r.set_theme(colors);
        }
    }

    fn refresh_usage(&mut self) {
        let usage = xon_core::usage::load_usage(&self.dir);
        self.matcher.set_usage_map(&usage.entries, xon_core::usage::now_ms());
    }

    fn build_view(&self, raw: &str) -> ViewState {
        let is_current = |a: &CommandAction| match a {
            CommandAction::Material(m) => *m == MaterialPref::parse(&self.cfg.material),
            _ => self.theme_module.is_option_current(a),
        };
        let has_icon = |p: &str| self.icon_pixels.contains_key(p);
        let now_ms = xon_core::usage::now_ms();
        let root_restore = self.snip_path.is_empty()
            && self.snip_restore.as_ref().is_some_and(|st| {
                let age = now_ms.saturating_sub(st.at_ms);
                (0..=RESTORE_TTL_MS).contains(&age)
            });
        let snippet_ctx = self.snippet_book.as_ref().map(|b| SnippetContext {
            book: b,
            path: &self.snip_path,
            filter: self.snip_filter,
            now_ms,
            root_restore,
            paste_default: self.cfg.snippet_paste_mode(),
        });
        let mut state = derive_view(&ViewParams {
            query: raw,
            selected: self.selected,
            browsing: self.browsing,
            active_cmd: self.view.active_cmd.as_deref(),
            hover_row: self.hover_row,
            max_rows: self.max_rows(),
            commands: &self.commands,
            matcher: &self.matcher,
            is_option_current: &is_current,
            has_icon: &has_icon,
            acrylic_percent: self.acrylic_percent(),
            snippets: snippet_ctx.as_ref(),
        });
        if let Some(notice) = &self.notice {
            if !notice.lines.is_empty() {
                let forced_list = !state.show_list;
                for line in &notice.lines {
                    state.rows.push(xon_core::view::ViewRow {
                        idx: 0,
                        name: line.clone(),
                        sub: None,
                        sub_current: false,
                        selected: false,
                        hover: false,
                        avatar: None,
                        is_note: true,
                        action: RowAction::None,
                    });
                }
                if forced_list {
                    state.show_list = true;
                    state.footer.show_list = true;
                    if state.row_count == 0 {
                        state.footer.no_hits = true;
                    }
                }
                state.target_height = logical_height(true, state.rows.len());
            }
        }
        state
    }

    fn default_acrylic_opacity(&self) -> f32 {
        let dark = self.theme_module.appearance().theme == xon_core::theme::ThemeMode::Dark;
        render::acrylic_bg_alpha(dark, None, None)
    }

    /// Effective concentration: preview value > committed config value > theme default.
    fn effective_acrylic_opacity(&self) -> f32 {
        let dark = self.theme_module.appearance().theme == xon_core::theme::ThemeMode::Dark;
        render::acrylic_bg_alpha(dark, self.preview_opacity, self.committed_opacity)
    }

    fn acrylic_percent(&self) -> u32 {
        (self.effective_acrylic_opacity() * 100.0).round() as u32
    }

    /// Re-sync the dynamic Acrylic row label after `sync_preview` changed the effective
    /// theme/appearance (build_view may have run against the previous preview theme).
    fn update_acrylic_row_text(&mut self) {
        let pct = self.acrylic_percent();
        let is_cur = MaterialPref::parse(&self.cfg.material) == MaterialPref::Acrylic;
        let hint = "半透明微透 · ←→ 调浓度";
        for row in &mut self.view.rows {
            if matches!(row.action, RowAction::Option(CommandAction::Material(MaterialPref::Acrylic))) {
                row.name = format!("材质 · Acrylic（浓度 {pct}%）");
                row.sub = Some(if is_cur { format!("当前 · {hint}") } else { hint.to_string() });
                row.sub_current = is_cur;
            }
        }
    }

    fn trace_invalid_opacity(&self) {
        if let Some(raw) = self.cfg.acrylic_opacity_invalid_raw() {
            self.trace(
                "acrylic_opacity_invalid",
                &format!("raw={} fallback=auto config_preserved=1", raw.replace('"', "'")),
            );
        }
    }

    /// While the Acrylic row is selected under `/theme`, ←/→ steps the preview concentration
    /// by `ACRYLIC_OPACITY_STEP` (0.01, clamped to the legal range), updates the live presentation
    /// and leaves disk untouched. Returns false when the key keeps its normal cursor-move behavior.
    fn adjust_acrylic_opacity(&mut self, delta: f32, hwnd: HWND) -> bool {
        let on_acrylic_row = self.view.active_cmd.as_deref() == Some("theme")
            && self.view.preview_target.as_ref().and_then(|a| a.material_pref()) == Some(MaterialPref::Acrylic);
        if !on_acrylic_row {
            return false;
        }
        let next = xon_core::config::step_acrylic_opacity(self.effective_acrylic_opacity(), delta);
        self.preview_opacity = Some(next);
        self.recompute(hwnd);
        self.trace(
            "acrylic_opacity_preview",
            &format!("value={next:.2} preview={} committed={} written=0", self.preview_opacity.is_some() as u8, self.committed_opacity.map(|v| format!("{v:.2}")).unwrap_or_else(|| "auto".into())),
        );
        true
    }

    fn cancel_animations(&mut self, hwnd: HWND) {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_SHOW);
            let _ = KillTimer(Some(hwnd), TIMER_SEL);
        }
        self.show_anim = None;
        self.sel_anim = None;
    }

    fn finish_show_anim(&mut self, hwnd: HWND) {
        let Some(a) = self.show_anim.take() else { return };
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_SHOW);
            self.window_alpha = 255;
            let (pw, ph) = layout::window_px(self.dpi, self.logical_h);
            let _ = SetWindowPos(hwnd, None, a.x, a.y, pw, ph, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if self.visible {
            self.draw(hwnd);
        }
    }

    fn finish_sel_anim(&mut self, hwnd: HWND) {
        if self.sel_anim.is_none() {
            return;
        }
        self.sel_anim = None;
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_SEL);
        }
        self.draw(hwnd);
    }

    fn interrupt_animations(&mut self, hwnd: HWND) {
        self.finish_show_anim(hwnd);
        if self.sel_anim.is_some() {
            self.finish_sel_anim(hwnd);
        }
    }

    fn on_timer(&mut self, hwnd: HWND, id: usize) {
        if id == TIMER_SHOW {
            let Some((start, x, y)) = self.show_anim.as_ref().map(|a| (a.start, a.x, a.y)) else { return };
            let t = start.elapsed().as_secs_f32() * 1000.0 / SHOW_ANIM_MS;
            if t >= 1.0 || !self.visible {
                self.finish_show_anim(hwnd);
                return;
            }
            let e = ease_out(t);
            self.window_alpha = (255.0 * e).round().clamp(1.0, 255.0) as u8;
            let rise = (SHOW_RISE_DIP * self.dpi / 96.0).round() as i32;
            let yy = y + ((rise as f32) * (1.0 - e)).round() as i32;
            self.draw_at(hwnd, Some((x, yy)));
        } else if id == TIMER_SEL {
            let Some(start) = self.sel_anim.as_ref().map(|a| a.start) else { return };
            if start.elapsed().as_secs_f32() * 1000.0 >= SEL_ANIM_MS {
                self.finish_sel_anim(hwnd);
            } else {
                self.draw(hwnd);
            }
        } else if id == TIMER_ICON {
            self.icon_fade.retain(|_, start| start.elapsed().as_secs_f32() * 1000.0 < ICON_ANIM_MS);
            if self.icon_fade.is_empty() {
                unsafe { let _ = KillTimer(Some(hwnd), TIMER_ICON); }
                if self.visible { self.draw(hwnd); }
            } else if self.visible {
                self.draw(hwnd);
            }
        } else if id == TIMER_CLIP_CLEAR {
            unsafe { let _ = KillTimer(Some(hwnd), TIMER_CLIP_CLEAR); }
            if let Some(seq) = self.clip_seq.take() {
                let cleared = clipboard::clear_if_sequence_matches(hwnd, seq);
                self.trace("snippet_clip_clear", &format!("cleared={}", cleared as u8));
            }
        }
    }

    fn reset_view_state(&mut self, hwnd: HWND) {
        self.cancel_animations(hwnd);
        self.icon_fade.clear();
        unsafe { let _ = KillTimer(Some(hwnd), TIMER_ICON); }
        self.edit.reset();
        self.view = ViewState::default();
        self.browsing = false;
        self.selected = 0;
        self.hover_row = None;
        self.mouse_down_row = None;
        self.theme_module.preview(None);
        self.preview_material = None;
        self.preview_opacity = None;
        self.apply_appearance(&self.theme_module.appearance());
        let _ = self.apply_material_state(hwnd, false);
        let new_h = logical_height(false, 0);
        self.logical_h = new_h;
        self.resize_window(hwnd);
    }

    fn recompute(&mut self, hwnd: HWND) {
        while !self.snip_path.is_empty()
            && self.snippet_book.as_ref().is_none_or(|b| b.branch_at(&self.snip_path).is_none())
        {
            self.snip_path.pop();
        }
        let raw = self.query_string();
        if self.snippet_book.is_some() {
            if let Some((filter, _)) = xon_core::view::parse_snippet_scope(&raw) {
                self.snip_filter = filter;
            } else if self.snip_path.is_empty() && !raw.trim().is_empty() {
                self.snip_filter = SnippetFilter::All;
            }
        }
        let mut state = self.build_view(&raw);
        if !state.filtered.is_empty() {
            // Decode cached icons before the final row build so cached icons render immediately
            // instead of staying on Letter avatars until an unrelated refresh.
            let filtered = state.filtered.clone();
            self.decode_visible_cached_icons(&filtered);
            state = self.build_view(&raw);
        }
        self.selected = state.selected;
        if (state.target_height - self.logical_h).abs() > 0.01 {
            self.logical_h = state.target_height;
            self.resize_window(hwnd);
        }
        self.view = state;
        self.sync_preview(hwnd);
        self.update_acrylic_row_text();
        self.request_missing_icons();
        self.draw(hwnd);
        self.trace_view_state();
    }

    fn sync_preview(&mut self, hwnd: HWND) {
        let choice = self.view.preview_target.as_ref().and_then(|a| a.theme_choice());
        if let Some(app) = self.theme_module.preview(choice) {
            self.apply_appearance(&app);
        }
        let mp = self.view.preview_target.as_ref().and_then(|a| a.material_pref());
        self.preview_material = mp;
        // Moving off the Acrylic row (or leaving /theme via Esc) drops the live
        // concentration preview so committed material + opacity are restored.
        if mp != Some(MaterialPref::Acrylic) {
            self.preview_opacity = None;
        }
        let _ = self.apply_material_state(hwnd, false);
    }

    /// Compute committed-or-preview material preference + environment fallback, apply the
    /// DWM backdrop (or revert to opaque backdrop-off) and keep renderer mode in sync.
    /// Never writes settings.json on fallback; committed config value stays intact.
    /// Returns `true` when effective material state changed.
    fn apply_material_state(&mut self, hwnd: HWND, force: bool) -> bool {
        let dark_theme = self.theme_module.appearance().theme == xon_core::theme::ThemeMode::Dark;
        let opacity = render::acrylic_bg_alpha(dark_theme, self.preview_opacity, self.committed_opacity);
        if let Some(r) = self.renderer.as_mut() {
            r.set_material_mode(self.applied_material == MaterialPref::Acrylic, dark_theme);
            r.set_acrylic_opacity(self.preview_opacity, self.committed_opacity);
        }

        let pref = self.preview_material.unwrap_or_else(|| MaterialPref::parse(&self.cfg.material));
        let mut reason = match pref {
            MaterialPref::Opaque => None,
            MaterialPref::Acrylic if self.test_fallback_code != 0 => material::fallback_for_test_code(self.test_fallback_code),
            MaterialPref::Acrylic => material::detect_fallback_reason(true),
        };
        let mut effective = material::effective_material(pref, reason);

        let unchanged = effective == self.applied_material
            && reason == self.applied_fallback_reason
            && (opacity - self.applied_opacity).abs() < 1e-6;
        if unchanged && !force {
            return false;
        }

        if effective == MaterialPref::Acrylic {
            if let Err(e) = material::apply_backdrop(hwnd, true, self.test_fallback_code == 6) {
                self.trace("material_backdrop_err", &format!("api={e:?}"));
                reason = Some(material::REASON_API_FAILED);
                effective = MaterialPref::Opaque;
            }
        }
        if effective == MaterialPref::Opaque {
            if let Err(e) = material::apply_backdrop(hwnd, false, false) {
                self.trace("material_backdrop_off_err", &format!("api={e:?}"));
            }
        }

        // Re-assert acrylic flag and opacity on renderer after any fallback decision.
        if let Some(r) = self.renderer.as_mut() {
            r.set_material_mode(effective == MaterialPref::Acrylic, dark_theme);
            r.set_acrylic_opacity(self.preview_opacity, self.committed_opacity);
        }

        self.applied_material = effective;
        self.applied_fallback_reason = reason;
        self.applied_opacity = opacity;
        let committed = MaterialPref::parse(&self.cfg.material).as_str();
        let pref_str = pref.as_str();
        if let Some(r) = reason {
            self.trace(
                "material_fallback",
                &format!("reason={r} pref={pref_str} effective=opaque committed={committed} config_preserved=1"),
            );
        } else {
            self.trace(
                "material_apply",
                &format!("pref={pref_str} effective={} committed={committed} preview={} opacity={opacity:.2}", effective.as_str(), self.preview_material.is_some() as u8),
            );
        }
        true
    }

    fn set_active(&mut self, i: i32, hwnd: HWND) {
        if self.selected == i {
            return;
        }
        let old = self.selected;
        self.selected = i;
        self.view.select(i);
        let from = if old >= 0 && (old as usize) < self.view.rows.len() && !self.view.rows[old as usize].is_note {
            Some(old as usize)
        } else {
            None
        };
        self.sel_anim = Some(SelAnim { from, start: Instant::now() });
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_SEL);
            SetTimer(Some(hwnd), TIMER_SEL, 16, None);
        }
        self.sync_preview(hwnd);
        self.update_acrylic_row_text();
        self.draw(hwnd);
        self.trace_view_state();
    }

    fn trace_view_state(&self) {
        if self.trace_path.is_none() {
            return;
        }
        let names: Vec<&str> = self.view.rows.iter().take(10).map(|r| r.name.as_str()).collect();
        self.trace(
            "view",
            &format!(
                "sel={} rows={} list={} cmd={} names={}",
                self.selected,
                self.view.row_count,
                self.view.show_list as u8,
                self.view.active_cmd.as_deref().unwrap_or(""),
                names.join("|")
            ),
        );
    }

    fn decode_visible_cached_icons(&mut self, filtered: &[usize]) {
        let target_px = self.icon_target_px.load(std::sync::atomic::Ordering::Relaxed).max(16);
        let mut upgrade: Vec<(String, Option<String>, u32)> = Vec::new();
        for &ai in filtered {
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
        for &ai in &self.view.filtered {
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
                    self.icon_fade.insert(path.clone(), Instant::now());
                    self.icon_pixels.insert(path, pixels);
                }
                None => {
                    let t = self.icon_tries.get(&path).copied().unwrap_or(0) + 1;
                    self.icon_tries.insert(path, t);
                }
            }
        }
        if !self.icon_fade.is_empty() {
            unsafe { SetTimer(Some(hwnd), TIMER_ICON, 16, None); }
        }
        if self.visible {
            self.recompute(hwnd);
        }
    }

    /// Manual rescan shared by the tray menu and the `WM_TEST_RESCAN` hook.
    fn begin_manual_rescan(&mut self, hwnd: HWND) {
        self.icon_tries.clear();
        let note = self.reload_snippets_manual(hwnd);
        self.pending_rescan = Some(note);
        self.request_index_rebuild(hwnd);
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
            let new_targets: HashSet<String> = apps.iter().map(|a| a.target_path.clone()).collect();
            let added = new_targets.difference(&self.index_targets).count();
            let removed = self.index_targets.difference(&new_targets).count();
            self.index_targets = new_targets;
            self.trace("index_ready", &format!("count={total} store={store_n} system={sys_n}"));
            self.known_paths = apps.iter().map(|a| a.launch_path.clone()).collect();
            self.matcher.index(apps);
            self.refresh_usage();
            if let Some(note) = self.pending_rescan.take() {
                let msg = format_rescan_report(total, added, removed, &note);
                self.trace("rescan_report", &msg.replace('"', "'"));
                self.notify_user("xon", &msg);
                self.notice = Some(Notice { lines: notice_lines(&msg) });
                if self.form.is_some() {
                    // Keep the form view intact; surface the report in its status
                    // row and in the list notice once the form closes.
                    self.set_form_status(&msg);
                    if self.visible {
                        self.refresh_form_view(hwnd);
                    } else {
                        self.show(hwnd);
                    }
                } else if self.visible {
                    self.recompute(hwnd);
                } else {
                    self.show(hwnd);
                }
                return;
            }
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
            Ok(()) => self.recompute(hwnd),
            Err(e) => {
                self.trace("theme_commit_err", &e.replace('"', "'"));
                self.recompute(hwnd);
            }
        }
    }

    fn activate(&mut self, i: i32, admin: bool, hwnd: HWND) {
        if i < 0 || i as usize >= self.view.row_count {
            return;
        }
        let Some(action) = self.view.rows.get(i as usize).map(|r| r.action.clone()) else { return };
        match action {
            RowAction::Launch(a) => self.launch(hwnd, &a, admin),
            RowAction::Command(ci) => {
                let Some(cmd) = self.commands.get(ci) else { return };
                if cmd.has_options() {
                    let input = format!("/{}", cmd.name);
                    self.view.active_cmd = Some(cmd.name.to_string());
                    self.edit.reset();
                    self.edit.insert_str(&input);
                    self.selected = 0;
                    self.browsing = false;
                    self.recompute(hwnd);
                } else if let Some(action) = cmd.action.clone() {
                    self.run_command_action(action, hwnd);
                }
            }
            RowAction::Option(action) => {
                self.run_command_action(action, hwnd);
            }
            RowAction::Snippet(sref) => self.snippet_enter_action(hwnd, &sref),
            RowAction::None => {}
        }
    }

    fn run_command_action(&mut self, action: CommandAction, hwnd: HWND) {
        match action {
            CommandAction::ThemePref(pref) => {
                self.commit_theme(xon_core::theme::ThemeChoice::Theme(pref.as_str().to_string()), hwnd);
            }
            CommandAction::Palette(id) => {
                self.commit_theme(xon_core::theme::ThemeChoice::Palette(id), hwnd);
            }
            CommandAction::DefaultColors => {
                self.commit_theme(xon_core::theme::ThemeChoice::Default, hwnd);
            }
            CommandAction::Material(m) => {
                let opacity_to_commit = if m == MaterialPref::Acrylic {
                    let v = self.preview_opacity.or(self.committed_opacity).unwrap_or_else(|| self.default_acrylic_opacity());
                    Some((v.clamp(ACRYLIC_OPACITY_MIN, ACRYLIC_OPACITY_MAX) * 100.0).round() / 100.0)
                } else {
                    None
                };
                let res = self.store.set_material_with_opacity(m.as_str(), opacity_to_commit);
                match res {
                    Ok(c) => {
                        self.cfg.material = c.material;
                        self.cfg.acrylic_opacity = c.acrylic_opacity;
                        self.committed_opacity = self.cfg.acrylic_opacity_valid();
                        self.preview_material = None;
                        self.preview_opacity = None;
                        let _ = self.apply_material_state(hwnd, false);
                        self.trace(
                            "material_commit",
                            &format!(
                                "material={} opacity={}",
                                self.cfg.material,
                                opacity_to_commit.map(|v| format!("{v:.2}")).unwrap_or_else(|| "unchanged".into())
                            ),
                        );
                        self.recompute(hwnd);
                    }
                    Err(e) => {
                        self.trace("material_commit_err", &e.replace('"', "'"));
                        self.recompute(hwnd);
                    }
                }
            }
            CommandAction::OpenConfig => self.open_config(),
        }
    }

    fn open_config(&self) {
        self.store.ensure_settings_exists();
        let p = self.store.settings_path();
        let _ = tray::open_path(&p.to_string_lossy());
    }

    /// Open the user data folder (`%APPDATA%\com.xon.launcher\`): settings,
    /// snippets and their backups live here.
    fn open_user_folder(&self) {
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = tray::open_path(&self.dir.to_string_lossy());
    }

    fn resize_window(&self, hwnd: HWND) {
        let (pw, ph) = layout::window_px(self.dpi, self.logical_h);
        unsafe {
            let _ = SetWindowPos(hwnd, None, 0, 0, pw, ph, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn draw(&mut self, hwnd: HWND) {
        self.draw_at(hwnd, None);
    }

    fn draw_at(&mut self, hwnd: HWND, dst_pos: Option<(i32, i32)>) {
        if self.renderer.is_none() {
            let colors = xon_core::theme::resolved_colors(&self.theme_module.appearance());
            match Renderer::new(hwnd, self.dpi, &self.cfg.font, colors) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => self.trace("render_init_err", &format!("{e:?}")),
            }
        }
        let sel_anim = self.sel_anim.as_ref().map(|a| {
            let t = (a.start.elapsed().as_secs_f32() * 1000.0 / SEL_ANIM_MS).clamp(0.0, 1.0);
            render::SelectionAnim { from: a.from, progress: ease_out(t) }
        });
        let fades = &self.icon_fade;
        let icon_alpha = move |path: &str| -> u8 {
            match fades.get(path) {
                Some(start) => {
                    let t = (start.elapsed().as_secs_f32() * 1000.0 / ICON_ANIM_MS).clamp(0.0, 1.0);
                    (ease_out(t) * 255.0).round() as u8
                }
                None => 255,
            }
        };
        let dark_theme = self.theme_module.appearance().theme == xon_core::theme::ThemeMode::Dark;
        let mat_acrylic = self.applied_material == MaterialPref::Acrylic;
        let input_masked = self.form.as_ref().is_some_and(|f| f.is_secret_input());
        let placeholder = match self.form.as_ref() {
            Some(f) if f.is_secret_input() => {
                if matches!(f.mode, FormMode::EditLeaf { .. }) {
                    "留空 = 不修改"
                } else {
                    "输入敏感值（保存时加密）"
                }
            }
            Some(f) if f.editing => match (f.editing_field, &f.mode) {
                (Some(FormField::Key), FormMode::NewBranch { .. }) => "输入分支名（回车提交）",
                (Some(FormField::Key), FormMode::Rename { .. }) => "输入新键名（回车提交）",
                (Some(FormField::Key), _) => "输入键名（回车提交）",
                (Some(FormField::Value), _) => "输入值（回车提交）",
                (Some(FormField::Length), _) => "密码长度 6–64（回车提交）",
                (Some(FormField::Classes), _) => "字符集，如 ULDS（回车提交）",
                _ => "想到什么了？",
            },
            _ => "想到什么了？",
        };
        if let Some(r) = self.renderer.as_mut() {
            r.set_material_mode(mat_acrylic, dark_theme);
            r.set_finish(xon_core::finish::resolve_finish(&self.theme_module.appearance()));
            r.set_acrylic_opacity(self.preview_opacity, self.committed_opacity);
            r.set_input_masked(input_masked);
            r.set_placeholder(placeholder);
            if let Err(e) = r.render(
                hwnd,
                &self.edit,
                &self.view.rows,
                self.view.show_list,
                &self.view.footer,
                &self.icon_pixels,
                sel_anim,
                &icon_alpha,
                render::PresentParams { window_alpha: self.window_alpha, dst_pos },
            ) {
                self.trace("render_err", &format!("{e:?}"));
            }
        }
    }

    fn after_edit(&mut self, hwnd: HWND, query_changed: bool, event: &str) {
        if self.form.is_some() {
            // Field typing stays in the edit buffer; nothing is persisted until
            // the field is committed with Enter.
            self.draw(hwnd);
            if self.form.as_ref().is_some_and(|f| f.editing) {
                let pos = self.ime_anchor_dip();
                unsafe { update_ime_position(hwnd, pos, self.dpi); }
            }
            self.trace(event, "");
            return;
        }
        if query_changed {
            if !self.query_string().is_empty() {
                self.snip_restore = None;
            }
            self.notice = None;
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
        if !self.visible {
            self.paste_target = clipboard::capture_paste_target(hwnd);
        }
        unsafe {
            self.reset_view_state(hwnd);
            self.refresh_usage();
            let form_open = self.form.is_some();
            if form_open {
                let target = self.build_form_view();
                self.logical_h = target;
                if self.form.as_ref().is_some_and(|f| f.editing) {
                    self.restore_form_edit_buffer();
                }
            } else {
            self.snip_path.clear();
            self.snip_filter = SnippetFilter::All;
            let mut restore_select: Option<String> = None;
            let restore_plan = if let Some(st) = self.snip_restore.clone() {
                self.snippet_book.as_ref().map(|book| {
                    let children = book
                        .branch_at(&st.path)
                        .map(|b| b.ordered_child_keys())
                        .unwrap_or_default();
                    resolve_restore(Some(&st), xon_core::usage::now_ms(), &children)
                })
            } else {
                None
            };
            if let Some(plan) = restore_plan {
                if plan.clear {
                    self.snip_restore = None;
                    self.trace("snippet_restore", "cleared=1");
                } else {
                    self.snip_path = plan.path;
                    restore_select = plan.select_key;
                    self.trace(
                        "snippet_restore",
                        &format!("depth={} select={}", self.snip_path.len(), restore_select.as_deref().unwrap_or("")),
                    );
                }
            }
            if self.snippet_book.is_some() || self.notice.is_some() {
                // Empty-query recent snippets need a view before the window size is
                // computed so the window appears at its final height on the first frame.
                let raw = self.query_string();
                let mut state = self.build_view(&raw);
                if let Some(k) = restore_select {
                    if let Some(idx) = state.rows.iter().position(|r| !r.is_note && r.name == k) {
                        self.selected = idx as i32;
                        state = self.build_view(&raw);
                    }
                }
                self.selected = state.selected;
                if (state.target_height - self.logical_h).abs() > 0.01 {
                    self.logical_h = state.target_height;
                }
                self.view = state;
            }
            }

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
            if let Some(d) = forced_dpi() {
                self.dpi = d;
            }
            self.icon_target_px.store(layout::icon_px(self.dpi), std::sync::atomic::Ordering::Relaxed);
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
            let (pw, ph) = layout::window_px(self.dpi, self.logical_h);
            let ww = mi.rcWork.right - mi.rcWork.left;
            let wh = mi.rcWork.bottom - mi.rcWork.top;
            let x = mi.rcWork.left + (ww - pw).max(0) / 2;
            let y = mi.rcWork.top + (wh - ph).max(0) / 2;

            let rise = (SHOW_RISE_DIP * scale_of(self.dpi)).round() as i32;
            self.window_alpha = 0;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y + rise, pw, ph, SWP_NOACTIVATE);
            self.visible = true;
            let _ = ShowWindow(hwnd, SW_SHOW);
            // Acrylic translucency lives in the premultiplied ULW frame itself; no DWM
            // system backdrop is mounted, so every wake (including the first one after
            // process start) composites per-pixel alpha directly over the desktop.
            let _ = self.apply_material_state(hwnd, true);
            force_foreground(hwnd);
            self.last_cursor = Some((pt.x, pt.y));
            if form_open {
                self.refresh_form_view(hwnd);
            } else if self.snippet_book.is_some() || self.notice.is_some() {
                self.recompute(hwnd);
            } else {
                self.draw(hwnd);
            }
            self.show_anim = Some(ShowAnim { start: Instant::now(), x, y });
            let _ = KillTimer(Some(hwnd), TIMER_SHOW);
            SetTimer(Some(hwnd), TIMER_SHOW, 16, None);
            let pending = self.snippet_book.as_ref().map(|b| b.pending_count()).unwrap_or(0);
            if pending > 0 && !self.pending_balloon_shown {
                self.pending_balloon_shown = true;
                tray::show_balloon(hwnd, "xon", &format!("有 {pending} 项待确认改密（旧密码仍有效）· Ctrl+回车 编辑处理"));
                self.trace("snippet_pending_recovery", &format!("count={pending}"));
            }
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
            if self.form.is_some() {
                // Flush committed changes, keep the form and any uncommitted
                // field draft in memory so a focus loss / hide never discards input.
                if self.form.as_ref().is_some_and(|f| f.editing) {
                    let draft = self.edit.text_string();
                    if let Some(f) = self.form.as_mut() {
                        f.clear_edit_draft();
                        f.edit_draft = Some(draft);
                    }
                }
                let _ = self.form_autosave(hwnd, None);
                self.trace("form_preserve", "hidden=1");
            } else {
                self.form_return_query.clear();
                self.snip_path.clear();
                self.snip_filter = SnippetFilter::All;
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            self.visible = false;
            self.notice = None;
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
        // Only report the caret location to the IME; candidate placement stays native.
        self.renderer
            .as_ref()
            .map(|r| r.caret_client_dip(&self.edit))
            .unwrap_or((INPUT_X, 17.0))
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
        let Some(action) = self.view.rows.get(row).map(|r| r.action.clone()) else { return };
        match action {
            RowAction::Snippet(sref) => {
                self.show_snippet_context_menu(hwnd, row, &sref, x, y);
            }
            RowAction::Launch(app) => {
                let location = reveal_path(&app.launch_path);
                let Some(location) = location else { return };
                self.set_active(row as i32, hwnd);

                let items = vec![
                    (tray::CM_RUN_ADMIN, "以管理员身份运行".to_string()),
                    (tray::CM_REVEAL, "打开文件所在的位置".to_string()),
                ];
                let colors = xon_core::theme::resolved_colors(&self.theme_module.appearance());
                self.modal_guard += 1;
                let picked = menu::show_menu(hwnd, (x, y), &items, colors, &self.cfg.font);
                self.modal_guard = self.modal_guard.saturating_sub(1);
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
            _ => {}
        }
    }

    fn tray_menu(&self) -> (Vec<MenuItem>, Vec<String>) {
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
        if self.cfg.snippets_enabled {
            items.push(MenuItem::Sep);
            items.push(MenuItem::Item(tray::TID_NEW_SNIPPET, "新建片段".to_string()));
            items.push(MenuItem::Item(tray::TID_IMPORT_SNIPPETS, "导入片段模板…".to_string()));
        }
        items.push(MenuItem::Item(tray::TID_OPEN_CONFIG, "打开用户文件夹".to_string()));
        items.push(MenuItem::Item(tray::TID_RESCAN, "重建索引".to_string()));
        items.push(MenuItem::Item(tray::TID_CLEAR_USAGE, "清空使用记录".to_string()));
        items.push(MenuItem::Item(tray::TID_CLEAR_ICONS, "清除图标缓存".to_string()));
        items.push(MenuItem::Sep);
        items.push(MenuItem::Item(tray::TID_ABOUT, "关于 xon".to_string()));
        items.push(MenuItem::Item(tray::TID_QUIT, "退出".to_string()));
        (items, remove_paths)
    }

    fn show_tray_menu(&mut self, hwnd: HWND) {
        let (items, remove_paths) = self.tray_menu();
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
            Some(tray::TID_NEW_SNIPPET) => {
                self.show(hwnd);
                self.open_form_new(hwnd, Vec::new());
            }
            Some(tray::TID_IMPORT_SNIPPETS) => {
                self.show(hwnd);
                self.import_snippets(hwnd);
            }
            Some(tray::TID_OPEN_CONFIG) => self.open_user_folder(),
            Some(tray::TID_RESCAN) => {
                self.begin_manual_rescan(hwnd);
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
            let skipped = std::env::var_os("XON_TEST_HOOKS").is_some()
                && std::env::var_os("XON_SKIP_AUTOSTART").is_some();
            if skipped {
                self.applied_autostart = cfg.autostart;
                self.trace("autostart_skip", &format!("autostart={}", cfg.autostart));
            } else {
                match xon_core::autostart::apply(cfg.autostart) {
                    Ok(()) => self.applied_autostart = cfg.autostart,
                    Err(e) => self.trace("autostart_apply_err", &e),
                }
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

        let mat_changed = self.cfg.material != cfg.material;
        let old_opacity_raw = self.cfg.acrylic_opacity.clone();
        let old_snippets_enabled = self.cfg.snippets_enabled;
        self.cfg = cfg;
        self.committed_opacity = self.cfg.acrylic_opacity_valid();
        if self.cfg.snippets_enabled && !old_snippets_enabled {
            self.init_snippets();
        } else if !self.cfg.snippets_enabled && old_snippets_enabled {
            self.disable_snippets();
        }
        if self.cfg.acrylic_opacity != old_opacity_raw || self.cfg.acrylic_opacity_invalid_raw().is_some() {
            self.trace_invalid_opacity();
        }
        let _ = self.apply_material_state(hwnd, false);
        self.trace(
            "cfg_reload",
            &format!(
                "rows={} theme={} mat={} mat_changed={} opacity={}",
                self.cfg.result_rows,
                self.cfg.theme,
                self.cfg.material,
                mat_changed as u8,
                self.committed_opacity.map(|v| format!("{v:.2}")).unwrap_or_else(|| "auto".into())
            ),
        );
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
        // CFS_POINT is the system default: lets IME adjust using caret position and client area.
        dwStyle: CFS_POINT,
        ptCurrentPos: POINT { x: px, y: py },
        rcArea: cr,
    };
    let ok_comp = ImmSetCompositionWindow(himc, &comp_form);
    // Do not override candidate window position; IME places it relative to composition/caret.
    let _ = ImmReleaseContext(hwnd, himc);
    let _ = ok_comp;
    let caret_h = (22.0 * scale).round().max(1.0) as i32;
    let _ = CreateCaret(hwnd, Default::default(), 1, caret_h);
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
    if !state.view.show_list {
        return None;
    }
    let r = layout::row_index_at(ly)?;
    if r < state.view.rows.len() && r < state.view.row_count {
        Some(r)
    } else {
        None
    }
}

unsafe fn set_caret_from_mouse(hwnd: HWND, state: &mut App, lparam: LPARAM, extend: bool) {
    let (lx, ly) = mouse_dip(state, lparam);
    if layout::input_hit(ly) {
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

    if state.form.is_some() {
        return Some(state.handle_form_key(hwnd, vk, ctrl, shift));
    }

    if alt && !ctrl {
        if (VK_0.0 as u32..=VK_9.0 as u32).contains(&vk) || (VK_NUMPAD0.0 as u32..=VK_NUMPAD9.0 as u32).contains(&vk) {
            let digit = if (VK_0.0 as u32..=VK_9.0 as u32).contains(&vk) {
                (vk - VK_0.0 as u32) as usize
            } else {
                (vk - VK_NUMPAD0.0 as u32) as usize
            };
            let idx = if digit == 0 { 9 } else { digit - 1 };
            if (idx as i32) < state.view.row_count as i32 {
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
        if vk == VK_N.0 as u32 {
            if state.snippet_book.is_some() {
                let parent = if state
                    .snippet_book
                    .as_ref()
                    .is_some_and(|b| b.branch_at(&state.snip_path).is_some())
                {
                    state.snip_path.clone()
                } else {
                    Vec::new()
                };
                if shift {
                    state.open_form_new_branch(hwnd, parent);
                } else {
                    state.open_form_new(hwnd, parent);
                }
            }
            return Some(LRESULT(0));
        }
        if vk == VK_RETURN.0 as u32 {
            // Inside snippet context Ctrl+Enter is a paste modifier for leaves;
            // admin launch on app rows requires Shift (Ctrl+Shift+Enter).
            if let Some(RowAction::Snippet(sref)) = state.selected_row_action() {
                if sref.kind == NodeKind::Branch {
                    state.enter_snippet_branch(hwnd, sref.path);
                } else {
                    state.snippet_paste_action(hwnd, &sref.path, sref.kind, true);
                }
            } else {
                state.activate(state.selected, shift, hwnd);
            }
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

    let n = state.view.row_count as i32;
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
        x if x == VK_LEFT.0 as u32 => {
            if !state.adjust_acrylic_opacity(-ACRYLIC_OPACITY_STEP, hwnd) {
                state.edit.move_left(shift);
                state.draw(hwnd);
            }
            true
        }
        x if x == VK_RIGHT.0 as u32 => {
            if !state.adjust_acrylic_opacity(ACRYLIC_OPACITY_STEP, hwnd) {
                state.edit.move_right(shift);
                state.draw(hwnd);
            }
            true
        }
        x if x == VK_HOME.0 as u32 => { state.edit.move_home(shift); state.draw(hwnd); true }
        x if x == VK_END.0 as u32 => { state.edit.move_end(shift); state.draw(hwnd); true }
        x if x == VK_BACK.0 as u32 => {
            if state.query_string().is_empty() && !state.snip_path.is_empty() {
                state.snip_path.pop();
                if state.snip_path.is_empty() {
                    state.snip_filter = SnippetFilter::All;
                    state.snip_restore = None;
                }
                state.selected = 0;
                state.browsing = false;
                state.recompute(hwnd);
            } else {
                let changed = state.edit.backspace();
                if changed { state.after_edit(hwnd, true, "backspace"); } else { state.draw(hwnd); }
            }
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
            if let Some(RowAction::Snippet(sref)) = state.selected_row_action() {
                if sref.kind == NodeKind::Branch {
                    state.enter_snippet_branch(hwnd, sref.path);
                } else if shift {
                    state.snippet_copy_action(hwnd, &sref.path, sref.kind, true);
                } else {
                    state.snippet_paste_action(hwnd, &sref.path, sref.kind, false);
                }
            } else {
                state.activate(state.selected, shift && ctrl, hwnd);
            }
            true
        }
        x if x == VK_ESCAPE.0 as u32 => {
            if state.view.active_cmd.is_some() {
                state.view.active_cmd = None;
                state.selected = 0;
                state.recompute(hwnd);
            } else if state.browsing {
                state.browsing = false;
                state.selected = 0;
                state.recompute(hwnd);
            } else if state.query_string().starts_with('/') {
                state.edit.reset();
                state.selected = 0;
                state.snip_filter = SnippetFilter::All;
                state.recompute(hwnd);
            } else if !state.snip_path.is_empty() {
                state.edit.reset();
                state.snip_path.pop();
                if state.snip_path.is_empty() {
                    state.snip_restore = None;
                    state.snip_filter = SnippetFilter::All;
                }
                state.selected = 0;
                state.browsing = false;
                state.recompute(hwnd);
            } else {
                state.snip_restore = None;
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
    let mut origin = POINT { x: 0, y: 0 };
    let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin);
    let (sx, sy) = if !from_mouse {
        tray::cursor_pos_screen()
    } else {
        // WM_RBUTTONUP lparam is in client coordinates; convert to screen so the
        // row hit-test and popup anchor use the same coordinate space.
        let cx = (lparam.0 as i32) as i16 as i32;
        let cy = ((lparam.0 >> 16) as i32) as i16 as i32;
        (origin.x + cx, origin.y + cy)
    };
    let scale = state.dpi / 96.0;
    let ly = (sy - origin.y) as f32 / scale;
    if let Some(row) = hit_row(state, ly) {
        state.show_context_menu(hwnd, row, sx, sy);
    }
}

fn collect_menu_labels(items: &[MenuItem], out: &mut Vec<String>) {
    for it in items {
        match it {
            MenuItem::Item(_, label) => out.push(label.clone()),
            MenuItem::Sub(label, sub) => {
                out.push(label.clone());
                collect_menu_labels(sub, out);
            }
            MenuItem::Sep => {}
        }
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

    if matches!(
        msg,
        WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_CHAR
            | WM_IME_COMPOSITION
            | WM_IME_STARTCOMPOSITION
            | WM_LBUTTONDOWN
            | WM_RBUTTONUP
            | WM_CONTEXTMENU
    ) {
        state.interrupt_animations(hwnd);
    }

    match msg {
        WM_CREATE => LRESULT(0),
        WM_TIMER => {
            state.on_timer(hwnd, (wparam.0 & 0xffff) as usize);
            LRESULT(0)
        }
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
        m if m == WM_TEST_MATERIAL_FALLBACK && std::env::var_os("XON_TEST_HOOKS").is_some() => {
            state.test_fallback_code = wparam.0 as u32;
            let changed = state.apply_material_state(hwnd, true);
            state.trace(
                "test_material_fallback",
                &format!("code={} effective={} reason={} committed={}", state.test_fallback_code, state.applied_material.as_str(), state.applied_fallback_reason.unwrap_or("-"), state.cfg.material),
            );
            if changed && state.visible {
                state.draw(hwnd);
            }
            LRESULT(0)
        }
        m if m == WM_TEST_FORM_NEW && std::env::var_os("XON_TEST_HOOKS").is_some() => {
            let parent = state.snip_path.clone();
            state.open_form_new(hwnd, parent);
            LRESULT(0)
        }
        m if m == WM_TEST_FORM_EDIT_SELECTED && std::env::var_os("XON_TEST_HOOKS").is_some() => {
            if let Some(RowAction::Snippet(sref)) = state.selected_row_action() {
                if sref.kind != NodeKind::Branch {
                    state.open_form_edit_leaf(hwnd, &sref.path);
                }
            }
            LRESULT(0)
        }
        m if m == WM_TEST_TRAY_MENU && std::env::var_os("XON_TEST_HOOKS").is_some() => {
            let (items, _) = state.tray_menu();
            let mut labels = Vec::new();
            collect_menu_labels(&items, &mut labels);
            state.trace("tray_menu", &format!("items={}", labels.join("|")));
            LRESULT(0)
        }
        m if m == WM_TEST_RESCAN && std::env::var_os("XON_TEST_HOOKS").is_some() => {
            state.begin_manual_rescan(hwnd);
            LRESULT(0)
        }
        m if m == WM_TEST_RESTORE_SELECTED && std::env::var_os("XON_TEST_HOOKS").is_some() => {
            if let Some(RowAction::Snippet(sref)) = state.selected_row_action() {
                if sref.kind != NodeKind::Branch && !sref.path.is_empty() {
                    let parent = sref.path[..sref.path.len() - 1].to_vec();
                    let key = sref.path.last().cloned().unwrap_or_default();
                    state.snip_restore = Some(RestoreState::record(&parent, &key, xon_core::usage::now_ms()));
                    state.trace("test_restore_selected", &format!("depth={}", parent.len()));
                    state.hide(hwnd);
                }
            }
            LRESULT(0)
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
            } else if state.form.is_some() {
                force_foreground(hwnd);
                state.refresh_form_view(hwnd);
            } else {
                state.reset_view_state(hwnd);
                state.refresh_usage();
                force_foreground(hwnd);
                if state.snippet_book.is_some() {
                    state.recompute(hwnd);
                } else {
                    state.draw(hwnd);
                }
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
            let mut dirty = false;
            if let Some(app) = state.theme_module.set_system_theme(next) {
                state.apply_appearance(&app);
                dirty = true;
            }
            if state.apply_material_state(hwnd, true) {
                dirty = true;
            }
            if dirty && IsWindowVisible(hwnd).as_bool() {
                state.draw(hwnd);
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
            let suppress = std::env::var_os("XON_TEST_HOOKS").is_some()
                && std::env::var_os("XON_TEST_NO_AUTOHIDE").is_some();
            if !suppress && state.modal_guard == 0 && IsWindowVisible(hwnd).as_bool() {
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
                state.icon_target_px.store(layout::icon_px(new_dpi), std::sync::atomic::Ordering::Relaxed);
                if let Some(r) = state.renderer.as_mut() { r.set_dpi(new_dpi); }
            }
            if lparam.0 != 0 {
                let r = &*(lparam.0 as *const RECT);
                let (pw, ph) = layout::window_px(state.dpi, state.logical_h);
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
            if let Some(f) = &state.form {
                if !f.editing {
                    return LRESULT(0);
                }
            }
            state.edit.begin_composition();
            let pos = state.ime_anchor_dip(); update_ime_position(hwnd, pos, state.dpi);
            state.draw(hwnd);
            state.trace("ime_start", "");
            LRESULT(0)
        }
        WM_IME_COMPOSITION => {
            if let Some(f) = &state.form {
                if !f.editing {
                    return LRESULT(0);
                }
            }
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
        WM_IME_NOTIFY => DefWindowProcW(hwnd, msg, wparam, lparam),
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
            if let Some(f) = &state.form {
                if !f.editing {
                    state.pending_high = None;
                    return LRESULT(0);
                }
            }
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
                if layout::input_hit(ly) {
                    state.mouse_drag = true;
                    SetCapture(hwnd);
                    set_caret_from_mouse(hwnd, state, lparam, key_down(VK_SHIFT.0));
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut cur = POINT::default();
            let _ = GetCursorPos(&mut cur);
            let pos = (cur.x, cur.y);
            let synthetic = !state.mouse_drag && state.last_cursor == Some(pos);
            state.last_cursor = Some(pos);
            if synthetic {
                return LRESULT(0);
            }
            if state.mouse_drag {
                set_caret_from_mouse(hwnd, state, lparam, true);
            } else {
                let (_lx, ly) = mouse_dip(state, lparam);
                let hover = hit_row(state, ly);
                if hover != state.hover_row {
                    state.hover_row = hover;
                    for (i, rv) in state.view.rows.iter_mut().enumerate() {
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
            if state.form.is_some() {
                let _ = state.form_autosave(hwnd, None);
            }
            if state.hotkey_registered {
                let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
                state.hotkey_registered = false;
            }
            if let Some(mut t) = state.tray.take() {
                t.remove();
            }
            state.icon_cache.flush_force();
            if let Some(seq) = state.clip_seq.take() {
                clipboard::clear_if_sequence_matches(hwnd, seq);
            }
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
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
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
        let dpi = forced_dpi().unwrap_or(dx as f32);
        let (pw, ph) = layout::window_px(dpi, CHROME_H);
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
        app.trace_invalid_opacity();
        if app.cfg.snippets_enabled {
            app.init_snippets();
        }
        // Reconcile the Run key with current_exe() on every startup so moving or
        // rebuilding the exe updates the registered path even when `autostart` stays true.
        // Does not touch an existing StartupApproved value (respects Task Manager disable).
        let autostart_skipped = std::env::var_os("XON_TEST_HOOKS").is_some()
            && std::env::var_os("XON_SKIP_AUTOSTART").is_some();
        app.applied_autostart = if autostart_skipped {
            // Isolated tests must never read/write the real HKCU Run entry.
            app.trace("autostart_skip", &format!("autostart={}", app.cfg.autostart));
            app.cfg.autostart
        } else {
            match xon_core::autostart::reconcile(app.cfg.autostart) {
                Ok(()) => {
                    app.trace("autostart_sync", &format!("autostart={}", app.cfg.autostart));
                    app.cfg.autostart
                }
                Err(e) => {
                    app.trace("autostart_sync_err", &e);
                    !app.cfg.autostart
                }
            }
        };
        let app_ptr = (&mut *app) as *mut App as *const c_void;
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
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
        let initial_appearance = app.theme_module.appearance();
        app.apply_appearance(&initial_appearance);
        app.apply_material_state(hwnd, true);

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
    fn ease_out_matches_css_curve_bounds() {
        assert!(ease_out(0.0).abs() < 1e-4);
        assert!((ease_out(1.0) - 1.0).abs() < 1e-4);
        assert!(ease_out(0.5) > 0.5);
        let mut prev = 0.0;
        for i in 0..=20 {
            let v = ease_out(i as f32 / 20.0);
            assert!(v + 1e-6 >= prev);
            prev = v;
        }
    }

    #[test]
    fn reveal_path_filters_non_filesystem_entries() {
        assert_eq!(reveal_path(" C:\\a\\b.exe ").as_deref(), Some("C:\\a\\b.exe"));
        assert!(reveal_path("").is_none());
        assert!(reveal_path("ms-settings:display").is_none());
        assert!(reveal_path("store:Example.App").is_none());
    }

    #[test]
    fn rescan_report_formats_all_outcomes() {
        let ok = SnippetReloadNote::Reloaded { top_level: 5, total: 56, skipped: 0 };
        assert_eq!(
            format_rescan_report(182, 2, 1, &ok),
            "索引已重建：应用共 182 个（新增 2，移除 1）；片段库已重载：5 个顶层节点 / 56 个节点"
        );
        let bad = SnippetReloadNote::Failed { reason: "第 4 行第 0 列".into(), had_old: true };
        assert_eq!(
            format_rescan_report(182, 0, 0, &bad),
            "应用索引已重建（共 182 个，新增 0，移除 0）；片段库加载失败，已保留旧数据：第 4 行第 0 列"
        );
        assert_eq!(
            format_rescan_report(182, 0, 0, &SnippetReloadNote::Disabled),
            "索引已重建：应用共 182 个（新增 0，移除 0）"
        );
        assert_eq!(
            format_rescan_report(182, 0, 0, &SnippetReloadNote::Editing),
            "索引已重建：应用共 182 个（新增 0，移除 0）；片段库编辑中，未重载"
        );
    }

    #[test]
    fn notice_lines_split_and_chunk_without_losing_text() {
        let msg = "索引已重建：应用共 182 个（新增 0，移除 0）；片段库已重载：5 个顶层节点 / 56 个节点";
        let lines = notice_lines(msg);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.chars().count() <= 38));
        assert_eq!(lines.concat(), msg.replace('；', ""));
        let long = "a".repeat(80);
        let chunks = notice_lines(&long);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks.concat(), long);
    }
}
