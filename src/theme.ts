/**
 * 主题模块（deep module）。
 *
 * 已提交的主题偏好 + 配色、`/theme` 的预览态、三种选中项（配色预设 / 主题三档 /
 * 「默认配色」）的解析与提交规则，全部藏在这个接口后面。main.ts 只负责把事件
 * 送进来（配置、系统深浅色、选中行、回车）以及把「当前」标记读出去。
 *
 * 外部世界通过两个 adapter 注入：
 *   · `persist`    —— 写盘（对应后端 set_theme / set_palette），返回最新配置；
 *   · `appearance` —— 把算完的 `{ theme, colors }` 画到界面与原生窗口。
 * 生产实现包 Tauri invoke / DOM；测试注入内存假实现，直接断言状态与写入序列。
 *
 * 规则（必须只有这一处实现）：
 *   · `ThemeChoice` 的预览效果与提交动作一一对应；
 *   · 跨端切换时，若已提交配色恰好等于另一端的某套预设，则一并清掉（预设是不可拆对）；
 *   · 预览只在「选中项真的会改变画面」时成立，已生效的项不挂预览；
 *   · 写盘失败回滚到已提交画面并把错误抛回调用方。
 *
 * 词表单一来源：`THEME_PREFS` / `THEME_COLOR_KEYS` 从这里导出；palettes.ts 的预设
 * 配色按 `ThemeColorKey` 做类型约束（漏一项编译期报错）。Rust 侧 set_theme 的白名单
 * 与 settings.json 模板注释仍靠人工同步。
 */

import { PALETTES, type Palette } from "./palettes.ts";

/** 主题三档，顺序即 `/theme` 二级列表里的展示顺序。 */
export const THEME_PREFS = ["auto", "light", "dark"] as const;
/** 主题偏好：auto 跟随 Windows 应用模式；另两档钉死。 */
export type ThemePref = (typeof THEME_PREFS)[number];
/** 实际生效的深浅端。 */
export type Theme = "light" | "dark";

/** 可覆盖的全部 17 个配色令牌，彼此独立（不做任何推导）。与 style.css 的 :root 同名。 */
export const THEME_COLOR_KEYS = [
  // 基础
  "bg",
  "bg-raised",
  "text",
  "text-head",
  "muted",
  "accent",
  // 强调族
  "accent-dim",
  "accent-faint",
  "accent-row",
  "accent-zero",
  "border-raised",
  // 中性族
  "hover",
  "border",
  "sub-on-accent",
  // 阴影 / 辉光
  "glow-color",
  "shadow-1",
  "shadow-2",
] as const;
export type ThemeColorKey = (typeof THEME_COLOR_KEYS)[number];
/** 令牌名 → 任意 CSS 颜色。未知键由生产 appearance adapter 警告并跳过。 */
export type ThemeColors = Record<string, string>;

/**
 * 一条主题动作：`/theme` 的三种二级选项，也是预览态的唯一输入形状。
 * 三者各自对应一种提交动作（见 commit）。
 */
export type ThemeChoice =
  | { kind: "palette"; palette: Palette }
  | { kind: "theme"; pref: ThemePref }
  | { kind: "default" };

/** settings.json 里与主题相关的字段（后端 Config 的子集）。 */
export type ThemeSettings = {
  theme?: string | null;
  colors?: ThemeColors;
};

/** 画到界面上的最终结果（已解析成实际深浅端与最终配色）。 */
export type ThemeAppearance = {
  theme: Theme;
  colors: ThemeColors;
};

/** 写盘 adapter：与后端两个命令一一对应，返回最新配置。 */
export type ThemePersist = {
  setTheme(theme: ThemePref): Promise<ThemeSettings>;
  setPalette(theme: ThemePref, colors: ThemeColors): Promise<ThemeSettings>;
};

/** 呈现 adapter：只收算完的数据，不反向查询主题状态。 */
export type ThemeAppearanceAdapter = {
  show(appearance: ThemeAppearance): void;
};

export type ThemeDeps = {
  persist: ThemePersist;
  appearance: ThemeAppearanceAdapter;
  /** 系统深浅端初值（拿不到 Tauri 主题时由 matchMedia 给出）。 */
  systemTheme?: Theme;
};

export type ThemeModule = {
  /** 配置入口（启动与 settings-changed 共用）。主题与配色都没变时不重画。 */
  applySettings(theme?: string | null, colors?: ThemeColors): void;
  /** 系统深浅色变化。只有当前画面解析到 auto 时才重画。 */
  setSystemTheme(theme: Theme): void;
  /** 选中行变化：传入选中的动作，或 null 清空预览。不写盘。 */
  preview(choice: ThemeChoice | null): void;
  /** 回车确认：写盘 → 用返回的配置更新已提交值并重画；失败回滚后抛错。 */
  commit(choice: ThemeChoice): Promise<void>;
  /** 已提交的主题偏好（「当前」标记用）。 */
  currentTheme(): ThemePref;
  /** 已提交的配色状态：预设 id / "default"（无自定义）/ "custom"。 */
  currentPalette(): string;
};

/** 容错：拼错或大小写不符（"Light" / "system" / 空）一律回落到 auto。 */
export function parseThemePref(value?: string | null): ThemePref {
  const v = value?.trim().toLowerCase();
  return v === "light" || v === "dark" ? v : "auto";
}

function effectiveTheme(pref: ThemePref, systemTheme: Theme): Theme {
  return pref === "auto" ? systemTheme : pref;
}

/** 两套配色映射是否逐键相等（键序无关）。预设写盘的就是同一批字符串，按值比较即可。 */
function sameColors(a: ThemeColors, b: ThemeColors): boolean {
  const ak = Object.keys(a);
  if (ak.length !== Object.keys(b).length) return false;
  return ak.every((key) => a[key] === b[key]);
}

function paletteIdFor(colors: ThemeColors): string {
  if (Object.keys(colors).length === 0) return "default";
  for (const palette of PALETTES) {
    if (sameColors(colors, palette.colors)) return palette.id;
  }
  return "custom";
}

/**
 * 切到 `pref` 这一端时，已提交的配色是否要一并清掉。
 *
 * 只在 colors **恰好等于**某套预设、且该预设不是目标端时触发。用户手写的自定义配色
 * 仍按约定跨两端生效 —— 那是用户显式写下的选择，这里不替他做推导。
 */
function shouldDropPresetColors(
  pref: ThemePref,
  systemTheme: Theme,
  colors: ThemeColors,
): boolean {
  const target = effectiveTheme(pref, systemTheme);
  return PALETTES.some((p) => p.theme !== target && sameColors(colors, p.colors));
}

function previewSignature(choice: ThemeChoice | null): string {
  switch (choice?.kind) {
    case "palette":
      return `palette:${choice.palette.id}`;
    case "theme":
      return `theme:${choice.pref}`;
    case "default":
      return "default";
    default:
      return "";
  }
}

export function createTheme({
  persist,
  appearance,
  systemTheme = "dark",
}: ThemeDeps): ThemeModule {
  let committedPref: ThemePref = "auto";
  let committedColors: ThemeColors = {};
  let committedKey = "";
  let applied = false;
  let system = systemTheme;
  let preview: ThemeChoice | null = null;
  let previewKey = "";

  const currentPalette = () => paletteIdFor(committedColors);

  /**
   * 把选中项规整成实际要挂的预览：这一项已经是当前生效状态时返回 null
   * （光标停留不会让「已提交」看起来像没生效，也不让预览遮住之后的已提交重画）。
   */
  function normalizePreview(choice: ThemeChoice | null): ThemeChoice | null {
    if (!choice) return null;
    switch (choice.kind) {
      case "palette":
        return committedPref === choice.palette.theme && currentPalette() === choice.palette.id
          ? null
          : choice;
      case "theme":
        return committedPref === choice.pref &&
          !shouldDropPresetColors(choice.pref, system, committedColors)
          ? null
          : choice;
      case "default":
        return currentPalette() === "default" ? null : choice;
    }
  }

  /** 按「已提交值 + 预览覆盖」算出最终外观并交给 appearance adapter。 */
  function render() {
    let pref = committedPref;
    let colors = committedColors;
    if (preview?.kind === "palette") {
      pref = preview.palette.theme;
      colors = preview.palette.colors;
    } else if (preview?.kind === "theme") {
      pref = preview.pref;
      if (shouldDropPresetColors(pref, system, committedColors)) colors = {};
    } else if (preview?.kind === "default") {
      colors = {};
    }
    appearance.show({ theme: effectiveTheme(pref, system), colors });
  }

  function setCommitted(theme: string | null | undefined, colors: ThemeColors | undefined) {
    committedPref = parseThemePref(theme);
    committedColors = colors ?? {};
    committedKey = JSON.stringify(committedColors);
  }

  function clearPreview() {
    preview = null;
    previewKey = "";
  }

  return {
    applySettings(theme, colors) {
      const pref = parseThemePref(theme);
      const nextColors = colors ?? {};
      const key = JSON.stringify(nextColors);
      if (applied && pref === committedPref && key === committedKey) return;
      committedPref = pref;
      committedColors = nextColors;
      committedKey = key;
      applied = true;
      render();
    },

    setSystemTheme(next) {
      system = next;
      if (!applied) return;
      const shownPref =
        preview?.kind === "palette"
          ? preview.palette.theme
          : preview?.kind === "theme"
            ? preview.pref
            : committedPref;
      if (shownPref === "auto") render();
    },

    preview(choice) {
      const next = normalizePreview(choice);
      const key = previewSignature(next);
      if (key === previewKey) return;
      preview = next;
      previewKey = key;
      render();
    },

    async commit(choice) {
      try {
        let cfg: ThemeSettings;
        if (choice.kind === "palette") {
          cfg = await persist.setPalette(choice.palette.theme, choice.palette.colors);
        } else if (choice.kind === "theme") {
          // 跨端切换时，旧端的整套预设配色一起清掉；set_palette 支持一次写入
          // theme + colors，避免先落盘「新偏好 + 旧配色」闪一帧。
          cfg = shouldDropPresetColors(choice.pref, system, committedColors)
            ? await persist.setPalette(choice.pref, {})
            : await persist.setTheme(choice.pref);
        } else {
          cfg = await persist.setPalette(committedPref, {});
        }
        clearPreview();
        setCommitted(cfg.theme, cfg.colors);
        applied = true;
        render();
      } catch (e) {
        // 写盘失败就不能让预览色留在屏幕上 —— 那会看起来像「已经生效了」。
        clearPreview();
        render();
        throw e;
      }
    },

    currentTheme: () => committedPref,
    currentPalette,
  };
}
