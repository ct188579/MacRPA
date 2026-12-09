#!/usr/bin/env node
// 节点清单契约检查。
//
// 加一种节点要改四处：nodeCatalog.ts / flow.rs 的 NodeKind / 引擎分支 / README。
// 漏改任何一处都会产生"用户可见但单元测试发现不了"的缺陷：
//   · 前端有、后端没有 → 拖进画布一运行就报「未知节点类型」
//   · 后端有、前端没有 → 能力做了，用户在界面上根本摸不到
//   · 文档数量对不上 → 用户数来数去以为漏了东西（这个真发生过：README 写 22，实际 25）
//
// 所以这里做**双向差集 + 显式豁免登记 + 文档数字校验**，任何一项不通过就退出码 1。
// 判定一律用双向差集，不允许靠放宽条件消差——豁免必须写明理由，供人工评审。
//
// 用法：node scripts/check-inventory.mjs

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

// ---------------------------------------------------------------- 读取与解析

function read(rel) {
  return readFileSync(join(ROOT, rel), "utf8");
}

/** 解析 flow.rs 里 type_name() 的 `NodeKind::X { .. } => "x"` 映射 */
function parseRustNodeKinds() {
  const src = read("crates/macrpa-core/src/flow.rs");
  const anchor = "pub fn type_name(&self) -> &'static str {";
  const start = src.indexOf(anchor);
  if (start < 0) {
    fail([
      "在 crates/macrpa-core/src/flow.rs 中找不到 type_name() 的声明。",
      "如果签名改了，请同步更新本脚本的解析规则（不要让它静默通过）。",
    ]);
  }
  const end = src.indexOf("\n    }", start);
  if (end < 0) fail(["type_name() 的 match 块没有正常闭合，解析规则需更新。"]);

  const body = src.slice(start, end);
  const map = new Map();
  const re = /NodeKind::(\w+)\s*(?:\{[^}]*\})?\s*=>\s*"([a-z0-9_]+)"/g;
  for (const m of body.matchAll(re)) {
    map.set(m[2], m[1]); // type_name -> Rust variant
  }

  // 解析数量明显偏少 = 正则已与代码脱节，必须报错而不是"测了个空"
  if (map.size < 10) {
    fail([`从 flow.rs 只解析出 ${map.size} 个 NodeKind，明显偏少，解析规则需更新。`]);
  }
  return map;
}

/** 解析 nodeCatalog.ts 的顶层条目，返回 type -> { unimplemented, hidden, flowType, label } */
function parseCatalog() {
  const src = read("src/lib/nodeCatalog.ts");
  const anchor = "export const NODE_SPECS";
  const start = src.indexOf(anchor);
  if (start < 0) fail(["在 src/lib/nodeCatalog.ts 中找不到 NODE_SPECS 声明。"]);

  // 顶层键：两种形态都认——
  //   1. 普通/隐藏/预设字面量：`  name: {`
  //   2. 预设通过工厂函数生成：`  name: freeApiPreset("name", ...)`
  //   （flowType 藏在工厂调用里，无法从字面量读，所以预设的 flowType 用正则从
  //    对象里 `flowType: "x"` 兜底；工厂形态则按工厂函数名反推，见下）
  const head = /^ {2}([a-z][a-z0-9_]*): (?:\{|\w+Preset\()/gm;
  const hits = [];
  const scope = src.slice(start);
  for (const m of scope.matchAll(head)) hits.push({ type: m[1], index: m.index });
  if (hits.length < 10) {
    fail([`从 nodeCatalog.ts 只解析出 ${hits.length} 个节点，明显偏少，解析规则需更新。`]);
  }

  // 预设键 → 实际 Rust 类型：工厂函数名 camelCase 转 snake_case
  // freeApiPreset → free_api；macUtilPreset → mac_util；powerPreset → power
  // 新加一组预设时只要沿用「xxxPreset」命名，这里不用再改
  const factoryFlowType = (chunk) => {
    const m = chunk.match(/([a-zA-Z]+)Preset\(/);
    if (!m) return null;
    return m[1].replace(/([a-z0-9])([A-Z])/g, "$1_$2").toLowerCase();
  };

  const specs = new Map();
  hits.forEach((h, i) => {
    const chunk = scope.slice(h.index, i + 1 < hits.length ? hits[i + 1].index : undefined);
    const label = chunk.match(/^\s{4}label: "([^"]+)"/m)?.[1] ?? h.type;
    // 字面量里的 flowType（隐藏基础项）优先；否则按工厂名推断
    const literalFlow = chunk.match(/^\s{4}flowType: "([a-z0-9_]+)"/m)?.[1];
    const flowType = literalFlow ?? factoryFlowType(chunk);
    specs.set(h.type, {
      unimplemented: /unimplemented:\s*true/.test(chunk),
      hidden: /hidden:\s*true/.test(chunk),
      flowType,
      label,
    });
  });
  return specs;
}

/** 取节点中文名（拼音覆盖率检查用） */
function catalogLabel(type) {
  return catalog.get(type)?.label ?? type;
}

/**
 * 扫描 README / 根目录总结 / docs 里的「N 种节点」类表述。
 *
 * `功能总览.md` 也要扫：它是仓库根目录的功能地图（上一版叫 `功能总结.md`，
 * 改名后如果这里不同步，节点数就会静默漂移——检查直接报"扫不到任何表述"，
 * 而不是假装通过）。
 */
function scanDocumentedCounts() {
  const files = ["README.md", "README.zh.md", "功能总结.md", "功能总览.md", ...listDocs()];
  const patterns = [
    /(\d+)\s*种(?:可用)?节点/g,
    /(\d+)\s*个可用节点/g,
    /可用\s*(\d+)\s*个节点/g,
    /\*\*(\d+)\s*个\*\*（前端面板）/g,
    // 默认 README 是英文版，节点数写在概览表里：| Available nodes | **116** (…) |
    /Available nodes\s*\|\s*\*\*(\d+)\*\*/g,
  ];
  const hits = [];
  for (const rel of files) {
    let text;
    try {
      text = read(rel);
    } catch {
      continue;
    }
    blankFencedCode(text)
      .split("\n")
      .forEach((line, i) => {
        for (const p of patterns) {
          for (const m of line.matchAll(p)) {
            hits.push({ file: rel, line: i + 1, num: Number(m[1]) });
          }
        }
      });
  }
  return hits;
}

/**
 * 官网首页与侧栏里也写死了节点 / 插件数。
 *
 * 官网已抽成同级独立仓库（MacRPA_Website），所以这里**找不到就跳过**——
 * 是"存在才检查"，不是让主仓库依赖它。
 */
function scanSiteCounts() {
  const candidates = ["MacRPA_website/src", "../MacRPA_Website/src", "../MacRPA_website/src"];
  const SITE = candidates.find((c) => existsSync(join(ROOT, c)));
  if (!SITE) return null;
  const files = [
    `${SITE}/App.tsx`,
    `${SITE}/layout/DocsLayout.tsx`,
    `${SITE}/docs/pages/basics.tsx`,
  ];
  const rules = [
    { re: /(\d+)\s*个(?:可用)?节点/g, kind: "nodes" },
    { re: /(\d+)\s*available nodes/g, kind: "nodes" },
    { re: /(\d+)\s*nodes\b/g, kind: "nodes" },
    { re: /(\d+)\s*个\s*MCP\s*插件/g, kind: "plugins" },
    { re: /(\d+)\s*MCP plugins/g, kind: "plugins" },
  ];
  const hits = [];
  for (const rel of files) {
    if (!existsSync(join(ROOT, rel))) continue;
    read(rel)
      .split("\n")
      .forEach((line, i) => {
        for (const { re, kind } of rules) {
          for (const m of line.matchAll(re)) {
            hits.push({ file: rel, line: i + 1, num: Number(m[1]), kind });
          }
        }
      });
  }
  return hits;
}

/**
 * 插件市场条目数。`PLUGINS` 数组里每条都以四空格的 `id: "…"` 开头，
 * 而 `inputs` / `tools` 用的是 `key` / `name`，不会误伤。
 */
function countPlugins() {
  const src = read("docs-content/pluginsData.ts");
  const body = src.slice(src.indexOf("export const PLUGINS"));
  return [...body.matchAll(/^    id: "/gm)].length;
}

/**
 * 把 ``` 围栏代码块的内容清空（保留行数与换行，行号才对得上）。
 *
 * 代码块里出现的数字是**示例**，不是对外披露口径——
 * 文档里写"改动前 README 写的是 23 种节点"这种举例，不该被当成文档自己写错了。
 */
function blankFencedCode(text) {
  const out = [];
  let inFence = false;
  for (const line of text.split("\n")) {
    if (/^\s*(```|~~~)/.test(line)) {
      inFence = !inFence;
      out.push("");
      continue;
    }
    out.push(inFence ? "" : line);
  }
  return out.join("\n");
}

function listDocs() {
  try {
    return readdirSync(join(ROOT, "docs"))
      .filter((n) => n.endsWith(".md"))
      .map((n) => `docs/${n}`);
  } catch {
    return [];
  }
}

// ---------------------------------------------------------------- 口径与豁免

/** 不是用户可添加节点的伪类型：specOf() 的兜底、纯视觉容器 */
const PSEUDO_TYPES = new Set(["placeholder"]);

/**
 * 允许只存在于一侧的条目。**每条必须写明理由**，禁止为了让检查变绿而登记。
 * 新增豁免项要能被人工评审：为什么这个类型合法地只存在于一侧？
 */
const EXEMPT_TYPES = new Map([
  [
    "placeholder",
    "specOf() 对未知 type 的兜底，永远不写进流程文件，因此不需要 Rust 侧对应变体",
  ],
  [
    "notion",
    "Notion 已改为插件市场（MCP）接入，独立节点从前端面板移除；保留 Rust 变体仅兼容历史流程文件，不再作为可新建节点",
  ],
]);

/** 引擎尚未实现、面板里置灰的节点：不算进"可用节点"数量，但仍必须两侧都存在 */
const SOON_TYPES = new Set([]);

// ---------------------------------------------------------------- 校验

function fail(lines) {
  console.error("\n✗ 节点清单检查未通过\n");
  for (const l of lines) console.error(`  ${l}`);
  console.error("");
  process.exit(1);
}

const rust = parseRustNodeKinds(); // type_name -> variant
const catalog = parseCatalog(); // type -> { unimplemented, hidden, flowType, label }

const rustTypes = new Set(rust.keys());

// 前端每个条目「最终映射到的 Rust 类型」：预设节点的 flowType，其余用 key 本身
function rustTypeOf(type) {
  const spec = catalog.get(type);
  return spec?.flowType ?? type;
}
const catalogTypes = new Set(catalog.keys());

// 前端侧：按「映射后的 Rust 类型」去和 Rust 比对（预设节点不要求同名变体，
// 只要求 flowType 指向的那个基础变体在 Rust 里存在）
const frontendOnly = [...catalogTypes]
  .filter((t) => !rustTypes.has(rustTypeOf(t)) && !EXEMPT_TYPES.has(t))
  .sort();
const backendOnly = [...rustTypes]
  .filter((t) => !catalogTypes.has(t) && !EXEMPT_TYPES.has(t))
  .sort();

const problems = [];

if (frontendOnly.length) {
  problems.push(
    `以下 ${frontendOnly.length} 个节点在 nodeCatalog.ts 里有登记，但 flow.rs 的 NodeKind 没有对应变体（含预设节点 flowType 指向的变体），`,
    "用户拖到画布上一运行就会报「未知节点类型」：",
    ...frontendOnly.map((t) => `  · ${t}（映射到 Rust 类型 ${rustTypeOf(t)}）`),
    "请补 Rust 变体 + 引擎分支，或在 EXEMPT_TYPES 中登记并写明理由。",
    ""
  );
}

if (backendOnly.length) {
  problems.push(
    `以下 ${backendOnly.length} 个节点在 flow.rs 里已实现，但 nodeCatalog.ts 没有登记，`,
    "用户在界面上根本创建不出来：",
    ...backendOnly.map((t) => `  · ${t}（Rust 变体 NodeKind::${rust.get(t)}）`),
    "请补前端 spec，或在 EXEMPT_TYPES 中登记并写明理由。",
    ""
  );
}

// 豁免表自检：理由不能为空；也不许留下两侧都不存在的死条目
for (const [type, reason] of EXEMPT_TYPES) {
  if (!reason || !reason.trim()) {
    problems.push(`EXEMPT_TYPES 中的 ${type} 没有写理由——豁免必须能被人工评审。`);
  }
  if (!catalogTypes.has(type) && !rustTypes.has(type)) {
    problems.push(`EXEMPT_TYPES 中的 ${type} 在两侧都不存在，应删除这条过期豁免。`);
  }
}

// 置灰节点必须两侧都在（否则"待实现"这个标记本身就是在骗人）
for (const t of SOON_TYPES) {
  if (!catalogTypes.has(t) || !rustTypes.has(t)) {
    problems.push(`SOON_TYPES 里的 ${t} 必须在两侧都存在（catalog=${catalogTypes.has(t)}, rust=${rustTypes.has(t)}）。`);
  }
  if (catalogTypes.has(t) && !catalog.get(t).unimplemented) {
    problems.push(`${t} 列在 SOON_TYPES 里，但 nodeCatalog.ts 没有标 unimplemented: true。`);
  }
}

// 口径：可用节点 = 目录条目 - 伪类型 - 隐藏基础项 - 置灰节点
const addable = [...catalogTypes].filter(
  (t) => !PSEUDO_TYPES.has(t) && !catalog.get(t).unimplemented && !catalog.get(t).hidden
);
const disclosed = addable.length;

// 文档里的数字必须与口径一致
const docHits = scanDocumentedCounts();
if (docHits.length === 0) {
  problems.push(
    "没有在 README / docs 中扫描到任何「N 种节点」的表述——",
    "要么文档里真的没写，要么识别规则已与写法脱节，两种情况都需要人工确认。"
  );
}
for (const h of docHits) {
  if (h.num !== disclosed) {
    problems.push(`${h.file}:${h.line} 写的是「${h.num} 种节点」，但实际可用节点是 ${disclosed} 个。`);
  }
}

// 官网文案里的数字同样要对得上。扫不到任何数字 = 识别规则已与写法脱节，
// 也要报出来——否则这项检查会在某次改版后静默失效。
const siteHits = scanSiteCounts();
const pluginCount = countPlugins();
if (siteHits) {
  if (siteHits.length === 0) {
    problems.push(
      "官网三个门面文件里没扫到任何「N 个节点 / N 个 MCP 插件」的表述——",
      "要么文案改了写法，要么文件挪了位置，两种情况都需要更新本脚本的识别规则。"
    );
  }
  for (const h of siteHits) {
    const want = h.kind === "nodes" ? disclosed : pluginCount;
    const what = h.kind === "nodes" ? "节点" : "插件";
    if (h.num !== want) {
      problems.push(`${h.file}:${h.line} 写的是 ${h.num} 个${what}，实际是 ${want} 个。`);
    }
  }
}

// 拼音检索覆盖率：加节点忘了往 pinyin.ts 补字，会导致「搜不到」这种极难查的故障
const pinyinSrc = read("src/lib/pinyin.ts");
const pinyinKeys = new Set([...pinyinSrc.matchAll(/([\u4e00-\u9fa5]): "[a-z]+"/g)].map((m) => m[1]));
if (pinyinKeys.size < 20) {
  problems.push("从 src/lib/pinyin.ts 只解析出很少的拼音条目，解析规则可能已失效。");
}
const missingPy = new Set();
for (const type of catalogTypes) {
  const label = catalogLabel(type);
  for (const ch of label) {
    if (/[\u4e00-\u9fa5]/.test(ch) && !pinyinKeys.has(ch)) missingPy.add(ch);
  }
}
if (missingPy.size) {
  problems.push(
    `以下汉字在 src/lib/pinyin.ts 里没有拼音，含这些字的节点将无法用拼音搜到：`,
    `  ${[...missingPy].sort().join(" ")}`,
    ""
  );
}

if (problems.length) fail(problems);

// ---------------------------------------------------------------- 输出

const soon = [...catalogTypes].filter((t) => catalog.get(t).unimplemented).sort();
console.log(
  `✓ 节点清单一致：可用 ${disclosed} 个` +
    (soon.length ? `，待实现 ${soon.length} 个（${soon.join(" / ")}）` : "") +
    `，Rust 变体 ${rustTypes.size} 个`
);
console.log(`  已核对 ${docHits.length} 处文档表述：${[...new Set(docHits.map((h) => h.file))].join(", ")}`);
// 官网是「存在才检查」，不存在时不能假装核对过——输出里也要说清
if (siteHits && siteHits.length) {
  const files = [...new Set(siteHits.map((h) => h.file))];
  console.log(
    `  已核对官网 ${files.length} 个门面文件的数字：${disclosed} 节点 · ${pluginCount} 插件`
  );
  for (const f of files) console.log(`    · ${f}`);
} else {
  console.log("  官网目录不存在，跳过门面数字校验（符合「官网可单独抽出部署」的约定）");
}
