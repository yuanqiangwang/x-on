# 给 Windows 启动器加真毛玻璃：两轮实测，最后放弃

> 2026-12-29 晚，为自研启动器 xon（纯 Rust + Win32 + GDI/DirectWrite，闲置内存约 8MB、唤出 p50 约 7ms）探索真毛玻璃（背景模糊）。结论先行：**技术上做得到，但不适合高频唤出的浮层；对常驻窗口则完全可行。** 本文记录两轮 spike 的实测数据与取舍，供以后做其他应用时查阅。

## 背景：现状与目标

xon 当前的材质是「微透」：主窗口为分层窗口（`WS_EX_LAYERED`），整帧渲染为预乘 alpha 的 32bpp DIB，经 `UpdateLayeredWindow(ULW_ALPHA)` 上屏，背景 tint 的 alpha 小于 255，桌面从帧的 alpha 里透出。透出的是**清晰桌面，没有背景模糊**，所以浓度调到 95% 不透明才舒服，半透明时看着不高级。

目标是真毛玻璃：像 Windows 11 右键菜单那样，窗口背后的内容被实时模糊，透出的是色块而非细节。硬约束：唤出 p50 不劣化超过 +2ms、闲置私有内存 ≤12MB、材质预览切换零闪帧、IME 与焦点行为不退化、core 层零改动。

## 第一轮审查：候选方案被推翻一半

最初的候选路线是「非分层窗口 + `WS_EX_NOREDIRECTIONBITMAP` + `DwmExtendFrameIntoClientArea(-1)` + `DWMWA_SYSTEMBACKDROP_TYPE=DWMSBT_TRANSIENTWINDOW` + DirectComposition 上屏」。独立审查指出几个想当然之处：

- `WS_EX_NOREDIRECTIONBITMAP` 与系统 backdrop 的组合没有官方依据，社区有退化纯色的报告；且删掉重定向表面等于删掉 GDI 兜底。
- 纯 `WS_POPUP` 无边框窗口会被 DWM 静默忽略 backdrop（PowerToys 实测），需要 `WS_POPUP|WS_CAPTION` + `WM_NCCALCSIZE` 返回 0，保留框架身份拿圆角、阴影和材质。
- GDI 直接画到 DComp surface 保不住 alpha（GDI 填充把 alpha 写成 0），现有绘制应保留预乘 DIB，只换上屏通道。
- DComp 的 opacity/transform 动画只作用于内容 visual，backdrop 不在 visual 树里，**整窗淡入做不了**，只能内容淡入、材质直接出现。
- 系统 Acrylic 自带不透明度，现有浓度参数不能按原数值映射，需重标定。
- 远程桌面不等于 backdrop 不可用，不能拿它当技术依据切换路径。

修正后的路线：非分层窗口（保留重定向表面）+ caption 框架 + DWM backdrop + DComp 内容上屏，预览期间不切换 DWM 属性、只改内容绘制以避免闪帧。审查结论：不批准直接迁移，只批准 spike，且停损项前置。

## Spike 门 A：DComp 路线死于内存

独立原型工程验证三项，任一失败即停：

| 项 | 结果 |
| --- | --- |
| A1 真模糊 | 首显纯色；失活→再激活后才出真模糊。纯 `WS_POPUP` 永不模糊；加 `NOREDIRECTIONBITMAP` 与候选一致、未退化 |
| A2 闲置内存 | **49.73 MiB**，门槛 12 MB 的 4.1 倍。`D3D11CreateDevice` 单独 +28 MB，DComp 全链再 +21.8 MB，隐藏 10s 不回收 |
| A3 唤出闪帧 | 因 A2 明确失败，按停损纪律未执行 |

50MB 绝对值不大，但对闲置 8MB、卖点是轻量的启动器是 7 倍膨胀，且冷启动到首帧约 466ms。DComp 上屏路线判定放弃。

## 变体戊补测：GDI 路线技术全通，败在时机

审查里还有一条没测的廉价路线：非分层 caption 窗口 + backdrop + **保留重定向表面，用 GDI 把预乘 DIB 直接画到窗口 DC**，不建 D3D11、不建 DComp。补测结果：

- `AlphaBlend` 不通：alpha 被写成不透明，且每次重画往旧画面上再混合，逐帧变暗 + 重影。
- **`BitBlt` 直拷通**：32bpp 预乘 DIB 的 alpha 被重定向表面原样保留，半透明区透出真模糊，不透明区完全覆盖，无黑底，像素取样与预乘公式精确吻合。
- 闲置私有内存 **7.36 MiB**，达标；高频 resize（每 100ms 改高度 ×20）无闪烁、无拖影；预乘缩放可做内容淡入。

但时机问题无解：

- **首次显示永不自动出模糊**（6 秒 180 帧全纯色），失活→再激活才出现；无激活预显规避无效。
- **失活约 0.3s 回退纯灰**，再激活约 0.4s 淡入。
- **每次隐藏→唤出首帧纯灰**，约 0.4s 才淡入模糊，偶发 1 帧空白。

这是 DWM 对系统 backdrop 的过渡行为，应用侧压不掉（至少公开 API 内）。

## 为什么放弃：与使用节奏冲突

启动器的典型使用是 Alt+Space → 输入 → 回车，全程约 1 秒。0.4s 淡入意味着大多数时候看到的是灰板，模糊刚建立就已离开；每次唤出还多一段可见状态变化。要的是按键即达、画面即定，系统 backdrop 的过渡哲学面向驻留窗口，不面向高频浮层。

定案：材质维持微透，观感提升只在自有绘制层内做（内高光、发丝线、噪点纹理、阴影层次），不依赖桌面采样；自定义 shader、截屏模糊同样不做。重开条件：微软提供面向临时浮层、首帧即模糊的官方 backdrop，或实测证明新版 Windows 无纯灰过渡。

## 换个产品就可行：常驻窗口的绿灯清单

同样的三个毛病，对固定驻留窗口（设置、文件管理器、聊天、笔记、媒体应用）全都不是问题：

- 首显纯灰零点几秒无人注意，之后常驻，模糊一直在；
- 激活/失活的材质渐变是系统级细腻感（Win11 设置、资源管理器即如此）；
- DComp 的 50MB 对正经应用无所谓，且 GPU 渲染本就是刚需；
- resize 低频，不像启动器候选框每敲一键就伸缩。

微软的材质分工本就如此：Mica（只采样壁纸、近乎静态）给主窗口，Acrylic（实时采样背后内容）给临时浮层——但前提是系统自己的浮层，由 DWM 内部消化过渡时序。第三方浮层蹭同一材质，要自己吃首显与淡入的亏。

以后做常驻窗口应用时可直接复用的结论：

1. 窗口用 `WS_POPUP|WS_CAPTION`（或标准框架）+ `WM_NCCALCSIZE=0` 拿无边框外观与系统圆角/阴影/材质；纯 `WS_POPUP` 拿不到 backdrop。
2. 轻量路线：预乘 DIB + `BitBlt` 直拷重定向表面，零额外内存；不要用 `AlphaBlend`（alpha 被吞 + 二次混合）。
3. 重型路线：D3D11 + DComp，动画与合成最完整，预算约 50MB 闲置。
4. 浓度参数要按「系统材质之上再压多少色」重标定，叠加层 alpha 大概率在 0–0.35 区间。
5. `DwmSetWindowAttribute` 返回 S_OK 不等于真画了，回归测试必须像素断言，不能读回属性判定。
6. 截图判定注意采集口径：gdigrab 与 ddagrab 色值不同，阈值不能跨 API 混用。

## 环境与 caveat

实测环境：Windows 11 26H2 Build 26300.10251（预览版）、3072×1920、200% DPI、Intel Arc 140T + Todesk 虚拟显示器。首显纯色是否与预览版构建/虚拟显示器有关未定论；但内存数据与唤出淡入是 API/驱动层行为，与环境无关，足以支撑放弃决定。带激活的离屏预显未测——它只能修首显，修不了每次唤出的淡入，不影响结论。

## 一句话总结

毛玻璃不是一个参数，是一次跨窗口合成：框架应用（WinUI 一行 `DesktopAcrylicBackdrop`）的复杂被框架吃掉了，裸 Win32 自绘就得自己吃。吃得下，但要先问产品形态配不配——常驻窗口配，高频浮层不配。

---

## 附录：最小可运行骨架（常驻窗口版，GDI 路线）

以下骨架从 spike 工程 `src/main.rs` 的变体戊实测代码抽取简化（去掉实验模式、日志与取样，只留窗口 + DWM 属性 + 预乘 DIB + BitBlt 上屏主干），在原工程中已编译运行验证。适用于常驻窗口；高频浮层请先读正文的放弃理由。

依赖（`Cargo.toml`，只需四个 feature，比 spike 全量少得多）：

```toml
[dependencies]
windows = { version = "0.61.3", features = [
    "Win32_Foundation",
    "Win32_Graphics_Dwm",
    "Win32_Graphics_Gdi",
    "Win32_System_LibraryLoader",
    "Win32_UI_Controls",
    "Win32_UI_HiDpi",
    "Win32_UI_WindowsAndMessaging",
] }
```

```rust
#![windows_subsystem = "windows"]

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering};

use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWA_COLOR_NONE, DWMSBT_TRANSIENTWINDOW, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    EndPaint, GetDC, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, HBITMAP,
    HBRUSH, HDC, HGDIOBJ, PAINTSTRUCT, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics,
    LoadCursorW, PostQuitMessage, RegisterClassExW, ShowWindow, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, HCURSOR, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    WM_DESTROY, WM_ERASEBKGND, WM_NCCALCSIZE, WM_PAINT, WNDCLASSEXW, WS_CAPTION,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

// 帧缓冲登记（单窗口示例用全局；多窗口请改存窗口用户数据）
static DIB_MEMDC: AtomicIsize = AtomicIsize::new(0);
static DIB_W: AtomicI32 = AtomicI32::new(0);
static DIB_H: AtomicI32 = AtomicI32::new(0);

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // 保留 WS_CAPTION 框架身份（拿 backdrop/圆角/阴影），但客户区铺满整窗
        WM_NCCALCSIZE => LRESULT(0),
        // 不擦除：透明区要露出 DWM backdrop，擦了就成不透明板
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mem = DIB_MEMDC.load(Ordering::Relaxed);
            if mem != 0 {
                // BitBlt 直拷预乘 DIB：alpha 被重定向表面原样保留（实测）
                // 不要用 AlphaBlend：alpha 被写成不透明，且逐帧二次混合变暗+重影
                let _ = BitBlt(
                    hdc, 0, 0,
                    DIB_W.load(Ordering::Relaxed),
                    DIB_H.load(Ordering::Relaxed),
                    Some(HDC(mem as *mut c_void)), 0, 0, SRCCOPY,
                );
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => { PostQuitMessage(0); LRESULT(0) }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// 32bpp 预乘 DIB 画布：bits 直接可写，格式 BGRA 预乘
struct DibCanvas { dib: HBITMAP, memdc: HDC, old: HGDIOBJ, bits: *mut u8, w: i32, h: i32 }

impl DibCanvas {
    fn new(w: i32, h: i32) -> Self {
        unsafe {
            let screen = GetDC(None);
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h; // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;
            let mut bits: *mut c_void = ptr::null_mut();
            let dib = CreateDIBSection(Some(screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("CreateDIBSection");
            let _ = ReleaseDC(None, screen);
            let memdc = CreateCompatibleDC(None);
            let old = SelectObject(memdc, HGDIOBJ(dib.0));
            Self { dib, memdc, old, bits: bits as *mut u8, w, h }
        }
    }
    // 写一个预乘像素：RGB 先乘 alpha/255 再存，alpha=0 即全透明（露出 backdrop）
    fn put(&self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h { return; }
        let i = ((y * self.w + x) * 4) as usize;
        let af = a as u32;
        unsafe {
            *self.bits.add(i)     = (b as u32 * af / 255) as u8;
            *self.bits.add(i + 1) = (g as u32 * af / 255) as u8;
            *self.bits.add(i + 2) = (r as u32 * af / 255) as u8;
            *self.bits.add(i + 3) = a;
        }
    }
    fn fill(&self, x0: i32, y0: i32, x1: i32, y1: i32, r: u8, g: u8, b: u8, a: u8) {
        for y in y0..y1 { for x in x0..x1 { self.put(x, y, r, g, b, a); } }
    }
    fn clear(&self) {
        unsafe { ptr::write_bytes(self.bits, 0, (self.w * self.h * 4) as usize); }
    }
    fn publish(&self) {
        DIB_MEMDC.store(self.memdc.0 as isize, Ordering::Relaxed);
        DIB_W.store(self.w, Ordering::Relaxed);
        DIB_H.store(self.h, Ordering::Relaxed);
    }
}

fn dwm_set<T>(hwnd: HWND, attr: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, val: T) {
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd, attr, &val as *const T as *const c_void, size_of::<T>() as u32,
        );
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let scale = GetDpiForSystem() as f64 / 96.0;
        let (w, h) = ((640.0 * scale) as i32, (420.0 * scale) as i32);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w) / 2,
                      (GetSystemMetrics(SM_CYSCREEN) - h) / 2);

        let hinst = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or(HCURSOR::default()),
            hbrBackground: HBRUSH(ptr::null_mut()),
            lpszClassName: w!("FrostedWindow"),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        // 关键样式：WS_POPUP|WS_CAPTION（纯 WS_POPUP 拿不到 backdrop，实测）
        // 不加 WS_EX_LAYERED、不加 WS_EX_NOREDIRECTIONBITMAP（保留重定向表面）
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("FrostedWindow"), w!("frosted"),
            WS_POPUP | WS_CAPTION,
            x, y, w, h, None, None, Some(hinst), None,
        ).expect("CreateWindowExW");

        // DWM 属性顺序：backdrop 在 ExtendFrame 之后
        dwm_set(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32);
        dwm_set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, 0i32); // 跟随主题改 0/1
        dwm_set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);
        dwm_set(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1,
                                cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        // DWMSBT_TRANSIENTWINDOW=Desktop Acrylic；常驻主窗口可换 DWMSBT_MAINWINDOW=Mica
        dwm_set(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW.0);

        // 画一帧：半透明面板（alpha 51）透出模糊，不透明块完全覆盖
        let canvas = DibCanvas::new(w, h);
        canvas.clear();
        canvas.fill(0, 0, w, h, 18, 20, 26, 51);
        canvas.fill(w / 2, h / 2, w / 2 + 200, h / 2 + 80, 240, 160, 20, 255);
        canvas.publish();

        let _ = ShowWindow(hwnd, SW_SHOW);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
```

### 回退清单（上生产前逐项处理）

| 情况 | 行为 | 处理 |
| --- | --- | --- |
| Windows 10 / Win11 < 22621 | 无系统 backdrop 属性 | `DwmSetWindowAttribute` 失败或无效果；内容按不透明绘制（背景 alpha=255），其余不变 |
| 系统透明效果关 / 高对比度 / 省电 | DWM 自动回退纯色 | 不用处理，但内容须保证纯色底上可读；不要改写用户配置 |
| 窗口失活 | backdrop 约 0.3s 淡出为纯灰 | 常驻窗口的正常系统行为；不要试图阻止 |
| 首次显示 | 可能先纯色、激活后才模糊 | 常驻窗口可接受；高频浮层见正文放弃理由 |
| DPI 变化 | 帧缓冲尺寸失效 | 按新 DPI 重建 DIB 并重画；`WM_DPICHANGED` 里处理 |
| resize | 重定向表面 alpha 保留（实测无闪烁） | 重画整帧后 `InvalidateRect + UpdateWindow`；DIB 按最大尺寸预分配可免重建 |
| 深浅主题切换 | backdrop 变体是否跟随未文档化 | 同步改 `DWMWA_USE_IMMERSIVE_DARK_MODE` 并重画内容，实测自家主题 |

### Mica vs Acrylic 选择

| | Mica（`DWMSBT_MAINWINDOW`） | Acrylic（`DWMSBT_TRANSIENTWINDOW`） |
| --- | --- | --- |
| 采样对象 | 桌面壁纸，近乎静态 | 窗口背后全部内容，实时模糊 |
| 适合 | 常驻主窗口（设置、文件管理器） | 临时浮层（菜单、flyout） |
| 观感 | 壁纸色调的素色板，稳 | 真玻璃感，随背景变化 |
| 成本 | 近乎免费 | 持续 GPU 采样，resize 更贵 |
| 可读性 | 背景恒定，对比度可控 | 随背景漂移 |

注：Mica 变体在本 spike 中只测了内存（与 Acrylic 同量级），观感与过渡未单独实测，选用前请自行截图验证。
