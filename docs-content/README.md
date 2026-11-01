# docs-content —— 文档的唯一权威源

这个目录是「所有给人看、给 AI 读的文档」的源头。官网（`MacRPA_Website/`，
同级独立仓库）只是它的一份镜像；主仓库**不反向依赖官网**。

**没有自动同步脚本**（2026-11 起已移除）。改文档靠人 + AI 手动同步：
改完下面任何一处，让 AI 按照本页的对照关系把其余几处一并改掉，
否则官网与 AI 小助手会按旧文档回答。

## 四类内容

| 文件 | 性质 | 需要同步到哪 |
|---|---|---|
| `nodeNotes.ts` | **手写** | 官网副本 `MacRPA_Website/src/docs/nodeNotes.ts`；相关说明体现进 `docs-skill.md` |
| `pluginsData.ts` | **手写** | 官网副本 `pluginsData.ts`；`src/lib/mcpPresets.ts` 的示例参数；`docs-skill.md` |
| `nodes.json` | 手动导出 | 与 `src/lib/nodeCatalog.ts` 保持一致；官网镜像 `nodeRef.json`；`docs-skill.md` |
| `tutorial/*.md` | 手动抽取 | 与官网 `src/docs/pages/*.tsx` 保持一致；汇入 `docs-skill.md` |

## 数据流向

```
src/lib/nodeCatalog.ts ──对齐──→ nodes.json ──────────┐
nodeNotes.ts / pluginsData.ts ─────────────────────────┼─→ crates/macrpa-core/assets/docs-skill.md
官网 pages/*.tsx ──抽取──→ tutorial/*.md ──────────────┘        （include_str! 进二进制）
        └──镜像──→ nodeNotes.ts / pluginsData.ts / nodeRef.json 的官网副本
```

## 加节点 / 加插件后的同步清单

改了 `src/lib/nodeCatalog.ts`（节点）或插件数据（插件）之后，让 AI 依次核对：

1. `docs-content/nodes.json` —— 节点 key / 分类 / 默认值 / 可选值 / note 与目录一致
2. `MacRPA_Website/src/docs/nodeRef.json` —— 与 `nodes.json` 内容相同
3. `docs-content/nodeNotes.ts` / `pluginsData.ts` —— 新字段的通用说明、插件条目
4. 官网同名副本（`MacRPA_Website/src/docs/`）—— 两份 TS 保持一致
5. 教程页（官网 `pages/*.tsx`）↔ `docs-content/tutorial/*.md` —— 新节点的教程段落
6. `crates/macrpa-core/assets/docs-skill.md` —— 把以上变化合进手册
   （`include_str!` 进二进制，改完要重新构建才会进 App）
7. `npm run check:nodes` —— 节点清单契约检查要过（前端目录 ↔ `flow.rs` ↔ 引擎 ↔ 文档数字）

## 为什么教程正文是 Markdown

`pages/*.tsx` 是 React 组件，中英双语交织（`t("中文", "English")`），Rust 侧读不了。
`docs_kb.rs` 按 `##` / `###` 切小节做关键词召回，所以抽取时遵循这些规则：

- 只收 `t(...)` 里**含中日韩字符**的第一个参数（英文那份不进中文手册）；
- 按 `<H2>` 切节（**不是** `<H1>`——一个 `.tsx` 常含多个页面组件，读 H1 会拿错）；
  行数少于 6 行的页面跳过（那些页面全是参数表格，正文在 `nodes.json` 里）；
- 第一个参数可以是字符串字面量，也可以是 JSX fragment（`t(<>…</>)`，剥掉
  `<B>` / `<C>` 这类标签取纯文本）；**不要用 `t(<Comp/>)` 或 `t(变量)`**——
  那两种抽不出来，正文会静默丢失；
- 同步 `tutorial/*.md` 时，对照这些规则检查官网页面的每一段都进来了。

**新增教程页要登记**：`MacRPA_Website/src/docs/structure.ts` 的 `DOC_GROUPS`
（侧边栏与路由都从它生成，漏了页面访问不到）。

## 为什么 `nodes.json` 要放这里

它既是 AI 小助手的节点参考，也是官网节点页的数据源。放在官网里会变成「app 依赖
官网」；放在 app 的 `src/` 里又会把 300 KB 的 JSON 打进前端 bundle。放 `docs-content/`
两头都干净。
