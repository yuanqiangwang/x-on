import { test } from "node:test";
import assert from "node:assert/strict";

import { PALETTES } from "./palettes.ts";
import {
  createTheme,
  parseThemePref,
  THEME_COLOR_KEYS,
  THEME_PREFS,
  type Theme,
  type ThemeAppearance,
  type ThemePersist,
  type ThemeSettings,
} from "./theme.ts";

const ocean = PALETTES.find((p) => p.id === "ocean")!;
const paper = PALETTES.find((p) => p.id === "paper")!;

const last = <T,>(xs: T[]): T | undefined => xs[xs.length - 1];

type Call = { method: "setTheme" | "setPalette"; args: unknown[] };

/** 每次测试拿一份干净实例：内存假 adapter 记录 show 序列与写盘调用。 */
function setup(systemTheme: Theme = "dark") {
  const shown: ThemeAppearance[] = [];
  const calls: Call[] = [];
  let reply: ThemeSettings = {};
  let fail: Error | null = null;

  const persist: ThemePersist = {
    async setTheme(theme) {
      calls.push({ method: "setTheme", args: [theme] });
      if (fail) throw fail;
      return structuredClone(reply);
    },
    async setPalette(theme, colors) {
      calls.push({ method: "setPalette", args: [theme, colors] });
      if (fail) throw fail;
      return structuredClone(reply);
    },
  };

  const theme = createTheme({
    systemTheme,
    persist,
    appearance: {
      show(appearance) {
        shown.push({ theme: appearance.theme, colors: { ...appearance.colors } });
      },
    },
  });

  return {
    theme,
    shown,
    calls,
    reply: (r: ThemeSettings) => {
      reply = r;
    },
    failWith: (e: Error | null) => {
      fail = e;
    },
  };
}

test("parseThemePref 容错：大小写、空白、未知值回落到 auto", () => {
  assert.equal(parseThemePref(" Light "), "light");
  assert.equal(parseThemePref("DARK"), "dark");
  assert.equal(parseThemePref("system"), "auto");
  assert.equal(parseThemePref(""), "auto");
  assert.equal(parseThemePref(undefined), "auto");
});

test("词表单一来源：三档主题与 17 个配色令牌在各预设中齐全", () => {
  assert.deepEqual([...THEME_PREFS], ["auto", "light", "dark"]);
  assert.equal(THEME_COLOR_KEYS.length, 17);
  const keys = [...THEME_COLOR_KEYS].sort();
  for (const palette of PALETTES) {
    assert.deepEqual(Object.keys(palette.colors).sort(), keys, palette.id);
  }
});

test("applySettings：auto 按系统深浅端解析", () => {
  const t = setup("light");
  t.theme.applySettings("auto", {});
  assert.deepEqual(t.shown, [{ theme: "light", colors: {} }]);
  assert.equal(t.theme.currentTheme(), "auto");
  assert.equal(t.theme.currentPalette(), "default");
});

test("applySettings：主题与配色都没变时不重画", () => {
  const t = setup("dark");
  t.theme.applySettings("dark", { bg: "#111111" });
  const n = t.shown.length;
  t.theme.applySettings("dark", { bg: "#111111" });
  assert.equal(t.shown.length, n);
  t.theme.applySettings("dark", { bg: "#222222" });
  assert.equal(t.shown.length, n + 1);
});

test("applySettings：首帧前 setSystemTheme 只记值、不画", () => {
  const t = setup("dark");
  t.theme.setSystemTheme("light");
  assert.equal(t.shown.length, 0);
  t.theme.applySettings("auto", {});
  assert.deepEqual(t.shown, [{ theme: "light", colors: {} }]);
});

test("配色预设预览：只覆盖画面，不碰已提交值、不写盘", () => {
  const t = setup("dark");
  t.theme.applySettings("auto", {});
  t.theme.preview({ kind: "palette", palette: ocean });
  assert.deepEqual(last(t.shown), { theme: "dark", colors: ocean.colors });
  assert.equal(t.theme.currentTheme(), "auto");
  assert.equal(t.theme.currentPalette(), "default");
  assert.equal(t.calls.length, 0);
});

test("配色预设提交：一次 set_palette，提交后当前状态与画面都更新", async () => {
  const t = setup("dark");
  t.theme.applySettings("auto", {});
  t.theme.preview({ kind: "palette", palette: ocean });
  t.reply({ theme: ocean.theme, colors: ocean.colors });
  await t.theme.commit({ kind: "palette", palette: ocean });
  assert.deepEqual(t.calls, [{ method: "setPalette", args: [ocean.theme, ocean.colors] }]);
  assert.equal(t.theme.currentTheme(), "dark");
  assert.equal(t.theme.currentPalette(), "ocean");
  assert.deepEqual(last(t.shown), { theme: "dark", colors: ocean.colors });

  // 提交已清空预览：再调 preview(null) 不应重画。
  const n = t.shown.length;
  t.theme.preview(null);
  assert.equal(t.shown.length, n);
});

test("主题三档预览/提交：旧端整套预设被清掉，走 set_palette 一次写", async () => {
  const t = setup("light");
  // 手改配置留下的组合：浅色偏好 + 深色端整套预设。
  t.theme.applySettings("light", ocean.colors);
  t.theme.preview({ kind: "theme", pref: "light" });
  assert.deepEqual(last(t.shown), { theme: "light", colors: {} });

  t.reply({ theme: "light", colors: {} });
  await t.theme.commit({ kind: "theme", pref: "light" });
  assert.deepEqual(t.calls, [{ method: "setPalette", args: ["light", {}] }]);
  assert.equal(t.theme.currentPalette(), "default");
});

test("主题三档预览/提交：自定义配色跨端保留，走 set_theme", async () => {
  const t = setup("dark");
  t.theme.applySettings("auto", { bg: "#123456" });
  t.theme.preview({ kind: "theme", pref: "light" });
  assert.deepEqual(last(t.shown), { theme: "light", colors: { bg: "#123456" } });
  assert.equal(t.theme.currentTheme(), "auto");

  t.reply({ theme: "light", colors: { bg: "#123456" } });
  await t.theme.commit({ kind: "theme", pref: "light" });
  assert.deepEqual(t.calls, [{ method: "setTheme", args: ["light"] }]);
  assert.equal(t.theme.currentTheme(), "light");
  assert.equal(t.theme.currentPalette(), "custom");
});

test("默认配色预览/提交：清空 colors，主题偏好保持已提交值", async () => {
  const t = setup("dark");
  t.theme.applySettings("light", paper.colors);
  t.theme.preview({ kind: "default" });
  assert.deepEqual(last(t.shown), { theme: "light", colors: {} });
  assert.equal(t.theme.currentPalette(), "paper");

  t.reply({ theme: "light", colors: {} });
  await t.theme.commit({ kind: "default" });
  assert.deepEqual(t.calls, [{ method: "setPalette", args: ["light", {}] }]);
  assert.equal(t.theme.currentTheme(), "light");
  assert.equal(t.theme.currentPalette(), "default");
});

test("预览已生效的项：不挂预览、不重画", () => {
  const t = setup("dark");
  t.theme.applySettings("auto", {});
  const n = t.shown.length;
  t.theme.preview({ kind: "theme", pref: "auto" });
  t.theme.preview({ kind: "default" });
  assert.equal(t.shown.length, n);

  t.theme.applySettings("dark", ocean.colors);
  const m = t.shown.length;
  t.theme.preview({ kind: "palette", palette: ocean });
  assert.equal(t.shown.length, m);
});

test("重复预览同一项不重画；preview(null) 回到已提交画面", () => {
  const t = setup("dark");
  t.theme.applySettings("auto", {});
  t.theme.preview({ kind: "palette", palette: ocean });
  const n = t.shown.length;
  t.theme.preview({ kind: "palette", palette: ocean });
  assert.equal(t.shown.length, n);
  t.theme.preview(null);
  assert.deepEqual(last(t.shown), { theme: "dark", colors: {} });
});

test("写盘失败：清预览、回滚到已提交画面，并把错误抛回调用方", async () => {
  const t = setup("dark");
  t.theme.applySettings("auto", {});
  t.theme.preview({ kind: "palette", palette: ocean });
  t.failWith(new Error("disk full"));

  await assert.rejects(t.theme.commit({ kind: "palette", palette: ocean }), /disk full/);
  assert.deepEqual(last(t.shown), { theme: "dark", colors: {} });
  assert.equal(t.theme.currentTheme(), "auto");
  assert.equal(t.theme.currentPalette(), "default");

  const n = t.shown.length;
  t.theme.preview(null);
  assert.equal(t.shown.length, n, "失败的提交必须已经把预览清空");
});

test("预览期间外部 settings-changed：更新已提交值，但保留预览覆盖", () => {
  const t = setup("dark");
  t.theme.applySettings("auto", {});
  t.theme.preview({ kind: "palette", palette: ocean });

  t.theme.applySettings("light", paper.colors);
  assert.equal(t.theme.currentTheme(), "light");
  assert.equal(t.theme.currentPalette(), "paper");
  assert.deepEqual(last(t.shown), { theme: "dark", colors: ocean.colors });

  t.theme.preview(null);
  assert.deepEqual(last(t.shown), { theme: "light", colors: paper.colors });
});

test("系统深浅色变化：只有当前画面解析到 auto 才重画", () => {
  const t = setup("dark");
  t.theme.applySettings("auto", {});
  t.theme.setSystemTheme("light");
  assert.deepEqual(last(t.shown), { theme: "light", colors: {} });

  t.theme.applySettings("dark", {});
  const n = t.shown.length;
  t.theme.setSystemTheme("dark");
  assert.equal(t.shown.length, n);
});

test("currentPalette：预设按值识别、键序无关；非预设判为 custom", () => {
  const t = setup("dark");
  const reversed = Object.fromEntries(Object.entries(ocean.colors).reverse());
  t.theme.applySettings("dark", reversed);
  assert.equal(t.theme.currentPalette(), "ocean");

  t.theme.applySettings("dark", { ...ocean.colors, bg: "#000001" });
  assert.equal(t.theme.currentPalette(), "custom");
});
