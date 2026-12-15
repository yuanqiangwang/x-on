<div align="center">

  <a href="https://github.com/yuanqiangwang/x-on">
    <img src="https://raw.githubusercontent.com/yuanqiangwang/x-on/main/docs/assets/logo.png" alt="xon Logo" width="100" height="100" onError="this.style.display='none'">
  </a>

  <h1 align="center"><span style="color:#3b82f6">x</span><span style="color:#ef4444">on</span></h1>

  <p align="center">
    <strong>面向中文环境的 Windows 应用启动器 —— 专注拼音搜索，按键即达。</strong>
    <br />
    <em>Tauri v2 + 原生 TypeScript：轻量、零延迟、深度中文拼音匹配。</em>
  </p>

  <p align="center">
    <a href="https://github.com/yuanqiangwang/x-on/releases"><img src="https://img.shields.io/github/v/release/yuanqiangwang/x-on?style=flat-square&color=3dff9e" alt="Latest Release"></a>
    <a href="https://github.com/yuanqiangwang/x-on/blob/main/LICENSE"><img src="https://img.shields.io/github/license/yuanqiangwang/x-on?style=flat-square&color=green" alt="License"></a>
    <a href="https://github.com/yuanqiangwang/x-on/stargazers"><img src="https://img.shields.io/github/stars/yuanqiangwang/x-on?style=flat-square&logo=github" alt="Stars"></a>
  </p>

  <p align="center">
    <a href="#亮点">亮点</a> •
    <a href="#性能">性能</a> •
    <a href="#匹配引擎">匹配引擎</a> •
    <a href="#快捷键">快捷键</a> •
    <a href="#快速开始">快速开始</a> •
    <a href="#配置">配置</a>
  </p>

  ---
</div>

按下 `Alt + Space` 唤出面板，输入几个字母或拼音，回车即可启动。开始菜单程序、便携应用、系统设置、命令行工具，都在同一个入口里。

> 输入 `jsq` 打开「计算器」，输入 `wx` 打开「微信」。

## 亮点

- **中文优先的拼音搜索** —— 全拼、首字母、词首字母三路并行：`weixin` / `wx` / 微信都能命中「微信」；输入确切汉字时抑制同音词（「钉钉」不会带出「丁丁」）。
- **英文也能直达** —— 本地化条目自动补英文别名，`control panel`、`calc`、`devmgmt.msc` 均可命中；系统 shell 项与 37 条常用系统命令一并收录。
- **极速** —— 热键唤出 4.2 ms，按键到结果 64.3 ms（其中约 40 ms 是有意设置的输入防抖）；闲置 CPU 0.00%，安装包 1.47 MB。
- **原生 Windows 集成** —— 右键「以管理员身份运行」「打开文件所在的位置」，失焦自动隐藏，单实例唤出，批量并行提取图标。
- **主题与配色可配** —— 默认跟随 Windows 浅色/深色实时切换（终端绿 / 纸白）；内置 5 套配色预设，悬停即实时预览；17 个配色令牌可逐项覆盖。
- **精简技术栈** —— Tauri v2 后端 + 手写 DOM/TypeScript 前端，不引 React/Vue/组件库。样式只用 Tailwind CSS v4 的原子类与令牌投影；组件视觉移植 shadcn/ui，行为层因 Portal/焦点陷阱与「失焦即隐藏」冲突而不引入。

## 性能

以下数据由 `pnpm bench` 从外部黑盒测量生成（注入合成按键 + Win32 窗口轮询，应用内无埋点），指标边界见 [`benchmarks/README.md`](benchmarks/README.md)。

_测量于 2026-09-17，Windows 11 家庭版（Intel Core Ultra 7 255H，32 GB），release 构建 `0.7.1`，经由全局热键唤起。p50/p95 分别取 25 与 15 次样本。完整环境与原始样本见 `benchmarks/results/latest.md`。_

> 按键延迟对机器负载敏感：样本呈双峰（约 64.5 ms 与约 80 ms）时应重跑单轮。本次迁移前后的对照与排查细节见 [`benchmarks/README.md`](benchmarks/README.md)。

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

两项预算分开计量：**热键 → 可见**（面板出现速度）与**按键 → 结果**（输入体验，含防抖、列表重建与图标回传）。约 64 ms 中约 40 ms 来自 `src/main.ts` 的可调输入防抖，真正过滤 + 渲染 + 自适应调整约 24 ms。

## 匹配引擎

`src/matcher.ts` 内的定制 7 级评分算法，对显示名与系统别名在一次遍历中同时评分：

```
1  名称精确匹配     "cmd"    → "cmd"
2  名称前缀匹配     "post"   → "Postman"
3  全拼前缀匹配     "dingding" → "钉钉"
4  词首字母匹配     "gc"     → "Google Chrome"
5  拼音首字母匹配   "dd"     → "钉钉"
6  子串 / 全名包含  "panel"  → "控制面板"
7  模糊子序列匹配   "vsc"    → "Visual Studio Code"
```

同级内先比匹配覆盖长度，再按使用频次（frecency）排序；第 4/5 级同属缩写匹配，由频次裁决（常用的「钉钉」可排在同样命中 `dd` 的 Docker Desktop 之前）。任何使用记录都不会把精确命中或名称前缀挤下去。匹配策略对外只暴露 `index()` 与 `search()`，可独立、确定性地单元测试。

## 快捷键

| 快捷键 | 动作 |
| --- | --- |
| **`Alt + Space`** | 唤出启动器（默认全局快捷键，可配置） |
| **`↑` / `↓`** | 切换结果 |
| **`Enter`** | 启动选中项 |
| **`Ctrl + Enter`** | 以管理员身份运行 |
| **`Alt + 1..9, 0`** | 直接启动第 1 至第 10 项结果 |
| **`Esc`** | 关闭右键菜单 / 隐藏窗口 |

## 快速开始

环境要求：Node.js v18+、Rust（Tauri v2）、WebView2 运行时（Win10/11 已预装）。

```bash
git clone https://github.com/yuanqiangwang/x-on.git
cd x-on
pnpm install
pnpm tauri dev      # 开发模式
pnpm tauri build    # 发布构建，产物在 src-tauri/target/release/，同时生成 NSIS 安装包
```

## 配置

配置文件位于 `%APPDATA%\com.xon.launcher\settings.json`，`font`、`resultRows`、`theme` 与 `colors` 修改后即时生效（`accelerator` 仅启动时读取）：

```jsonc
{
  "accelerator": "Alt+Space",  // 全局快捷键，修改后需重启
  "autostart": true,           // 开机自启
  "font": "JetBrains Mono NF", // 界面字体
  "resultRows": 6,             // 最大结果行数
  "theme": "auto",             // auto 跟随 Windows；或固定 light / dark
  "colors": {                  // 17 个配色令牌可逐项覆盖，互不推导
    "accent": "#ff7a45"
  }
}
```

`colors` 取值可为任意 CSS 颜色（`#hex`、`rgb()`、`hsl()`、命名色），覆盖值对浅色/深色两套主题同时生效。只改强调色通常需同时改 `accent`、`accent-dim`、`accent-faint`、`accent-row`、`accent-zero`、`border-raised`、`glow-color` 这 7 项（其中 `accent-zero` 应与 `accent-dim` 同色相且全透明，否则搜索行渐隐线途中偏色）。配色请自行保证对比度。

### 内置配色预设

在启动器输入 `/theme`，可选 `auto` / `light` / `dark`、5 套完整配色的预设和「默认配色」。**悬停或 ↑↓ 移动时会实时预览**（不写盘），回车才生效；支持按 slug / 中文名前缀筛选（如 `/theme o`、`/theme 深`）。选中预设会把 `theme` 固定到对应深浅端并一次性写入全部 17 个 `colors`，之后仍可手动微调。若切到预设相反的一端（如套用「纸墨」后执行 `/dark`），整套 `colors` 会随 `theme` 一起清除，回到该端内置配色；手写且不等同于任一预设的 `colors` 不受此规则影响。

| 预设 | 类型 | 强调色 |
| --- | --- | --- |
| 深海蓝 | 深色 | `#4cc9f0` |
| 琥珀 | 深色 | `#ffb454` |
| 赛博紫 | 深色 | `#c77dff` |
| 纸墨 | 浅色 | `#a8362a` |
| 石墨 | 深色 | `#e8e8e8` |

「默认配色」清空 `colors`，回到当前主题的内置值。

<details>
<summary>全部 17 个配色令牌</summary>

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

</details>

便携应用清单独立存放于同目录下的 `apps.json`，可通过托盘菜单「添加便携应用」维护。

## 相关文档

- [`CONTEXT.md`](CONTEXT.md) —— 领域词汇表。
- [`docs/adr/0001-opaque-window-with-dom-glass.md`](docs/adr/0001-opaque-window-with-dom-glass.md) —— 窗口为何不透明与毛玻璃取舍。
- [`docs/roadmap.md`](docs/roadmap.md) —— 路线图与「不做」清单。
- [`benchmarks/README.md`](benchmarks/README.md) —— 性能测量协议与指标解读。

## 许可

本项目基于 [MIT License](LICENSE) 开源。
