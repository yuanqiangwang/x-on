<div align="center">

  <h1 align="center">xon</h1>

  <p align="center">
    <strong>面向中文环境的 Windows 应用启动器 —— 专注拼音搜索，按键即达。</strong>
    <br />
    <em>纯 Rust + Win32 原生实现，轻量、零依赖、深度中文拼音匹配。</em>
  </p>

  <p align="center">
    <a href="https://github.com/yuanqiangwang/x-on/releases"><img src="https://img.shields.io/github/v/release/yuanqiangwang/x-on?style=flat-square&color=3dff9e" alt="Latest Release"></a>
    <a href="https://github.com/yuanqiangwang/x-on/blob/main/LICENSE"><img src="https://img.shields.io/github/license/yuanqiangwang/x-on?style=flat-square&logo=github" alt="License"></a>
    <a href="https://github.com/yuanqiangwang/x-on/stargazers"><img src="https://img.shields.io/github/stars/yuanqiangwang/x-on?style=flat-square&logo=github" alt="Stars"></a>
  </p>

  <p align="center">
    <a href="#亮点">亮点</a> •
    <a href="#匹配引擎">匹配引擎</a> •
    <a href="#快捷键">快捷键</a> •
    <a href="#快速开始">快速开始</a> •
    <a href="#配置">配置</a>
  </p>

  ---
</div>

按下 `Alt + Space` 唤出面板，输入几个字母或拼音，回车即可启动。开始菜单程序、便携应用、系统设置、Store 应用、命令行工具，都在同一个入口里。

> 输入 `jsq` 打开「计算器」，输入 `wx` 打开「微信」。

## 亮点

- **纯原生 Win32 + GDI** —— 无 WebView2、无 Electron/Tauri、无 Node 运行时依赖，编译产物为单个独立 exe（约 2.7 MB）。
- **极低开销** —— 唤出即见、输入即出；隐藏闲置 CPU 为 0，纯显隐后闲置私有内存约 8 MB。
- **拼音优先** —— 全拼、首字母、词首字母三路并行；打对汉字时抑制同音词。
- **英文直达** —— 本地化条目自动补英文别名，`control panel`、`calc`、`devmgmt.msc` 均可命中。
- **原生集成** —— 右键提权、打开所在位置，失焦自动隐藏，单实例唤出，多显示器与高 DPI 自适应。
- **五类数据源** —— 开始菜单快捷方式、便携应用、系统功能、Store/UWP 应用、PATH 命令，均可独立开关。
- **主题与配色** —— 跟随系统深浅色实时切换；内置 5 套配色预设，上下移动实时预览、回车写盘，全部配色令牌可逐项覆盖。

## 匹配引擎

对显示名与系统别名统一评分，常用路径优先、个人习惯破平：

```
1  精确匹配     cmd     → cmd
2  前缀匹配     post    → Postman
3  全拼前缀     dingding → 钉钉
4  词首缩写     gc      → Google Chrome
5  拼音首字母   dd      → 钉钉
6  子串包含     panel   → 控制面板
7  模糊子序列   vscode  → Visual Studio Code
```

任何使用记录都不会把精确命中或名称前缀挤下去。模糊子序列只在查询足够具体时生效（至少 3 个字符且覆盖目标名称的 1/3 以上），短查询不会满屏碎片。

## 快捷键

| 快捷键 | 动作 |
| --- | --- |
| **`Alt + Space`** | 唤出启动器（默认，可配置） |
| **`↑` / `↓`** | 切换结果 |
| **`Enter`** | 启动选中项 |
| **`Ctrl + Enter`** | 以管理员身份运行 |
| **`Alt + 1..9, 0`** | 直接启动第 1 至第 10 项结果 |
| **`Esc`** | 关闭右键菜单 / 取消合成 / 收起二级指令 / 隐藏窗口 |
| **`Ctrl + Q`** | 退出启动器 |

## 快速开始

仅需安装 **Rust stable 工具链（MSVC）** 与 Windows SDK（Windows 10/11 默认自带 Visual Studio Build Tools），**无需 Node.js / pnpm**。构建脚本会将应用图标与 Common Controls v6 / PerMonitorV2 manifest 直接嵌入 exe。

```bash
git clone https://github.com/yuanqiangwang/x-on.git
cd x-on

cargo run --release      # 编译并直接运行（默认读取 %APPDATA%\com.xon.launcher\）
cargo build --release    # 发布构建，生成单文件 target/release/xon.exe
```

### 测试与性能基准

```bash
cargo test --workspace          # 运行全部单元测试（core 匹配/索引/配置 + 原生交互编辑）

# 黑盒性能基准（需先 cargo build --release，PowerShell 7+）：
pwsh -File benchmarks/bench.ps1 -ExePath target/release/xon.exe
```

基准协议说明见 [benchmarks/README.md](benchmarks/README.md)。

<!-- benchmarks:start -->

| Metric | xon 0.10.0 |
| --- | --- |
| Hotkey -> window visible (p50) | 10.5 ms |
| Hotkey -> window visible (p95) | 17.3 ms |
| Keystroke -> results (p50) | 6.5 ms |
| Keystroke -> results (p95) | 29.7 ms |
| Cold start -> usable | n/a |
| Memory, idle (private) | 8.7 MB |
| Memory, idle (working set) | 30.3 MB |
| CPU while idle | 0.00 % |
| Executable size | 2.74 MB |

> 上表为黑盒脚本外部轮询口径（含 PowerShell 轮询循环开销与系统调度，偏保守）；基准在搜索加载图标后隐藏采样，隐藏闲置私有内存为 8.7 MB。

<!-- benchmarks:end -->

## 项目结构

- `src-native/` —— 纯 Win32 窗口过程、GDI 双缓冲绘制、TSF/IME 中文输入支持、系统菜单与托盘。
- `core/` —— 独立的 `xon-core` 库 crate：拼音匹配与评分、frecency、索引构建、配置读写、主题令牌与图标缓存，不依赖窗口/UI 壳。
- `assets/` —— 应用图标与嵌入的 Windows manifest。
- `tools/` —— 可选的开发辅助脚本（如拼音字典生成器 `gen_pinyin_dict.mjs`；字典已预生成到 `core/src/pinyin_dict.bin`，日常构建不需要它）。

## 配置

配置文件位于 `%APPDATA%\com.xon.launcher\settings.json`（支持 JSONC 注释）：

- `font`、`resultRows`、`sources`、`theme`、`colors`、`autostart` 修改保存后**即时热生效**（`sources` 变化自动重建索引）。
- `accelerator` 修改后需**重启**生效。

```jsonc
{
  "accelerator": "Alt+Space",  // 全局快捷键
  "autostart": true,           // 开机自启
  "font": "Microsoft YaHei",   // 界面字体
  "resultRows": 6,             // 最大结果行数
  "sources": {                 // 数据源开关，默认只开开始菜单快捷方式
    "startMenu": true,         // 开始菜单快捷方式
    "portable": false,         // 便携应用（apps.json）
    "system": false,           // 系统功能（ms-settings 等）
    "store": false,            // Microsoft Store / UWP 应用
    "path": false              // PATH 命令（管理工具与英文别名）
  },
  "theme": "auto",             // auto / light / dark
  "colors": { "accent": "#ff7a45" }
}
```

内置 `/theme` 指令可切换主题与配色预设（深海蓝、琥珀、赛博紫、纸墨、石墨），选中即预览，回车即生效；预设与手写配色可随时用「默认配色」清空。可用配色令牌以 `core/src/theme.rs` 为准。

便携应用清单位于同目录 `apps.json`，通过托盘菜单「添加便携应用…」维护。

## 友链

- [LINUX DO](https://linux.do) — 本项目在 LINUX DO 社区发布与交流

## 许可

本项目基于 [MIT License](LICENSE) 开源。
