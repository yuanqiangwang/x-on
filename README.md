# xon

Windows 应用启动器，支持拼音搜索。

Rust + Win32 API 实现，无 WebView，无 Node 运行时。单个 exe，约 2.74 MB。

按下 `Alt + Space` 唤出，输入拼音或字母，回车启动。输入 `jsq` 打开「计算器」，输入 `wx` 打开「微信」。

## 功能

- 拼音搜索：全拼、首字母、词首缩写；英文别名可命中本地化条目
- 数据源：开始菜单、便携应用、系统功能、Store 应用、PATH 命令，可独立开关
- 中文输入法（TSF）：合成串内联显示，候选窗按光标位置定位
- 主题与配色：跟随系统深浅色，5 套配色预设，`/theme` 实时预览
- 窗口材质：不透明（默认）或半透明微透，浓度可调，无背景模糊
- 片段库（默认关闭）：KV 树存储常用资料与敏感值，拼音搜索，Enter 粘贴
- 全局热键可配，单实例，失焦隐藏，多显示器适配，开机自启可选

隐藏时闲置 CPU 为 0%，私有内存约 8–10 MB。

## 匹配顺序

```
1  精确匹配     cmd      → cmd
2  前缀匹配     post     → Postman
3  全拼前缀     dingding → 钉钉
4  词首缩写     gc       → Google Chrome
5  拼音首字母   dd       → 钉钉
6  子串包含     panel    → 控制面板
7  模糊子序列   vscode   → Visual Studio Code
```

使用记录只影响同档内排序。

## 快捷键

| 快捷键 | 动作 |
| --- | --- |
| `Alt + Space` | 唤出 / 隐藏（可改） |
| `↑` / `↓` | 选择结果 |
| `Enter` | 启动 |
| `Ctrl + Shift + Enter` | 以管理员身份运行 |
| `Alt + 1..9, 0` | 启动第 1 至第 10 项 |
| `Esc` | 取消合成 / 关闭菜单 / 返回上一层 / 隐藏 |
| `Ctrl + Q` | 退出 |

内置指令：`/theme` 主题与材质，`/light` `/dark` `/auto` 切换深浅色，`/config` 打开配置文件，`/snip` 只看片段，`/vault` 只看含敏感叶的路径。

## 片段库

默认关闭，在 `settings.json` 中开启：

```jsonc
{ "snippets_enabled": true }
```

数据存在配置目录的 `snippets.json`，是嵌套 KV 树：分支是对象，普通叶是明文值，敏感叶是 DPAPI 密文（绑定当前 Windows 用户）。分支结构、键名、普通叶内容为明文，只有敏感值加密。

- `Enter` 进入分支或粘贴叶值（默认追加 `Ctrl+V`）
- `Ctrl + Enter` 覆盖粘贴（`Ctrl+A` + `Ctrl+V`），可用 `snippet_paste_default` 反转
- `Shift + Enter` 只复制不粘贴
- 敏感值不进搜索索引；写入剪贴板时设置排除标记，30 秒后自动清空
- 支持密码生成器、两阶段改密、JSON 模板导入
- 手动改 `snippets.json` 后，托盘菜单「重建索引」重载

详细说明见[片段库使用手册](docs/snippets-manual.md)。

不要把真实密码交给外部 AI 或在线服务转换导入模板。导入完成后删除模板文件。

## 构建

需要 Rust stable（MSVC 目标）与 Visual Studio Build Tools（含 Windows 10/11 SDK）。

```bash
git clone https://github.com/yuanqiangwang/x-on.git
cd x-on
cargo build --release
cargo test --workspace
```

产物为 `target/release/xon.exe`。首次运行在 `%APPDATA%\com.xon.launcher\` 生成 `settings.json`。

## 性能

Windows 11，Intel Core Ultra 7 255H，200% DPI，外部轮询口径：

| 指标 | 数值 |
| --- | --- |
| 热键到窗口可见 p50 / p95 | 7.6 / 11.2 ms |
| 按键到结果 p50 / p95 | 4.8 / 6.9 ms |
| 冷启动 | 146.5 ms |
| 闲置私有内存 | 9.1 MB |
| 闲置 CPU | 0.00% |
| exe 大小 | 2.74 MB |

基准脚本见 `benchmarks/bench.ps1`。

## 配置

`%APPDATA%\com.xon.launcher\settings.json`，支持注释。多数项修改后热生效，`accelerator` 需重启。

```jsonc
{
  "accelerator": "Alt+Space",
  "autostart": false,
  "font": "",
  "resultRows": 6,
  "sources": {
    "startMenu": true,
    "portable": false,
    "system": false,
    "store": false,
    "path": false
  },
  "theme": "auto",
  "material": "opaque",
  "snippets_enabled": false,
  "snippet_paste_default": "append"
}
```

便携应用清单在同目录 `apps.json`，也可用托盘菜单添加。

## 结构

- `core/` —— 拼音匹配、索引、配置、主题、片段库逻辑，不依赖窗口
- `src-native/` —— Win32 窗口、渲染、托盘、菜单、剪贴板、DPAPI
- `docs/` —— ADR、路线图、片段库手册
- `benchmarks/` —— 基准脚本与结果

## 许可

MIT。交流：[LINUX DO](https://linux.do)
