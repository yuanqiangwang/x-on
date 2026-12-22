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

test("tier 7 覆盖率分母用去空白键", () => {
  // 去空白后键长 6（50% 通过）；含空格原长 11 会是 27%，被门槛拒掉。
  const m = new AppMatcher();
  m.index([app("a b c d e f")]);
  assert.deepEqual(names(m, "ace"), ["a b c d e f"]);
});
