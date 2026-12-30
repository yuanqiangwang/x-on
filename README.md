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
    <a href="#片段库默认关闭">片段库</a> •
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
- **可搜索片段库（默认关闭）** —— 嵌套 KV 树存储常用资料与敏感值，全路径索引与应用程序同池搜索；`Enter` 进入分支或粘贴叶子值，支持层级面包屑导航、层内过滤、会话恢复与窗口内增删改；敏感叶以当前 Windows 用户绑定的 DPAPI 密文落盘，剪贴板排除历史记录并在 30 秒后自动清空；支持密码生成器、两阶段改密、v1 自动迁移与嵌套 JSON 模板导入。开启方式与安全边界见[片段库](#片段库默认关闭)。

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
| **`Ctrl + Shift + Enter`** | 以管理员身份运行（`Ctrl + Enter` 不再触发管理员运行；普通应用行按普通启动处理） |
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

托盘图标菜单提供：添加便携应用…、移除便携应用（子菜单）、打开用户文件夹（`%APPDATA%\com.xon.launcher\`，settings.json、snippets.json 与备份所在目录）、重建索引（同时重建应用索引并重载 `snippets.json`，结果用气泡与窗口内提示一次报清）、清空使用记录、清除图标缓存、关于 xon、退出。

开机自启通过配置项 `autostart` 开关（也可用 `/config` 打开修改，立即生效），写入注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\xon`（值指向当前 `xon.exe --autostart`）。每次启动程序时还会按当前 exe 实际路径自动对账一次该路径（移动或重新编译产物后自启不会指向旧路径）；若你在 Windows 任务管理器的「启动应用」里禁用了 xon，启动对账会保留该禁用状态，只有重新开关配置项才会恢复启用。

## 片段库（默认关闭）

片段库把常用资料收进一棵可层层下钻的嵌套键值（KV）树：输入键名、路径、别名或普通叶内容即可命中；`Enter` 进入分支或把叶子的值粘贴到唤出前的窗口。默认关闭，需在 `settings.json` 显式打开（完整操作步骤与排错见 [片段库使用手册](docs/snippets-manual.md)）：

```jsonc
{ "snippets_enabled": true }   // 默认 false；修改保存后热生效
```

关闭状态下不读取任何片段文件、不进入搜索池，搜索与唤出行为与没有片段库时完全一致。

### 数据模型与存储

- **节点模型**：分支是 JSON 对象（可嵌套，深度上限 16 层）；普通叶是 `{"$uid":"...","$value":"..."}`（旧版裸字符串仍可读取，下次保存时补写 `$uid`）；敏感叶是 `{"$secret":"<base64 DPAPI 密文>","$uid":"..."}`。用户键名以 `$` 开头非法会被拒绝。
- **保留键**：`$alias`（别名数组，分支与敏感叶都可带；旧 `$id` 不再识别）、`$uid`（所有节点统一的稳定 UUID，重命名后 frecency 仍跟随节点）、`$value`（普通叶明文值）、`$modifiedAt`（修改时间）、`$pending` / `$pendingSince`（待确认改密候选密码密文与时间）、`$history`（旧密码指纹）、`$policy`（密码生成策略）。已移除的 `$paste` 字段在加载时静默忽略（不报错、不丢节点），下次保存时不再写出。
- **文件格式**：配置目录的 `snippets.json` 为 `{ "version": 2, "hmacKey": "...", "root": { ... }, "usage": { ... } }`，原子写盘并保留 `.bak` 上一版；加载时逐节点容错，坏节点跳过并在启动时提示，其余节点照常可用。
- **手动编辑后重载**：`snippets.json` 只在启动和手动重载时读取（不做文件监听）。手动改完文件后点托盘菜单「重建索引」即可生效，无需重启：应用索引照常重建，片段库同时重载，结果在气泡与窗口内（列表底部的提示行）一次报清（系统开启专注助手/勿扰时会压制托盘气泡，窗口内提示仍会显示）；若 JSON 解析或校验失败、文件不存在，则保留内存旧数据并提示原因；表单编辑或待确认改密进行中触发时不会冲掉编辑状态，提示「编辑中，未重载」。
- **不是加密数据库**：分支结构、键名、普通叶内容和 `$alias` 等元数据都是明文；只有敏感叶的 `$secret`、待确认候选 `$pending` 与历史指纹（及 `hmacKey` 本身）受 DPAPI（当前 Windows 用户绑定）保护。库文件拷到其他 Windows 用户或换机后，密文无法解密。
- **v1 自动迁移**：首次加载旧版 `{ "version": 1, "snippets": [...] }` 时自动迁移：按名称中的 `·` 拆成层级，账号/密码/地址/正文变为同名叶子，旧别名与标签合并进顶层分段的 `$alias`，旧密文、待确认候选、历史指纹与生成策略原样沿用。迁移前先把旧文件保留为 `snippets.v1.bak.json`，写入成功后才替换为新格式并提示迁移计数；若备份或写入失败，旧文件保持原样、片段库本次禁用并提示。

### 使用

- **全路径索引**：每个节点的搜索结果同时匹配键名与沿途祖先路径，键名和路径走拼音全拼/首字母/词首缩写三路；沿途（含自身）的 `$alias` 支持精确命中与前缀命中且排在拼音之前；普通叶的内容也参与搜索但优先级低，副标题显示面包屑与命中片段；**敏感叶的值永不进入索引、不出现在列表或表单回填中**。结果副标题显示面包屑，使用记录（frecency）统一按节点 `$uid` 统计（分支/普通叶/敏感叶都一样，改名不丢；旧 `p:<路径>` usage 键加载时直接丢弃不迁移）。
- **范围**：主搜索池与片段同池；`/snip` 只看片段（可跟搜索词），`/vault` 只看包含敏感叶的路径（可跟搜索词，如 `/vault czey`）。
- **层级导航**：根层空输入保持原始空启动界面（不列片段根节点）；输入搜索词、`/snip`、`/vault` 或会话恢复生效时显示片段。进入分支后空输入只列当前层条目（分支优先、其后叶子按名称排序），输入即层内过滤；路径与面包屑始终显示在副标题。
- 按键：

| 操作 | 动作 |
| --- | --- |
| `Enter` | 选中分支：进入下一层；选中普通/敏感叶：按默认方式粘贴（默认 `Enter` = 追加 `Ctrl+V`，`snippet_paste_default: "replace"` 时 = 覆盖 `Ctrl+A`+`Ctrl+V`） |
| `Ctrl + Enter` | 选中片段叶：执行另一种粘贴方式（默认覆盖，配置 `"replace"` 时追加）；选中分支：进入该分支；选中应用行：普通启动 |
| `Ctrl + Shift + Enter` | 选中应用行：以管理员身份运行（右键「以管理员身份运行」也可用） |
| `Shift + Enter` | 只把选中叶的值复制到剪贴板（不自动粘贴；不受粘贴方式影响） |
| `Esc` | 有搜索词先清搜索词；在分支内返回上一层；在根层隐藏窗口并清除会话恢复状态 |
| `Backspace`（输入为空） | 返回上一层 |
| `Ctrl + N` | 在**当前层**新建键值对（片段库启用时） |
| 右键 / 菜单键 | 复制、打开地址（仅当普通叶的值是 `http`/`https`）、生成新密码（敏感叶）、编辑（叶，打开编辑表单）、重命名、删除、在此新建键值（分支） |

- **粘贴方式（按键决定，无守卫）**：粘贴由你按下的键直接决定——**追加 = `Ctrl+V`，覆盖 = 先 `Ctrl+A` 再 `Ctrl+V`**（覆盖与追加都在同一次 `SendInput` 中注入）。**不做同层敏感叶默认判定、没有 `$paste` 字段、也不做输入环境守卫**（覆盖就是无条件发 `Ctrl+A`，请只在确认光标位于目标输入框时按覆盖键，切勿在文件夹/桌面误按）。默认习惯可用 `settings.json` 的 `snippet_paste_default` 调整：`"append"`（默认）时 `Enter` 追加、`Ctrl+Enter` 覆盖；设为 `"replace"` 时反转（`Enter` 覆盖、`Ctrl+Enter` 追加），非法值回退 append，改后热生效。选中片段叶时底部提示条实时显示当前 `↵` / `Ctrl+↵` / `Shift+↵` 的语义并随配置同步；`Ctrl+Enter` 只在片段叶上下文表示粘贴；应用行的管理员运行已移到 `Ctrl+Shift+Enter`（应用行 `Ctrl+Enter` 为普通启动）。UIPI 或焦点确认失败时不发送任何按键，保留剪贴板并提示手动贴。编辑表单改用右键「编辑」。
- **会话恢复**：粘贴叶子后仅在内存中记录其父路径、键名与时间；2 分钟内再次唤出且无搜索输入时，直接停在父层并默认选中相邻的下一个条目（若粘贴的是最后一个则选上一个；父层为根层时仍列出根层条目，这是根层空输入的例外）；超时、按 `Esc` 回到根层、输入任意搜索词或退出程序后清除，不落盘。
- 托盘菜单在片段库启用时提供「新建片段」「导入片段模板…」。

### 编辑表单与密码生成

表单支持三种模式：**在当前层新建键值、重命名已有键、编辑叶的值**。表单没有单独的「保存」按钮，也不依赖 `Ctrl + S`：**提交即保存**——`↑`/`↓` 移动、`Enter` 进入字段编辑或执行该行；编辑字段时 `Enter` 提交并立即尝试保存、`Esc` 取消该字段编辑（丢弃未提交草稿，原值/旧密文不变）；不在字段编辑时 `Esc` 关闭表单；切换类型/策略、关闭或隐藏窗口前也会 flush。普通值与敏感「新值」都以字段提交为保存点，敏感值提交时才 DPAPI 加密替换（绝不逐字落盘）。新建模式下键名与值都合法（键名非空、不以 `$` 开头、同层不重名、值非空）时自动落盘并转入编辑模式；不合法时不写盘并在表单提示原因。写盘失败时表单提示「保存失败：…」、回滚内存状态并保持表单打开以便重试。表单打开期间失焦自动隐藏或热键隐藏会保留表单与未提交草稿，再次唤出回到原表单继续编辑。新建或编辑敏感叶时可选择普通/敏感类型与密码生成策略（长度 6–64、字符集 `U` 大写 / `L` 小写 / `D` 数字 / `S` 符号、是否排除易混字符 `0 O 1 l I`）。

编辑已有敏感叶时永远不显示明文、不回填原值：输入框始终掩码，**留空 = 不修改，输入新值并回车提交时加密替换**；明文只在内存中短暂存在并清零，不写临时文件。删除有子节点的分支时会二次确认并提示将连带删除的子节点数量。

敏感叶可在表单内生成新密码：生成使用系统 CSPRNG、无偏采样、每类字符至少一个，并避开当前密码与最近 5 次历史密码（历史只存 HMAC-SHA256 指纹，指纹密钥每条库随机生成并以 DPAPI 保护，不存明文历史）。改密为两阶段：生成新密码后先进入「待确认」并复制到剪贴板，**旧密码保持不变**；在目标系统改密成功后回到 xon 编辑表单点「确认改密成功」，才写入新密码、刷新修改时间并把旧密码指纹记入历史；点「放弃待确认」则丢弃候选密码，旧密码与修改时间不变。待确认密码同样以 DPAPI 密文作为 `$pending` 持久化在 `snippets.json` 中：生成后即使进程退出或系统重启，下次唤出会提示有未完成改密（右键「编辑」打开该叶处理），可重新复制、确认或放弃，未确认前绝不会覆盖旧密码。

### 导入模板

托盘菜单「导入片段模板…」选择 JSON 文件。顶层为 `{ "version": 2, "tree": { ... } }`（也接受裸树对象）。树中普通叶是字符串，分支是对象，敏感叶是 `{"$secret":"明文密码"}`；`$alias` 放在分支对象内给分支加别名，也可放在敏感叶对象内；根对象的 `$alias` 会被拒绝。其他 `$` 开头的键（包括旧名 `$id`）为非法保留键会被跳过；空字符串值、非法键名、超过 16 层嵌套同样跳过并计入跳过数。

示例：

```json
{
  "version": 2,
  "tree": {
    "常州二院": {
      "$alias": ["HOSP001", "常州二院"],
      "堡垒机": {
        "账号": "zhangsan",
        "密码": { "$secret": "change-me" },
        "地址": "https://example.com"
      }
    },
    "公司地址": "北京市海淀区某路 1 号"
  }
}
```

- **合并语义**：同一路径的叶更新，新路径新增，同名分支递归合并；分支上的 `$alias` 去重合并。导入前确认框显示「新增 X、更新 Y、跳过 Z」（跳过含模板坏数据与叶/分支路径冲突）。
- **明文处理**：解析时立即把 `$secret` 的明文加密为内存密文并清零原 JSON 中的明文；整份计划先全部加密成功后才改树，加密失败不改动现有库。程序不保留导入文件副本，**导入完成后请手动删除模板文件**。
- **安全提醒**：**不要把真实密码交给外部 AI 或在线服务转换模板**——模板中含明文密码，转换过程即泄露；请手工编写或在可信离线环境生成。

### 安全说明

- **落盘**：仅敏感叶的 `$secret`、待确认候选 `$pending`、历史指纹 `$history` 与历史指纹密钥 `hmacKey` 经 DPAPI 加密（`CryptProtectData`，绑定当前 Windows 用户，不设 `CRYPTPROTECT_LOCAL_MACHINE`，启用 `CRYPTPROTECT_UI_FORBIDDEN`，描述串不含敏感内容）；分支结构、键名、普通叶值与 `$alias` 等明文。不要把 `snippets.json` 当作保险箱，也不建议把它放在云同步目录。
- **内存与日志**：解密出的明文只存在于专用敏感缓冲区，用毕清零（zeroize）；DPAPI 返回的内存也在 `LocalFree` 前清零；敏感叶的值不进入搜索索引、明文缓存、列表副标题或表单回填。trace 在敏感值输入时以 `***` 代替，导入计划 Debug 也对密文值脱敏。
- **剪贴板**：写入时设置 `ExcludeClipboardContentFromMonitorProcessing`、`CanIncludeInClipboardHistory=0`、`CanUploadToCloudClipboard=0`，使 Win+V 剪贴板历史与云同步不收录；同时记录写入后的剪贴板序号，30 秒后序号未变化才清空剪贴板，期间你复制了别的内容则不会误清。
- **粘贴上屏**：唤出前记录目标窗口 HWND / 进程 / 完整性级别；写入剪贴板后隐藏 xon、恢复目标焦点、确认前台窗口无误再发送粘贴按键（追加 `Ctrl+V`；覆盖在同一 `SendInput` 中无条件发 `Ctrl+A` 再 `Ctrl+V`，不做输入环境守卫）。只记录模式、目标进程与注入按键事件数用于诊断（`snippet_paste` trace：`kind` / `mode` / `target_pid` / `sent`），不记录内容。若目标窗口已关闭、焦点无法确认或目标以管理员权限运行（UIPI 限制），不会盲发按键：保留剪贴板并提示你手动按 `Ctrl+V`。
- **地址**：只允许 `http` / `https` 链接，拒绝 `file:`、`javascript:` 等其他协议与任意 shell 执行。
- **降级**：单个坏节点只跳过该节点并在启动时提示；DPAPI 解密失败（例如库文件被拷到另一个 Windows 用户下）时敏感叶不可用并提示，普通叶照常可用；v1 迁移失败时旧文件保持完整、片段库本次禁用并提示，不丢数据。
- **解锁**：跟随 Windows 登录态与当前用户 DPAPI，不设主密码、不接入 Windows Hello。

## 快速开始

仅需 **Rust stable 工具链（MSVC 目标）** 与 Visual Studio Build Tools（含 Windows 10/11 SDK），**不需要 Node.js / pnpm**。`build.rs` 会自动把应用图标与 Common Controls v6 / PerMonitorV2 manifest 嵌入 exe。

```bash
git clone https://github.com/yuanqiangwang/x-on.git
cd x-on

cargo build --release    # 发布构建，生成单文件 target/release/xon.exe
cargo run --release      # 编译并直接运行（默认读取 %APPDATA%\com.xon.launcher\）
```

首次运行会自动在 `%APPDATA%\com.xon.launcher\` 生成 `settings.json`。该目录下的 `settings.json`、`apps.json`、`usage.json`、`icon-cache.json` 磁盘格式保持原有规范，历史版本数据可直接沿用。启用片段库后同目录会生成 `snippets.json`（v2 KV 树，及其 `.bak` 备份），仅在 `snippets_enabled` 为 `true` 时读取或写入；检测到旧版 v1 片段文件时先保留 `snippets.v1.bak.json` 再自动迁移。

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

- `src-native/` —— Win32 程序入口与窗口过程（`main.rs`）、预乘 alpha DIB 渲染器（`render.rs`，整帧经 `UpdateLayeredWindow` 上屏，文字经 `text.rs` 的 DirectWrite 位图目标绘制）、窗口材质与环境回退检测（`material.rs`）、单行文本编辑缓冲（`edit.rs`）、自绘右键菜单（`menu.rs`）、系统托盘与原生菜单（`tray.rs`）、彩色 emoji 预渲染位图（`emoji_assets.rs`）；片段库原生侧：DPAPI 密封（`dpapi.rs`）、剪贴板排除标记/定时清空与粘贴上屏（`clipboard.rs`）、编辑表单状态（`snipform.rs`）。窗口与材质决策见 [ADR 0003](docs/adr/0003-native-window-and-material.md)。
- `core/` —— 独立的 `xon-core` 库 crate：拼音匹配与评分、frecency、五源索引构建、配置读写（保留注释）、配色令牌与 `/` 指令解析、图标提取与缓存，不依赖窗口壳；片段库纯逻辑在 `snippets/`（KV 树模型与容错解析、全路径索引与评分、短密码学原语、无偏密码生成器、JSON v2 存储与原子写、v1 迁移、会话恢复状态机、嵌套模板解析与合并），不依赖 Win32。
- `assets/` —— 应用图标（`icon.ico`）与嵌入的 Windows manifest（`xon.manifest`）。
- `benchmarks/` —— 黑盒基准脚本（`bench.ps1`）与最新测试结果（`results/latest.md`）。
- `tools/` —— 可选的开发辅助脚本（如拼音字典生成器 `gen_pinyin_dict.mjs`；字典已预生成到 `core/src/pinyin_dict.bin`，日常构建不需要 Node）。

## 配置

配置文件位于 `%APPDATA%\com.xon.launcher\settings.json`（支持 JSONC 注释）：

- `font`、`resultRows`、`sources`、`theme`、`material`、`acrylic_opacity`、`colors`、`autostart`、`snippets_enabled`、`snippet_paste_default` 修改保存后**即时热生效**（`sources` 变化自动后台重建索引）。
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
  // "acrylic_opacity": 0.95,  // 可选，0.60–0.98（/theme 步进 0.01）；缺省自动（深浅色均 0.95），非法值回退自动并保留原值
  "colors": {                  // 配色令牌覆盖，留空按主题预设取值
    "accent": "#ff7a45"
  },
  "snippets_enabled": false,   // 片段库（默认关闭；开启后同目录使用 snippets.json，详见「片段库」章节）
  "snippet_paste_default": "append" // 片段叶 Enter 默认方式："append" = Enter 追加 / Ctrl+Enter 覆盖；"replace" = 反转
}
```

可用配色令牌键名见 `core/src/theme.rs`；使用 `/theme` 写入预设后会自动填好全部令牌，选择「默认配色」可一键清空自定义颜色。

便携应用清单位于同目录 `apps.json`，结构为 `{"apps": [{"path": "D:\\tools\\app.exe", "name": "可选名称"}]}`；也可通过托盘菜单「添加便携应用…」直接选择 exe 添加。

## 友链

- [LINUX DO](https://linux.do) — 本项目在 LINUX DO 社区发布与交流

## 许可

本项目基于 [MIT License](LICENSE) 开源。
