# UI 重构规范（shadcn/ui + 品牌靛蓝）

这次改造的目标：**只换皮，不换脑**。

- 界面从手搓的 `<div className="btn">`、`<input className="input">`、
  自绘遮罩层，换成 shadcn/ui 组件（Radix 行为 + Tailwind 工具类）。
- 颜色一律走 CSS 变量，色值只允许出现在 `src/theme.css` 里。
- **任何逻辑代码都不许动**：state、effect、事件处理、API 调用、props、
  条件判断、循环、排序、节流防抖——一行都不许改。

---

## 1. 品牌色（唯一真源）

品牌色取自 App 图标 `src/assets/brand-icon.png` 的主色 `#111885`（深靛蓝）。
色阶全部定义在 `src/theme.css`：

| 变量 | 值 | 用途 |
| --- | --- | --- |
| `--brand` | `#111885` | 填充色：主按钮、激活态、焦点环 |
| `--brand-deep` | `#0a0e5c` | 悬停 / 按下态 |
| `--brand-ink` | `#111885` | 文字色（浅底上对比度 ≥ 12:1） |
| `--brand-soft` | `#e9eaf6` | 浅底：选中项、标签、hover |
| `--brand-line` | `#b9bee6` | 描边：选中项边框、开关轨道 |

shadcn 的 token（`--primary` / `--accent` / `--ring` …）已经指向同一批值，
所以 `bg-primary`、`text-primary-foreground`、`ring-ring` 全都是品牌靛蓝。

**红线**：组件里出现任何字面色值（`#111885`、`rgb(...)`、`text-[#...]`）都算不合格。

### 两个同名不同义的坑（改之前务必知道）

1. **`--accent` 在两套体系里含义不同**：
   - shadcn 的 `--accent` = **浅底**（选中项 / 悬停态），`--accent-foreground` = 靛蓝字。
   - 旧样式的"实心填充靛蓝"已经迁到 `--brand` / `--brand-deep` / `--brand-ink` / `--brand-soft`。
   - 写"实心靛蓝"一律用 `--brand`（或 `bg-brand`），别再写 `--accent`。
2. **Tailwind v4 的 `border` 默认取 `currentColor`**（也就是黑边）。
   `src/theme.css` 的 `@layer base` 里已经把全站默认描边色定成 `--line`，
   需要别的颜色时用 `border-[var(--xxx)]` 覆盖（工具类层级更高，一定压得住）。

### 品牌色在 Tailwind 里的名字

`bg-brand` · `text-brand-ink` · `bg-brand-soft` · `border-brand-line` ·
`bg-brand-deep` · `hover:bg-brand-soft-2` · `text-brand` —— 都在 `@theme inline` 里接好了，
不需要再自己写任意值。

---

## 2. 密度规格（一台工作台，不是消费级 App）

shadcn 默认尺寸偏大（36px 控件 / 14px 文字），这个应用原本是 30px / 13px 的紧凑工作台。
**已按下面的规格改过 shadcn 组件，不要再改回去**：

| 控件 | 高 | 文字 | 圆角 |
| --- | --- | --- | --- |
| Button default | 30px | 13px | 8px |
| Button sm | 26px | 12px | 8px |
| Button xs | 22px | 11px | 6px |
| Button icon / icon-sm / icon-xs | 30 / 26 / 22px | — | 8px |
| Input / Select / Textarea | 30px（多行自适） | 13px | 8px |
| 正文 | — | 13px | — |
| 弱提示 / 说明文字 | — | 11–12px | — |
| 代码 / 变量 / 数据 | — | 12px 等宽 | — |

圆角阶梯：小挂件 6 / 控件与按钮 8 / 卡片 12 / 浮层 16。
控件和按钮**必须是同一个半径**——表单里两者并排，差 1px 都看得出来虚。

---

## 3. 组件清单（已在 `src/components/ui/`）

```
button  input  textarea  label  select  checkbox  switch  radio-group
tabs  card  badge  separator  scroll-area  dialog  sheet  alert-dialog
dropdown-menu  tooltip  popover  command  table  progress  skeleton
toggle-group  accordion  alert  sonner  slider  collapsible  hover-card
```

常用 API（shadcn v4 / Radix）：

```tsx
<Button variant="default|secondary|outline|ghost|destructive|link"
        size="default|sm|xs|icon|icon-sm|icon-xs">…</Button>

<Input placeholder=… value=… onChange=… disabled=… />
<Textarea rows=… />
<Label htmlFor=…>…</Label>

<Select value={v} onValueChange={setV}>
  <SelectTrigger><SelectValue placeholder="…" /></SelectTrigger>
  <SelectContent>
    <SelectItem value="x">…</SelectItem>
  </SelectContent>
</Select>

<Checkbox checked={b} onCheckedChange={setB} />
<Switch checked={b} onCheckedChange={setB} />
<Tabs value={v} onValueChange={setV}>
  <TabsList><TabsTrigger value="a">A</TabsTrigger></TabsList>
  <TabsContent value="a">…</TabsContent>
</Tabs>

<Sheet open={open} onOpenChange={setOpen}>
  <SheetContent side="right"><SheetHeader><SheetTitle>…</SheetTitle></SheetHeader>…</SheetContent>
</Sheet>

<AlertDialog open={open} onOpenChange={setOpen}>
  <AlertDialogContent><AlertDialogHeader><AlertDialogTitle>…</AlertDialogTitle></AlertDialogHeader>
  <AlertDialogFooter><AlertDialogCancel>取消</AlertDialogCancel><AlertDialogAction>删除</AlertDialogAction></AlertDialogFooter>
  </AlertDialogContent>
</AlertDialog>

<Command><CommandInput /><CommandList><CommandGroup><CommandItem onSelect={fn}>…</CommandItem></CommandGroup></CommandList></Command>

<Table><TableHeader><TableRow><TableHead>…</TableHead></TableRow></TableHeader>
       <TableBody><TableRow><TableCell>…</TableCell></TableRow></TableBody></Table>
```

**换原生控件时的坑**：

- 原生 `<select value onChange>` → Radix `Select`：`onChange(e.target.value)`
  变成 `onValueChange(v)`；原生 `<option>` 变成 `SelectItem`；空值用 `"__none__"`
  之类的哨兵值（Radix 不接受空字符串作为 item value）。
- 原生 `<input type="checkbox" checked onChange>` → `Checkbox`：
  `onChange` 变成 `onCheckedChange`，取值是 `boolean | "indeterminate"`。
- Radix 组件是 **controlled**：必须传 `value/checked` + `onValueChange/onCheckedChange`，
  不要用 `defaultValue` 走非受控，否则数据和界面会不同步。
- `Dialog` / `Sheet` / `AlertDialog` 默认是 `modal`，会在里面锁滚动并做焦点陷阱——
  这正是原来手写遮罩缺的东西。

---

## 4. 旧类名 → shadcn 对照表

| 旧类名 | 新组件 |
| --- | --- |
| `.btn .btn-primary` | `<Button>` |
| `.btn .btn-quiet` | `<Button variant="ghost">` |
| `.btn .btn-outline` | `<Button variant="outline">` |
| `.btn .btn-danger` | `<Button variant="destructive">` |
| `.btn .btn-ok` | `<Button>` + `className="bg-[var(--ok-fill)] hover:bg-[var(--ok-fill)]/90"` |
| `.btn .btn-warn` | `<Button>` + `className="bg-[var(--warn-fill)] hover:bg-[var(--warn-fill)]/90"` |
| `.btn .btn-icon` | `<Button size="icon-sm">` |
| `.btn .btn-util` | `<Button size="sm" variant="ghost">` |
| `.input` | `<Input>` |
| `.textarea` | `<Textarea>` |
| `.select` | `<Select>` |
| `.card` | `<Card>` / `<CardHeader>` / `<CardContent>` |
| `.pill` / `.tag` | `<Badge>` |
| `.tabs` / `.tab` | `<Tabs>` / `<TabsTrigger>` |
| `.switch` | `<Switch>` |
| `.notice .notice-ok` | `<Alert variant="success">` |
| `.notice .notice-warn` | `<Alert variant="warning">` |
| `.notice .notice-danger` | `<Alert variant="destructive">` |
| `.sheet` / `.cmd-overlay` | `<Sheet>` / `<Dialog>` |
| `.confirm-box` | `<AlertDialog>` |
| `.cmd-panel` | `<Command>` |
| `.menu` | `<DropdownMenu>` |
| `.empty` | 保留旧类（空态是定制过的，文案分三段），但内部结构换成 shadcn 卡片 |

没列到的旧类名（`.topbar`、`.field`、`.row`、`.kv` 等纯排版类）继续用，
它们现在关在 `@layer components` 里，不会盖掉 shadcn 组件的 Tailwind 工具类。

---

## 5. 图标

继续用项目自带的 `src/components/Icon.tsx`（`import Icon from "@/components/Icon"`）。
这套图标是专门画的：`history` 和 `clock` 刻意不同，`stop` 用方块不用叉号——
换成 lucide 会丢掉这些语义区分。shadcn 组件的图标位直接塞 `<Icon />` 即可。

```tsx
<Button size="sm" variant="ghost"><Icon name="history" size={12} />历史</Button>
```

---

## 6. 一定要转发 ref（React 18 的坑，也是最贵的一个）

本项目是 **React 18.3**，不是 19。现在 shadcn registry 上的组件是按 React 19 写的
（`function Button(props)` 直接把 `ref` 当普通 prop），**在 React 18 下 ref 会断**。

Radix 的触发器几乎都用 `asChild` 把我们的组件包进去：

```tsx
<PopoverTrigger asChild>
  <Button>…</Button>
</PopoverTrigger>
```

Radix 会 clone 这个 `<Button>` 元素，把自己的 ref 塞进去，再指望它转给真实 DOM 节点。
`Button` 没有 forwardRef → ref 断在中间 → **Radix 拿不到锚点元素**，
浮层就没有定位基准，停在 `translate(0, -200%)`（跑到屏幕左上角外面去了），
同时焦点也管不住。React 18 还会报：

```
Warning: Function components cannot be given refs.
TypeError: Cannot add property current, object is not extensible
```

**规则**：`src/components/ui/` 里凡是渲染原生标签（button / input / textarea / div…）
或包着 Radix 根节点的组件，一律写成 `React.forwardRef`。
已补齐的：`button` `input` `textarea` `badge` `label` `checkbox` `switch`
`separator` `progress` `card`（含子件）`table`（含子件）`alert`（含子件）`skeleton`。

> 排查这类问题的快捷方式：在浏览器 console 里量浮层位置。
> `document.querySelector('[data-slot=popover-content]').getBoundingClientRect()`；
> 如果 wrapper 的 transform 是 `translate(0px, -200%)`，就是 ref 断了。

---

## 7. 面板（Sheet）必须是非模态的

`src/components/Sheet.tsx` 里的 `Dialog` 必须写 `modal={false}`。

Radix 的模态 Dialog 会给 `document.body` 加 `pointer-events: none`，把弹层之外的
整个应用（画布、顶栏、AI 助手）都变成不可点。于是用户在面板开着的时候点画布上的
按钮，**第一次点击只是把面板关掉，第二次才点得中**——看起来就是"按钮要点两下"。

面板的定位本来就是"盖在画布上的一层"，不是"接管整个应用的对话框"：
从面板点回画布应该一步到位。改法：

1. `modal={false}` → 背景保持可交互；
2. 遮罩自己画（`DialogContent` 的 `overlay={false}`），并加 `pointer-events-none`
   ——因为 Radix 的 `DialogOverlay` 只在 modal 时才渲染
   （源码就是 `context.modal ? <Presence>…</Presence> : null`）；
3. 遮罩不吃指针，但 Radix 仍在 document 上监听 pointerdown，
   所以"点面板外关闭"照样生效。

**该保持模态的**：删除确认框（`AlertDialog`）、命令面板（⌘K）——它们就该独占交互，
背景不可点是对的。

---

## 8. 有意保留的原生元素（不是漏改）

下面这些**故意**不用 shadcn 组件，换过去反而会丢东西：

| 位置 | 为什么保留 |
|---|---|
| 隐藏的 `<input type="file">` | 只是给后端 API 喂文件，没有可视 UI；系统文件选择器不该被 shadcn 包一层 |
| 画布节点上的断点圆点 / "从此处运行"（`MacRpaNode`） | React Flow 节点内部的命中区，尺寸和拖拽行为都是自己算的 |
| 节点面板里的行内改名输入框（`FlowFiles` 的 `.ft-input`） | 树形列表行内的紧凑输入，和行高绑死；shadcn Input 的 30px 高度会撑破行 |
| 变量自动补全的候选项（`VarComplete` 的 `.var-suggest-item`） | 自绘 listbox，要自己管键盘高亮；换成 Command 会多一层语义 |
| 节点画布上的分类折叠标题（`NodePalette` 的 `.palette-group-title`） | 分类点 + 计数 + 箭头的组合排版，Collapsible 套不上 |
| 文件树右键菜单项（`FlowFiles` 的 `.ctx-item`） | 目前的右键菜单是自绘浮层；换 `ContextMenu` 要重接 `onContextMenu`，属于改逻辑 |
| `.field` / `.field-row` / `.row` / `.col` / `.kv` / `.empty` 等排版类 | 纯排版工具类，不是组件；继续关在 `@layer components` 里 |

---

## 9. 红线

1. **不动逻辑**：不改 state / effect / handler / API 调用 / props 签名 / 条件分支。
   允许改的只有 JSX 结构与 `className`。
2. **不引入新依赖**：只用 `src/components/ui/` 里已有的组件 + 已装的
   `lucide-react` / `radix-ui` / `class-variance-authority`。
3. **不写死色值**：颜色一律 `var(--brand)` 系列或 shadcn 的 `bg-primary` 等。
4. **不删功能**：原来能点的地方，改造后还得能点；原来显示的信息一条都不能少。
5. **改完必须过类型检查**：`npx tsc --noEmit` 必须零报错。
6. 破坏性操作（删除、清空）用 `variant="destructive"`，并且默认焦点落在取消上。
7. 一屏之内实心主按钮不超过一个——次要动作走 `outline` / `ghost`。
