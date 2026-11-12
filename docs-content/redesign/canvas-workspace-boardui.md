# 画布工作区改造方案（BoardUI）

> 状态：方案待确认，**未动任何代码**。
> 范围：左侧节点/文件栏、画布工具栏、节点卡、右侧属性面板，以及挂在它们上面的浮层
> （删除确认、右键菜单、入参弹窗、暂停条、多选条、运行结果面板、toast）。
> **画布引擎（@xyflow/react）与全部后端逻辑、api 契约、流程 JSON 格式一律不动。**

---

## 0. 范围边界

| 区域 | 文件 | 改不改 |
| --- | --- | --- |
| 左栏（节点/文件两个页签） | `src/views/canvas/NodePalette.tsx`、`FlowFiles.tsx` | 重做 |
| 画布工具栏 | `FlowCanvas.tsx:815-921` | 重做 |
| 节点卡 | `MacRpaNode.tsx` | 重做视觉，结构不动 |
| 属性面板 | `NodeInspector.tsx` | 重做 |
| 暂停条 / 多选条 / toast / 运行结果面板 | `FlowCanvas.tsx`、`Flows.tsx` | 重做 |
| 删除确认 / 右键菜单 / 入参弹窗 | 同上 + `components/Confirm.tsx`、`ParamsDialog.tsx` | 换组件 |
| **画布引擎（连线、拖拽、缩放、框选、撤销重做）** | `FlowCanvas.tsx` 的 React Flow 配置 | **不动** |
| **样式**：`.canvas-*`、`.palette*`、`.ft-*`、`.rf-node*`、`.inspector*` | `styles.css` 约 1900 行 | 替换为 BoardUI token 层 |
| 顶栏（`Flows.tsx` 的 `.topbar`）与其余 6 个 Sheet 面板 | — | 本期不动（会与新工作区并存，见 §5 风险） |

---

## 1. 现状问题清单

### 1.1 信息层级

1. **属性面板把"几乎不碰"的东西放在最显眼的位置。**
   `NodeInspector.tsx:208-452` 的顺序是 概要（含 `id:` 一行）→ 节点名称 → 类型字段 →
   执行策略 → 操作。节点 id、分类徽标、"写操作"徽标占了第一屏最上面 60px，
   而用户 90% 的时间只想改一个文本框。
2. **执行策略永远展开。** `retry.max_attempts` / `retry.delay_ms` / `on_error` 三行
   （`:296-349`）对绝大多数节点保持默认值，却和真正的参数平起平坐。
3. **操作区混了三种性质不同的动作**：断点（调试配置）、试跑此节点（即时动作）、
   设为入口（结构变更）、删除节点（破坏性）全在一个 section 里平铺（`:352-449`）。
4. **左栏节点/文件用两个页签切换**，但两者是互补关系：拖一个节点上来时往往同时
   要确认当前在哪条流程里。现在切到「节点」就完全看不到文件名。
5. **节点面板默认全分类折叠**（`NodePalette.tsx:243-247`），116 个节点第一次打开时
   只有 9 行分类名 + 一个搜索框，没有"从哪开始"的引导；常用 tab 藏在第二级。

### 1.2 密度与一致性

6. 工具栏 50px 里塞了标题 + 未保存徽标 + 计数 + 9 个按钮（`FlowCanvas.tsx:815-921`），
   中英文切换时按钮宽度变化明显；撤销/重做与「运行」视觉上同档。
7. 节点卡 212px 宽、62px 高（`styles.css:2467`），里层同时放了 色条 + 标签 + 类型 +
   摘要 + 最多 4 个徽标（入口/运行中/失败/未配置目标），状态一多就挤。
8. 颜色来源不统一：组件里混用 `var(--brand)`、`text-[var(--warn)]`、`styles.css` 里的
   硬编码 `rgba(17,24,133,.16)`、以及 `flowAdapter.ts:70-76` 的边色字面值 `#34a853` 等。
   `theme.css` 自称"唯一取色台"，实际上有三处。
9. 圆角/间距没走 4px 阶梯：`.rf-node` 13px、`.inspector` 用 `var(--radius)`、
   工具栏 50px、面板头 46px、行高 25px，彼此不成体系。
10. 动效有 `motion/react` 弹簧、CSS `slideInRight 0.22s`、shadcn `animate-in` 三套并存，
    节点卡 hover 还带 `translateY(-1px)`。

### 1.3 交互反馈

11. **选中节点 → 属性面板** 这条主链路没有"正在编辑谁"的强信号：面板头是固定的
    「属性」二字，节点名在第二屏的输入框里。
12. 未配置目标只有一个「未配置目标」徽标，属性面板里对应字段没有错误态，
    用户要自己找是哪一项。
13. 校验失败（`FlowCanvas.tsx:923-943`）是一条整宽 Alert，与具体节点/字段无关联，
    点一下不能跳到出问题的地方。
14. 左栏的「待实现 / AX / 写」徽标（`NodePalette.tsx:533-548`）只有 tooltip 解释，
    没有在面板里做二次提示。

### 1.4 代码结构（改造时顺手收）

15. `CARD_CLS / HEAD_CLS / TITLE_CLS` 在 4 个视图各抄一份。
16. `NodeInspector.tsx` 2895 行里塞了 17 种字段编辑器 + MCP 参数表单，
    任何视觉调整都要在大文件里翻。
17. 注释有过期：`TemplateLibrary.tsx:30` 仍写"左侧「文件」页签"，
    实际文件树在 NodePalette 的 tab 里。

---

## 2. 目标布局线框

设计取向不变：**工作台，不是消费级 App**。中性灰打底、颜色只表达状态、
一屏一个实心主按钮。变的是层级、密度和一致性。

### 2.1 整体三区

```
┌───────────────────────────────────────────────────────────────────────────┐
│ 顶栏（本期不动）                                                            │
├──────────────┬────────────────────────────────────────────────────────────┤
│ 左栏 248px    │ 工具栏 44px                                                │
│ ┌──────────┐ │ ┌────────────────────────────────────────────────────────┐ │
│ │文件 ▸ 当前│ │ │ 流程名 ●未保存   ↶ ↷ │ 入参 校验 │ 演练 单步 │ ▶ 运行 │ │
│ │流程 一行  │ │ ├────────────────────────────────────────────────────────┤ │
│ ├──────────┤ │ │                                                        │ │
│ │[搜索节点] │ │ │                                                        │ │
│ │全部│常用  │ │ │                  画 布（引擎不动）                     │ │
│ │▾ 界面操作 │ │ │                                                        │ │
│ │  点击     │ │ │        ┌─────────────┐                                 │ │
│ │  输入文本 │ │ │        │ 节点卡       │            ┌─────────────────┐ │ │
│ │▸ 数据     │ │ │        └─────────────┘            │ 属性面板 320px   │ │ │
│ │▸ 控制流   │ │ │                                     │ （选中时浮层）   │ │ │
│ │…         │ │ │                                     └─────────────────┘ │ │
│ ├──────────┤ │ │                                                        │ │
│ │116 节点   │ │ │ ⊕ ⊖ ⤢                          [多选条] [toast]        │ │
│ └──────────┘ │ └────────────────────────────────────────────────────────┘ │
└──────────────┴────────────────────────────────────────────────────────────┘
```

- 左栏 226 → **248px**：一行能放下「图标 + 中文名 + 2 个徽标」，搜索框不用缩。
- 工具栏 50 → **44px**：9 个按钮按"编辑 / 验证 / 执行"分三组，组间分隔线。
- 属性面板 306 → **320px**，仍是浮层（不挤压画布坐标系，现有自动平移逻辑保留）。

### 2.2 左栏：文件头 + 节点库

```
┌────────────────────────┐
│ ▾ 工作目录          ⌘K │  ← 当前流程上下文常驻，不再随页签消失
│   ● 网页采集.macrpa    │     点击展开 = 完整文件树（原 FlowFiles 全部能力）
├────────────────────────┤
│ 🔍 搜索节点…           │  ← SearchField（Esc 清空、清除按钮）
│ [ 全部 ] [ 常用 ]      │  ← Segmented Control（替代两层 Tabs）
│                        │
│ ▾ 界面操作          11 │  ← Accordion，记住展开状态
│   ◇ 点击            AX │
│   ◇ 输入文本        AX │
│   ◇ 找图点击           │
│ ▾ 数据              12 │
│ ▸ 控制流             8 │
│ ▸ 系统              31 │
│ …                      │
│ ▾ 已安装插件           │  ← MCP 工具照常拖出
├────────────────────────┤
│ 116 节点 · 拖到画布    │  ← 单行，键盘提示进 Tooltip，不占第二行
└────────────────────────┘
```

**关键行为变化**
- 「文件」不再是平级页签，而是顶部一块**可展开的当前流程卡**：默认只显示当前
  流程名 + 所在目录；点开展开完整树（新建/重命名/拖拽/右键菜单原样保留）。
  顶栏的「新建流程」命令与画布始终有名字可对应。
- 节点分类默认展开「常用」而不是全折叠；用户手动折叠过的分类记 localStorage。
- 拖拽仍走现有 pointer 事件方案（WKWebView 不支持 HTML5 DnD），只换幽灵卡样式。
- 搜索仍走 `pinyinIndex` + i18n 标签匹配，逻辑不动。

### 2.3 工具栏：三组，执行动作靠右

```
┌──────────────────────────────────────────────────────────────────┐
│ 网页采集  ●未保存   12 节点 · 14 连线   ↶ ↷ │ 入参 校验 │ 演练 ○ │
│                                            [单步]      [▶ 运行]  │
└──────────────────────────────────────────────────────────────────┘
（同一行，左→右：第一组 流程名/状态/计数 · 第二组 编辑与验证 · 第三组 执行）

第一组（左）：流程名 + 未保存 Chip + 计数（caption 级）
第二组（中）：撤销/重做 IconButton · 入参 · 校验
第三组（右）：演练 Switch · 单步 · ▶ 运行（唯一实心）
```

- 「保存」从常驻按钮改为 **未保存 Chip 可点 = 保存**（⌘S 不变），省一个按钮；
  保存中/已保存在 Chip 文案里表达。
- 「演练」是状态不是动作：改用 Switch + 琥珀色提示条，避免"点了像没点"。
- 运行中：运行按钮位换成「■ 停止」（danger），其余执行类按钮禁用，与现在一致。

### 2.4 节点卡：两行，状态上右肩

```
常态                         运行中 / 失败
┌──────────────────────┐     ┌──────────────────────┐
│▎◇ 点击          入口 │     │▎◇ 点击    ● 运行中   │
│▎点击「登录」按钮     │     │▎点击「登录」按钮     │
└──────────────────────┘     └──────────────────────┘
 ▲3px 类别色条（保留签名元素）
```

- 高度 62 → **64px**，宽度 212 → **216px**，`NODE_WIDTH/HEIGHT` 同步改
  （`flowAdapter.ts:21-22`，只影响新节点自动布局，不改已存坐标）。
- 徽标收敛：入口 / 失败 / 未配置目标同时最多显示 2 个，其余进 Tooltip。
- 去掉 hover `translateY(-1px)`（BoardUI：press/hover 用色阶，不用位移），
  选中态改为 `ring-2 ring-border-focus-ring` + 类别色条加粗。
- 断点点、「从这里运行」仍探出卡片边界，`overflow: visible` 保留。

### 2.5 属性面板：按"改什么"排序，不按"是什么"排序

```
┌──────────────────────────────────┐
│ ◇ 点击                    ✕      │  ← 头部 = 当前节点（图标+名称可编辑）
│ 界面操作 · click_1               │     一行解决"我在改谁"
├──────────────────────────────────┤
│ ⚠ 未配置目标：先描述或拾取元素   │  ← 仅在有问题时出现，可点定位到字段
│                                  │
│ 目标                             │  ← 类型字段直接上第一屏，不再先给概要
│ ┌──────────────────────────────┐ │
│ │ 描述 [登录按钮            ]  │ │
│ │ 应用 [Safari            ▾]   │ │
│ │ [◎ 拾取元素]  候选 3 · 稳定  │ │
│ └──────────────────────────────┘ │
│ 按钮 ( 左键 ▾ )   次数 [ 1 ]     │
│                                  │
│ ▸ 执行策略        重试 1 · 中止  │  ← Accordion 收起，摘要一行说清当前值
│ ▸ 调试            未设断点       │
│ ▸ 高级            入口 / 坐标    │
├──────────────────────────────────┤
│ [▶ 试跑此节点]              🗑   │  ← 底部固定动作条：试跑 + 删除
└──────────────────────────────────┘
```

**结构调整**
| 现在 | 改为 |
| --- | --- |
| 概要（分类/id/写操作徽标） | 头部一行：可编辑名称 + 分类 caption + id 进 Tooltip |
| 节点名称独立 section | 并入头部 |
| 类型字段 | 第一屏主体，顺序不变（spec 驱动不动） |
| 执行策略（3 行常开） | Accordion 收起，标题右侧显示当前值摘要 |
| 操作（断点/试跑/入口/删除混排） | 断点 →「调试」折叠区；设为入口 →「高级」；试跑+删除 → 底部固定条 |
| 校验/未配置提示 | 顶部一条可点的 Alert，点击滚动到对应字段并高亮 |

**不变的部分**：`specOfFlowNode()` 的预设判别、`visibleWhen` 联动、17 种 FieldKind
的编辑器行为、MCP Schema 表单、变量补全 `$`、拾取倒计时——全部只换控件壳。

### 2.6 挂在上面的浮层

- **暂停条**：从画布顶部横条改为画布顶部居中的胶囊（当前节点名 + 变量 Chips +
  继续/单步/停止），避免和工具栏抢一行。
- **多选条**：保留底部居中，换 BoardUI ButtonGroup + Chip 计数。
- **删除确认**：换 BoardUI Modal（300ms 模糊进入），节点清单用 Chip，danger 按钮。
- **右键菜单**：`FlowFiles` 手写 `.ctx-menu` → BoardUI Context Menu（自带图标、
  快捷键、危险项、子菜单、Shift+F10）。
- **入参弹窗 / 运行结果面板**：结构不动，控件与表格换 BoardUI（表格换 `table`，
  运行结果不需要 `data-table` 的分页排序）。

---

## 3. 组件与 token 映射表

### 3.1 组件

| 现有（shadcn / 手写） | BoardUI | 用在哪 |
| --- | --- | --- |
| `ui/button` | `base/buttons/button` | 工具栏、面板底部动作 |
| `ui/button size=icon-*` | `base/buttons/icon-button` | 撤销/重做、关闭、删除 |
| `ui/button variant=ghost` 小动作 | `base/buttons/link-button` | 行内「清除」「知道了」 |
| 手写分段 `.palette-seg`、Tabs 全部/常用 | `base/segmented-control` | 左栏、节点分类切换 |
| `ui/tabs` | `base/tabs` | 仅保留给真正需要页签的地方 |
| `ui/input`、`ui/textarea` | `base/input/input`、`base/textarea/textarea` | 全部文本字段（自带 label/hint/error，替换 `.field` 三件套） |
| `ui/select` | `base/select/select` | 枚举字段、应用/流程/账号选择 |
| `ui/checkbox`、`ui/switch` | `base/checkbox`、`base/switch` | 布尔字段、演练开关 |
| 数字 `Input type=number` | `base/number-field` | 重试次数、坐标、延时 |
| `ui/popover` + `ui/command` | `base/combobox` | AppPicker、AndroidDevicePicker、McpToolPicker |
| 手写 `.var-suggest` | `base/popover` 承载，列表样式用 token | `$` 变量补全（逻辑自研保留） |
| `ui/badge` | `base/badges/badge`、`base/badges/chip` | 状态、未保存、计数 |
| `ui/alert` | `base/notification` / `base/announcement` | 面板内错误与提示条 |
| 手写 `.palette-group` 折叠 | `base/accordion` | 节点分类、执行策略/调试/高级 |
| 手写 `.tree`、`.ft-*` 树 | `base/tree-view`（外壳） | 文件树；拖拽/右键仍由现有逻辑接管 |
| 手写 `.ctx-menu` | `base/context-menu` | 文件树右键 |
| `ui/dialog`（Sheet、确认框） | `base/modal`、`base/drawer` | 入参弹窗、删除确认 |
| `ui/tooltip` / title 属性 | `base/tooltip` | 图标按钮、截断文本、快捷键提示 |
| `components/Icon.tsx`（43 个自绘 SVG） | `@remixicon/react` 组件引用 | 全部图标 |
| `ui/table` | `base/table` | 运行结果（标记 `"use client"` 不需要，本项目纯 CSR） |

**不需要 Pro**：本期没有图表、没有聊天输入区改造，免费组件够用。
若后续把 AI 小助手也换 BoardUI，`composer` / `agent-thinking` 再评估。

### 3.2 token

MacRPA 现有品牌靛蓝 `#111885` 保留，映射到 BoardUI 的 accent ramp：

| MacRPA 现有 | BoardUI | 说明 |
| --- | --- | --- |
| `--brand` `#111885` | `--color-accent-500`（主按钮渐变起点） | 品牌色不动 |
| `--brand-deep` | `--color-accent-600` | hover/press |
| `--brand-ink` | `--color-accent-700` | 浅底上的文字 |
| `--brand-soft` / `--brand-soft-2` | `--color-accent-50` / `-100` | 选中、hover 底 |
| `--brand-line` | `--color-accent-200` | 选中描边 |
| `--bg` `#f1f2f7` | `--color-background-full` | 页面底 |
| `--panel` `#fff` | `--color-background-primary-default` | 卡片 |
| `--panel-2` | `--color-background-secondary-default` | 凹槽/次级面板 |
| `--panel-3` | `--color-background-tertiary-default` | 分段控件底 |
| `--line` / `--line-2` | `--color-separator-border` / `--color-border-button-default` | 发丝线 / 控件描边 |
| `--ink` / `--ink-2` / `--ink-3` | `--color-text-primary` / `-secondary` / `-tertiary` | 三级文字 |
| `--ok` `--warn` `--danger` | 映射到 BoardUI 语义 error/success/warning 族 | 运行状态色不变语义 |
| `--radius-sm/md/lg/xl` 6/8/12/16 | 控件 `rounded-md`，卡片/面板 `rounded-3xl`，浮层 `rounded-3xl` | 统一到 BoardUI 阶梯 |
| `--shadow-1/2/3` | `shadow-dropdown` 等 BoardUI 阴影 | 只给浮层 |
| `--dur-fast/dur/dur-slow` 120/180/280 | 150（hover）/ 200（tooltip/switch）/ 300（modal） | 按 BoardUI 时长表 |
| `motion/react` 弹簧（stiffness 460 damping 34） | 面板：fade+scale+blur；行重排才用 spring | 去掉"从远处滑入" |
| 字体 SF Pro / SF Mono | **保留**，不接 Inter | macOS 原生工具，离线可用 |
| 13px 正文 / 12px 辅助 / 11px 极小 | `text-body-2-*` 13 / `text-caption-1-*` 12 / `text-caption-2-*` 11 | 不升 14px，保持工作台密度 |

**技术落点**：BoardUI 的 `@/*` 指向项目根（`components/`、`styles/`、`utils/`），
与本项目 `@/* → src/*` 冲突。方案是**在 tsconfig/vite 增加别名** `@boardui/* →
./boardui/*`，把 init 产物落在 `boardui/` 目录，组件内 `@/components/...` 的导入
在安装后统一改写为 `@boardui/components/...`；`src` 现有代码零改动。

---

## 4. 分步改造清单

每步独立可验证、可回退；`tsc --noEmit` + `npm run check:nodes` 每步必过。
后端与 `src/lib/api.ts`、`types.ts`、`flowAdapter.ts`（除节点尺寸常量）不动。

**第 0 步 · 地基（不改任何视觉）**
1. 备份当前未提交改动（现有 Android 节点工作在进行中，先确认要不要先提交）。
2. `npx boardui@latest init -y`，产物改放到 `boardui/`，配置别名。
3. `styles/theme.css` 的 accent ramp 指向 MacRPA 品牌色阶；字体保持 SF。
4. 安装基础件：`button icon-button link-button input textarea select checkbox
   switch number-field badge chip tooltip popover combobox accordion segmented-control
   tabs context-menu tree-view modal drawer notification table search-field`。
5. 加一个 `src/lib/boardui.ts` 只做再导出，业务组件不直接写长路径。

**第 1 步 · 属性面板（收益最大、与其他区域解耦）**
6. `NodeInspector.tsx` 拆分：`inspector/Header.tsx`、`inspector/fields/*.tsx`、
   `inspector/Sections.tsx`；`Field` 的 17 种分派逻辑原样搬，只换控件。
7. 头部改为"可编辑名称 + 分类 + id Tooltip"；概要区删除。
8. 执行策略/调试/高级改 Accordion，带当前值摘要；试跑/删除沉底。
9. 未配置目标与校验错误：字段级 errorMessage + 顶部可点 Alert。
10. 变量补全、拾取器、MCP 表单、路径选择器逐个换壳（每次一个 PR 级改动）。

**第 2 步 · 节点卡与画布 chrome**
11. `MacRpaNode.tsx` 重写视觉（保留 Handle 位置、上下文、事件）。
12. `styles.css` 的 `.rf-node*` 段替换为 token 版本；React Flow 浅色适配段同步。
13. 工具栏三组化 + 44px；未保存 Chip 兼作保存；演练改 Switch。
14. 暂停条、多选条、toast、删除确认、入参弹窗换组件。

**第 3 步 · 左栏**
15. 文件/节点改"当前流程卡 + 节点库"结构，`FlowFiles` 全部能力保留到展开区。
16. 节点分类 Accordion + 常用默认展开 + 折叠状态持久化。
17. 右键菜单换 Context Menu；拖拽幽灵卡换样式。

**第 4 步 · 收尾**
18. 运行结果面板（`Flows.tsx` 的 `RunPanel`）换 BoardUI 表格与 Chip。
19. 清理 `styles.css` 中已被替换的段落；`CARD_CLS` 等重复常量归并。
20. 全量验证：`npm run check`、`npm run tauri:dev` 实测 WKWebView
    （焦点环、popover 定位、pointer 拖拽、减少动态效果）、中英文切换、
    窄窗口（左栏/属性面板同时打开）。

---

## 5. 风险与约束

| 风险 | 影响 | 对策 |
| --- | --- | --- |
| **两套设计系统并存** | 顶栏与 6 个 Sheet 面板仍是 shadcn，风格断层 | 本期接受；文档里明确"工作区先行"，后续面板逐个迁 |
| **BoardUI 基于 react-aria-components** | 与 Radix 事件/焦点模型不同，Sheet 非模态行为、⌘K、Esc 分层可能变化 | 第 0 步先做一个弹窗验证；保留 `Sheet.tsx` 不动直到确认 |
| **WKWebView 兼容性** | blur 滤镜大面积重绘会卡；popover 定位 | 大表面 blur ≤4px + `transform-gpu`；真机验证列入第 4 步 |
| **TreeView/ContextMenu 接管现有拖拽** | 文件树拖拽移动依赖自绘行与 data-drop-rel | 树只借外壳，行渲染与拖拽逻辑保留 |
| **工作区有未提交改动**（NodeInspector +454 行 Android 支持） | 第 1 步大改同一文件，冲突 | 开始前先确认这些改动的处置方式 |
| **节点尺寸常量变化** | 影响无坐标流程的自动布局 | 仅 212→216 / 62→64，已存坐标不受影响 |
| **图标全换 Remix** | 43 个自绘图标语义要一一对应 | 建映射表，特殊图标（GitHub 实心、品牌图）保留 |

---

## 6. 明确不做的事

- 不动 React Flow 的连线/拖拽/缩放/撤销重做实现。
- 不动 `api.ts`、`types.ts`、流程 JSON 结构、Rust 任何文件。
- 不引入暗色模式开关（现有应用没有，BoardUI token 天然支持，留作后续）。
- 不改 AI 小助手、设置、市场等其他面板（本期范围外）。
- 不购买/使用 BoardUI Pro 组件。
