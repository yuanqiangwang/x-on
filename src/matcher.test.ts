import { test } from "node:test";
import assert from "node:assert/strict";

import { AppMatcher, type AppInfo, type Syllabize } from "./matcher.ts";

const app = (name: string): AppInfo => ({
  name,
  launchPath: name,
  targetPath: name,
});

const names = (m: AppMatcher, query: string) => m.search(query).map((a) => a.name);

test("tier 7 最小长度：两字母查询不做子序列，qq 不命中长名碎片", () => {
  const m = new AppMatcher();
  m.index([app("碎片整理和优化驱动器"), app("记事本")]);
  assert.deepEqual(names(m, "qq"), []);
  // 两字母仍走前缀/包含等强层级：init "jsjgl" 前缀命中。
  const m2 = new AppMatcher();
  m2.index([app("计算机管理")]);
  assert.deepEqual(names(m2, "js"), ["计算机管理"]);
});

test("tier 7 字面子序列保留：vscode 命中 Visual Studio Code", () => {
  const m = new AppMatcher();
  m.index([app("Visual Studio Code")]);
  assert.deepEqual(names(m, "vscode"), ["Visual Studio Code"]);
});

test("tier 7 拼音只走音节首字母串：jsgl 命中计算机管理", () => {
  const m = new AppMatcher();
  m.index([app("计算机管理")]);
  assert.deepEqual(names(m, "jsgl"), ["计算机管理"]);
});

test("tier 7 拼音不再对全拼 full 做子序列", () => {
  // 全拼 "ceshi" 里 c-s-h 是子序列且覆盖 3/5，但首字母串 "cs" 不含 h → 不命中。
  const syl: Record<string, string> = { 测: "ce", 试: "shi" };
  const syllabize: Syllabize = (run) => [...run].map((ch) => syl[ch] ?? ch);
  const m = new AppMatcher(syllabize);
  m.index([app("测试")]);
  assert.deepEqual(names(m, "csh"), []);
});

test("tier 7 覆盖率门槛：低覆盖三字母拒绝，高覆盖通过", () => {
  const low = new AppMatcher();
  low.index([app("abcdefghijkl")]);
  assert.deepEqual(names(low, "adg"), []); // 3/12 = 25% < 1/3

  const high = new AppMatcher();
  high.index([app("abcdef")]);
  assert.deepEqual(names(high, "ace"), ["abcdef"]); // 3/6 = 50%
});

test("tier 6 init 连续子串压过 tier 7 离散子序列：zbj 先出哔哩哔哩直播姬", () => {
  const m = new AppMatcher();
  m.index([app("注册表编辑器"), app("哔哩哔哩直播姬")]);
  // 哔哩哔哩直播姬 init "blblzbj" 连续含 zbj（tier 6）；注册表编辑器 init "zcbbjq"
  // 只是离散子序列（tier 7），即便其 len 更短也不能排在前面。
  assert.deepEqual(names(m, "zbj"), ["哔哩哔哩直播姬", "注册表编辑器"]);
});

test("tier 6 init 连续子串最短 2 字符：zb 命中直播姬但不误伤注册表编辑器", () => {
  const m = new AppMatcher();
  m.index([app("注册表编辑器"), app("哔哩哔哩直播姬")]);
  assert.deepEqual(names(m, "zb"), ["哔哩哔哩直播姬"]);
});

test("输入降噪：误触标点回退命中，原始查询有结果时不混入降噪结果", () => {
  const m = new AppMatcher();
  m.index([app("微信"), app("C++"), app("Chrome")]);
  assert.deepEqual(names(m, "微信，"), ["微信"]);
  assert.deepEqual(names(m, "微，信"), ["微信"]);
  // 原始查询 "c++" 已有结果 → 不回退到降噪后的 "c"（否则 Chrome 等同前缀条目会混进来）。
  assert.deepEqual(names(m, "c++"), ["C++"]);
});

test("输入降噪：全角字母数字折半角", () => {
  const m = new AppMatcher();
  m.index([app("WeChat")]);
  assert.deepEqual(names(m, "ｗｅｃｈａｔ"), ["WeChat"]);
});

test("输入降噪：纯标点查询保持无结果", () => {
  const m = new AppMatcher();
  m.index([app("微信")]);
  assert.deepEqual(names(m, "，"), []);
  assert.deepEqual(names(m, "。"), []);
});

test("tier 7 覆盖率分母用去空白键", () => {
  // 去空白后键长 6（50% 通过）；含空格原长 11 会是 27%，被门槛拒掉。
  const m = new AppMatcher();
  m.index([app("a b c d e f")]);
  assert.deepEqual(names(m, "ace"), ["a b c d e f"]);
});
