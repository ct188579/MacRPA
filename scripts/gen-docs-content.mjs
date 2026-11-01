// 把「教程正文」和「手写文档源」同步进 docs-content/。
//
// 为什么需要这一步：AI 小助手的手册（build-docs-skill.mjs）必须在**不依赖
// MacRPA_website/** 的前提下生成——官网将来要单独抽出去开源部署。但教程正文
// 现在长在官网的 pages/*.tsx 里（React 组件，中英双语交织），没法直接给 Rust
// 侧读。所以这里把中文正文抽成纯 Markdown 落到 docs-content/tutorial/，
// 手册只读那份 md。
//
// 两个方向都在这个脚本里：
//   1. pages/*.tsx  →  docs-content/tutorial/*.md      （抽取，官网还在时才做）
//   2. docs-content/{nodeNotes,pluginsData}.ts → 官网副本（复制，官网还在时才做）
// 第 2 步是为了让 website 能整体拷走独立运行：它是消费者，不该是唯一副本。
//
// 用法：
//   node scripts/gen-docs-content.mjs           # 同步
//   node scripts/gen-docs-content.mjs --check   # 只检查是否过期

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const CONTENT = path.join(ROOT, "docs-content");
const TUTORIAL = path.join(CONTENT, "tutorial");
const SITE = path.join(ROOT, "MacRPA_website/src/docs");

/** 官网已被单独抽走时，两个方向都无事可做 */
const sitePresent = fs.existsSync(path.join(SITE, "pages"));

const PAGE_TITLES = {
  basics: "基础与入门",
  concepts: "核心概念",
  flowJson: "流程文件格式",
  nodesUi: "界面与系统节点",
  nodesData: "数据与网络节点",
  nodesAi: "AI、插件与扩展节点",
  nodesRef: "节点参数总表",
  customNodes: "自定义节点",
  productivity: "效率与实战",
  plugins: "插件市场",
  help: "疑难与帮助",
};

const CJK = /[\u3400-\u4dbf\u4e00-\u9fff]/;

// ---------------------------------------------------------------- 从 TSX 抽文本
//
// 教程页面是 React 组件，正文都写在 t("中文", "English") 里。这里只认带中文的
// 那个字面量——英文那份是给英文站的，进手册只会稀释检索。
// 不用正则一把梭：字符串里可能有转义引号和模板字符串，逐字符读才不出错。

function readStringLiteral(src, start) {
  let i = start;
  while (i < src.length && /\s/.test(src[i])) i++;
  const quote = src[i];
  if (quote !== '"' && quote !== "'" && quote !== "`") return null;
  i++;
  let out = "";
  while (i < src.length) {
    const ch = src[i];
    if (ch === "\\") {
      const next = src[i + 1];
      if (next === "n") out += "\n";
      else if (next === "t") out += "\t";
      else if (next === "r") out += "";
      else if (next === "\\") out += "\\";
      else if (next === '"' || next === "'" || next === "`") out += next;
      else out += next ?? "";
      i += 2;
      continue;
    }
    if (ch === quote) return [out, i + 1];
    if (ch === "\n" && quote !== "`") return [out, i];
    out += ch;
    i++;
  }
  return [out, i];
}

/**
 * `t(<>…</>, <>…</>)` 形式：参数是 JSX fragment，没有字符串字面量。
 *
 * 早期只认字面量，这种写法会被**整段静默丢弃**——官网渲染正常，手册里却少了
 * 一整节正文。文档正文里 fragment 只用来夹 `<B>` / `<C>` 这类强调标签，
 * 所以这里做「剥标签取文本」就够了，不引 JSX 解析器。
 *
 * 返回 `[text, nextIndex]`，与 `readStringLiteral` 同形。
 */
function readJsxText(src, start) {
  let i = start;
  while (i < src.length && /\s/.test(src[i])) i++;
  // 只处理顶层 `<>…</>`；`t(<SomeComp/>)` 这种交给别处，不猜
  if (src[i] !== "<" || src[i + 1] !== ">") return null;
  const close = src.indexOf("</>", i + 2);
  if (close < 0) return null;
  const raw = src.slice(i + 2, close);
  return [stripJsx(raw), close + 3];
}

/** 去掉 JSX 标签与表达式，留下人能读的文本 */
function stripJsx(raw) {
  const text = raw
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, " ") // {/* 注释 */}
    .replace(/\{\s*"\s*"\s*\}/g, " ") // {" "}
    .replace(/<[^>]*>/g, "") // <B> </B> <br/>
    .replace(/\{[^{}]*\}/g, " ") // 其余表达式：保守丢弃，不猜它的值
    .replace(/\s+/g, " ")
    .trim();
  return text;
}

function collectText(chunk, minLen = 4) {
  const parts = [];
  const seen = new Set();
  let i = 0;
  while (i < chunk.length) {
    const at = chunk.indexOf("t(", i);
    if (at < 0) break;
    const prev = at > 0 ? chunk[at - 1] : "";
    const isCall = prev === "" || !/[A-Za-z0-9_$.]/.test(prev);
    if (!isCall) {
      i = at + 2;
      continue;
    }
    const lit = readStringLiteral(chunk, at + 2) ?? readJsxText(chunk, at + 2);
    if (!lit) {
      i = at + 2;
      continue;
    }
    const [text, end] = lit;
    if (CJK.test(text)) {
      const clean = text.replace(/\s+/g, " ").trim();
      if (clean.length >= minLen && !seen.has(clean)) {
        seen.add(clean);
        parts.push(clean);
      }
    }
    i = end;
  }
  return parts;
}

function headingOf(chunk) {
  const h2 = chunk.indexOf("<H2");
  if (h2 < 0) return "";
  const seg = chunk.slice(h2, Math.min(chunk.length, h2 + 600));
  return collectText(seg, 1)[0] ?? "";
}

/** 一页 TSX → 一篇 Markdown（`# 页名` + 若干 `## 小节`） */
function pageToMarkdown(src, base) {
  const page = PAGE_TITLES[base] ?? base;
  const bounds = [];
  const re = /<H2\b/g;
  let m;
  while ((m = re.exec(src))) bounds.push(m.index);

  const chunks = [];
  if (bounds.length === 0) {
    chunks.push({ title: "概述", body: src });
  } else {
    const head = src.slice(0, bounds[0]);
    if (collectText(head).length) chunks.push({ title: "概述", body: head });
    for (let i = 0; i < bounds.length; i++) {
      const body = src.slice(bounds[i], bounds[i + 1] ?? src.length);
      chunks.push({ title: headingOf(body) || "小节", body });
    }
  }

  const lines = [`# ${page}`, ""];
  for (const c of chunks) {
    const paras = collectText(c.body).filter((p) => p !== c.title);
    if (!paras.length) continue;
    lines.push(`## ${c.title}`, "");
    for (const p of paras) lines.push(p, "");
  }
  return lines.join("\n").replace(/\n{3,}/g, "\n\n").trimEnd() + "\n";
}

function buildTutorial() {
  const out = new Map();
  const pagesDir = path.join(SITE, "pages");
  for (const f of fs.readdirSync(pagesDir).sort()) {
    if (!f.endsWith(".tsx")) continue;
    const base = path.basename(f, ".tsx");
    const src = fs.readFileSync(path.join(pagesDir, f), "utf8");
    const md = pageToMarkdown(src, base);
    // 只留真有正文的页：有些页面全是 <NodeBlock> 表格，抽不出散文
    if (md.split("\n").length < 6) continue;
    out.set(`${base}.md`, md);
  }
  return out;
}

// ---------------------------------------------------------------- 同步副本

const COPIES = ["nodeNotes.ts", "pluginsData.ts"];

const MIRROR_BANNER =
  "// ⚠ 由 scripts/gen-docs-content.mjs 从 docs-content/ 复制，勿手改。\n" +
  "// 权威源在主仓库的 docs-content/ 下；改那边，再跑 `npm run docs:sync`。\n\n";

function mirrorOf(file) {
  return MIRROR_BANNER + fs.readFileSync(path.join(CONTENT, file), "utf8");
}

// ---------------------------------------------------------------- 执行

const check = process.argv.includes("--check");
const problems = [];
let written = 0;

if (!sitePresent) {
  console.log("· 官网目录不在，跳过教程抽取与副本同步（docs-content 已自足）");
} else {
  const tutorial = buildTutorial();
  for (const [name, md] of tutorial) {
    const target = path.join(TUTORIAL, name);
    const old = fs.existsSync(target) ? fs.readFileSync(target, "utf8") : null;
    if (old === md) continue;
    if (check) problems.push(`docs-content/tutorial/${name}`);
    else {
      fs.mkdirSync(TUTORIAL, { recursive: true });
      fs.writeFileSync(target, md);
      written++;
    }
  }

  for (const file of COPIES) {
    const target = path.join(SITE, file);
    const want = mirrorOf(file);
    const old = fs.existsSync(target) ? fs.readFileSync(target, "utf8") : null;
    if (old === want) continue;
    if (check) problems.push(`MacRPA_website/src/docs/${file}`);
    else {
      fs.writeFileSync(target, want);
      written++;
    }
  }
}

if (check) {
  if (problems.length) {
    console.error(`✗ 文档内容已过期（${problems.join("、")}）：运行 \`npm run docs:sync\``);
    process.exit(1);
  }
  console.log("✓ 教程正文与文档副本都是最新的");
} else {
  console.log(
    written ? `✓ 已同步 ${written} 个文件` : "✓ 文档内容无变化",
  );
}
