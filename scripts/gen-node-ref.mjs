// 从节点目录（src/lib/nodeCatalog.ts）生成「节点参数总表」数据。
//
// 为什么生成而不是手抄：参数写错一个默认值，AI 照着写的流程就跑不起来。
// 节点目录本身是属性面板的唯一事实来源，这里把它的静态字段（key / 类型 /
// 默认值 / 可选值 / 提示）原样导出，官网再配一段手写说明，两边不会漂。
//
// **输出两个位置**：
// - `docs-content/nodes.json`：权威副本，主仓库的 AI 手册（build-docs-skill.mjs）
//   只读这里。放在 docs-content 而不是 website 里，是因为 website 将来要单独
//   抽出去开源部署，主仓库不能反过来依赖它。
// - `MacRPA_website/src/docs/nodeRef.json`：给官网用的镜像，让 website 能整体
//   拷走独立运行。两份由同一个脚本一次写出，不存在"改了一份忘另一份"。
//
// 用法：
//   node scripts/gen-node-ref.mjs           # 重新生成
//   node scripts/gen-node-ref.mjs --check   # 只检查是否过期
//
// 依赖 esbuild（vite 带的可执行文件）：把 TS 目录打成临时 ESM，在 Node 里
// 执行一次再序列化——比正则解析源码可靠。

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "esbuild";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const CANON = path.join(ROOT, "docs-content/nodes.json");
const SITE = path.join(ROOT, "MacRPA_website/src/docs/nodeRef.json");

/** website 可能已被单独抽走：不存在就只维护权威副本 */
const sitePresent = fs.existsSync(path.dirname(SITE));

const CATEGORY_EN = {
  ui: "UI Automation",
  data: "Data",
  control: "Control Flow",
  system: "System",
  tool: "Tools",
  ai: "AI",
  browser: "Browser",
  human: "Human-in-loop",
  ext: "Extensions",
};

/** 与 nodeCatalog.ts 的 discriminatorOf() 保持一致：预设靠哪个字段区分 */
const DISCRIMINATOR = {
  free_api: "api",
  mac_util: "action",
  power: "action",
  table_transform: "op",
};

function transform(specs, categories, en) {
  const tr = (s) => en[s] ?? s;

  const nodes = Object.values(specs).map((s) => {
    // 预设节点：序列化时 type 用 flowType，另外带上锁死的判别字段
    const fixed = {};
    const disc = s.flowType ? DISCRIMINATOR[s.flowType] : undefined;
    if (disc && s.defaults[disc] !== undefined) {
      fixed[disc] = s.defaults[disc];
    }
    return {
      type: s.type,
      serializedType: s.flowType ?? s.type,
      preset: Boolean(s.flowType),
      fixed,
      label: { zh: s.label, en: tr(s.label) },
      category: s.category,
      hidden: Boolean(s.hidden),
      unimplemented: Boolean(s.unimplemented),
      destructive: Boolean(s.destructive),
      notes: s.note
        ? s.note
            .split("。")
            .map((x) => x.trim())
            .filter(Boolean)
            .map((x) => ({ zh: `${x}。`, en: tr(`${x}。`) }))
        : [],
      defaults: s.defaults,
      fields: (s.fields ?? []).map((f) => ({
        key: f.key,
        label: { zh: f.label, en: tr(f.label) },
        kind: f.kind,
        hint: f.hint ? { zh: f.hint, en: tr(f.hint) } : null,
        placeholder: f.placeholder ? { zh: f.placeholder, en: tr(f.placeholder) } : null,
        options: (f.options ?? []).map((o) => ({ value: o.value, label: { zh: o.label, en: tr(o.label) } })),
        min: f.min ?? null,
        max: f.max ?? null,
      })),
    };
  });

  return {
    generated: "scripts/gen-node-ref.mjs",
    categories: categories.map((c) => ({ key: c.key, zh: c.label, en: CATEGORY_EN[c.key] ?? c.label, color: c.color })),
    nodes,
  };
}

async function load() {
  const tmpEntry = path.join(os.tmpdir(), `macrpa-node-ref-${process.pid}.ts`);
  const tmpOut = path.join(os.tmpdir(), `macrpa-node-ref-${process.pid}.mjs`);
  const catalog = path.join(ROOT, "src/lib/nodeCatalog.ts").replace(/\\/g, "/");
  const i18n = path.join(ROOT, "src/lib/i18nNodes.ts").replace(/\\/g, "/");
  fs.writeFileSync(
    tmpEntry,
    `import { NODE_SPECS, CATEGORIES } from ${JSON.stringify(catalog)};
import { EN_NODES } from ${JSON.stringify(i18n)};
const out = { specs: NODE_SPECS, categories: CATEGORIES, en: EN_NODES };
export default out;
`,
  );
  try {
    await build({
      entryPoints: [tmpEntry],
      bundle: true,
      format: "esm",
      platform: "node",
      outfile: tmpOut,
      logLevel: "silent",
    });
    const mod = await import(pathToFileURL(tmpOut).href);
    return transform(mod.default.specs, mod.default.categories, mod.default.en);
  } finally {
    fs.rmSync(tmpEntry, { force: true });
    fs.rmSync(tmpOut, { force: true });
  }
}

const data = await load();
const json = JSON.stringify(data, null, 2) + "\n";

/** 目标文件清单：权威副本一定有，官网镜像只在 website 还在时维护 */
const targets = sitePresent ? [CANON, SITE] : [CANON];

if (process.argv.includes("--check")) {
  const stale = targets.filter((f) => {
    const old = fs.existsSync(f) ? fs.readFileSync(f, "utf8") : "";
    return old !== json;
  });
  if (stale.length) {
    console.error(
      `✗ 节点参数表已过期（${stale.map((f) => path.relative(ROOT, f)).join("、")}）：运行 \`npm run docs:nodes\` 重新生成`,
    );
    process.exit(1);
  }
  console.log(`✓ 节点参数表与节点目录一致（${data.nodes.length} 个）`);
} else {
  for (const f of targets) {
    fs.mkdirSync(path.dirname(f), { recursive: true });
    fs.writeFileSync(f, json);
  }
  console.log(
    `✓ 已生成 ${targets.map((f) => path.relative(ROOT, f)).join(" + ")}（${data.nodes.length} 个节点）`,
  );
}
