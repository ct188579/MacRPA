#!/usr/bin/env node
// 节点可用性审计。
//
// 和 `check-inventory.mjs` 的分工：
//   · check-inventory 管**契约**——前后端条目是否对齐、文档数字是否过期。它不问"能不能跑"。
//   · 本脚本管**能不能真的用**——引擎分支在不在、演练模式有没有拦住副作用、
//     依赖的配置 / 权限 / 外部命令在本机是否具备。
//
// 为什么需要它：`cargo build` 通过只证明 match 是穷尽的（Rust 保证每个变体都有分支），
// 但**不证明这个分支有意义**。一个节点可能分支写了却在演练模式下真去滚窗口、
// 也可能要 AI Key 而用户没配——这两种情况编译和单测都不会报，只有真跑才暴露。
//
// 节点清单读 `docs-content/nodes.json`（生成物），不解析 nodeCatalog.ts：
// 29 个预设节点的 category 藏在工厂函数的默认参数里，正则读不出来，
// 而 nodes.json 是 TS 模块跑出来的，`serializedType` 还直接给出对应的 Rust 类型。
//
// 用法：
//   node scripts/audit-nodes.mjs            # 报告
//   node scripts/audit-nodes.mjs --strict   # 有不可用项时退出码 1（CI 用）

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const STRICT = process.argv.includes("--strict");
const read = (rel) => readFileSync(join(ROOT, rel), "utf8");

// ---------------------------------------------------------------- 源码解析

/** flow.rs 的 type_name 映射：type_name -> Rust 变体名 */
function parseTypeNames() {
  const src = read("crates/macrpa-core/src/flow.rs");
  const start = src.indexOf("pub fn type_name(&self) -> &'static str {");
  const end = src.indexOf("\n    }", start);
  const map = new Map();
  for (const m of src.slice(start, end).matchAll(
    /NodeKind::(\w+)\s*(?:\{[^}]*\})?\s*=>\s*"([a-z0-9_]+)"/g
  )) {
    map.set(m[2], m[1]);
  }
  return map;
}

/**
 * 引擎里每个 match 分支的源码片段。
 *
 * 两个坑：
 *   1. 只认 12 空格缩进的 `NodeKind::`——臂内部还有嵌套 match（浏览器 action、
 *      agent 子动作），缩进不同，混进来会把一个节点的依赖算到另一个头上。
 *   2. 必须在 `#[cfg(test)]` 之前截断。测试里也有一堆 12 空格缩进的
 *      `NodeKind::AgentMemory {`（造夹具），不截断会让 AgentMemory 出现四份。
 */
function parseEngineArms() {
  const src = read("crates/macrpa-core/src/engine.rs");
  const fnStart = src.indexOf("fn exec_node(");
  const testStart = src.indexOf("#[cfg(test)]", fnStart);
  const region = src.slice(fnStart, testStart);

  const hits = [...region.matchAll(/^ {12}NodeKind::(\w+)/gm)];
  // 最后一个臂的 body 会延伸到区段末尾（后面是辅助函数），按 match 收尾截掉
  const tail = region.indexOf("\n        }\n    }", hits.at(-1).index);
  const arms = new Map();
  hits.forEach((h, i) => {
    const end = i + 1 < hits.length ? hits[i + 1].index : tail > 0 ? tail : region.length;
    // 同一变体可能有多臂（按字段值再分派），合并起来看依赖
    arms.set(h[1], (arms.get(h[1]) ?? "") + region.slice(h.index, end));
  });

  // 跟一层委托：`BrowserOpen => self.exec_browser_open(...)` 这种臂里什么都没有，
  // 拦截和副作用都在辅助函数里。不跟就会把 6 个浏览器节点全报成"演练会真的动手"。
  // 只跟一层——再深的调用链靠读代码，脚本不假装懂整个调用图。
  for (const [variant, body] of arms) {
    const calls = [...body.matchAll(/self\.(\w+)\(/g)].map((m) => m[1]);
    let extra = "";
    for (const fn of new Set(calls)) {
      const at = src.indexOf(`fn ${fn}(`);
      if (at < 0) continue;
      // 取到下一个顶层方法为止。方法可能是 `pub fn` / `async fn`；
      // 只找 `    fn ` 会越过这些方法，把后续节点的权限依赖串进当前节点。
      const nextMethod = /\n    (?:(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn )/.exec(
        src.slice(at + 1),
      );
      const methodEnd = nextMethod ? at + 1 + nextMethod.index : -1;
      // Rust 的文档注释位于方法签名之前；截在注释起点，避免把下一方法的
      // 示例/说明（例如 `screencapture`）误算成当前方法的依赖。
      const docsEnd = src.indexOf("\n    ///", at + 1);
      const next = [methodEnd, docsEnd].filter((i) => i > 0).sort((a, b) => a - b)[0] ?? -1;
      extra += src.slice(at, next > 0 ? next : at + 4000);
    }
    if (extra) arms.set(variant, body + "\n" + extra);
  }
  return arms;
}

/**
 * 判定依据必须是**真实 API 调用**，不能是任何出现过的词。
 *
 * 踩过两次：`屏幕` 出现在「仅屏幕」这句提示文案里，把「桌面唤醒」误判成要屏幕录制；
 * `capture_` 命中了 `re.capture_names()`，把纯计算的「正则提取」误判成要截图。
 */
const PERM_DEPS = [
  [/self\.ax\.|AxAction::/, "accessibility", "辅助功能"],
  [/capture_screen|capture_to_clipboard|screenshot::|screencapture/, "screen", "屏幕录制"],
];

/**
 * 配置依赖。`soft` = 没配也不会失败，只是能力降级。
 *
 * 只有向量库是软的：`ai::embed` 报错时引擎会转去 `vector_store_keyword`，
 * 用关键词检索兜底并在结果里说明（服务商没有 `/embeddings` 很常见）。
 * 其余几个没配就是硬失败——节点直接报「未配置」。
 */
const CONFIG_DEPS = [
  [/opts\.ai_image/, "image", "生图模型", false],
  [/opts\.ai_video/, "video", "生视频模型", false],
  [/opts\.ai_embed/, "embed", "向量模型", true],
  [/opts\.ai\b/, "text", "AI 对话模型", false],
  [/opts\.email/, "email", "邮件账号", false],
  [/opts\.webhooks/, "webhook", "Webhook 通道", false],
  [/opts\.bark/, "bark", "Bark 设备 Key", false],
];

/** 有这些就说明分支会动外部世界；没配 dry_run 拦截 = 演练会真的动手 */
const SIDE_EFFECT = [
  /Command::new\(/,
  /fs::write\(|fs::remove|fs::create_dir|fs::rename|fs::copy/,
  /\.perform\(/,
  /capture_screen|capture_to_clipboard|screenshot::/,
  /reqwest|http::/,
];

/**
 * 分支只是调用辅助模块、真正的外部命令藏在模块里的情况。
 *
 * 不做通用传递分析——那要读整个调用图，收益不抵复杂度。这里只登记**已经确认**
 * 的几条，每条写清触发条件和「关掉就没事」的开关：漏登记的表现是"依赖没报出来"，
 * 比误报安全，但也要在加新节点时补。
 */
const INDIRECT_DEPS = new Map([
  // 转封装是可选项：关掉「转封装」就只留 .ts，不需要 ffmpeg
  ["m3u8", [{ bin: "ffmpeg", optional: true, when: "开启「转封装成 mp4」时" }]],
]);

// ---------------------------------------------------------------- 本机探针

const DATA = join(homedir(), "Library/Application Support/MacRPA");

function probeCommands(names) {
  const out = new Map();
  for (const c of names) {
    try {
      execFileSync("/usr/bin/which", [c], { stdio: "pipe" });
      out.set(c, true);
    } catch {
      out.set(c, false);
    }
  }
  return out;
}

function probeConfig() {
  const p = join(DATA, "settings.json");
  const empty = { text: false, image: false, video: false, embed: false, email: false, webhook: false, bark: false };
  if (!existsSync(p)) return { ...empty, model: "", host: "", present: false };
  const d = JSON.parse(readFileSync(p, "utf8"));
  const filled = (o) => !!(o && typeof o === "object" && o.api_key && o.base_url);
  return {
    text: filled(d),
    image: filled(d.image),
    video: filled(d.video),
    embed: filled(d.embed),
    email: Array.isArray(d.email) && d.email.length > 0,
    webhook: Array.isArray(d.webhooks) && d.webhooks.length > 0,
    bark: !!(d.bark && d.bark.key),
    model: d.model ?? "",
    host: d.base_url ?? "",
    present: true,
  };
}

function probePlugins() {
  const p = join(DATA, "mcp-servers.json");
  if (!existsSync(p)) return [];
  return JSON.parse(readFileSync(p, "utf8")).filter((s) => s.enabled).map((s) => s.id);
}

// ---------------------------------------------------------------- 主流程

const typeNames = parseTypeNames();
const arms = parseEngineArms();
const manifest = JSON.parse(read("docs-content/nodes.json"));

// 生成物过期 = 审计的是上一版清单。宁可先报出来，也不要给一份看着新鲜的旧结论
const manifestAt = statSync(join(ROOT, "docs-content/nodes.json")).mtimeMs;
const catalogAt = statSync(join(ROOT, "src/lib/nodeCatalog.ts")).mtimeMs;
const staleManifest = manifestAt < catalogAt;

const cfg = probeConfig();
const plugins = probePlugins();
const chrome = existsSync("/Applications/Google Chrome.app") || existsSync(`${homedir()}/Applications/Google Chrome.app`);

const nodes = manifest.nodes.filter((n) => !n.hidden && !n.unimplemented && n.type !== "placeholder");
const rows = [];
const structural = [];

for (const n of nodes) {
  const flowType = n.serializedType ?? n.type;
  const variant = typeNames.get(flowType);
  const body = variant ? arms.get(variant) : undefined;
  const row = {
    type: n.type,
    label: n.label?.zh ?? n.type,
    category: n.category ?? "other",
    preset: !!n.preset,
    variant: variant ?? null,
    hasArm: !!body,
    config: [],
    perms: [],
    cmds: [],
    dryRunMissing: false,
    optional: [],
    needsBrowser: n.category === "browser",
  };

  if (!body) {
    structural.push(`${n.type}（serializedType=${flowType}）在引擎里找不到分支`);
    rows.push(row);
    continue;
  }

  for (const [re, key, label, soft] of CONFIG_DEPS) if (re.test(body)) row.config.push({ key, label, soft });
  for (const [re, key, label] of PERM_DEPS) if (re.test(body)) row.perms.push({ key, label });
  for (const m of body.matchAll(/Command::new\("([^"]+)"\)/g)) {
    const bin = m[1].replace(/^\/.*\//, "");
    if (!row.cmds.includes(bin)) row.cmds.push(bin);
  }
  row.optional = INDIRECT_DEPS.get(n.type) ?? [];
  row.hasDryRun = body.includes("dry_run");
  row.dryRunMissing = SIDE_EFFECT.some((re) => re.test(body)) && !row.hasDryRun;

  rows.push(row);
}

// ---------------------------------------------------------------- 输出

const requiredCmds = [...new Set(rows.flatMap((r) => r.cmds))];
const optionalCmds = [...new Set(rows.flatMap((r) => r.optional.map((d) => d.bin)))]
  .filter((c) => !requiredCmds.includes(c));
const cmds = probeCommands([...requiredCmds, ...optionalCmds]);
const missingCmds = requiredCmds.filter((c) => !cmds.get(c));
const missingOptional = optionalCmds.filter((c) => !cmds.get(c));
const mark = (b) => (b ? "✓" : "✗");

console.log(`\n节点可用性审计 · ${rows.length} 个可用节点`);
if (staleManifest) {
  console.log("  ⚠ docs-content/nodes.json 比 nodeCatalog.ts 旧，先把两者手动同步（或让 AI 同步）再看结论");
}

console.log("\n本机环境");
console.log(`  AI 对话模型    ${mark(cfg.text)} ${cfg.text ? `${cfg.host} · ${cfg.model}` : "未配置「设置 → AI」"}`);
console.log(`  生图模型      ${mark(cfg.image)} ${cfg.image ? "已配置" : "未配置 → AI 生图不可用"}`);
console.log(`  生视频模型    ${mark(cfg.video)} ${cfg.video ? "已配置" : "未配置 → AI 文生视频不可用"}`);
console.log(`  向量模型      ${mark(cfg.embed)} ${cfg.embed ? "已配置" : "未配置 → 向量库退回本地词频检索"}`);
console.log(`  邮件账号      ${mark(cfg.email)} ${cfg.email ? "已配置" : "未配置 → 收/发邮件不可用"}`);
console.log(`  Webhook 通道  ${mark(cfg.webhook)} ${cfg.webhook ? "已配置" : "未配置 → Webhook 推送不可用"}`);
console.log(`  Bark Key      ${mark(cfg.bark)} ${cfg.bark ? "已配置" : "未配置 → Bark 推送不可用"}`);
console.log(`  MCP 插件      ${mark(plugins.length > 0)} ${plugins.length ? `${plugins.length} 个：${plugins.join(" / ")}` : "一个都没装"}`);
console.log(`  外部命令      ${mark(missingCmds.length === 0)} ${missingCmds.length ? `缺 ${missingCmds.join(" / ")}` : `都在（${requiredCmds.join(" / ")}）`}`);
if (optionalCmds.length) {
  console.log(
    `  可选命令      ${mark(missingOptional.length === 0)} ${
      missingOptional.length ? `缺 ${missingOptional.join(" / ")}（只影响对应节点的可选项）` : "都在"
    }`
  );
}
console.log(`  Chrome        ${mark(chrome)} ${chrome ? "已安装（CDP 自动化可用）" : "未安装 → 浏览器节点不可用"}`);

const byCat = new Map();
for (const r of rows) {
  if (!byCat.has(r.category)) byCat.set(r.category, []);
  byCat.get(r.category).push(r);
}
const catName = new Map(manifest.categories.map((c) => [c.key, c.zh]));

console.log("\n按分类");
for (const [cat, list] of [...byCat].sort((a, b) => b[1].length - a[1].length)) {
  const dep = list.filter((r) => r.config.length || r.perms.length || r.cmds.length).length;
  console.log(`  ${(catName.get(cat) ?? cat).padEnd(6, "　")} ${String(list.length).padStart(3)} 个，${dep} 个有前置依赖`);
}

const blocked = rows.filter((r) => {
  if (!r.hasArm) return true;
  if (r.config.some((c) => !c.soft && !cfg[c.key])) return true;
  if (r.cmds.some((c) => cmds.get(c) === false)) return true;
  if (r.needsBrowser && !chrome) return true;
  return false;
});

// 只差软依赖的：能跑，但能力打折。单列一栏，别和"跑不起来"混在一起
const degraded = rows.filter(
  (r) =>
    !blocked.includes(r) && r.config.some((c) => c.soft && !cfg[c.key])
);

console.log(`\n当前环境可直接使用：${rows.length - blocked.length} 个 / ${rows.length}`);
if (blocked.length) {
  console.log(`当前环境不可用：${blocked.length} 个`);
  for (const r of blocked) {
    const why = [];
    if (!r.hasArm) why.push("引擎无分支");
    for (const c of r.config) if (!c.soft && !cfg[c.key]) why.push(`${c.label}未配置`);
    for (const c of r.cmds) if (cmds.get(c) === false) why.push(`缺命令 ${c}`);
    if (r.needsBrowser && !chrome) why.push("缺 Chrome");
    console.log(`  · ${r.label}（${r.type}）：${why.join("；")}`);
  }
}
if (degraded.length) {
  console.log(`\n能跑但降级：${degraded.length} 个`);
  for (const r of degraded) {
    const c = r.config.find((x) => x.soft && !cfg[x.key]);
    console.log(`  · ${r.label}（${r.type}）：没配${c.label}，会退回关键词检索（配好后自动升级）`);
  }
}

const dryRisk = rows.filter((r) => r.dryRunMissing);
console.log(`\n演练模式不拦副作用：${dryRisk.length} 个`);
for (const r of dryRisk) console.log(`  · ${r.label}（${r.type}）—— 演练会真的动手`);

// 「等待」不算副作用（不改任何状态），所以不列进上面那一栏。但它会真的等满超时：
// 演练一个带 30s 等待的流程照样要 30s，用户容易误以为卡住了。这是设计选择不是缺陷
// ——等待类节点在演练里跑真逻辑，才能验证"元素到底在不在"。
const waiting = rows.filter((r) => !r.hasDryRun && /^wait_/.test(r.type));
if (waiting.length) {
  console.log(`演练仍会真实等待：${waiting.length} 个（${waiting.map((r) => r.label).join(" / ")}）`);
}

const permRows = rows.filter((r) => r.perms.length);
console.log(`\n需要 macOS 权限：${permRows.length} 个`);
const byPerm = new Map();
for (const r of permRows) {
  for (const p of r.perms) {
    if (!byPerm.has(p.label)) byPerm.set(p.label, []);
    byPerm.get(p.label).push(r.label);
  }
}
for (const [label, list] of byPerm) {
  console.log(`  ${label}（${list.length}）：${list.join(" / ")}`);
}
if (permRows.length) {
  // TCC 授权状态查不到：AXIsProcessTrusted 只对**本进程**有意义，
  // 脚本进程的答案和打包后的 App 不是一回事。宁可说清，也不给一个错的 ✓。
  console.log("  （授权状态要在 App 的「设置 → 权限」里看，命令行查不到本机对 App 的授权）");
}

const browserRows = rows.filter((r) => r.needsBrowser);
if (browserRows.length) {
  console.log(
    `\n浏览器节点：${browserRows.length} 个共用一条会话（Chrome 走 CDP，Safari 走 safaridriver / WebDriver），流程必须以「打开浏览器」开头`,
  );
}

if (structural.length) {
  console.log(`\n结构问题：${structural.length} 处`);
  for (const s of structural) console.log(`  · ${s}`);
}

console.log("");
if (STRICT && (blocked.length || structural.length || dryRisk.length)) process.exit(1);
