/**
 * 内置配色预设。
 *
 * 每一项都是一套**完整的 17 个配色令牌**（类型上按 theme.ts 的 `ThemeColorKey`
 * 约束，漏一项编译期报错），选中后由后端一次性写进 settings.json 的 `colors` ——
 * 不做任何推导。这样用户既能一键换一套，也能在落盘后继续逐项微调。
 *
 * ⚠️ `theme` 必须与配色同色系：`color-scheme`（原生滚动条 / 选区 / 光标）由主题
 * 决定，不在这 17 项里。深色套配 dark、浅色套配 light，否则原生控件会和界面打架。
 *
 * id 只用小写 slug，不要占用 `default`（清除自定义配色）与 `custom`（无法识别的
 * 自定义配色）这两个保留值。
 */

// 仅类型依赖（运行时擦除）：theme.ts 反向 import 本文件的 PALETTES，不构成运行时环。
import type { ThemeColorKey } from "./theme.ts";

export type Palette = {
  /** 写进配置、用于筛选的 slug。 */
  id: string;
  /** 列表里的显示名。 */
  label: string;
  /** 副标题：一句话说明风格。 */
  hint: string;
  /** 行首图标；指令列表与二级选项共用 emoji 头像。 */
  emoji: string;
  /** 选中后同时固定到这一端。 */
  theme: "dark" | "light";
  /** 17 个令牌的完整取值。 */
  colors: Record<ThemeColorKey, string>;
};

export const PALETTES: Palette[] = [
  {
    id: "ocean",
    label: "深海蓝",
    hint: "深色 · 青蓝强调",
    emoji: "🌊",
    theme: "dark",
    colors: {
      bg: "#071018",
      "bg-raised": "#0c1a26",
      text: "#a9c2d4",
      "text-head": "#e6f2f8",
      muted: "#708ba0",
      accent: "#4cc9f0",
      "accent-dim": "rgba(76, 201, 240, 0.35)",
      "accent-faint": "rgba(76, 201, 240, 0.1)",
      "accent-row": "rgba(76, 201, 240, 0.14)",
      "accent-zero": "rgba(76, 201, 240, 0)",
      "border-raised": "rgba(76, 201, 240, 0.18)",
      hover: "rgba(169, 194, 212, 0.06)",
      border: "rgba(169, 194, 212, 0.14)",
      "sub-on-accent": "#849eb2",
      "glow-color": "rgba(76, 201, 240, 0.35)",
      "shadow-1": "rgba(0, 0, 0, 0.5)",
      "shadow-2": "rgba(0, 0, 0, 0.45)",
    },
  },
  {
    id: "amber",
    label: "琥珀",
    hint: "深色 · 暖橙强调",
    emoji: "🍂",
    theme: "dark",
    colors: {
      bg: "#100c07",
      "bg-raised": "#1a140c",
      text: "#d6c4a8",
      "text-head": "#f5ead8",
      muted: "#9a876c",
      accent: "#ffb454",
      "accent-dim": "rgba(255, 180, 84, 0.35)",
      "accent-faint": "rgba(255, 180, 84, 0.1)",
      "accent-row": "rgba(255, 180, 84, 0.14)",
      "accent-zero": "rgba(255, 180, 84, 0)",
      "border-raised": "rgba(255, 180, 84, 0.18)",
      hover: "rgba(214, 196, 168, 0.06)",
      border: "rgba(214, 196, 168, 0.14)",
      "sub-on-accent": "#af9c81",
      "glow-color": "rgba(255, 180, 84, 0.35)",
      "shadow-1": "rgba(0, 0, 0, 0.55)",
      "shadow-2": "rgba(0, 0, 0, 0.5)",
    },
  },
  {
    id: "violet",
    label: "赛博紫",
    hint: "深色 · 霓虹紫强调",
    emoji: "🔮",
    theme: "dark",
    colors: {
      bg: "#0b0712",
      "bg-raised": "#140d20",
      text: "#c4b8db",
      "text-head": "#f0e9ff",
      muted: "#887aa6",
      accent: "#c77dff",
      "accent-dim": "rgba(199, 125, 255, 0.35)",
      "accent-faint": "rgba(199, 125, 255, 0.1)",
      "accent-row": "rgba(199, 125, 255, 0.14)",
      "accent-zero": "rgba(199, 125, 255, 0)",
      "border-raised": "rgba(199, 125, 255, 0.18)",
      hover: "rgba(196, 184, 219, 0.06)",
      border: "rgba(196, 184, 219, 0.14)",
      "sub-on-accent": "#9d90b9",
      "glow-color": "rgba(199, 125, 255, 0.35)",
      "shadow-1": "rgba(0, 0, 0, 0.5)",
      "shadow-2": "rgba(0, 0, 0, 0.45)",
    },
  },
  {
    id: "paper",
    label: "纸墨",
    hint: "浅色 · 纸白朱砂",
    emoji: "📜",
    theme: "light",
    colors: {
      bg: "#f7f5f0",
      "bg-raised": "#ffffff",
      text: "#3b3a36",
      "text-head": "#1c1b18",
      muted: "#6f6b62",
      accent: "#a8362a",
      "accent-dim": "rgba(168, 54, 42, 0.35)",
      "accent-faint": "rgba(168, 54, 42, 0.1)",
      "accent-row": "rgba(168, 54, 42, 0.14)",
      "accent-zero": "rgba(168, 54, 42, 0)",
      "border-raised": "rgba(168, 54, 42, 0.18)",
      hover: "rgba(59, 58, 54, 0.06)",
      border: "rgba(59, 58, 54, 0.14)",
      "sub-on-accent": "#5d5a53",
      "glow-color": "transparent",
      "shadow-1": "rgba(30, 28, 24, 0.14)",
      "shadow-2": "rgba(30, 28, 24, 0.12)",
    },
  },
  {
    id: "graphite",
    label: "石墨",
    hint: "深色 · 单色高对比",
    emoji: "🌑",
    theme: "dark",
    colors: {
      bg: "#0a0a0a",
      "bg-raised": "#151515",
      text: "#c8c8c8",
      "text-head": "#ffffff",
      muted: "#8a8a8a",
      accent: "#e8e8e8",
      "accent-dim": "rgba(232, 232, 232, 0.35)",
      "accent-faint": "rgba(232, 232, 232, 0.1)",
      "accent-row": "rgba(232, 232, 232, 0.14)",
      "accent-zero": "rgba(232, 232, 232, 0)",
      "border-raised": "rgba(232, 232, 232, 0.18)",
      hover: "rgba(200, 200, 200, 0.06)",
      border: "rgba(200, 200, 200, 0.14)",
      "sub-on-accent": "#a0a0a0",
      "glow-color": "rgba(232, 232, 232, 0.3)",
      "shadow-1": "rgba(0, 0, 0, 0.6)",
      "shadow-2": "rgba(0, 0, 0, 0.5)",
    },
  },
];
