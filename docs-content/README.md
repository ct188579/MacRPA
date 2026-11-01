# docs-content —— 文档的唯一权威源

这个目录是「所有给人看、给 AI 读的文档」的源头。官网（`MacRPA_website/`）只是它的
一份镜像，可以整体拷走独立开源部署；主仓库**不反向依赖官网**。

## 四类内容

| 文件 | 性质 | 谁生成 | 改了之后 |
|---|---|---|---|
| `nodeNotes.ts` | **手写** | 人 | `npm run docs:sync` |
| `pluginsData.ts` | **手写** | 人 | `npm run docs:sync` |
| `nodes.json` | 生成物 | `scripts/gen-node-ref.mjs` ← `src/lib/nodeCatalog.ts` | `npm run docs:nodes` |
| `tutorial/*.md` | 生成物 | `scripts/gen-docs-content.mjs` ← 官网 `src/docs/pages/*.tsx` | `npm run docs:sync` |

生成物**不要手改**，下次同步会被覆盖。

## 数据流向

```
src/lib/nodeCatalog.ts ──gen-node-ref──→ nodes.json ──┐
                                                     ├─→ build-docs-skill ─→ assets/docs-skill.md
nodeNotes.ts / pluginsData.ts ───────────────────────┤        （include_str! 进二进制）
                                                     │
MacRPA_website/src/docs/pages/*.tsx ──gen-docs-content──→ tutorial/*.md ──┘
```

反向只有一条：`gen-docs-content.mjs` 会把 `nodeNotes.ts` / `pluginsData.ts` 复制到
`MacRPA_website/src/docs/`，并在副本顶部加「勿手改」横幅。官网目录不存在时（已经
抽出去单独部署了）这一步自动跳过，脚本仍会正常抽取教程正文，`npm run check` 全绿。

## 标准流程

顺序不能反——后一步吃前一步的产物：

```bash
npm run docs:nodes   # nodeCatalog.ts → nodes.json（+ 官网镜像 nodeRef.json）
npm run docs:sync    # pages/*.tsx → tutorial/*.md，并镜像 nodeNotes / pluginsData
npm run docs:skill   # docs-content/ → crates/macrpa-core/assets/docs-skill.md
```

`npm run check` 会把这三步都以 `--check` 模式跑一遍，产物过期就报错并提示该跑哪条命令。
改节点、改插件、改教程之后**务必**跑一次，否则 AI 小助手会按旧版文档回答。

## 为什么教程正文要抽成 Markdown

`pages/*.tsx` 是 React 组件，中英双语交织（`t("中文", "English")`），Rust 侧读不了。
抽成 Markdown 之后：

- `docs_kb.rs` 能按 `##` / `###` 切小节做关键词召回；
- 教程正文可以脱离官网单独复用；
- 中英混排的 JSX 结构变化不会直接打碎知识库的切分边界。

抽取规则：只收 `t(...)` 调用里**含中日韩字符**的第一个参数（英文那份不进中文手册），
按页面里的 `<H2>` 切节，页名取 `gen-docs-content.mjs` 里的 `PAGE_TITLES` 表
（**不是**读 `<H1>`——一个 `.tsx` 常含多个页面组件，读 H1 会拿错）。行数少于 6 行的页面
跳过（那些页面全是 `NodeBlock` 参数表格，正文在 `nodes.json` 里）。

**新增教程页要登记两处**：`MacRPA_website/src/docs/structure.ts` 的 `DOC_GROUPS`
（侧边栏与路由都从它生成，漏了页面访问不到）和 `gen-docs-content.mjs` 的 `PAGE_TITLES`
（漏了手册标题会退化成文件名，`# customNodes`）。只加前者时官网一切正常、`check` 全绿，
问题只藏在手册的标题行里。

第一个参数可以是**字符串字面量**，也可以是 **JSX fragment**（`t(<>到 <B>设置</B> 里配</>, …)`）——
后者会剥掉 `<B>` / `<C>` 这类标签取纯文本。这条是 2026-10-29 补的：之前只认字面量，
`t(<>…</>)` 写法的整段正文会被**静默丢弃**（官网渲染正常，手册里少一整节），
累积下来手册少了 13 KB。

新写文档时：**正文用 `t("…")` 或 `t(<>…</>)` 都行，但不要用 `t(<Comp/>)` 或
`t(变量)`**——那两种抽不出来。改完跑 `npm run docs:sync`，然后确认
`docs-content/tutorial/<页>.md` 里能看到刚写的段落。

## 为什么 `nodes.json` 要放这里

它既是 AI 小助手的节点参考，也是官网节点页的数据源。放在官网里会变成「app 依赖
官网」；放在 app 的 `src/` 里又会把 300 KB 的 JSON 打进前端 bundle。放 `docs-content/`
两头都干净。
