// 生成「插件工具示例参数」表（src/lib/mcpPresets.ts）。
//
// 为什么需要它：MCP 工具的真实参数 Schema 只有「测试连接」之后才拿得到。
// 没探测过的服务在左侧面板里只剩一行服务名、args 是 `{}`，用户根本不知道
// 该填 query 还是 path。这里用官网插件文档（pluginsData.ts 的 tools[].params）
// 生成一份示例参数：装上插件就能拖出「带示例值」的节点，改完值即可跑。
//
// 数据不手抄：参数名同样来自 docs-content/pluginsData.ts，改文档 → 重新生成 → 两边一致。
//
// 用法：
//   node scripts/gen-mcp-presets.mjs           # 生成
//   node scripts/gen-mcp-presets.mjs --check   # 只检查是否过期（npm run check 用）

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "esbuild";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
// 权威源在 docs-content（website 要单独抽出去部署，主仓库不能依赖它）
const CONTENT = path.join(ROOT, "docs-content");
const OUT = path.join(ROOT, "src/lib/mcpPresets.ts");

// ---------------------------------------------------------------- 示例值

/** 按参数名给一个"看起来像真的"示例值。用户要改的是值，不是拼参数名。 */
const SAMPLES = {
  query: "MacRPA 是什么",
  pattern: "报表",
  keywords: "咖啡",
  topic: "hooks",
  prompt: "用一句话介绍 MacRPA",
  message: "hello",
  insight: "本周订单比上周多 12%",
  thought: "先确认输入文件是否存在",
  text: "示例文本",
  title: "示例标题",
  summary: "每周例会",
  body: "正文内容",
  description: "任务说明",
  content: '{"text":"你好"}',
  url: "https://example.com",
  uri: "/Users/you/Documents/年报.pdf",
  "function": "() => document.title",
  script: "document.title",
  path: "/Users/you/Documents/report.txt",
  filepath: "/Users/you/Documents/报表.xlsx",
  source: "/Users/you/Documents/a.txt",
  destination: "上海",
  repo_path: "/Users/you/code/my-project",
  owner: "your-name",
  repo: "macrpa",
  libraryName: "react",
  context7CompatibleLibraryID: "/facebook/react",
  address: "北京市朝阳区望京",
  city: "北京",
  location: "116.397,39.909",
  origins: "116.397,39.909,北京市朝阳区望京",
  origin: "北京市朝阳区望京",
  max_results: 5,
  limit: 10,
  max_count: 10,
  radius: 1000,
  max_length: 5000,
  start_index: 0,
  max_depth: 1,
  thoughtNumber: 1,
  totalThoughts: 3,
  nextThoughtNeeded: true,
  tokens: 2000,
  maxTokens: 1024,
  duration: 1,
  steps: 3,
  a: 1,
  b: 2,
  index: 0,
  pull_number: 1,
  head: 20,
  tail: 20,
  raw: false,
  onlyMainContent: true,
  sheet_name: "订单",
  start_cell: "A1",
  end_cell: "C10",
  cell: "A1",
  formula: "=SUM(A1:A10)",
  format: { font: { bold: true } },
  data_range: "A1:C10",
  chart_type: "bar",
  target_cell: "E2",
  table_name: "orders",
  table_id: "tbl示例",
  app_token: "bascn示例",
  fields: { 标题: "示例" },
  filter: {},
  document_id: "doxcn示例",
  folder_token: "fldcn示例",
  calendar_id: "primary",
  start_time: "2026-01-01T09:00:00+08:00",
  end_time: "2026-01-01T10:00:00+08:00",
  receive_id_type: "open_id",
  receive_id: "ou_示例",
  msg_type: "text",
  container_id_type: "chat",
  container_id: "oc_示例",
  page_id: "页面 ID",
  block_id: "block ID",
  parent: { page_id: "页面 ID" },
  properties: { title: [{ text: { content: "示例标题" } }] },
  children: [],
  sorts: [],
  database_id: "database ID",
  search_depth: "basic",
  topic: "general",
  // ⚠️ 必须留空。这里写死任何域名都会让**每一次**搜索都被限制在该站内：
  // 曾经填过 ["www.bing.com"]，结果 tavily_search 永远只返回 Bing 的站内页面，
  // 用户搜「kimi 最新的模型」拿回来的是一堆 Bing 词典/翻译页——看着像接口坏了，
  // 其实是示例参数把搜索范围锁死了。示例值只该是"可改的占位"，不能带倾向。
  include_domains: [],
  exclude_domains: [],
  include_raw_content: false,
  include_images: false,
  include_image_descriptions: false,
  include_favicon: false,
  extract_depth: "basic",
  time_range: "",
  start_date: "",
  end_date: "",
  country: "",
  exact_match: false,
  formats: ["markdown"],
  timezone: "Asia/Shanghai",
  source_timezone: "America/New_York",
  target_timezone: "Asia/Shanghai",
  time: "2026-01-01T09:00:00",
  element: "搜索框",
  ref: "e12",
  uid: "1_3",
  value: "示例文本",
  filename: "screenshot.png",
  action: "list",
  selector: "#login",
  name: "示例名称",
  id: "abc123",
  state: "open",
  branch: "main",
  branch_name: "feature/x",
  base_branch: "main",
  from_branch: "main",
  revision: "HEAD",
  entityType: "项目",
  relationType: "related",
};

const ARRAY_SAMPLES = {
  paths: ["/Users/you/Documents/report.txt"],
  files: ["/Users/you/Documents/report.txt"],
  urls: ["https://example.com"],
  names: ["日报流程"],
  ids: ["abc123"],
  entityNames: ["日报流程"],
};

/** 统一小写查表，但写进 JSON 的键保持文档里的写法 */
const LOW = Object.fromEntries(
  Object.entries({ ...SAMPLES, ...ARRAY_SAMPLES }).map(([k, v]) => [k.toLowerCase(), v])
);

/** 没有合适示例时用这个标记，argsOf 会整条跳过——比塞 "示例" 更不误导 */
const SKIP = Symbol("skip");

function sampleFor(name, over) {
  // 插件自己的示例优先：同一个参数名在不同插件里含义不同
  // （office 的 path 是 .xlsx，markitdown 的是任意文件）
  if (over && name in over) return over[name];
  return SAMPLES[name] ?? LOW[name.toLowerCase()];
}

/** 数组参数的示例；返回 undefined 表示"文档没说，别瞎填" */
function arraySampleFor(name, over) {
  const v = (over && name in over ? over[name] : undefined) ?? ARRAY_SAMPLES[name] ?? LOW[name.toLowerCase()];
  return Array.isArray(v) ? v : undefined;
}

// ---------------------------------------------------------------- 参数串解析

/** 去掉 "（网址或本地路径）" 这类中文注解和两侧空白 */
function clean(tok) {
  return tok
    .replace(/（[^）]*）/g, "")
    .replace(/\([^)]*\)/g, "")
    .trim();
}

/** 按顶层逗号切分：`a, b[{c,d}]` → ["a", "b[{c,d}]"] */
function splitTop(s) {
  const out = [];
  let depth = 0;
  let cur = "";
  for (const ch of s) {
    if (ch === "[" || ch === "{") depth++;
    if (ch === "]" || ch === "}") depth--;
    if (ch === "," && depth === 0) {
      out.push(cur);
      cur = "";
    } else {
      cur += ch;
    }
  }
  if (cur.trim()) out.push(cur);
  return out;
}

/** 解析一组字段（`name`, `name?`, `name[]`, `name[{a,b[]}]`） */
function parseFields(src) {
  const fields = [];
  for (const raw of splitTop(src)) {
    let tok = clean(raw);
    if (!tok || tok === "…" || tok === "—" || tok === "-") continue;
    const optional = tok.endsWith("?");
    if (optional) tok = tok.slice(0, -1);
    const bracket = tok.indexOf("[");
    const name = bracket < 0 ? tok : tok.slice(0, bracket);
    const rest = bracket < 0 ? "" : tok.slice(bracket);
    fields.push({ name, rest, optional });
  }
  return fields;
}

function valueFor(field, over) {
  const { name, rest, optional } = field;
  /** 找不到合适示例：必填给个占位，可选直接不出现（避免"示例"这种假值） */
  const fallback = (v, blank) =>
    v !== undefined && v !== "" ? v : optional ? SKIP : blank;

  if (!rest) return fallback(sampleFor(name, over), "示例");

  // 数组：`[]` / `[][]` / `[{...}]`
  if (rest.startsWith("[{")) {
    const inner = rest.slice(2, rest.lastIndexOf("}"));
    return [objectOf(inner, over)];
  }
  if (rest.startsWith("[[")) return [[sampleFor(name, over) ?? "示例"]];
  if (rest.startsWith("[]")) return fallback(arraySampleFor(name, over), ["示例"]);
  return fallback(sampleFor(name, over), "示例");
}

function objectOf(src, over) {
  const obj = {};
  for (const f of parseFields(src)) {
    const v = valueFor(f, over);
    if (v !== SKIP) obj[f.name] = v;
  }
  return obj;
}

function argsOf(params, over) {
  if (!params || params === "—") return {};
  const obj = {};
  for (const f of parseFields(params)) {
    const v = valueFor(f, over);
    if (v !== SKIP) obj[f.name] = v;
  }
  return obj;
}

// ---------------------------------------------------------------- 加载文档数据

async function loadPlugins() {
  const entry = path.join(os.tmpdir(), `macrpa-presets-${process.pid}.ts`);
  const out = path.join(os.tmpdir(), `macrpa-presets-${process.pid}.mjs`);
  fs.writeFileSync(
    entry,
    `import { PLUGINS } from ${JSON.stringify(path.join(CONTENT, "pluginsData.ts"))};
export default PLUGINS;
`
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
    return (await import(pathToFileURL(out).href)).default;
  } finally {
    fs.rmSync(entry, { force: true });
    fs.rmSync(out, { force: true });
  }
}

// ---------------------------------------------------------------- 生成

function render(plugins) {
  const servers = plugins.map((p) => {
    const tools = p.tools.map((tool) => ({
      name: tool.name,
      what: tool.what[0],
      params: tool.params,
      args: argsOf(tool.params, p.samples),
    }));
    return { id: p.id, tools };
  });

  const body = servers
    .map(
      (s) => `  ${JSON.stringify(s.id)}: [
${s.tools
  .map(
    (t) => `    {
      name: ${JSON.stringify(t.name)},
      what: ${JSON.stringify(t.what)},
      params: ${JSON.stringify(t.params)},
      args: ${JSON.stringify(t.args, null, 2).replace(/\n/g, "\n      ")},
    },`
  )
  .join("\n")}
  ],`
    )
    .join("\n");

  return `// 由 scripts/gen-mcp-presets.mjs 生成，勿手改。
//
// 插件还没点过「测试连接」时，左侧「已安装插件」用它列出工具并预填示例参数：
// 参数名取自官网插件文档（pluginsData.ts），值只是可编辑的示例。
// 探测成功后一律以服务端真实 Schema 为准。

export interface McpPresetTool {
  name: string;
  /** 一句话说明（文档原文） */
  what: string;
  /** 关键参数（文档原文，便于在提示里展示） */
  params: string;
  /** 示例参数：用户改值即可运行 */
  args: Record<string, unknown>;
}

export const MCP_PRESETS: Record<string, McpPresetTool[]> = {
${body}
};
`;
}

const plugins = await loadPlugins();
const content = render(plugins);

if (process.argv.includes("--check")) {
  const old = fs.existsSync(OUT) ? fs.readFileSync(OUT, "utf8") : "";
  if (old !== content) {
    console.error("✗ src/lib/mcpPresets.ts 与 pluginsData.ts 不一致，请运行 npm run docs:presets");
    process.exit(1);
  }
  const count = Object.values(plugins.reduce((a, p) => ({ ...a, [p.id]: p.tools }), {})).reduce(
    (n, ts) => n + ts.length,
    0
  );
  console.log(`✓ 插件示例参数一致（${plugins.length} 插件 · ${count} 工具）`);
} else {
  fs.writeFileSync(OUT, content);
  console.log(`✓ 已生成 ${path.relative(ROOT, OUT)}`);
}
