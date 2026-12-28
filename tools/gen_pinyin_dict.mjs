// Dev-only generator: exports pinyin-pro's built AC automaton (non-surname view,
// matching `surname: "off"`) plus DICT1 single-char first pronunciations into a
// compact little-endian binary embedded by xon-core (`include_bytes!`).
// Not part of `cargo build`; run manually only when upgrading pinyin-pro:
//   node tools/gen_pinyin_dict.mjs
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const rootDir = path.resolve(__dirname, "..");
let pkgDir;
try {
  pkgDir = fs.realpathSync(path.join(rootDir, "node_modules", "pinyin-pro"));
} catch {
  const pnpmDir = path.join(rootDir, "node_modules", ".pnpm");
  const entry = fs.readdirSync(pnpmDir).find((n) => n.startsWith("pinyin-pro@"));
  pkgDir = path.join(pnpmDir, entry, "node_modules", "pinyin-pro");
}
const esmUrl = (rel) => pathToFileURL(path.join(pkgDir, "dist", "esm", rel)).href;
const { ensureAcBuilt, acTree } = await import(esmUrl("common/segmentit/index.mjs"));
const { default: DICT1 } = await import(esmUrl("data/dict1.mjs"));
const { Priority } = await import(esmUrl("common/constant.mjs"));

const outPath = path.resolve(__dirname, "../core/src/pinyin_dict.bin");

ensureAcBuilt();

// 1. Number all trie nodes in deterministic BFS order (root = 0).
const nodeIndex = new Map([[acTree.root, 0]]);
const nodes = [acTree.root];
const queue = [acTree.root];
while (queue.length) {
  const cur = queue.shift();
  for (const child of cur.children.values()) {
    if (!nodeIndex.has(child)) {
      nodeIndex.set(child, nodes.length);
      nodes.push(child);
      queue.push(child);
    }
  }
}

// 2. Collect every non-surname "best pattern" used by AC.match per node.
const patIndex = new Map();
const patterns = [];
const bestPatFor = (node) => {
  const p = node.patterns.find((it) => it.priority !== Priority.Surname);
  if (!p) return 0xffffffff;
  if (!patIndex.has(p)) {
    patIndex.set(p, patterns.length);
    patterns.push(p);
  }
  return patIndex.get(p);
};
const bestPats = nodes.map(bestPatFor);

// 3. Nodes + edges (children sorted by code point for binary search).
const nodeRows = [];
const edgeRows = [];
for (let i = 0; i < nodes.length; i++) {
  const n = nodes[i];
  const fail = n.fail === null || n.fail === undefined ? 0xffffffff : nodeIndex.get(n.fail);
  const children = [...n.children.entries()]
    .map(([ch, child]) => [ch.codePointAt(0), nodeIndex.get(child)])
    .sort((a, b) => a[0] - b[0]);
  const edgeStart = edgeRows.length;
  for (const [code, target] of children) edgeRows.push([code, target]);
  nodeRows.push([fail, bestPats[i], edgeStart, children.length]);
}

// 4. Pool of UTF-8 strings (pattern pinyin phrases + DICT1 first syllables).
const poolParts = [];
let poolLen = 0;
const internPool = (s) => {
  const b = Buffer.from(s, "utf8");
  const off = poolLen;
  poolParts.push(b);
  poolLen += b.length;
  return [off, b.length];
};
const patRows = patterns.map((p) => {
  const [off, len] = internPool(p.pinyin);
  return [off, len, p.length, p.priority, p.probability];
});

// DICT1 first toned syllable per character (same as getSingleWordPinyin, kept toned).
const sylIntern = new Map();
const sylRows = [];
const sylIdFor = (toned) => {
  if (sylIntern.has(toned)) return sylIntern.get(toned);
  const [off, len] = internPool(toned);
  const id = sylRows.length;
  sylRows.push([off, len]);
  sylIntern.set(toned, id);
  return id;
};
const dict1Map = new Map();
const pushDict1 = (ch, val) => {
  if (!val) return;
  const first = val.indexOf(" ") === -1 ? val : val.slice(0, val.indexOf(" "));
  dict1Map.set(ch.codePointAt(0), sylIdFor(first));
};
for (let code = 0; code < DICT1.NumberDICT.length; code++) {
  const v = DICT1.NumberDICT[code];
  if (v) dict1Map.set(code, sylIdFor(v.indexOf(" ") === -1 ? v : v.slice(0, v.indexOf(" "))));
}
for (const [k, v] of DICT1.StringDICT.entries()) pushDict1(k, v);
const dict1Rows = [...dict1Map.entries()].sort((a, b) => a[0] - b[0]);

// Assemble binary.
const HEADER = 32;
const NODE_BYTES = nodeRows.length * 16;
const EDGE_BYTES = edgeRows.length * 8;
const PAT_BYTES = patRows.length * 32;
const SYL_BYTES = sylRows.length * 8;
const DICT1_BYTES = dict1Rows.length * 8;
const total = HEADER + NODE_BYTES + EDGE_BYTES + PAT_BYTES + SYL_BYTES + DICT1_BYTES + poolLen;
const buf = Buffer.alloc(total);

buf.write("XONPY01\0", 0, "ascii");
buf.writeUInt32LE(nodeRows.length, 8);
buf.writeUInt32LE(edgeRows.length, 12);
buf.writeUInt32LE(patRows.length, 16);
buf.writeUInt32LE(sylRows.length, 20);
buf.writeUInt32LE(dict1Rows.length, 24);
buf.writeUInt32LE(poolLen, 28);

let p = HEADER;
for (const [a, b, c, d] of nodeRows) {
  buf.writeUInt32LE(a, p); buf.writeUInt32LE(b, p + 4); buf.writeUInt32LE(c, p + 8); buf.writeUInt32LE(d, p + 12); p += 16;
}
for (const [code, target] of edgeRows) {
  buf.writeUInt32LE(code, p); buf.writeUInt32LE(target, p + 4); p += 8;
}
for (const [off, len, length, priority, prob] of patRows) {
  buf.writeUInt32LE(off, p); buf.writeUInt32LE(len, p + 4);
  buf.writeUInt32LE(length, p + 8); buf.writeUInt32LE(priority, p + 12);
  buf.writeDoubleLE(prob, p + 16); p += 32;
}
for (const [off, len] of sylRows) {
  buf.writeUInt32LE(off, p); buf.writeUInt32LE(len, p + 4); p += 8;
}
for (const [ch, sylId] of dict1Rows) {
  buf.writeUInt32LE(ch, p); buf.writeUInt32LE(sylId, p + 4); p += 8;
}
Buffer.concat(poolParts).copy(buf, p);

fs.mkdirSync(path.dirname(outPath), { recursive: true });
fs.writeFileSync(outPath, buf);
console.log(`wrote ${outPath}: ${buf.length} bytes (${(buf.length / 1024).toFixed(1)} KiB)`);
console.log({ nodes: nodes.length, edges: edgeRows.length, patterns: patterns.length, syls: sylRows.length, dict1: dict1Rows.length });
