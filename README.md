<div align="center">

  <!-- Logo -->
  <a href="https://github.com/yuanqiangwang/x-on">
    <img src="https://raw.githubusercontent.com/yuanqiangwang/x-on/main/docs/assets/logo.png" alt="xon Logo" width="100" height="100" onError="this.style.display='none'">
  </a>

  <h1 align="center">xon</h1>

  <p align="center">
    <strong>面向中文环境的 Windows 应用启动器 —— 专注拼音搜索，按键即达。</strong>
    <br />
    <em>基于 Tauri v2 与原生 TypeScript 构建：轻量、零延迟自适应窗口、深度中文拼音匹配。</em>
  </p>

  <!-- Badges -->
  <p align="center">
    <a href="https://github.com/yuanqiangwang/x-on/releases"><img src="https://img.shields.io/github/v/release/yuanqiangwang/x-on?style=flat-square&color=3dff9e" alt="Latest Release"></a>
    <a href="https://github.com/yuanqiangwang/x-on/blob/main/LICENSE"><img src="https://img.shields.io/github/license/yuanqiangwang/x-on?style=flat-square&color=green" alt="License"></a>
    <a href="https://github.com/yuanqiangwang/x-on/stargazers"><img src="https://img.shields.io/github/stars/yuanqiangwang/x-on?style=flat-square&logo=github" alt="Stars"></a>
  </p>

  <p align="center">
    <a href="#核心特性">核心特性</a> •
    <a href="#中文优先">中文优先</a> •
    <a href="#性能">性能</a> •
    <a href="#匹配引擎">匹配引擎</a> •
    <a href="#快速开始">快速开始</a> •
    <a href="#快捷键">快捷键</a>
  </p>

  ---
</div>

## xon 是什么

xon 是一款为中文 Windows 环境设计的极速应用启动器。

按下 `Alt + Space` 唤出面板，输入几个字母或拼音，回车即可启动 —— 开始菜单程序、便携应用、系统设置、命令行工具，都在同一个入口里。

它的目标只有一个：**把「打开一个程序」这件事做到最快**。为此它没有扩展系统、没有账号、没有联网，也不依赖任何前端框架。

> *输入 `jsq` 就能打开「计算器」，输入 `wx` 就能打开「微信」。*

## 中文优先

这是 xon 最根本的设计前提。

以英文环境为第一目标的启动器，对中文应用的匹配基本停留在**字面子串**层面，中文用户的真实输入习惯被系统性地忽略了。xon 针对中文环境重新设计了整套匹配逻辑：

- **拼音输入直达应用。** 「微信」可用 `wx`、`weixin` 命中；「钉钉」可用 `dd`、`dingding` 命中。搜索框里不需要先想清楚应用的中文全名。
- **全拼、首字母、词首字母三路并行。** 分别覆盖 `googlechrome`、`gc`、`g-chrome` 这类不同习惯的输入。
- **同音词抑制。** 输入具体汉字时（如「钉钉」），同名拼音的无关候选（如「丁丁」）会被抑制，不再污染结果列表。
- **本地化名称补英文别名。** Windows 的中文条目只有中文显示名（如「控制面板」），xon 会自动补上英文别名，`control panel`、`calc`、`devmgmt.msc` 均可用英文命中。
- **系统功能与 PATH 命令一并纳入。** 「此电脑」「回收站」等 shell 项，以及 37 条系统命令（设备管理器、磁盘管理、远程桌面等）都在索引内，多数并非开始菜单直接提供。

一句话：**面向中文环境、并以此为前提做设计**，而不是给英文交互加一层中文翻译。

## 核心特性

- **中文拼音搜索** —— 自定义多级匹配，支持汉字、全拼、首字母、词首字母与别名。
- **同音抑制** —— 输入确切汉字时优先字面命中，剔除无关拼音候选。
- **自适应窗口** —— 按结果行数逐像素调整高度，无边框、无多余装饰。
- **批量图标提取与降级** —— 通过 IPC 批量并行提取应用图标并自动重试；系统项降级为主题化 emoji，避免单调的白色文档图标。
- **原生 Windows 集成** —— 右键「以管理员身份运行」「打开文件所在的位置」，失焦自动隐藏，单实例唤出。
- **主题与配色可配** —— 默认跟随 Windows 的浅色/深色实时切换（终端绿 / 纸白两套）；可固定一端，也可直接覆盖全部 17 个配色令牌，各项独立、不做推导。
- **精简技术栈** —— Tauri v2 后端 + 手写 DOM/TypeScript 前端，不引 React/Vue、不引组件库。样式走 Tailwind CSS v4，但只取它的原子类与"令牌投影"（`@theme inline` 单向映射现有设计令牌，不持有任何颜色值）；组件配方移植 shadcn/ui 的**视觉层**。其**行为层**依赖 Radix + React，Portal 与焦点陷阱会和本应用"失焦即隐藏"的窗口语义硬冲突，故不引入。

## 性能

以下数据由 `pnpm bench` 生成。该脚本完全从外部驱动 xon —— 注入合成按键并轮询 Win32 窗口，应用内部无任何埋点，因此结果可复现、不依赖应用自身的度量。各指标的边界见 [`benchmarks/README.md`](benchmarks/README.md)。

_测量于 2026-09-17，Windows 11 家庭版（Intel Core Ultra 7 255H，32 GB），release 构建 `0.7.1`，经由其注册的全局热键唤起。黑盒测量：合成按键 → Win32 窗口轮询，p50/p95 分别取 25 与 15 次样本。完整环境与原始样本见 `benchmarks/results/latest.md`。_

> 本次迁移前后同机同会话各测一次，下表是三次复跑中最干净的一次（397 个进程）。**按键这一项对机器负载很敏感** —— 前两轮因环境较忙呈双峰分布（约 64.5 ms 与约 80 ms 各半），第三轮恢复单峰；另有一组 30 次顺序采样 30/30 落在快档（中位数 64.5 ms）。**单轮跑出的 p95 不可信，样本呈双峰就重跑。** 前后对照与这次排查的细节见 [`benchmarks/README.md`](benchmarks/README.md)。

<!-- benchmarks:start -->

| 指标 | xon 0.7.1 |
| --- | --- |
| 热键 → 窗口可见（p50） | 4.2 ms |
| 热键 → 窗口可见（p95） | 7.0 ms |
| 按键 → 结果呈现（p50） | 64.3 ms |
| 按键 → 结果呈现（p95） | 65.7 ms |
| 冷启动 → 可用 | n/a |
| 内存，闲置（私有） | 254.8 MB |
| 内存，闲置（工作集） | 505.3 MB |
| 闲置 CPU 占用 | 0.00 % |
| 安装包体积 | 1.47 MB |

<!-- benchmarks:end -->

两项预算分开计量，因为它们是两个不同的问题：**热键 → 可见**（面板出现的速度）与**按键 → 结果**（输入时用户实际感受到的延迟，包含输入防抖、列表重建与图标回传，通常慢数倍）。

在约 64 ms 的按键延迟中，约 40 ms 来自 `src/main.ts` 中有意设置的输入防抖；真正的过滤 + 渲染 + 自适应调整约为 24 ms。该防抖是可调参数而非下限 —— 它的作用是让快速连续输入只触发一次渲染，而不是每次按键都渲染。


## 匹配引擎

xon 采用定制的 7 级评分算法，对显示名与系统别名在一次遍历中同时评分：

```
第 1 级：名称精确匹配          （如 "cmd" -> "cmd"）
第 2 级：名称前缀匹配          （如 "post" -> "Postman"）
第 3 级：全拼前缀匹配          （如 "dingding" -> "钉钉"）
第 4 级：词首字母匹配          （如 "gc" -> "Google Chrome"）
第 5 级：拼音首字母匹配        （如 "dd" -> "钉钉"）
第 6 级：子串 / 全名包含       （如 "panel" -> "控制面板"）
第 7 级：模糊子序列匹配        （如 "vsc" -> "Visual Studio Code"）
```

同一级内先比匹配覆盖长度，再按使用频次（frecency）排序；第 4/5 级同属缩写匹配，由频次裁决（例如常用「钉钉」可以排在同样命中 `dd` 的 Docker Desktop 之前）。任何使用记录都不会把精确命中或名称前缀挤下去。

匹配策略全部集中在 `src/matcher.ts` 这一「深模块」中：对外仅暴露 `index()` 与 `search()`，评分逻辑可独立、确定性地进行单元测试。

## 快捷键

| 快捷键 | 动作 | 说明 |
| --- | --- | --- |
| **`Alt + Space`** | **唤出启动器** | 将 xon 带到前台（默认全局快捷键，可配置） |
| **`↑` / `↓`** | **切换结果** | 在候选中上下移动 |
| **`Enter`** | **启动选中项** | 执行目标应用或系统 URI |
| **`Ctrl + Enter`** | **以管理员身份运行** | 提权启动选中的应用 |
| **`Alt + 1..9, 0`** | **快速启动** | 直接启动第 1 至第 10 项结果 |
| **`Esc`** | **关闭 / 隐藏** | 关闭右键菜单或隐藏启动器窗口 |

## 快速开始

### 环境要求

* [Node.js](https://nodejs.org/)（v18+）
* [Rust](https://www.rust-lang.org/)（Tauri v2 所需）
* WebView2 运行时（Windows 10/11 已预装）

### 安装与开发

```bash
# 1. 克隆仓库
git clone https://github.com/yuanqiangwang/x-on.git
cd x-on

# 2. 安装前端依赖
pnpm install

# 3. 以开发模式运行
pnpm tauri dev
```

### 构建发布版

```bash
pnpm tauri build
```

构建产物位于 `src-tauri/target/release/`，同时生成 NSIS 安装包。

## 配置

配置文件位于 `%APPDATA%\com.xon.launcher\settings.json`，支持随时修改 `font`、`resultRows`、`theme` 与 `colors` 而无需重启：

```jsonc
{
  "accelerator": "Alt+Space",  // 全局快捷键，仅启动时读取，修改后需重启
  "autostart": true,           // 开机自启
  "font": "JetBrains Mono NF", // 界面字体
  "resultRows": 6,             // 最大结果行数
  "theme": "auto",             // 主题：auto = 跟随 Windows 浅色/深色，或固定 light / dark
  "colors": {                  // 自定义配色：17 个令牌全部可覆盖，各项独立
    "accent": "#ff7a45"        // 只改这一项；accent-dim 等不会自动跟着变
  }
}
```

`colors` 可覆盖全部 **17 个配色令牌**。每一项互相独立 —— 改 `accent` 不会连带改 `accent-dim` / `accent-row` / `border-raised`，想要整套配色就逐项给。取值是任意 CSS 颜色（`#hex`、`rgb()`、`hsl()`、命名色都可以），覆盖值对浅色/深色两套主题同时生效。

| 令牌 | 用途 | 深色默认 | 浅色默认 |
| --- | --- | --- | --- |
| `bg` | 窗口底色 | `#05060a` | `#f2f5f1` |
| `bg-raised` | 浮起层（右键菜单） | `#0a0d12` | `#ffffff` |
| `text` | 正文 | `#a7bdae` | `#3a4b40` |
| `text-head` | 结果名 | `#e6f2ea` | `#14201a` |
| `muted` | 元信息 / 序号 / 底栏 | `#6d8075` | `#5b6b60` |
| `accent` | 强调色（输入行 / 选中行 / 序号） | `#3dff9e` | `#056a3b` |
| `accent-dim` | 选中行描边 | `rgba(61, 255, 158, .35)` | `rgba(5, 106, 59, .35)` |
| `accent-faint` | 右键项悬停底 | `rgba(61, 255, 158, .1)` | `rgba(5, 106, 59, .1)` |
| `accent-row` | 选中行底 | `rgba(61, 255, 158, .14)` | `rgba(5, 106, 59, .14)` |
| `accent-zero` | 搜索行渐隐线终点 | `rgba(61, 255, 158, 0)` | `rgba(5, 106, 59, 0)` |
| `border-raised` | 浮层描边 | `rgba(61, 255, 158, .18)` | `rgba(5, 106, 59, .18)` |
| `hover` | 候选行悬停底 | `rgba(167, 189, 174, .06)` | `rgba(58, 75, 64, .06)` |
| `border` | 分隔线 / 头像描边 | `rgba(167, 189, 174, .14)` | `rgba(58, 75, 64, .14)` |
| `sub-on-accent` | 选中行上的次级文字 | `#819589` | `#4f6055` |
| `glow-color` | 选中名辉光色 | `rgba(61, 255, 158, .35)` | `transparent` |
| `shadow-1` | 浮层紧实阴影 | `rgba(0, 0, 0, .5)` | `rgba(20, 32, 26, .16)` |
| `shadow-2` | 浮层扩散阴影 | `rgba(0, 0, 0, .45)` | `rgba(20, 32, 26, .14)` |

> 换一个强调色通常要一起改 `accent`、`accent-dim`、`accent-faint`、`accent-row`、`accent-zero`、`border-raised`、`glow-color` 这 7 项。`accent-zero` 建议取与 `accent-dim` 同一色相的全透明值，否则搜索行渐隐线中途会偏色。

> 覆盖值对两套主题同时生效（`theme: auto` 下切到另一端也会沿用）。想为一端定制整套配色时，请把 `theme` 固定为 `light` 或 `dark`。

> 配色请自行保证对比度：输入行与选中行是仅有的两处满强度强调色，用浅色强调色配浅色底会让它们直接读不出来。

### 内置配色预设

在启动器输入 `/theme`，二级选项里除 `auto` / `light` / `dark` 外，还有 5 套完整配色和「默认配色」。选中预设会**一次性**把 `theme` 固定到对应深浅端，并把 17 个 `colors` 全部写进 `settings.json` —— 之后仍可继续手动微调。输入 `/theme o` 或 `/theme 深` 可以按 slug / 中文名前缀筛选。

| 预设 | 类型 | 强调色 |
| --- | --- | --- |
| 深海蓝 | 深色 | `#4cc9f0` |
| 琥珀 | 深色 | `#ffb454` |
| 赛博紫 | 深色 | `#c77dff` |
| 纸墨 | 浅色 | `#a8362a` |
| 石墨 | 深色 | `#e8e8e8` |

「默认配色」会清空 `colors`，回到当前主题的内置值。

便携应用清单独立存放于同目录下的 `apps.json`，可通过托盘菜单「添加便携应用」维护。

## 许可

本项目基于 [MIT License](LICENSE) 开源。

## 相关文档

- [`CONTEXT.md`](CONTEXT.md) —— 领域词汇表（扫描根、便携应用、AppInfo、去重、唤出等）。
- [`docs/adr/0001-opaque-window-with-dom-glass.md`](docs/adr/0001-opaque-window-with-dom-glass.md) —— 窗口为何不透明，以及 Windows 毛玻璃的取舍。
- [`docs/roadmap.md`](docs/roadmap.md) —— 路线图与明确的「不做」清单。
- [`benchmarks/README.md`](benchmarks/README.md) —— 性能测量协议与指标解读。
