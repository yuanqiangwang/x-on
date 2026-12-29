<div align="center">

  <h1 align="center">xon</h1>

  <p align="center">
    <strong>面向中文环境的 Windows 应用启动器 —— 专注拼音搜索，按键即达。</strong>
    <br />
    <em>纯 Rust + Win32 API 原生实现 · 零 WebView / 零 Node 运行时 · 深度中文拼音匹配</em>
  </p>

  <p align="center">
    <a href="https://github.com/yuanqiangwang/x-on/releases"><img src="https://img.shields.io/github/v/release/yuanqiangwang/x-on?style=flat-square&color=3dff9e" alt="Latest Release"></a>
    <a href="https://github.com/yuanqiangwang/x-on/blob/main/LICENSE"><img src="https://img.shields.io/github/license/yuanqiangwang/x-on?style=flat-square&logo=github" alt="License"></a>
    <a href="https://github.com/yuanqiangwang/x-on/stargazers"><img src="https://img.shields.io/github/stars/yuanqiangwang/x-on?style=flat-square&logo=github" alt="Stars"></a>
  </p>

  <p align="center">
    <a href="#亮点">亮点</a> •
    <a href="#匹配引擎">匹配引擎</a> •
    <a href="#快捷键与交互">快捷键与交互</a> •
    <a href="#快速开始">快速开始</a> •
    <a href="#性能基准">性能基准</a> •
    <a href="#配置">配置</a>
  </p>

  ---
</div>

按下 `Alt + Space` 唤出面板，输入几个字母或拼音，回车即可启动。开始菜单程序、便携应用、系统设置、Store 应用、命令行工具，都在同一个入口里。

> 输入 `jsq` 打开「计算器」，输入 `wx` 打开「微信」。

## 亮点

- **纯原生单文件** —— 直接基于 `windows` crate 调用 Win32 API，无 WebView2、无 Tauri/Electron、无 Node 依赖；发布产物是约 **2.74 MB** 的单个 `xon.exe`。
- **极低开销** —— 隐藏闲置 CPU 为 `0%`；纯显隐及搜索后隐藏的闲置私有内存均稳定在 **10 MB 以内**（预乘 alpha DIB 整帧经 `UpdateLayeredWindow` 上屏，DirectWrite Natural 灰阶文字）。
- **拼音优先** —— 全拼、首字母、词首缩写多路并行；精确命中优先，输入汉字时抑制同音干扰，模糊子序列设门槛防刷屏。
- **英文直达** —— 本地化条目自动补英文别名，`control panel`、`calc`、`devmgmt.msc` 均可命中。
- **完整中文输入法（TSF）** —— 支持小狼毫等纯 TSF 输入法：拼音合成串与下划线内联绘制在输入框内、光标移动与选区、上屏不丢字、候选窗位置由输入法结合真实光标位置原生定位、合成中 `Esc` 只取消合成不关闭窗口。
- **五类数据源** —— 开始菜单快捷方式、便携应用、系统功能、Store/UWP 应用、PATH 命令，均可独立开关；图标按显示器物理像素精确提取，高 DPI 下 1:1 清晰显示。
- **原生集成** —— 全局热键可配、单实例二次唤起、失焦自动隐藏、多显示器与不同缩放比例（PerMonitorV2）适配；跟随主题配色的自绘右键菜单、系统托盘菜单、开机自启。
- **主题、配色与材质** —— 跟随系统深浅色实时切换；内置 5 套配色预设，`/theme` 中上下移动实时预览、回车写盘（保留原配置注释），全部配色令牌可逐项覆盖。主窗口材质可选不透明（默认）或半透明微透（`acrylic`，浓度可调；无背景模糊，不是真毛玻璃），环境不支持时自动回退不透明。

## 匹配引擎

对显示名与系统别名统一评分，常用路径优先、个人习惯破平：

```
1  精确匹配     cmd      → cmd
2  前缀匹配     post     → Postman
3  全拼前缀     dingding → 钉钉
4  词首缩写     gc       → Google Chrome
5  拼音首字母   dd       → 钉钉
6  子串包含     panel    → 控制面板
7  模糊子序列   vscode   → Visual Studio Code
```

使用记录（frecency）只影响同档内的排序，不会把精确命中或名称前缀挤下去。模糊子序列只在查询足够具体时生效（至少 3 个字符且覆盖目标名称的 1/3 以上），短查询不会满屏碎片。

## 快捷键与交互

| 快捷键 / 操作 | 动作 |
| --- | --- |
| **`Alt + Space`** | 唤出 / 隐藏启动器（默认，可在配置中修改） |
| **`↑` / `↓`** | 在结果列表中切换选中项（循环） |
| **`Enter`** | 启动选中项 |
| **`Ctrl + Enter` / `Ctrl + Shift + Enter`** | 以管理员身份运行 |
| **`Alt + 1..9, 0`** | 直接启动第 1 至第 10 项结果（支持主键盘与小键盘数字） |
| **`Esc`** | 取消输入法合成 / 关闭右键菜单；否则依次：退出二级指令 → 收起浏览列表 → 清空 `/` 指令输入 → 隐藏窗口 |
| **`Ctrl + Q`** | 退出启动器（含托盘进程） |
| **`Ctrl + A` / `C` / `X` / `V`** | 输入框全选 / 复制 / 剪切 / 粘贴 |
| **`←` / `→` / `Home` / `End`**（按住 `Shift`） | 移动光标 / 选中对应区间文本 |
| **鼠标左键单击结果行** | 直接启动该项（按住拖动为移动光标或框选文本） |
| **鼠标右键 / 上下文菜单键** | 自绘右键菜单：以管理员身份运行、打开文件所在的位置 |

输入 `/` 可直接使用内置指令：

- **`/theme`** —— 主题、配色预设（深海蓝、琥珀、赛博紫、纸墨、石墨，以及「默认配色」）与窗口材质（末尾两行「材质 · 不透明 / 材质 · Acrylic」）：移动选中实时预览，回车写入配置；选中 Acrylic 行时用 `←`/`→` 调浓度（实时预览不写盘，移开恢复，回车提交）。
- **`/light` / `/dark` / `/auto`** —— 立即切换浅色 / 深色 / 跟随 Windows。
- **`/config`** —— 直接用默认编辑器打开 `settings.json`。

托盘图标菜单提供：添加便携应用…、移除便携应用（子菜单）、打开配置文件…、重扫索引、清空使用记录、清除图标缓存、关于 xon、退出。

开机自启通过配置项 `autostart` 开关（也可用 `/config` 打开修改，立即生效），写入注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\xon`（值指向当前 `xon.exe --autostart`）。每次启动程序时还会按当前 exe 实际路径自动对账一次该路径（移动或重新编译产物后自启不会指向旧路径）；若你在 Windows 任务管理器的「启动应用」里禁用了 xon，启动对账会保留该禁用状态，只有重新开关配置项才会恢复启用。

## 快速开始

仅需 **Rust stable 工具链（MSVC 目标）** 与 Visual Studio Build Tools（含 Windows 10/11 SDK），**不需要 Node.js / pnpm**。`build.rs` 会自动把应用图标与 Common Controls v6 / PerMonitorV2 manifest 嵌入 exe。

```bash
git clone https://github.com/yuanqiangwang/x-on.git
cd x-on

cargo build --release    # 发布构建，生成单文件 target/release/xon.exe
cargo run --release      # 编译并直接运行（默认读取 %APPDATA%\com.xon.launcher\）
```

首次运行会自动在 `%APPDATA%\com.xon.launcher\` 生成 `settings.json`。该目录下的 `settings.json`、`apps.json`、`usage.json`、`icon-cache.json` 磁盘格式保持原有规范，历史版本数据可直接沿用。

### 单元测试

```bash
cargo test --workspace   # xon-core 匹配/索引/配置/图标缓存测试 + 原生输入框编辑测试
```

## 性能基准

黑盒基准脚本通过模拟全局热键与按键、外部轮询窗口状态来测量（PowerShell 7+）：

```powershell
cargo build --release
pwsh -File benchmarks/bench.ps1 -ExePath target/release/xon.exe -ColdStart -UpdateReadme
# 若本机已有实例占用了默认 Alt+Space，可改用 Alt+F12 跑基准：
pwsh -File benchmarks/bench.ps1 -ExePath target/release/xon.exe -HotkeyKey F12
```

基准协议细节见 [benchmarks/README.md](benchmarks/README.md)。

<!-- benchmarks:start -->

| Metric | xon 0.10.0 |
| --- | --- |
| Hotkey -> window visible (p50) | 7.6 ms |
| Hotkey -> window visible (p95) | 11.2 ms |
| Keystroke -> results (p50) | 4.8 ms |
| Keystroke -> results (p95) | 6.9 ms |
| Cold start -> usable | 146.5 ms |
| Memory, idle (private) | 9.1 MB |
| Memory, idle (working set) | 32.5 MB |
| CPU while idle | 0.00 % |
| Executable size | 2.74 MB |

<!-- benchmarks:end -->

> **测试环境**：Windows 11（Intel Core Ultra 7 255H，31 GB 内存，200% DPI），使用默认 `Alt+Space` 热键与真实用户配置副本。
> **口径说明**：热键与按键延迟为脚本外部轮询口径（含轮询循环开销，比进程内埋点保守）；按键测试前将窗口线程切到英文键盘布局，避免中文输入法候选窗弹出耗时混入搜索过滤延迟；内存为搜索并加载图标后隐藏的采样结果（纯显隐场景闲置私有内存更低，约 7.9 MB）。

## 项目结构

- `src-native/` —— Win32 程序入口与窗口过程（`main.rs`）、预乘 alpha DIB 渲染器（`render.rs`，整帧经 `UpdateLayeredWindow` 上屏，文字经 `text.rs` 的 DirectWrite 位图目标绘制）、窗口材质与环境回退检测（`material.rs`）、单行文本编辑缓冲（`edit.rs`）、自绘右键菜单（`menu.rs`）、系统托盘与原生菜单（`tray.rs`）、彩色 emoji 预渲染位图（`emoji_assets.rs`）。窗口与材质决策见 [ADR 0003](docs/adr/0003-native-window-and-material.md)。
- `core/` —— 独立的 `xon-core` 库 crate：拼音匹配与评分、frecency、五源索引构建、配置读写（保留注释）、配色令牌与 `/` 指令解析、图标提取与缓存，不依赖窗口壳。
- `assets/` —— 应用图标（`icon.ico`）与嵌入的 Windows manifest（`xon.manifest`）。
- `benchmarks/` —— 黑盒基准脚本（`bench.ps1`）与最新测试结果（`results/latest.md`）。
- `tools/` —— 可选的开发辅助脚本（如拼音字典生成器 `gen_pinyin_dict.mjs`；字典已预生成到 `core/src/pinyin_dict.bin`，日常构建不需要 Node）。

## 配置

配置文件位于 `%APPDATA%\com.xon.launcher\settings.json`（支持 JSONC 注释）：

- `font`、`resultRows`、`sources`、`theme`、`material`、`acrylic_opacity`、`colors`、`autostart` 修改保存后**即时热生效**（`sources` 变化自动后台重建索引）。
- `accelerator` 修改后需**重启生效**。

```jsonc
{
  // 支持 Alt / Ctrl / Shift / Win 修饰键 + Space、Enter、Esc、方向键、Home/End、F1-F24 或字母数字
  "accelerator": "Alt+Space",
  "autostart": false,          // 开机自启（默认关闭，改后立即同步注册表 Run 项；每次启动自动对账 exe 路径）
  "font": "",                  // 界面字体，留空默认使用 Microsoft YaHei
  "resultRows": 6,             // 最大结果行数（默认 6）
  "sources": {                 // 数据源开关，默认只开开始菜单快捷方式
    "startMenu": true,         // 开始菜单快捷方式
    "portable": false,         // 便携应用（apps.json）
    "system": false,           // 系统功能（ms-settings 等，含英文别名）
    "store": false,            // Microsoft Store / UWP 应用
    "path": false              // PATH 命令（管理工具与英文别名）
  },
  "theme": "auto",             // auto / light / dark
  "material": "opaque",        // opaque 不透明（默认）/ acrylic 半透明微透（仅主窗口，无背景模糊）
  // "acrylic_opacity": 0.95,  // 可选，0.60–0.95；缺省自动（深色 0.80 / 浅色 0.85），非法值回退自动并保留原值
  "colors": {                  // 配色令牌覆盖，留空按主题预设取值
    "accent": "#ff7a45"
  }
}
```

可用配色令牌键名见 `core/src/theme.rs`；使用 `/theme` 写入预设后会自动填好全部令牌，选择「默认配色」可一键清空自定义颜色。

便携应用清单位于同目录 `apps.json`，结构为 `{"apps": [{"path": "D:\\tools\\app.exe", "name": "可选名称"}]}`；也可通过托盘菜单「添加便携应用…」直接选择 exe 添加。

## 友链

- [LINUX DO](https://linux.do) — 本项目在 LINUX DO 社区发布与交流

## 许可

本项目基于 [MIT License](LICENSE) 开源。
