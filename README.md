<div align="center">

  <h1 align="center">xon</h1>

  <p align="center">
    <strong>面向中文环境的 Windows 应用启动器 —— 专注拼音搜索，按键即达。</strong>
    <br />
    <em>轻量、零延迟、深度中文拼音匹配。</em>
  </p>

  <p align="center">
    <a href="https://github.com/yuanqiangwang/x-on/releases"><img src="https://img.shields.io/github/v/release/yuanqiangwang/x-on?style=flat-square&color=3dff9e" alt="Latest Release"></a>
    <a href="https://github.com/yuanqiangwang/x-on/blob/main/LICENSE"><img src="https://img.shields.io/github/license/yuanqiangwang/x-on?style=flat-square&color=green" alt="License"></a>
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

按下 `Alt + Space` 唤出面板，输入几个字母或拼音，回车即可启动。开始菜单程序、便携应用、系统设置、命令行工具，都在同一个入口里。

> 输入 `jsq` 打开「计算器」，输入 `wx` 打开「微信」。

## 亮点

- **拼音优先** —— 全拼、首字母、词首字母三路并行；打对汉字时抑制同音词。
- **英文直达** —— 本地化条目自动补英文别名，`control panel`、`calc`、`devmgmt.msc` 均可命中。
- **快** —— 唤出即见、输入即出；闲置零占用，安装包不到 2 MB。
- **原生集成** —— 右键提权、打开所在位置，失焦自动隐藏，单实例唤出。
- **主题与配色** —— 跟随系统深浅色实时切换；内置 5 套配色预设，悬停预览、回车生效，全部配色令牌可逐项覆盖。
- **精简** —— 单窗口、无框架、无宿主，依赖与体积都克制。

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
| **`Esc`** | 关闭右键菜单 / 隐藏窗口 |

## 快速开始

从 [Releases](https://github.com/yuanqiangwang/x-on/releases) 下载安装包，或自行构建（需 Node.js v18+、Rust）：

```bash
git clone https://github.com/yuanqiangwang/x-on.git
cd x-on
pnpm install
pnpm tauri dev      # 开发模式
pnpm tauri build    # 发布构建
```

## 配置

配置文件位于 `%APPDATA%\com.xon.launcher\settings.json`，`font`、`resultRows`、`sources`、`theme`、`colors` 修改后即时生效，`accelerator` 重启生效：

```jsonc
{
  "accelerator": "Alt+Space",  // 全局快捷键
  "autostart": true,           // 开机自启
  "font": "JetBrains Mono NF", // 界面字体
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

内置 `/theme` 指令可切换主题与配色预设（深海蓝、琥珀、赛博紫、纸墨、石墨），选中即预览，回车即生效；预设与手写配色可随时用「默认配色」清空。可用配色令牌以 `src/theme.ts` 为准。

便携应用清单位于同目录 `apps.json`，通过托盘菜单「添加便携应用」维护。


## 友链

- [LINUX DO](https://linux.do) — 本项目在 LINUX DO 社区发布与交流

## 许可

本项目基于 [MIT License](LICENSE) 开源。
