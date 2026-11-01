// 把官网教程导出成一份 Markdown 手册（AI 小助手的知识库）。
//
// 这份 md 就是「skill」本身：小助手在回答前会从中检索最相关的小节塞进提示词，
// 所以它必须把 AI 写流程需要的东西写全——流程文件格式、全部节点的字段与默认值、
// 全部插件的安装参数与工具、以及教程原文。数据不手抄：
//   · 节点字段 ← src/lib/nodeCatalog.ts（scripts/gen-node-ref.mjs 生成 nodeRef.json）
//   · 字段说明 ← docs/nodeNotes.ts
//   · 插件 ← docs/pluginsData.ts
//   · 教程原文 ← docs/pages/*.tsx 的 t("中文", …)
//
// 用法：
//   node scripts/build-docs-skill.mjs           # 生成
//   node scripts/build-docs-skill.mjs --check   # 只检查是否过期（npm run check 用）

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "esbuild";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
// 只读 docs-content：官网要单独抽出去部署，主仓库不能依赖 MacRPA_website/。
// 教程正文由 gen-docs-content.mjs 从 pages/*.tsx 抽成 md 落在这里。
const CONTENT = path.join(ROOT, "docs-content");
const TUTORIAL = path.join(CONTENT, "tutorial");
const OUT = path.join(ROOT, "crates/macrpa-core/assets/docs-skill.md");

const KIND_ZH = {
  text: "文本",
  number: "数字",
  textarea: "多行文本",
  select: "下拉",
  bool: "开关",
  target: "界面元素",
  value: "值",
  lines: "多行列表",
  app: "应用",
  mcp_server: "插件",
  mcp_tool: "工具",
  email_account: "邮箱账号",
  flow: "流程",
  paths: "路径列表",
  point: "坐标",
  rect: "矩形",
};

const CATEGORY_TITLES = {
  ui: "界面操作",
  data: "数据处理",
  control: "流程控制",
  system: "文件与系统",
  tool: "联网工具",
  ai: "AI 节点",
  browser: "浏览器自动化",
  human: "通知与人工",
  ext: "流程组织与扩展",
};

/** 把值塞进单行：长数组/对象截断，避免手册里出现半屏 JSON */
function inline(v, max = 300) {
  if (v === null || v === undefined) return "null";
  if (typeof v === "string") return JSON.stringify(v);
  const s = JSON.stringify(v);
  return s.length > max ? s.slice(0, max) + "…" : s;
}

/** 与 nodesRef.tsx 的 hintOf 保持一致：专属 → 类型专属 → 通用 */
function hintOf(node, key, field) {
  if (field.hint) return field.hint.zh;
  return (
    NODE_NOTES.TYPE_NOTES[`${node.type}.${key}`]?.zh ??
    NODE_NOTES.FIELD_NOTES[key]?.zh ??
    ""
  );
}

// ---------------------------------------------------------------- 加载数据

let NODE_NOTES;
let PLUGS;

async function loadData() {
  const entry = path.join(os.tmpdir(), `macrpa-skill-${process.pid}.ts`);
  const out = path.join(os.tmpdir(), `macrpa-skill-${process.pid}.mjs`);
  fs.writeFileSync(
    entry,
    `import { FIELD_NOTES, TYPE_NOTES } from ${JSON.stringify(path.join(CONTENT, "nodeNotes.ts"))};
import { GROUPS, PLUGINS } from ${JSON.stringify(path.join(CONTENT, "pluginsData.ts"))};
import ref from ${JSON.stringify(path.join(CONTENT, "nodes.json"))};
export default { FIELD_NOTES, TYPE_NOTES, GROUPS, PLUGINS, ref };
`,
  );
  try {
    await build({
      entryPoints: [entry],
      bundle: true,
      format: "esm",
      platform: "node",
      outfile: out,
      logLevel: "silent",
    });
    const m = (await import(pathToFileURL(out).href)).default;
    NODE_NOTES = { FIELD_NOTES: m.FIELD_NOTES, TYPE_NOTES: m.TYPE_NOTES };
    PLUGS = { GROUPS: m.GROUPS, PLUGINS: m.PLUGINS };
    return m.ref;
  } finally {
    fs.rmSync(entry, { force: true });
    fs.rmSync(out, { force: true });
  }
}

// ---------------------------------------------------------------- 教程原文

const PAGE_TITLES = {
  basics: "基础与入门",
  concepts: "核心概念",
  nodesUi: "界面与系统节点",
  nodesData: "数据与网络节点",
  nodesAi: "AI、插件与扩展节点",
  productivity: "效率与实战",
  plugins: "插件市场",
  help: "疑难与帮助",
};

/**
 * 一篇教程 md → [{title, text}]，按 `## ` 切节。
 *
 * 教程正文是 gen-docs-content.mjs 从官网 pages/*.tsx 抽出来的纯 Markdown
 * （见 docs-content/tutorial/）。这里不再解析 TSX——官网要单独抽出去部署，
 * 手册生成不能依赖它。
 */
function proseOf(file) {
  const src = fs.readFileSync(path.join(TUTORIAL, file), "utf8");
  const base = path.basename(file, ".md");
  const page = PAGE_TITLES[base] ?? base;
  const chunks = src.split(/^## /m);
  const out = [];

  // 第一段是 `# 页名` + 该页的概述
  const head = (chunks.shift() ?? "").replace(/^# .*$/m, "").trim();
  if (head) out.push({ title: `${page} · 概述`, text: head });

  for (const c of chunks) {
    const nl = c.indexOf("\n");
    const title = (nl < 0 ? c : c.slice(0, nl)).trim();
    const body = (nl < 0 ? "" : c.slice(nl + 1)).trim();
    if (!body) continue;
    out.push({ title: `${page} · ${title || "小节"}`, text: body });
  }
  return out;
}

// ---------------------------------------------------------------- Markdown

function nodeSection(n) {
  const lines = [];
  const label = n.label.zh;
  lines.push(`### ${label}（\`${n.serializedType}\`）`);
  lines.push("");
  const tags = [];
  if (n.preset) {
    const fixed = Object.entries(n.fixed)
      .map(([k, v]) => `\`${k}="${v}"\``)
      .join("、");
    tags.push(`面板预设，JSON 里写 \`type: "${n.serializedType}"\`${fixed ? ` 并固定 ${fixed}` : ""}`);
  }
  if (n.hidden) tags.push("基础节点，节点面板里不显示，但可以直接写进流程 JSON");
  if (n.destructive) tags.push("写操作，会改动本机数据");
  if (tags.length) {
    lines.push(tags.map((t) => `> ${t}`).join("\n>\n"));
    lines.push("");
  }
  for (const note of n.notes ?? []) lines.push(`> ${note.zh}`, "");

  if (n.fields.length === 0) {
    lines.push("无参数。");
  } else {
    lines.push("参数：");
    for (const f of n.fields) {
      const kind = KIND_ZH[f.kind] ?? f.kind;
      const opts = f.options.length > 0 ? `；可选值 ${f.options.map((o) => `\`${o.value}\``).join(" / ")}` : "";
      const dflt = f.key in n.defaults ? `，默认 ${inline(n.defaults[f.key], 60)}` : "";
      const hint = hintOf(n, f.key, f);
      lines.push(`- \`${f.key}\`（${kind}${dflt}）：${hint || f.label.zh}${opts}`);
    }
  }
  lines.push("");

  const skeleton = { id: "n1", label, type: n.serializedType, ...n.defaults };
  lines.push("JSON 写法：", "", "```json", inline(skeleton, 500), "```", "");
  return lines.join("\n");
}

function pluginSection(p) {
  const lines = [`### ${p.name[0]}（\`${p.id}\`）`, ""];
  lines.push(`${p.summary[0]} 运行时：${p.runtime}；来源：${p.publisher}。`, "");
  if (p.inputs.length === 0) {
    lines.push("安装参数：无，安装即用。");
  } else {
    lines.push("安装参数：");
    for (const i of p.inputs) {
      lines.push(
        `- \`${i.key}\`（${i.required ? "必填" : "可选"}${i.secret ? "，密钥" : ""}）：${i.hint[0]} 示例：${i.example}`,
      );
    }
  }
  lines.push("", "常用工具（完整清单以应用里「测试连接」为准）：");
  for (const tool of p.tools) {
    lines.push(`- \`${tool.name}\` — ${tool.what[0]}（参数：${tool.params}）`);
  }
  if (p.recipe) {
    lines.push("", `用法示例（${p.recipe.title[0]}）：`, "", "```text", p.recipe.code, "```");
  }
  lines.push("");
  return lines.join("\n");
}

function buildSkill(ref) {
  const parts = [];
  parts.push(`# MacRPA 工作流手册

> 这是 MacRPA 内置 AI 小助手使用的知识库（skill），由 \`scripts/build-docs-skill.mjs\`
> 从 \`docs-content/\` 里的教程正文、节点参数表与插件数据生成。写流程时优先依据
> 这里的字段名、默认值与取值，不要凭记忆编造节点字段。生成时间不固定，内容跟着代码走。

## 怎么用这份手册

1. 用户要一条新流程：先确认触发方式、数据来源、输出位置，再选节点。
2. 节点字段名、类型、默认值一律以「节点参考」为准；字段直接摊在节点对象上，没有 \`data\` 层。
3. 写完必须自检：entry 存在、边两端存在、id 不重复、字段类型匹配（数字不加引号）。
4. 插件调用用 \`mcp_call\`，\`args\` 是 JSON **字符串**，里面可用 \`$变量\`。

## 流程文件格式（JSON）

顶层字段：

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| \`id\` | string | 否 | 流程 id，缺省自动补 |
| \`name\` | string | 否 | 流程名 |
| \`version\` | number | 否 | 固定 1 |
| \`description\` | string | 否 | 一句话说明 |
| \`variables\` | array | 否 | 初始变量 \`{name, value, description}\` |
| \`nodes\` | array | 是 | 节点列表，至少一个 |
| \`edges\` | array | 否 | \`{from, to, label?}\` |
| \`entry\` | string | 是 | 入口节点 id |
| \`triggers\` | array | 否 | 触发方式，缺省手动 |

节点对象 = 公共字段 + 该类型的字段，平铺在同一个对象里：

- \`id\`：流程内唯一，建议 start / step1 这类可读名字
- \`label\`：画布显示名
- \`type\`：节点类型（snake_case）；预设节点用基础类型 + 判别字段
- \`retry\`：\`{max_attempts, delay_ms, backoff}\`，backoff = none / linear / exponential
- \`on_error\`：\`abort\`（默认）/ \`continue\` / \`{"goto":"节点id"}\`
- \`position\`：\`[x, y]\`，可省略

边标签：无条件边不用 label；条件节点用 \`true\` / \`false\` 两条出边；循环体从循环节点指向体入口用 \`body\`，体尾连回循环节点；循环出口 / 拆分完成用 \`done\`；错误边用 \`error\`。

触发器：\`{"type":"manual"}\`、\`{"type":"schedule","cron":"0 9 * * *"}\`、\`{"type":"file_watch","path":"~/Desktop/in"}\`、\`{"type":"hotkey","combo":"cmd+shift+r"}\`、\`{"type":"login"}\`。

变量：字符串字段里写 \`$name\` 会在运行时替换；整串是 \`$var\` 时保留类型（表格 / 列表 / 数字）；嵌在文本里转成字符串；变量名可以是中文。

校验规则（不满足就渲染失败）：

1. \`nodes\` 非空，\`entry\` 必须指向存在的节点；
2. 节点 id 不重复；
3. 每条边的 from / to 都存在；
4. \`on_error.goto\`、循环节点的 \`body_entry\` 都存在；
5. 字段类型匹配（数字不写成字符串、布尔不写成 0/1）；
6. \`type\` 必须是已知类型，预设节点要带判别字段。

界面节点定位：\`target\` 是对象，\`selector.candidates\` 由拾取器生成；空 candidates 会在解析阶段失败，不要手写空 selector。浏览器节点用字符串选择器：CSS、\`text=登录\`、\`role=button[name="提交"]\`、\`xpath=//td[2]\`、\`a >>> b\`（穿透 shadow DOM）。

## 完整示例

\`\`\`json
{
  "id": "headlines",
  "name": "抓取头条并写入 Excel",
  "version": 1,
  "variables": [{ "name": "url", "value": "https://news.ycombinator.com", "description": "起始页" }],
  "nodes": [
    { "id": "start", "label": "打开网页", "type": "browser_open", "url": "$url", "headless": true },
    { "id": "wait", "label": "等待列表", "type": "browser_wait", "selector": ".titleline", "state": "visible", "timeout_ms": 15000 },
    { "id": "grab", "label": "抽取标题", "type": "browser_extract", "row": ".titleline", "columns": "标题=a\\n链接=a@href", "into": "rows" },
    { "id": "save", "label": "写入 Excel", "type": "mcp_call", "server": "office-excel", "tool": "excel_write", "args": "{\\"path\\":\\"~/Desktop/headlines.xlsx\\",\\"rows\\":\\"$rows\\"}", "into": "saved" }
  ],
  "edges": [
    { "from": "start", "to": "wait" },
    { "from": "wait", "to": "grab" },
    { "from": "grab", "to": "save" }
  ],
  "entry": "start",
  "triggers": [{ "type": "manual" }]
}
\`\`\`
`);

  // ---- 节点参考
  parts.push("## 节点参考\n");
  const cats = ref.categories.map((c) => c.key);
  for (const key of cats) {
    const list = ref.nodes.filter((n) => n.category === key);
    if (list.length === 0) continue;
    parts.push(`### 分类：${CATEGORY_TITLES[key] ?? key}\n`);
    for (const n of list) parts.push(nodeSection(n));
  }
  // 分类没在 categories 里的兜底
  const known = new Set(cats);
  const rest = ref.nodes.filter((n) => !known.has(n.category));
  for (const n of rest) parts.push(nodeSection(n));

  // ---- 插件
  parts.push("## 插件参考（MCP）\n");
  parts.push(
    "插件由「插件市场」安装，安装时可填参数；流程里用 \`mcp_call\` 节点调用：\n\n" +
      "\`\`\`json\n{ \"id\": \"call\", \"type\": \"mcp_call\", \"server\": \"sqlite\", \"tool\": \"read_query\", \"args\": \"{\\\"query\\\": \\\"SELECT 1\\\"}\", \"into\": \"rows\" }\n\`\`\`\n\n" +
      "\`args\` 是 JSON 字符串；结果存进 \`into\`，是 JSON 时用 \`$rows.字段\` 取值。Agent 节点也可以在工具白名单里写 \`mcp:插件id.工具名\`。\n",
  );
  for (const g of PLUGS.GROUPS) {
    const list = PLUGS.PLUGINS.filter((p) => p.group === g.key);
    if (list.length === 0) continue;
    parts.push(`### 插件分类：${g.title[0]}\n`);
    for (const p of list) parts.push(pluginSection(p));
  }

  // ---- 教程原文
  parts.push("## 教程原文\n");
  const files = fs
    .readdirSync(TUTORIAL)
    .filter((f) => f.endsWith(".md"))
    .sort();
  for (const file of files) {
    for (const s of proseOf(file)) {
      parts.push(`### ${s.title}\n`);
      parts.push(s.text + "\n");
    }
  }

  return parts.join("\n");
}

const ref = await loadData();
const md = buildSkill(ref);
const banner = `<!-- 由 scripts/build-docs-skill.mjs 生成，勿手改。节点数 ${ref.nodes.length}，插件数 ${PLUGS.PLUGINS.length}。 -->\n`;

if (process.argv.includes("--check")) {
  const old = fs.existsSync(OUT) ? fs.readFileSync(OUT, "utf8") : "";
  if (old !== banner + md) {
    console.error("✗ 手册已过期：运行 `npm run docs:skill` 重新生成");
    process.exit(1);
  }
  console.log(`✓ 手册与教程 / 节点目录一致（${ref.nodes.length} 节点 · ${PLUGS.PLUGINS.length} 插件）`);
} else {
  fs.mkdirSync(path.dirname(OUT), { recursive: true });
  fs.writeFileSync(OUT, banner + md);
  const kb = fs.statSync(OUT).size;
  console.log(
    `✓ 已生成 ${path.relative(ROOT, OUT)}（${ref.nodes.length} 节点 · ${PLUGS.PLUGINS.length} 插件 · ${(kb / 1024).toFixed(1)} KB）`,
  );
}
