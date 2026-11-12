# MacRPA 前端全量重设计：BoardUI 实施手册

> 文档版本：2026-11-13  
> 目标：使用 **BoardUI Skill 的真实组件与设计规则**，重新设计 MacRPA 的全部前端页面与组件。  
> 唯一例外：**React Flow 画布引擎不改**。节点卡外观、连线颜色、画布工具栏和画布周边 UI 可以改；连线、拖拽、缩放、框选、撤销重做的实现不改。  
> 后端 Rust 功能逻辑、`src/lib/api.ts` 的命令契约、流程 JSON 格式不改。  
> 本文是设计与实施方案，不代表这些页面已经改完。

---

## 目录

1. 总体设计方向
2. BoardUI 的安装、目录与强制规则
3. 品牌、颜色、字体、尺寸、动效
4. 应用信息架构与公共组件
5. 页面 01：流程工作区
6. 页面 02：概览
7. 页面 03：录制器
8. 页面 04：触发中心
9. 页面 05：插件市场
10. 页面 06：元素拾取器
11. 页面 07：设置总览与常规
12. 页面 08：AI 与翻译设置
13. 页面 09：通知、邮件与失败告警
14. 页面 10：自定义节点
15. 页面 11：权限设置
16. AI 小助手完整重设计
17. 全部弹窗、抽屉、菜单与反馈组件
18. 属性面板 17 类字段逐项设计
19. 响应式、中英文、可访问性与状态
20. 文件拆分、实施顺序与验收

---

# 1. 总体设计方向

## 1.1 产品定位

MacRPA 是一台 **macOS 自动化工作台**，不是营销网站，也不是消费级聊天应用。视觉目标：

- 让流程、节点状态、当前编辑对象始终清晰。
- 颜色只表达品牌、类别、运行状态或危险程度。
- 信息密度高，但不能靠缩小字体和堆按钮实现。
- 设置和触发中心采用相同的信息架构：摘要 → 状态 → 配置 → 危险操作。
- AI 小助手是工作区的协作工具，不抢走画布的主导地位。

## 1.2 保留的产品识别

- 品牌靛蓝：`#111885`。
- 品牌图标：`src/assets/brand-icon.png`。
- SF Pro / PingFang SC / SF Mono，保持 macOS 原生工具感。
- 画布节点左侧类别色条，但由 3px 调整为更克制的 2px。
- 「运行」是执行区唯一主按钮；「试跑」「保存」「安装」不能在所有区域同时抢主按钮。

## 1.3 信息架构

不再把六个功能都做成容易互相覆盖的大弹窗。统一成三类界面：

1. **主工作区**：流程库、节点库、画布、属性面板、运行结果。
2. **工作面板**：概览、录制器、触发中心、插件市场、拾取器。
   使用右侧全高 Drawer；画布保持挂载，不被卸载。
3. **管理面板**：设置、自定义节点。
   使用 Settings Modal 或全高 Drawer 内的分组导航。

顶栏仍保留现有入口，但视觉和交互统一。Drawer 打开时允许继续查看画布；只有真正需要确认的 Modal 才阻断操作。

---

# 2. BoardUI 的安装、目录与强制规则

## 2.1 必须先加载 Skill

开始任何页面之前先调用 BoardUI Skill。后续流程固定为：

1. 在 `.claude/skills/boardui/references/components.md` 查准确组件名。
2. 用 `npx boardui@latest add <name> --yes` 安装真实组件。
3. 打开安装后的源码，按实际 props 组合。
4. 不手写 BoardUI 已有组件的仿制品。
5. 完成后检查 token、排版、`cx()`、焦点与动效。

## 2.2 在现有 Vite + React 项目中的目录

BoardUI 默认假设 `@/*` 指向项目根，而 MacRPA 已把 `@/*` 指向 `src/*`。为避免破坏旧代码，采用独立目录：

```text
boardui/
  components/
    base/
    application/
  styles/
    globals.css
    theme.css
    typography.css
  utils/
    cx.ts
    use-dismiss-on-outside-press.ts
src/
  components/macrpa/       # MacRPA 自己的业务组合组件
  views/                   # 页面
```

新增别名：

```jsonc
// tsconfig.json
"paths": {
  "@/*": ["./src/*"],
  "@boardui/*": ["./boardui/*"]
}
```

```ts
// vite.config.ts
resolve: {
  alias: {
    "@": new URL("./src", import.meta.url).pathname,
    "@boardui": new URL("./boardui", import.meta.url).pathname,
  },
}
```

安装 BoardUI 后，将安装源码中的 `@/components/...`、`@/utils/cx` 等导入统一改为 `@boardui/components/...`、`@boardui/utils/cx`。这是导入路径适配，不是重写组件。

## 2.3 初始化与组件安装

```bash
npx boardui@latest init -y
```

初始化后检查并安装真实组件。按页面分批安装，不必一次装完整目录：

```bash
npx boardui@latest add button icon-button link-button button-group close-button input textarea number-field select combobox checkbox switch slider search-field --yes
```

```bash
npx boardui@latest add badge chip status-dot tooltip popover dropdown context-menu accordion tabs segmented-control table tree-view --yes
```

```bash
npx boardui@latest add modal drawer toast notification announcement progress meter skeleton spinner kbd command-palette settings-modal agent-thinking composer-loader --yes
```

`file-upload` 只在需要上传文件时使用；AI 小助手已有图片选择与 data URL 逻辑，不为了形式替换它。

## 2.4 禁止事项

- 不写 `text-gray-500`、`bg-white`、`text-blue-600` 等原始色板类。
- 不在组件里写新的十六进制或 oklch 颜色。
- 不用 `text-sm font-medium leading-5` 拼排版，使用复合排版类。
- 不用 `cn()` 或字符串拼接替代 BoardUI 组件内的 `cx()`。
- 不手写 BoardUI 已有的 Modal、Select、Accordion、Context Menu。
- 不为了“更像 BoardUI”而增加无意义渐变、玻璃、大圆角或长动画。
- 不把 Pro 组件当作免费组件使用。

---

# 3. 品牌、颜色、字体、尺寸、动效

## 3.1 品牌映射

在 `boardui/styles/theme.css` 改语义层，业务组件不引用品牌字面值：

| MacRPA 现有语义 | BoardUI 落点 | 用途 |
|---|---|---|
| `--brand #111885` | `--color-accent-500` | 主操作、焦点、选中 |
| `--brand-deep` | `--color-accent-600` | 主操作 hover |
| `--brand-ink` | `--color-accent-700` | 浅底品牌文字 |
| `--brand-soft` | `--color-accent-50` | 浅选中底 |
| `--brand-soft-2` | `--color-accent-100` | 更强选中底 |
| `--brand-line` | `--color-accent-200` | 品牌描边 |
| 页面灰底 | `bg-background-full` | 应用与页面底色 |
| 一级白卡 | `bg-background-primary-default` | 面板、卡片 |
| 次级凹槽 | `bg-background-secondary-default` | 输入区、摘要区 |
| 分隔线 | `border-separator-border` | 卡片内部、表格 |
| 控件描边 | `border-border-button-default` | 输入框、按钮、面板 |
| 正文 | `text-text-primary` | 标题、重要值 |
| 次要说明 | `text-text-secondary` | 描述 |
| 提示/元信息 | `text-text-tertiary` | 时间、路径、数量 |

accent ramp 需要完整 50–950 十一个梯度；不能只改 500 而让 hover、focus、dark 使用不匹配的蓝色。

## 3.2 字体与密度

不加载 Inter，继续使用系统字体：

- 页面标题：`text-title-2-medium`，20px。
- Drawer/卡片标题：`text-title-3-semibold`，18px；紧凑卡片可用 `text-headline-medium`。
- 正文：`text-body-regular`。
- 密集工具界面：`text-body-2-regular` / `text-body-2-medium`，13px。
- 字段标签、表格、时间：`text-caption-1-*`，12px。
- id、节点类型、最小注释：`text-caption-2-*`，11px。
- 路径、JSON、cron、组合键：保留 mono 字体，但尺寸和颜色仍用语义类。

## 3.3 间距、圆角、阴影

- 间距走 4px 阶梯：`gap-1/2/3/4/6`，不用大量内联 margin。
- 页面 padding：20–24px；Drawer 内容：20px；紧凑工作区：12–16px。
- 按钮/输入：`rounded-md` 至 `rounded-xl`。
- 卡片、Drawer、属性面板：`rounded-3xl`，但工作区内部小字段组可用 `rounded-xl`。
- Chip、状态点、运行胶囊：`rounded-full`。
- 阴影只给 Modal、Drawer、Popover、浮动属性面板；普通卡片靠描边。

## 3.4 动效

遵循 BoardUI `references/motion.md`：

- hover 与颜色：150ms。
- Tooltip、Switch、Checkbox：200ms。
- Modal：300ms，fade + scale + ≤4px blur。
- Popover：150ms，fade + scale + 2px blur。
- 删除/退出比进入快。
- 不用按钮缩小表达按下，用 `active:` 色阶。
- 节点运行状态不做无限呼吸或闪烁；运行中只有状态点和一条稳定描边。
- 所有关键帧必须支持 `prefers-reduced-motion`。

---

# 4. 应用信息架构与公共组件

## 4.1 顶栏重新设计

对应：`src/views/Flows.tsx:501-639`。

```text
[品牌图] MacRPA   12 条流程       全局变量  模板库  历史
                 │ 录制器  触发中心  插件市场 │ 概览 拾取 文档 GitHub 设置
```

改为：

- 左：品牌图 + MacRPA + 当前工作目录/流程数量，只保留一个次级说明。
- 中：全局变量、模板库、历史为 Link Button 或 ghost Button。
- 右：三个主要工作面板用 Button；概览、拾取器、文档、GitHub、设置用 Icon Button + Tooltip。
- 权限异常通过设置按钮旁的 Status Dot 表示，不再额外加红点样式系统。
- 顶栏所有按钮高度 28px，间距 4px；窄窗口只隐藏文字，不隐藏图标。

## 4.2 公共页面壳

新增业务组件，而非重复抄卡片类：

```text
src/components/macrpa/
  PageHeader.tsx        # 标题、描述、状态、右侧动作
  SectionCard.tsx       # 统一 Card 外壳
  StatusChip.tsx        # 成功/警告/失败/中性/品牌
  KeyValueList.tsx      # 路径、环境、诊断信息
  EmptyState.tsx        # 图标、标题、说明、动作
  LoadingBlock.tsx      # Skeleton/Spinner
  ConfirmDialog.tsx     # 对 BoardUI Modal 的业务包装
  SecretField.tsx       # 掩码、保留原值、清除
  ConnectionResult.tsx  # 延迟、结果、错误
```

这解决目前 `CARD_CLS`、`HEAD_CLS`、`TITLE_CLS` 在多个视图重复的问题。

## 4.3 面板壳

- **工作面板**：BoardUI Drawer，右侧全高，宽度 760–1040px，按内容分档。
- **设置**：Settings Modal 作为导航壳；内容区使用 MacRPA 自己的设置页面。
- **确认**：Modal 的 alert dialog 模式。
- **轻量提示**：Toast，不再在页面顶部长期堆成功 Alert。
- **错误**：字段错误留在字段；请求错误放在相关卡片；应用级错误才放全局。

---

# 5. 页面 01：流程工作区

对应：`Flows.tsx`、`NodePalette.tsx`、`FlowFiles.tsx`、`FlowCanvas.tsx`、`MacRpaNode.tsx`、`NodeInspector.tsx`。

## 5.1 整体布局

```text
┌──────── 左栏 248px ────────┬──────────── 工作区 ────────────┬── 属性 320px ──┐
│ 当前流程 / 文件树入口       │ 工具栏                         │ 当前节点        │
│ 搜索节点                    │                                │ 参数字段        │
│ 全部 / 常用                 │      React Flow 画布不动       │ 折叠高级区      │
│ 分类节点 / 已安装插件       │                                │ 试跑 / 删除     │
└────────────────────────────┴────────────────────────────────┴───────────────┘
```

- 左栏从 226px 调至 248px。
- 属性面板从 306px 调至 320px，选中节点时浮动出现。
- 中间画布始终占剩余空间。
- 运行结果在画布底部形成可收起面板，不另开页面。

## 5.2 左栏：当前流程与文件

现有「文件 / 节点」互斥页签改为：

1. 顶部当前流程卡：流程名、所在目录、节点数；点击展开文件树。
2. 文件树展开后使用 BoardUI Tree View 作为视觉与键盘导航外壳。
3. 根目录工具：新建流程、新建文件夹、刷新、访达、更换目录，用 Icon Button + Tooltip。
4. 搜索使用 Search Field。
5. 右键使用 Context Menu：打开、重命名、拷贝、导出、显示、删除。
6. 拖拽移动保留现有 pointer 逻辑与 `data-drop-rel` 命中，不交给 Tree View 重写。
7. 坏文件用 danger Chip；当前文件用 accent 浅底，不用实心蓝。

## 5.3 节点库

- Search Field：支持中文、英文、拼音、首字母，逻辑不变。
- Segmented Control：全部 / 常用。
- Accordion：九类节点与已安装插件。
- 常用默认展开；用户折叠状态写 localStorage。
- 每行：类别图标、节点名、AX/写/待实现状态；最多两个徽标，其余进 Tooltip。
- 点击添加、Enter/Space 添加、pointer 拖到画布全部保留。
- 拖拽幽灵卡使用 BoardUI 卡片 token，不用旧 `.drag-ghost` 硬编码色。

## 5.4 工具栏

```text
流程名 [未保存]  12 节点 · 14 连线   ↶ ↷ │ 入参 校验 │ 演练 ○  单步  [▶ 运行]
```

- 高度 44px，三组之间用 Divider。
- 未保存 Chip 可点击保存；⌘S 不变；保存中显示 Spinner。
- 撤销/重做 Icon Button。
- 入参 Button 带数量 Badge。
- 校验 Button；失败结果可点击定位节点。
- 演练 Switch + 当前状态说明；演练运行时主按钮改 warning 色。
- 单步为 secondary；运行为唯一 primary；运行中该位置换成 danger 停止。

## 5.5 节点卡

- 216 × 64px；类别色条 2px。
- 第一行：节点图标、名称、最多两个状态 Chip。
- 第二行：一行摘要，超长截断，完整内容 Tooltip。
- 入口、失败、未配置目标、运行中不再同时堆四个 Badge。
- 选中：focus ring + 色条增强；不用 hover 上移。
- 断点与从这里运行按钮位置、Handle、上下文不变。
- 连线标签仍表达 true/false/body/error，颜色映射到 BoardUI 语义 token；不改边 id 与 sourceHandle。

## 5.6 属性面板

```text
[图标] 节点名称（可直接编辑）                         [关闭]
界面操作 · click_1

[未配置目标提示，点击定位字段]

目标 / 参数字段（第一屏主体）
▸ 执行策略     重试 1 次 · 失败中止
▸ 调试         未设断点
▸ 高级         非入口

[▶ 试跑此节点]                                [删除]
```

- 删除原“概要”大区块；id 放 Tooltip/可复制 caption。
- 写操作在头部使用小型 danger Chip。
- 参数字段仍由 `specOfFlowNode()` 与 `visibleWhen` 生成，逻辑不动。
- 执行策略、断点、入口设置改为 Accordion。
- 试跑与删除固定底部，但面板内容短时底部不遮挡字段。
- 校验错误显示在对应字段 `errorMessage`，顶部只保留可点击摘要。

## 5.7 运行结果

- 头部：状态 Chip、流程名、总耗时、收起、关闭。
- 表格使用 BoardUI Table；时间为 mono，结果用 Chip，降级与耗时右对齐。
- 失败时表格下显示 AI 自愈卡：诊断 secondary、修复 primary、应用修复只在无 issues 时出现。
- 变量区使用 Accordion；值较长时用 Popover/Modal 查看完整 JSON。
- 不为运行结果引入 Data Table 的排序分页，除非后续运行日志确实需要筛选。

---

# 6. 页面 02：概览

对应：`src/views/Dashboard.tsx`。

## 6.1 页面目标

回答三个问题：现在能不能用、最近跑得怎样、下一步去哪。

## 6.2 结构

1. Page Header：概览、环境状态、刷新、返回画布。
2. 权限摘要 Stat Cards：辅助功能、屏幕录制、自动化。
3. 有缺权限时才显示权限修复卡；每项包含状态、影响、打开系统设置、重置授权。
4. 流程/上次运行/macOS 版本统计卡。
5. 快速开始：前四条流程，名称、描述、运行按钮。
6. 上次运行：状态 + 最近步骤 Table。
7. 环境：KeyValueList，数据目录、流程目录、版本。
8. 权限排查：默认折叠 Accordion，展开后才显示可执行文件、bundle、签名、cdhash、探测结果。

## 6.3 组件

Stat Cards、Button、Icon Button、Chip、Status Dot、Table、Accordion、Tooltip、Skeleton、Toast。

## 6.4 行为

- 不为了视觉统一删除“权限为什么对不上”的诊断细节。
- 演示运行仍走 `api.runFlow`，不新增假数据。
- 卡片 hover 不抬升，不可点击的统计卡不做按钮样式。

---

# 7. 页面 03：录制器

对应：`src/views/Recorder.tsx`。

## 7.1 结构

1. Page Header：录制器、当前状态、计时。
2. 权限/浏览器环境提示。
3. 录制控制卡：一颗主录制按钮、事件数、步骤数、已录时间、能力说明。
4. 实时步骤：紧凑 Table 或列表；录制中显示。
5. 停止后进入草稿编辑器：流程名 + 可编辑步骤表 + 底部“丢弃 / 生成流程”。
6. 录制提示：Notification。
7. 能力边界：Accordion 中的 KeyValueList。

## 7.2 草稿步骤行

- 行号、动作名、关键参数、时间、排序、删除。
- click：Select 鼠标键 + Number Field 次数。
- type_text：Input 文本 + Checkbox 先清空。
- key：Input 组合键 + Number Field 次数。
- scroll：Number Field delta + hint。
- 不支持的字段显示“到属性面板继续编辑”，不伪造编辑器。
- 排序保留上下按钮和现有动画；不额外实现 HTML5 拖拽。

## 7.3 组件

Button、Chip、Status Dot、Table、Input、Select、Number Field、Checkbox、Icon Button、Notification、Accordion、Modal（丢弃确认）。

---

# 8. 页面 04：触发中心

对应：`src/views/Schedules.tsx`。页面名从“定时任务”改为“触发中心”，因为邮件、Webhook、热键都不是定时。

## 8.1 结构

1. Page Header：触发中心、运行状态、刷新、新建定时。
2. Stat Cards：触发器总数、可安装、已安装。
3. Tabs 或 Segmented Control：全部 / 定时 / 热键 / Webhook / 邮件。
4. 触发器列表 Table：流程、类型、计划/地址/组合键、状态、操作。
5. 选中行后右侧或下方详情卡：launchd plist、热键注册、Webhook URL、邮件查询。
6. 新建配置统一用 Drawer 内表单，不再把多个新建表单长期插在页面里。

## 8.2 定时

- 流程 Select。
- cron Input，mono；220ms 防抖说明。
- 常用预设 Chip。
- 添加为 primary，仅表达式有效时可点。
- 安装/卸载/立即运行放行操作；删除为 danger。

## 8.3 热键

- 服务状态卡：运行、权限、已注册、触发、跳过、开机启动。
- 新增：流程 Select + 组合键 Input + 实时校验。
- 绑定列表：符号组合键、流程、冲突/生效状态、删除。
- 最近触发：紧凑日志列表。
- 登录项 Switch 放在服务状态卡，不另开设置页。

## 8.4 Webhook

- 服务状态、端口、LAN Switch。
- 新增流程触发器后展示 URL，只读 Input + 复制 Button。
- Token 不在列表完整展示，复制动作明确复制的是完整 URL。
- 空状态解释如何触发，而不是只写“暂无”。

## 8.5 邮件

- 流程 Select、账号 ComboBox/Select、查询 Input。
- 轮询周期用 Status Chip。
- 现有触发器列表显示流程、账号、查询。
- 保留重启守护与索引防错位逻辑，UI 不把内部实现暴露成技术术语。

---

# 9. 页面 05：插件市场

对应：`src/views/Marketplace.tsx`。

## 9.1 结构

1. Page Header：插件市场、可用工具数、刷新、自定义服务。
2. 运行时摘要：Node/npx、uv/uvx、已安装、工具数。
3. Tabs：发现插件 / 已安装。
4. 发现页：Search Field + 分类 Chips + 卡片网格。
5. 已安装页：服务器列表，不用再把市场卡片和已安装列表挤在一屏。
6. 自定义服务：Modal 或 Drawer 表单。

## 9.2 插件卡

- 顶部：名称、publisher、类别色小方块或 Remix 图标。
- 摘要最多三行。
- 标签最多三个，其余 `+N`。
- 底部：runtime、未就绪提示、安装按钮。
- 安装后按钮变“已安装”，点击跳已安装详情。
- 安装参数在 Modal 中填写；secret 用 SecretField，不回显。

## 9.3 已安装服务器

- Switch 启用/停用。
- 名称、传输方式、连接状态 Chip、工具数量。
- 操作：测试连接、查看工具、删除。
- 展开后：工具 Badge/Chip、只读/破坏性标记、协议版本、探测耗时、错误。
- 凭据只显示 env/header key 名，不显示值。

## 9.4 自定义服务

- stdio/http Segmented Control。
- stdio：名称、命令、参数、环境变量。
- http：名称、URL、请求头。
- 校验在对应字段显示；服务器错误用 Notification。

---

# 10. 页面 06：元素拾取器

对应：`src/views/Inspector.tsx`。

## 10.1 布局

右侧全高 Drawer，宽度 960px；内部左右分栏：

- 左 360–400px：应用选择、UI 树。
- 右：元素详情、候选选择器、路径。

## 10.2 头部与操作

- 应用 ComboBox，支持搜索。
- 刷新应用 Icon Button。
- 读取 UI 树 Button。
- 拾取光标位置 primary Button，带 3 秒倒计时。
- 无 AX 权限时显示空状态和授权动作，仍保留 Drawer 壳。

## 10.3 UI 树

- Tree View 作为树的外观与键盘导航。
- 每行：展开箭头、role、title、identifier、press 状态。
- 选中行 accent 浅底。
- 递归与 handle 选择逻辑不变。

## 10.4 右侧详情

1. ElementCard：role/subrole、enabled、title、description、identifier、value、rect、actions。
2. 候选选择器 Table：类型、稳定性、命中数、描述。
3. 命中数 >1 用 warning，不用 danger；命中 0 用 danger。
4. 路径：Breadcrumb 或 `role[index]` 列表。
5. 无 actions 时解释自绘界面需要视觉回退。

---

# 11. 页面 07：设置总览与常规

对应：`Settings.tsx` 的 general tab。

## 11.1 设置壳

采用 Settings Modal 的“左导航 + 右内容”结构：

```text
常规
网络
AI 与翻译
通知与邮件
自定义节点
权限
```

内容区顶部始终显示当前分组标题与说明。原 tab 持久化改为分组持久化。

## 11.2 常规页

1. 语言：Radio Card 两张，中文/English。
2. 更新：当前版本、检查、下载 Progress、发布说明、重启。
3. 开机启动：Switch + 当前 target + 开发模式提示。
4. 数据：KeyValueList，数据目录、流程目录、系统版本。
5. 关于：品牌图、版本、许可证、文档/GitHub Link Button。

不增加无意义的大图标和营销文案。

---

# 12. 页面 08：AI 与翻译设置

对应：`Settings.tsx` 的 AiCard、AssistantModelsEditor、BaiduTranslateCard。

## 12.1 AI 页结构

1. AI 状态摘要：是否配置、当前模型、连接测试。
2. 模型类型 Tabs：对话 / 生图 / 视频 / 向量 / 验证码 OCR。
3. 当前类型表单。
4. 小助手模型列表，只在对话组显示。
5. AI 语义自愈 Switch。
6. 百度翻译独立 Section Card。

## 12.2 模型表单

- 服务商预设 Select。
- Base URL Input。
- 模型 Input 或 ComboBox（允许自定义）。
- 超时 Number Field。
- API Key SecretField：留空保留、显式清除、只显示掩码。
- 非对话模型显示“继承对话配置”Chip，并列出 effective 值。
- 保存按钮只在 dirty 时可用。
- 测试连接结果：模型、延迟、回复摘要。

## 12.3 小助手模型

每行：名称、id、Base URL、模型、Key 状态、编辑、删除。  
行多时改为列表 + 编辑 Drawer，不在窄卡片里塞五个输入框。

## 12.4 百度翻译

- APPID Input。
- Secret 与 API Key 两个 SecretField。
- 通用/LLM 状态 Chip。
- 保存、试译；结果展示翻译文本、模式、延迟。

---

# 13. 页面 09：通知、邮件与失败告警

对应：BarkCard、WebhookCard、EmailCard、FailureNotifyCard。

## 13.1 页内 Tabs

Bark / 群机器人 / 邮件 / 失败告警。避免四张长表单纵向连在一起。

## 13.2 Bark

- 服务器 Input，placeholder 为官方地址。
- 设备 Key SecretField。
- 分组 Input、铃声 Input、级别 Select。
- 保存与发送测试推送。
- 测试结果显示 Toast；详细错误留在卡片。

## 13.3 群机器人

- 通道列表：平台、名称、地址掩码、状态、测试/编辑/删除。
- 新增/编辑 Drawer：平台 Select、名称 Input、URL SecretField。
- 企业微信/飞书/Slack 使用明确名称，不用模糊“机器人”。

## 13.4 邮件

- 账号列表：名称、邮箱、SMTP/IMAP 状态、缺密码 Chip。
- 新增/编辑 Drawer：服务商预设、显示名、邮箱、SMTP、安全、用户名、密码、IMAP。
- 测试连接分 SMTP/IMAP 两行结果。
- 发送测试邮件用 Modal 收集收件人，留空发给自己。

## 13.5 失败告警

- 总开关 Switch。
- Bark、Webhook、邮件三个通道 Checkbox/Select。
- 未配置的通道禁用并给设置入口。
- 保存后 Toast，不长期显示成功 Alert。

---

# 14. 页面 10：自定义节点

对应：`CustomNodesSettings.tsx`。

## 14.1 布局

上下两区，或宽屏左右两区：

1. JSON 编辑器：Textarea mono、格式化、插入示例、重新加载、保存。
2. 已生效节点：列表、字段数、执行类型、写操作、试跑、删除。

## 14.2 状态

- 文件路径：只读 Input + 复制。
- dirty：标题旁 Chip。
- 解析失败：编辑器下 Notification，保留原文和完整错误。
- 试跑结果：对应节点行的可展开日志。
- 删除：Confirm Modal。
- 保存成功后节点库更新， Toast 说明“节点面板已刷新”。

不为 JSON 编辑器手写伪代码高亮；本期保持可验证、可编辑的文本域。

---

# 15. 页面 11：权限设置

对应：Settings 的 perm tab，与 Dashboard 的诊断保持同一组件源。

## 15.1 三个权限卡

辅助功能、屏幕录制、自动化：

- 状态 Status Dot + Chip。
- 一句话说明影响哪些节点。
- 打开系统设置、请求/重置授权。
- 屏幕录制明确提示重启后生效。

## 15.2 权限排查

Accordion 默认折叠：

- 运行文件、App bundle、签名、cdhash。
- AX API、AX 探测、屏幕预检、窗口标题探测。
- 自动化 granted/denied/undetermined/unknown。
- `inconclusive` 显示“无法判定”，不能显示失败。
- 操作：重置辅助功能、重置屏幕录制、请求自动化、重启 App。

## 15.3 复用

把权限诊断抽成 `components/macrpa/PermissionDiagnostics.tsx`，Dashboard 和 Settings 共用，避免两处文案和状态再次分叉。

---

# 16. AI 小助手完整重设计

对应：`src/components/AssistantPanel.tsx`、`App.tsx` 的悬浮球。

## 16.1 免费与 Pro 边界

BoardUI 免费可用：Agent Chat、Agent Thinking、Composer Loader、Textarea、Popover、Dropdown、Button、Chip、Drawer。

**Composer、Composer Panel、Composer Attachments 是 Pro**。没有许可证时：

- 不安装、不仿制其专有源码。
- 使用 BoardUI Textarea + 公共按钮 + Popover 组成 MacRPA 自己的业务输入区。
- 如果用户有 Pro，再评估直接采用 Composer；它不是本次改造的前提。

## 16.2 入口与布局

- 悬浮球保留可拖动，位置仍按比例存 localStorage。
- 视觉改为品牌图标 + “AI 小助手”紧凑 Button；拖动时不触发动画。
- 点击打开右侧全高 Drawer，宽 420px；放大后 640px。
- 不再用贴着悬浮球的短抽屉，长对话和流程提案需要稳定滚动区域。

## 16.3 头部

品牌图、AI 小助手、当前模型与在线状态；右侧：新对话、历史、放大、关闭 Icon Button。

## 16.4 消息区

- 用户消息：accent 浅底或实心品牌块，靠右。
- 助手消息：不套厚重气泡，直接排版。
- 思考：Agent Thinking + 可折叠 reasoning 区。
- 流式：Composer Loader 只用于输入区加载边缘或 Agent Thinking，不给整个消息列表加发光。
- Markdown 保留现有安全 React 渲染，不引入 HTML 注入。
- 图片缩略图统一圆角与最大高度，点击查看可使用 Modal。

## 16.5 历史

历史以 Drawer 内覆盖列表或独立 Drawer 页展示：标题、时间、消息数、删除。当前会话 accent 浅底。保留最多 30 条与现有存储结构。

## 16.6 输入区

- 图片附件缩略图在文本域上方。
- 自动增高 Textarea。
- 底部：附件 Icon Button、模型 Select/Popover、发送 Icon Button。
- 发送中可停止时才显示停止；若现有后端不支持取消，不伪造停止功能。
- 快捷提问 Chips 在空会话或输入区上方出现，对话长时不常驻占空间。

## 16.7 流程提案卡

- 标题、解释、节点数、issues。
- 已保存时显示路径与“打开画布”primary。
- 未保存/有问题时明确说明，不出现误导性的成功状态。
- 放弃为 secondary/danger ghost。
- `macrpa:flows-changed` 与打开流程逻辑不变。

---

# 17. 全部弹窗、抽屉、菜单与反馈组件

| 现有组件/位置 | 新设计 |
|---|---|
| `Sheet.tsx` 大弹层 | 工作面板换 Drawer；设置换 Settings Modal |
| `Confirm.tsx` | BoardUI Modal alert dialog，保留 Promise 队列 API |
| 删除节点确认 | Modal，节点 Chip 列表，danger 确认 |
| 删除流程/文件夹/插件/账号 | 同一 ConfirmDialog，不写四套 |
| 流程入参 `ParamsDialog` | Drawer/Modal + Input/Number/Checkbox，校验在字段 |
| 运行前填参 `Flows.tsx` | Modal，必填标记，Enter 运行 |
| 模板库 | Modal：Search Field、分类 Chip、模板卡、导入按钮 |
| 全局变量 | Drawer：键值行、未保存 Chip、保存 |
| 版本历史 | 右侧 Drawer：快照时间、摘要、大小、恢复 |
| 文件树右键 | Context Menu |
| 节点/模型/应用菜单 | Dropdown 或 Popover，按是否有输入区分 |
| 命令面板 | BoardUI Command Palette，保留 ⌘K |
| 启动公告 | BoardUI Announcement + Modal 内容；保留“不再提示” |
| 更新提示 | Toast + 设置更新卡；新版本可点击 |
| 成功消息 | Toast.success |
| 失败消息 | 相关卡片内 Notification；全局失败才 Toast.error |
| 加载 | Skeleton 首次加载；Spinner 按钮内；进度用 Progress |
| 空状态 | 统一 EmptyState，说明原因和下一步 |
| 快捷键提示 | Kbd + Tooltip |
| 错误边界 | BoardUI 卡片 + 重试；画布错误仍提供 JSON 复制 |

---

# 18. 属性面板 17 类字段逐项设计

NodeInspector 不按节点类型重写 116 份表单，继续按 FieldSpec 分派。

| FieldKind | BoardUI 控件 | 具体设计 |
|---|---|---|
| `text` | Input | label/hint/error 一体化；支持 `$` 补全 |
| `textarea` | Textarea | 自动增高，长脚本有最大高度与滚动 |
| `number` | Number Field | min/max/step，非法值字段级错误 |
| `select` | Select | 空值 sentinel 保留；动态 channel 有加载/空态 |
| `bool` | Checkbox 或 Switch | 参数选项用 Checkbox，模式开关用 Switch |
| `target` | 业务组合卡 | 描述 Input、应用 ComboBox、候选摘要、拾取 Button |
| `value` | Select + 动态控件 | null/bool/string/number 分支保留 |
| `lines` | Textarea | 每行一项，hint 说明空行处理 |
| `app` | ComboBox | 搜索应用、bundle id 次级文本、刷新 |
| `mcp_tool` | ComboBox | 服务/工具两级选择，schema 表单在下方 |
| `email_account` | Select/ComboBox | 显示账号与 SMTP/IMAP 状态 |
| `flow` | ComboBox | 排除当前流程；失效引用 warning |
| `android_device` | ComboBox | 型号、serial、在线状态；允许手输 |
| `paths` | 路径列表 + Button | 文件/目录选择、去重、逐项删除 |
| `point` | 两个 Number Field + 拾取 | 3 秒倒计时，字段级错误 |
| `rect` | 四个 Number Field | 全空 = null 的逻辑保留 |
| `json_object` | 键值行 + 原始 JSON Accordion | 两种入口不同时抢焦点；解析错误就地显示 |

MCP 参数表单继续按 JSON Schema 生成：enum→Select、boolean→Checkbox、number→Number Field、字符串数组→列表编辑、路径→Path Field、复杂对象→原始 JSON。

---

# 19. 响应式、中英文、可访问性与状态

## 19.1 响应式

- ≥1280px：左栏 + 画布 + 属性面板。
- 960–1279px：属性面板浮动，左栏保持。
- <960px：左栏可折叠为 44px 图标轨；Drawer 宽度 `min(94vw, 设计宽度)`。
- 顶栏先隐藏文字，再合并低频动作到 Dropdown。
- 设置表单双栏在窄屏落单栏。
- 表格允许横向滚动，不压到文字不可读。

## 19.2 中英文

- 所有新文案走 `t()`，英文加入 `EN_UI` 或 `EN_NODES`。
- 不用固定宽度依赖中文两个字；按钮允许英文增长。
- 节点名、错误、路径不翻译。
- 页面标题“触发中心”对应“Triggers”，不再叫 Schedules。

## 19.3 可访问性

- Icon Button 必须有 `aria-label` 和 Tooltip。
- 焦点统一 `focus-visible:ring-2 focus-visible:ring-border-focus-ring`。
- 状态不能只靠颜色，配文字或图标。
- Modal 焦点陷阱、Esc 分层、Drawer 返回焦点必须实测。
- 键盘可完成：搜索节点、添加节点、编辑字段、保存、运行、关闭面板。
- 减少动态效果时所有非必要动画关闭。

## 19.4 状态矩阵

每个页面都要设计并验收：

- 首次加载。
- 空数据。
- 正常数据。
- 请求失败。
- 操作中/按钮 busy。
- 未保存。
- 无权限。
- 无配置（AI Key、邮件账号等）。
- 长文本/长路径。
- 中英文。
- 窄窗口。

---

# 20. 文件拆分、实施顺序与验收

## 20.1 文件拆分

```text
src/components/macrpa/
  AppTopbar.tsx
  PageHeader.tsx
  SectionCard.tsx
  StatusChip.tsx
  KeyValueList.tsx
  EmptyState.tsx
  SecretField.tsx
  ConfirmDialog.tsx
  PermissionDiagnostics.tsx

src/views/canvas/inspector/
  NodeInspector.tsx
  InspectorHeader.tsx
  InspectorSections.tsx
  fields/Field.tsx
  fields/TargetField.tsx
  fields/McpArgsField.tsx
  fields/Pickers.tsx

src/components/assistant/
  AssistantDrawer.tsx
  MessageList.tsx
  MessageItem.tsx
  AssistantComposer.tsx
  SessionHistory.tsx
  FlowProposalCard.tsx
```

`nodeCatalog.ts` 仍是节点规格真源，不把字段配置复制进新组件。

## 20.2 实施顺序

1. BoardUI 基础、别名、品牌 token、公共组件。
2. 属性面板与节点卡。
3. 左栏与工具栏。
4. 顶栏、Drawer/Modal/Confirm/Toast 公共壳。
5. 概览、录制器、触发中心。
6. 插件市场、拾取器。
7. 设置所有分组与自定义节点。
8. AI 小助手。
9. 模板库、全局变量、历史、命令面板、公告等收尾。
10. 删除旧 CSS 与重复常量，全量验证。

每一步都要让应用可运行，不做一次性不可回退的全仓重写。

## 20.3 验证命令

```bash
npm run check
npm run build
npm run tauri:dev
```

后端未改，不要求用 Rust 测试证明 UI；但若修改到节点契约，必须通过 `check:nodes`。

## 20.4 手工验收清单

- 打开、新建、重命名、删除、导入、导出流程。
- 拖节点、连线、分支、循环、撤销重做、框选、坐标自动保存。
- 编辑所有 FieldKind，MCP 动态参数，变量补全。
- 保存、校验、演练、单步、断点、暂停改变量、停止。
- 录制、编辑草稿、生成流程。
- 安装/卸载 launchd，热键、Webhook、邮件触发。
- MCP 安装、测试、启停、删除、自定义服务。
- 拾取应用 UI 树与光标元素。
- AI 设置五类端点、掩码 Key、测试连接、小助手模型。
- Bark、群机器人、邮件、失败告警。
- 自定义节点保存、错误、试跑、删除。
- AI 流式对话、图片、历史、生成流程、打开流程。
- 中文/英文、窄窗口、键盘、减少动态效果。
- WKWebView 中 Popover 定位、Drawer 滚动、pointer 拖拽、无文字叠影。

---

## 最终原则

1. **安装 BoardUI 的真实组件，不画一个相似版本冒充。**
2. **所有页面共享一套壳、状态、字段和反馈语言。**
3. **视觉重设计不改变流程数据、后端命令与画布引擎。**
4. **先保证工作台清晰、可靠、高密度，再考虑装饰。**
5. **每个页面按真实状态验收，而不是只看一张静态截图。**
