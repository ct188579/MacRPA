// 节点类型目录：默认值、字段定义、分类配色。
// 字段定义同时驱动「节点属性面板」的渲染，避免每个节点写一遍表单。

import { t } from "./i18n";
import type { CustomNodeDef, FlowNode } from "./types";

/** 免费API节点 summary 用的接口短名（与 freeapi.rs APIS 保持一致） */
const FREE_API_LABELS: Record<string, string> = {
  hash: "字符串加密",
  captcha: "运算验证码",
  qrcode: "二维码",
  password: "随机密码",
  mock: "Mock 数据",
  picsum: "随机图片",
  ping: "连通检测",
  mgc: "敏感词",
  bing: "必应壁纸",
  video_parse: "短视频解析",
};

export type Category =
  | "ui"
  | "data"
  | "control"
  | "system"
  | "tool"
  | "human"
  | "ai"
  | "browser"
  | "ext";

export type FieldKind =
  | "text"
  | "number"
  | "textarea"
  | "select"
  | "bool"
  | "target"
  | "value"
  | "lines"
  /** 从「已安装的 App」里搜一个（open_app 用） */
  | "app"
  /** 列出已安装插件的全部工具，选中即确定 server + tool（mcp_call 用） */
  | "mcp_tool"
  /** 从「设置 → 邮件账号」里选一个（email_send / email_read 用） */
  | "email_account"
  /** 从流程库里选一条（sub_flow 用） */
  | "flow"
  /** 选一台已连接的 Android 设备：可手填序列号，也可从 `adb devices` 里挑（android 用） */
  | "android_device"
  /** 文件 / 文件夹路径列表：多行输入 + 系统原生选择按钮（lan_share 用） */
  | "paths"
  /** 屏幕点坐标 {x, y}：两个数字输入（drag 的终点、find_image 的区域用） */
  | "point"
  /** 屏幕矩形 {origin:{x,y}, size:{width,height}}：四个数字输入 */
  | "rect"
  /**
   * 键值对编辑器：一行一个 key / value，整体序列化成 JSON 对象字符串存储。
   * 给 AI 节点的「自定义参数」用——厂商可选字段太多，让用户直接写 JSON 门槛太高。
   */
  | "json_object";

export interface FieldSpec {
  key: string;
  label: string;
  kind: FieldKind;
  options?: { value: string; label: string }[];
  placeholder?: string;
  hint?: string;
  min?: number;
  max?: number;
  /**
   * text 字段旁加一个「浏览…」按钮：
   * - `save`：系统「存储」对话框，用来给还不存在的文件起名
   * - `open`：系统「打开」对话框，用来挑一个已有的文件
   * - `dir`：系统目录选择，用来挑一个文件夹
   */
  picker?: "save" | "open" | "dir";
  /**
   * 点「浏览…」时对话框里预填的文件名（字段为空时用）。
   *
   * 不填的话对话框打开是空文件名，用户得自己想一个——截图这种"一定有输出文件"
   * 的字段给个默认名能省一步。字段里已经有值时以字段值为准。
   */
  pickerName?: string;
  /**
   * 动态选项来源：选项不在目录里写死，运行时去问后端。
   *
   * 目前只有 `webhook_channels`——通道是用户自己配的（可能零个、可能五个），
   * 写死选项既不可能也不该：nodeCatalog 是静态表，还要生成文档。
   */
  source?: "webhook_channels";
  /**
   * 只在另一个字段等于某个值时才显示。
   *
   * 用在「这个字段对当前选择没有意义」的地方——截图选了「复制到剪贴板」，
   * 保存路径就不该还占着一行让人以为填了会生效。
   * 只支持「等于」：需要更复杂的联动时，说明该拆节点了。
   */
  visibleWhen?: { key: string; equals: string };
}

export interface NodeSpec {
  type: string;
  label: string;
  category: Category;
  /** 该节点是写操作，Agent 模式下需要人工审批 */
  destructive?: boolean;
  /** 条件节点：两条出边 true / false */
  branch?: boolean;
  /** 循环节点：额外一条 body 边 */
  hasBody?: boolean;
  /**
   * 预设节点：本身不是一种新 NodeKind，而是「某个基础节点 + 固定字段」的
   * 快捷方式。序列化进流程文件时 type 用的是 flowType（如 free_api / mac_util），
   * 预设只负责把 `api` / `action` 等判别字段预先填好、并给一个更具体的名字。
   * 例：free_api_hash → type 仍是 free_api，但 api 固定为 "hash"。
   */
  flowType?: string;
  /**
   * 不进节点面板（如被拆成 14 个预设的 free_api 基础项本身）。
   * 仍然保留在 NODE_SPECS 里，供 specOf() 按流程 type 找到它、渲染属性面板。
   */
  hidden?: boolean;
  /**
   * 引擎尚未实现该节点（跑起来会返回 Unsupported）。
   * 面板里置灰、不可添加，避免「能拖进画布、运行才报错」的陷阱。
   * 已存在的旧流程仍能正常渲染，只是跑不过去。
   */
  unimplemented?: boolean;
  /**
   * 节点级提示：显示在属性面板顶部的一条警示。
   *
   * 和字段的 `hint` 分工不同——`hint` 解释「这个字段怎么填」，
   * `note` 讲「这个节点在什么情况下会失效 / 有什么前置条件」，
   * 属于整块能力层面的限制，不适合挂在某一个输入框下面。
   */
  note?: string;
  defaults: Record<string, unknown>;
  fields: FieldSpec[];
  /** 一句话说明，显示在节点卡片上 */
  summary: (data: Record<string, unknown>) => string;
}

export const CATEGORIES: { key: Category; label: string; color: string }[] = [
  { key: "ui", label: "界面操作", color: "#0071e3" },
  { key: "data", label: "数据", color: "#34a853" },
  { key: "control", label: "控制流", color: "#8b5cf6" },
  { key: "system", label: "系统", color: "#f59e0b" },
  // 「工具」放的是联网取数据/取文件的节点：免费 API 封装，以及 m3u8 下载这类
  // 自包含的抓取节点。它们和「系统」的区别是：系统节点动的是本机
  // （App、文件、剪贴板、进程），工具节点要出网换东西回来。
  // 混在一起时用户找「天气」要在「打开 App / 文件操作」之间翻，很难找。
  { key: "tool", label: "工具", color: "#14b8a6" },
  { key: "ai", label: "AI", color: "#6366f1" },
  { key: "browser", label: "浏览器", color: "#0ea5e9" },
  { key: "human", label: "人机协作", color: "#ec4899" },
  { key: "ext", label: "扩展", color: "#6b7280" },
];

export function categoryColor(c: Category): string {
  return CATEGORIES.find((x) => x.key === c)?.color ?? "#6b7280";
}

// ---------------------------------------------------------------- 默认值

export function emptyTarget() {
  return {
    description: "",
    app: null as null | { pid?: number; name?: string; bundle_id?: string },
    selector: { candidates: [] as unknown[], min_score: 0.75, min_margin: 0.15 },
  };
}

const WAIT_STATES = [
  { value: "exists", label: "出现" },
  { value: "not_exists", label: "消失" },
  { value: "enabled", label: "可点击" },
  { value: "value_changed", label: "值变化" },
];

const COMPARE_OPS = [
  { value: "eq", label: "等于" },
  { value: "ne", label: "不等于" },
  { value: "gt", label: "大于" },
  { value: "ge", label: "大于等于" },
  { value: "lt", label: "小于" },
  { value: "le", label: "小于等于" },
  { value: "contains", label: "包含" },
  { value: "starts_with", label: "开头是" },
  { value: "is_empty", label: "为空" },
  { value: "is_not_empty", label: "不为空" },
];

const TABLE_AGGS = [
  { value: "count", label: "计数" },
  { value: "sum", label: "求和" },
  { value: "avg", label: "平均" },
  { value: "min", label: "最小值" },
  { value: "max", label: "最大值" },
];

const targetField = (): FieldSpec => ({
  key: "target",
  label: "目标元素",
  kind: "target",
});

/**
 * 免费 API 预设节点的公共字段：每个接口都共享 params/save_to/into/timeout，
 * 只是 `api` 固定 + 标签不同。返回的 fields 里**不含** api 下拉——api 已经由预设
 * 锁死，用户要换接口就拖另一个节点。
 *
 * ALAPI 接口额外多两个字段：token（留空读环境变量 ALAPI_TOKEN）和
 * url_into（把 data.video_url 这类直链单独存一个变量）。
 */
function freeApiFields(opts: {
  binary?: boolean;
  /** 图片类接口在「存储」面板里预填的文件名（必须带扩展名） */
  pickerName?: string;
  hint: string;
  token?: boolean;
  urlInto?: string;
  intoHint?: string;
}): FieldSpec[] {
  const { binary, hint, pickerName, token, urlInto, intoHint } = opts;
  const fields: FieldSpec[] = [
    {
      key: "params",
      label: "参数（每行 name=value）",
      kind: "lines",
      placeholder: "text=你好\nsize=300",
      hint,
    },
  ];
  if (binary) {
    fields.push({ key: "save_to", label: "图片保存到（必填）", kind: "text", picker: "save", pickerName: pickerName ?? "图片.png", placeholder: "/tmp/qr.png", hint: "图片接口必须落盘；变量里存的是路径" });
  }
  if (token) {
    fields.push({
      key: "token",
      label: "ALAPI Token",
      kind: "text",
      placeholder: "留空则读环境变量 ALAPI_TOKEN",
      hint: "获取方法：登录 alapi.cn → 控制台 → 个人管理 → 个人中心，复制 Token（官网教程见节点顶部提示）。会明文写进流程文件，分享/上传前请清空",
    });
  }
  fields.push({
    key: "into",
    label: "结果存入变量",
    kind: "text",
    hint: intoHint ?? (binary ? "图片落盘路径" : "JSON 响应原文"),
  });
  if (urlInto) {
    fields.push({
      key: "url_into",
      label: "直链存入变量（可选）",
      kind: "text",
      placeholder: urlInto,
      hint: "从响应里提取 data.video_url 单独存一个变量，下载 / 播放直接用",
    });
  }
  fields.push({ key: "timeout_secs", label: "超时（秒）", kind: "number", min: 1, max: 3600 });
  return fields;
}

/** 构造一个免费 API 预设节点（type 仍是 free_api，api 已锁死） */
function freeApiPreset(
  key: string,
  api: string,
  label: string,
  opts: {
    binary?: boolean;
    /** 图片类接口在「存储」面板里预填的文件名（必须带扩展名） */
    pickerName?: string;
    token?: boolean;
    category?: Category;
    hint: string;
    into?: string;
    intoHint?: string;
    urlInto?: string;
    params?: string[];
    defaults?: Record<string, string>;
    /** 节点级警示（面板顶部），用于"需要会员 / 需要先完成某步"这类前置条件 */
    note?: string;
  }
): NodeSpec {
  const into = opts.into ?? (opts.token ? "api_text" : "api_resp");
  return {
    type: key,
    flowType: "free_api",
    label,
    // 默认归到「工具」：这些节点都是调外部 HTTP 接口换数据，
    // 和本机操作（App / 文件 / 剪贴板）不是一类东西；AI 翻译归到「AI」
    category: opts.category ?? "tool",
    destructive: false,
    note: opts.note,
    defaults: {
      api,
      params: opts.params ?? [],
      into,
      save_to: null,
      token: null,
      url_into: opts.urlInto ?? null,
      timeout_secs: 30,
      ...(opts.defaults ?? {}),
    },
    fields: freeApiFields({
      binary: opts.binary,
      pickerName: opts.pickerName,
      token: opts.token,
      urlInto: opts.urlInto,
      intoHint: opts.intoHint,
      hint: opts.hint,
    }),
    summary: (d) => {
      const n = Array.isArray(d.params) ? d.params.length : 0;
      return t(label) + (n ? t(" · {n} 参数", { n }) : "") + (d.save_to ? t(" · 存图") : "");
    },
  };
}

/** 百度翻译支持的常用语种（官方 201 种，这里只放常打的；其余可在文本里直接写代码） */
const BAIDU_LANGS: { value: string; label: string }[] = [
  { value: "zh", label: "中文（简体）" },
  { value: "en", label: "英语" },
  { value: "jp", label: "日语" },
  { value: "kor", label: "韩语" },
  { value: "fra", label: "法语" },
  { value: "de", label: "德语" },
  { value: "spa", label: "西班牙语" },
  { value: "ru", label: "俄语" },
  { value: "cht", label: "中文（繁体）" },
  { value: "yue", label: "粤语" },
  { value: "wyw", label: "文言文" },
];

function baiduLangLabel(code: string): string {
  return BAIDU_LANGS.find((l) => l.value === code)?.label ?? code;
}

/**
 * 百度翻译节点（`mode` 区分通用文本翻译 / 大模型翻译）。
 *
 * 为什么不做成 free_api 的预设：百度这套凭证是 **APPID + 密钥**（签名鉴权），
 * 不是一个 token 字符串，free_api 的 `token` 字段塞不下；而翻译节点最常被
 * 导出分享，凭证只能放设置里（见「设置 → AI → 百度翻译」）。
 *
 * 两种模式的接口、鉴权、参数都不同，所以拆成两个面板节点，共用一个 flowType
 * （`baidu_translate`），由 `mode` 决定走哪个接口。
 */
function baiduTranslatePreset(
  key: string,
  mode: "nmt" | "llm",
  label: string,
  opts: { hint: string; note?: string }
): NodeSpec {
  const fields: FieldSpec[] = [
    {
      key: "q",
      label: "要翻译的文本",
      kind: "textarea",
      placeholder: "你好，世界（也可以写 $variable 引用上游变量）",
      hint: opts.hint,
    },
    {
      key: "from",
      label: "源语言",
      kind: "select",
      options: [{ value: "auto", label: "自动检测" }, ...BAIDU_LANGS],
      hint: "不确定原文是什么语言就留「自动检测」",
    },
    {
      key: "to",
      label: "目标语言",
      kind: "select",
      options: BAIDU_LANGS,
      hint: "目标语言不能是自动检测",
    },
  ];
  if (mode === "llm") {
    fields.push({
      key: "reference",
      label: "翻译指令（可选）",
      kind: "text",
      placeholder: "采用学术风格翻译",
      hint: "告诉模型怎么翻：如「采用意译」「保持口语化」「面向小学生」。最多 500 字，只有大模型翻译支持",
    });
  }
  fields.push({ key: "into", label: "结果存入变量", kind: "text", hint: "纯译文文本；原文有多行时译文也按行返回" });
  fields.push({ key: "timeout_secs", label: "超时（秒）", kind: "number", min: 1, max: 3600 });

  return {
    type: key,
    flowType: "baidu_translate",
    label,
    category: "ai",
    destructive: false,
    note: opts.note,
    defaults: {
      mode,
      q: "",
      from: "auto",
      to: "zh",
      ...(mode === "llm" ? { reference: null } : {}),
      into: "translated",
      timeout_secs: 30,
    },
    fields,
    summary: (d) => t("译成{lang}", { lang: baiduLangLabel(String(d.to ?? "zh")) }),
  };
}

/** 构造一个 Mac 原生操作预设节点（type 仍是 mac_util，action 已锁死） */function macUtilPreset(
  key: string,
  action: string,
  label: string,
  opts: {
    input: boolean;
    output: "save" | "dir" | false;
    /** 「存储」面板预填的文件名（必须带扩展名），避免默认的 untitled */
    pickerName?: string;
  }
): NodeSpec {
  const fields: FieldSpec[] = [];
  if (opts.input) {
    fields.push({
      key: "input",
      label: "输入路径",
      kind: "text",
      picker: "open",
      placeholder: "~/Downloads/report.pdf",
      hint: "支持 $变量与 ~",
    });
  }
  if (opts.output) {
    // 压缩要起新文件名，解压要选落地目录 —— 两者对话框不同，不能都按「存储」给
    fields.push({
      key: "output",
      label: opts.output === "dir" ? "输出目录" : "输出路径",
      kind: "text",
      picker: opts.output,
      pickerName: opts.pickerName,
      placeholder:
        opts.output === "dir" ? "留空 = 与输入同目录" : "留空 = 与输入同目录自动推断",
      hint: opts.output === "dir" ? "解压到哪个文件夹" : "压缩包路径，通常以 .zip 结尾",
    });
  }
  fields.push({ key: "into", label: "结果存入变量", kind: "text", hint: "输出路径 / 操作摘要" });

  return {
    type: key,
    flowType: "mac_util",
    label,
    category: "system",
    destructive: true,
    defaults: { action, input: null, output: null, into: null },
    fields,
    summary: (d) => (opts.input ? `${t(label)} ${String(d.input ?? "")}` : t(label)),
  };
}

/**
 * 构造一个电源动作预设节点（type 仍是 power，action 已锁死）。
 *
 * 只有「延迟」一个字段：动作本身已经写在节点名里（息屏 / 关机 / 重启…），
 * 再摆一个锁死的下拉框只是噪音。
 */
function powerPreset(
  key: string,
  action: string,
  label: string,
  opts: { destructive?: boolean } = {}
): NodeSpec {
  return {
    type: key,
    flowType: "power",
    label,
    category: "system",
    destructive: opts.destructive ?? false,
    defaults: { action, delay_secs: "" },
    fields: [
      {
        key: "delay_secs",
        label: "延迟（秒）",
        kind: "text",
        placeholder: "0 = 立刻",
        hint: "支持 $变量。填了延迟就立刻返回，流程剩下的节点照跑，到点才执行",
      },
    ],
    summary: (d) => {
      const s = String(d.delay_secs ?? "").trim();
      return s && s !== "0" ? t("{label}（{s} 秒后）", { label: t(label), s }) : t(label);
    },
  };
}

/**
 * 构造一个表格变换预设（type 是 table_transform，op 已锁死）。
 *
 * 六个动作拆成六个预设而不是一个带下拉的节点：每种的必填字段不同，
 * 混在一起会让「排序」面板里挂着三个用不上的输入框。
 */
function tableTransformPreset(
  key: string,
  op: string,
  label: string,
  fields: FieldSpec[],
  summary: (d: Record<string, unknown>) => string
): NodeSpec {
  return {
    type: key,
    flowType: "table_transform",
    label,
    category: "data",
    destructive: false,
    defaults: {
      source: "rows",
      op,
      condition: "",
      column: "",
      columns: "",
      ascending: true,
      agg: "count",
      value_column: "",
      other: "",
      right_column: "",
      into: "result",
    },
    fields: [
      {
        key: "source",
        label: "表格变量",
        kind: "text",
        placeholder: "rows",
        hint: "表格变量名；支持 $sheet.rows 这种点路径",
      },
      ...fields,
      { key: "into", label: "结果存入变量", kind: "text", placeholder: "result" },
    ],
    summary,
  };
}

/** 表格变换的公共列字段：多数动作都是「按某一列」 */
const columnField = (label: string, hint: string): FieldSpec => ({
  key: "column",
  label,
  kind: "text",
  placeholder: "部门",
  hint,
});

// ---------------------------------------------------------------- 目录

export const NODE_SPECS: Record<string, NodeSpec> = {
  // ---- 界面操作 ----
  click: {
    type: "click",
    label: "点击",
    category: "ui",
    destructive: true,
    defaults: { target: emptyTarget(), point: null, button: "left", count: 1 },
    fields: [
      targetField(),
      {
        key: "point",
        label: "屏幕坐标（可选）",
        kind: "point",
        hint: "填了就跳过元素定位，先把光标移到这个点再点击。元素定位报「命中多个」或节点没有稳定标识时用它",
      },
      {
        key: "button",
        label: "按键",
        kind: "select",
        options: [
          { value: "left", label: "左键" },
          { value: "right", label: "右键" },
          { value: "middle", label: "中键" },
        ],
      },
      { key: "count", label: "点击次数", kind: "number", min: 1, max: 3 },
    ],
    summary: (d) =>
      d.point
        ? `${t("坐标点击")} ${formatPoint(d.point)}`
        : str(d, "target", "description") || t("未指定目标"),
  },
  type_text: {
    type: "type_text",
    label: "输入文本",
    category: "ui",
    destructive: true,
    defaults: { target: emptyTarget(), text: "", clear_first: false },
    fields: [
      targetField(),
      { key: "text", label: "文本", kind: "textarea", placeholder: "支持 $变量名" },
      { key: "clear_first", label: "先清空", kind: "bool" },
    ],
    summary: (d) => (d.text ? `"${String(d.text).slice(0, 20)}"` : t("未填写文本")),
  },
  read_text: {
    type: "read_text",
    label: "读取文本",
    category: "ui",
    defaults: { target: emptyTarget(), into: "text" },
    fields: [targetField(), { key: "into", label: "存入变量", kind: "text" }],
    summary: (d) => (d.into ? `→ $${String(d.into)}` : t("未指定变量")),
  },
  press: {
    type: "press",
    label: "按下",
    category: "ui",
    destructive: true,
    defaults: { target: emptyTarget() },
    fields: [targetField()],
    summary: (d) => str(d, "target", "description") || t("未指定目标"),
  },
  scroll: {
    type: "scroll",
    label: "滚动",
    category: "ui",
    defaults: { target: emptyTarget(), delta: -3 },
    fields: [targetField(), { key: "delta", label: "行数（负=向下）", kind: "number" }],
    summary: (d) => t("{n} 行", { n: Number(d.delta ?? 0) }),
  },
  /**
   * 悬停：把光标停在元素上并停留一会儿。
   *
   * 这是「悬停才展开」的菜单（菜单栏、Office 功能区、网页下拉）唯一通吃的做法——
   * AX 的 AXShowMenu 只对一部分控件有效，剩下那些只能真的把鼠标移过去。
   */
  hover: {
    type: "hover",
    label: "悬停",
    category: "ui",
    defaults: { target: emptyTarget(), dwell_ms: 400 },
    fields: [
      targetField(),
      {
        key: "dwell_ms",
        label: "停留（毫秒）",
        kind: "number",
        min: 50,
        max: 10000,
        hint: "光标停在那里多久。菜单类一般 300–600ms 就展开；太短会被当成路过",
      },
    ],
    summary: (d) => {
      const who = str(d, "target", "description") || t("未指定目标");
      return t("悬停 {who} {ms}ms", { who, ms: Number(d.dwell_ms ?? 400) });
    },
  },
  /**
   * 拖拽：从一处按住左键拖到另一处。
   *
   * 终点可以给元素（元素中心）或坐标；两个都给时元素优先。
   * 拖动是分步合成的——一步跳到终点会被多数应用当成"点击后光标移开"。
   */
  drag: {
    type: "drag",
    label: "拖拽",
    category: "ui",
    destructive: true,
    defaults: {
      from: emptyTarget(),
      to: null,
      to_point: null,
      duration_ms: 600,
    },
    fields: [
      { key: "from", label: "起点元素", kind: "target" },
      { key: "to", label: "终点元素", kind: "target", hint: "填了就用它的中心；和下面的坐标二选一" },
      {
        key: "to_point",
        label: "终点坐标",
        kind: "point",
        hint: "屏幕点坐标（左上角原点）。不知道元素在哪时用它，如滑块拖到某个位置",
      },
      {
        key: "duration_ms",
        label: "拖动时长（毫秒）",
        kind: "number",
        min: 80,
        max: 10000,
        hint: "拖得越慢越像人手。太短（<100ms）某些控件会不认",
      },
    ],
    summary: (d) => {
      const from = str(d, "from", "description") || t("未指定起点");
      const to =
        str(d, "to", "description") ||
        (d.to_point ? formatPoint(d.to_point) : t("未指定终点"));
      return `${from} → ${to}`;
    },
  },
  /**
   * 找图：在截图里找一张模板小图，可选直接点过去。
   *
   * 与「AI 看图」的分工：这个本地匹配、毫秒级、零成本、结果确定，
   * 但要求模板和屏幕上的样子逐像素接近；换皮肤也能认的那种要靠 vision。
   */
  find_image: {
    type: "find_image",
    label: "找图点击",
    category: "ui",
    destructive: true,
    defaults: {
      template: "",
      threshold: 0.88,
      region: null,
      click: false,
      into: "hit",
    },
    fields: [
      {
        key: "template",
        label: "模板图片",
        kind: "text",
        picker: "open",
        placeholder: "~/Pictures/btn.png",
        hint: "PNG / JPEG，支持 $变量。用「截图」节点先截一块按钮存下来最省事",
      },
      {
        key: "threshold",
        label: "相似度下限（0–1）",
        kind: "number",
        min: 0,
        max: 1,
        hint: "默认 0.88。同机同主题通常是 0.99+；压到 0.7 会开始乱匹配",
      },
      {
        key: "region",
        label: "只在区域里找",
        kind: "rect",
        hint: "留空 = 主屏全屏。给了区域更快，也避免在别的窗口里找到长得一样的东西",
      },
      {
        key: "click",
        label: "找到就点它的中心",
        kind: "bool",
        hint: "算写操作；演练模式下只定位不点",
      },
      {
        key: "into",
        label: "结果存入变量",
        kind: "text",
        hint: "found / x / y / score；找不到时 found=false（不算失败，交给条件节点分支）",
      },
    ],
    summary: (d) => {
      const p = String(d.template ?? "").trim();
      if (!p) return t("未选择模板图");
      const name = p.split("/").pop() || p;
      return `🖼 ${name}${d.click ? t(" → 点击") : ""}`;
    },
  },
  key: {
    type: "key",
    label: "按键",
    category: "ui",
    defaults: { combo: "return", count: 1 },
    fields: [
      {
        key: "combo",
        label: "按键组合",
        kind: "text",
        hint: "如 return / tab / cmd+s / ctrl+a / down；修饰键可用 ⌘⌥⇧⌃ 连写",
      },
      { key: "count", label: "次数", kind: "number", min: 1 },
    ],
    summary: (d) => `${d.combo ?? "?"}${Number(d.count ?? 1) > 1 ? ` ×${d.count}` : ""}`,
  },
  wait_for: {
    type: "wait_for",
    label: "等待",
    category: "ui",
    defaults: { target: emptyTarget(), state: "exists", timeout_ms: 10000 },
    fields: [
      targetField(),
      { key: "state", label: "等待条件", kind: "select", options: WAIT_STATES },
      { key: "timeout_ms", label: "超时（毫秒）", kind: "number", min: 100 },
    ],
    summary: (d) => t("{state}，{ms}ms", { state: t(labelOf(WAIT_STATES, d.state)), ms: Number(d.timeout_ms ?? 0) }),
  },
  assert: {
    type: "assert",
    label: "断言",
    category: "ui",
    defaults: { target: emptyTarget(), state: "exists" },
    fields: [targetField(), { key: "state", label: "断言条件", kind: "select", options: WAIT_STATES }],
    summary: (d) => t("要求{state}", { state: t(labelOf(WAIT_STATES, d.state)) }),
  },
  android: {
    type: "android",
    label: "Android 手机操作",
    category: "system",
    defaults: { action: "tap", device: "", package: "", by: "text", selector: "", text: "", x: 0, y: 0, x2: 0, y2: 0, duration_ms: 400, keycode: "BACK", path: "", into: "", timeout_ms: 10000 },
    fields: [
      { key: "action", label: "操作", kind: "select", options: [{ value: "launch", label: "启动应用" }, { value: "tap", label: "点击" }, { value: "type", label: "输入文本" }, { value: "swipe", label: "滑动" }, { value: "key", label: "按键" }, { value: "read_text", label: "读取文本" }, { value: "screenshot", label: "截图" }] },
      { key: "device", label: "设备序列号", kind: "android_device", hint: "运行 adb devices 查看序列号。需打开 USB 调试并授权这台电脑。" },
      { key: "package", label: "应用包名", kind: "text", placeholder: "com.example.app" },
      { key: "by", label: "控件定位方式", kind: "select", options: [{ value: "coordinate", label: "屏幕坐标" }, { value: "text", label: "文本" }, { value: "resource_id", label: "资源 ID" }, { value: "content_desc", label: "无障碍描述" }] },
      { key: "selector", label: "控件定位内容", kind: "text" },
      { key: "timeout_ms", label: "等待控件超时（毫秒）", kind: "number", min: 0, hint: "只影响按控件定位的「点击」和「读取文本」：控件还没出现就每 400ms 重试到超时。0 = 只找一次。" },
      { key: "text", label: "输入内容", kind: "textarea", hint: "使用 adb shell input text；中文、表情及部分特殊字符可能无法输入。" },
      { key: "x", label: "起点 X / 点击 X", kind: "number" }, { key: "y", label: "起点 Y / 点击 Y", kind: "number" },
      { key: "x2", label: "终点 X", kind: "number" }, { key: "y2", label: "终点 Y", kind: "number" },
      { key: "duration_ms", label: "滑动时长（毫秒）", kind: "number", min: 1 },
      { key: "keycode", label: "按键", kind: "text", placeholder: "BACK / HOME / ENTER" },
      { key: "path", label: "截图保存路径", kind: "text", picker: "save", pickerName: "android-screen.png" },
      { key: "into", label: "读取结果存入变量", kind: "text", placeholder: "screen_text" },
    ],
    summary: (d) => `${t(labelOf([{ value: "launch", label: "启动应用" }, { value: "tap", label: "点击" }, { value: "type", label: "输入文本" }, { value: "swipe", label: "滑动" }, { value: "key", label: "按键" }, { value: "read_text", label: "读取文本" }, { value: "screenshot", label: "截图" }], d.action))} · ${d.device || "未选设备"}`,
  },
  /**
   * 通用等待：等的是**任意条件**，不是 AX 元素。
   * 与「等待」的分工写在字段提示里——用户分不清两个"等待"时，
   * 提示语比文档更管用。
   */
  wait_until: {
    type: "wait_until",
    label: "等待条件",
    category: "control",
    defaults: { expr: "", timeout_ms: 30000, interval_ms: 200 },
    fields: [
      {
        key: "expr",
        label: "条件表达式",
        kind: "text",
        placeholder: 'file_exists("$保存路径")',
        hint: '为真就往下走。例：$n > 3、file_exists("$out")、file_size("$p") > 0',
      },
      { key: "timeout_ms", label: "超时（毫秒）", kind: "number", min: 100 },
      {
        key: "interval_ms",
        label: "检查间隔（毫秒）",
        kind: "number",
        min: 20,
        hint: "默认 200ms；太密会空转 CPU",
      },
    ],
    summary: (d) => {
      const e = String(d.expr ?? "").trim();
      const ms = Number(d.timeout_ms ?? 0);
      const secs = ms >= 1000 ? `${Math.round(ms / 1000)}s` : `${ms}ms`;
      return e ? t("等「{expr}」≤ {secs}", { expr: e, secs }) : t("等待条件");
    },
  },
  /**
   * 延时：等"一段时间"。与「等待」「等待条件」的分工写在提示里——
   * 那两个等的是"某个东西变化"，这里只负责固定节拍。
   */
  sleep: {
    type: "sleep",
    label: "延时",
    category: "control",
    defaults: { seconds: "1" },
    fields: [
      {
        key: "seconds",
        label: "等待（秒）",
        kind: "text",
        placeholder: "1.5",
        hint: "支持小数与 $变量；上限 24 小时，点「停止」会立刻打断",
      },
    ],
    summary: (d) => {
      const s = String(d.seconds ?? "").trim() || "?";
      return t("等 {s} 秒", { s });
    },
  },

  // ---- 数据 ----
  set_var: {
    type: "set_var",
    label: "设置变量",
    category: "data",
    defaults: { name: "value", value: { type: "str", value: "" } },
    fields: [
      { key: "name", label: "变量名", kind: "text" },
      { key: "value", label: "值", kind: "value" },
    ],
    summary: (d) => `${d.name ?? "?"} = ${valuePreview(d.value)}`,
  },
  compute: {
    type: "compute",
    label: "计算",
    category: "data",
    defaults: { name: "result", expr: "" },
    fields: [
      { key: "name", label: "变量名", kind: "text" },
      {
        key: "expr",
        label: "表达式",
        kind: "text",
        placeholder: '$价格 * $数量 或 upper(trim($姓名))',
        hint: "支持 + - * / % 比较 and/or/not 括号，以及函数：len/split/join/substr/replace/regex_extract/sum/avg/round/now/format_date/b64encode/md5/sha256…",
      },
    ],
    summary: (d) => `${d.name ?? "?"} = ${d.expr || "?"}`,
  },
  /**
   * 正则提取：从一段文本里按正则取出字段。
   *
   * 数据采集绕不开这一步——用表达式拼 split/index_of 既难写又难读。
   * 结果形状由「有没有命名组」决定，不做两套开关：
   * 有命名组 → 对象（字段名就是组名），没命名组 → 字符串（有捕获组取第 1 组）。
   */
  regex_extract: {
    type: "regex_extract",
    label: "正则提取",
    category: "data",
    defaults: { text: "", pattern: "", all: false, ignore_case: false, into: "match" },
    fields: [
      {
        key: "text",
        label: "源文本",
        kind: "textarea",
        placeholder: "$body",
        hint: "支持 $变量；网页正文、接口返回、日志都能喂进来",
      },
      {
        key: "pattern",
        label: "正则",
        kind: "text",
        placeholder: "订单\\s*(?P<no>[A-Z]\\d+)",
        hint: "Rust 语法（不支持反向引用与环视）。命名组 (?P<名>…) 会变成字段",
      },
      { key: "all", label: "取全部匹配", kind: "bool", hint: "关掉只取第一处" },
      { key: "ignore_case", label: "忽略大小写", kind: "bool" },
      {
        key: "into",
        label: "存入变量",
        kind: "text",
        hint: "有命名组 → 对象（all 时是对象数组）；没有 → 字符串（all 时是数组）",
      },
    ],
    summary: (d) => {
      const p = String(d.pattern ?? "").trim();
      if (!p) return t("未填写正则");
      const short = p.length > 22 ? `${p.slice(0, 22)}…` : p;
      return `/${short}/${d.all ? "g" : ""}${d.ignore_case ? "i" : ""} → $${d.into ?? "?"}`;
    },
  },
  /**
   * 表格变换：读表格之后、写表格之前的那一步。
   *
   * 以前"筛出金额大于 1000 的行"只能 loop + condition 手搓，或者在 AI 节点里
   * 让模型改数据——同一个变换每次跑出来可能不一样。这里按动作拆成六个预设，
   * 每个只显示自己要填的字段。
   */
  table_filter: tableTransformPreset(
    "table_filter",
    "filter",
    "过滤表格",
    [
      {
        key: "condition",
        label: "过滤条件",
        kind: "text",
        placeholder: "$row.金额 > 1000",
        hint: "为真的行留下。$row.列名 取当前行，支持 and/or/not 与函数",
      },
    ],
    (d) => {
      const c = String(d.condition ?? "").trim();
      return c
        ? t("{source} 筛「{cond}」", {
            source: `$${String(d.source ?? "rows")}`,
            cond: c.length > 20 ? `${c.slice(0, 20)}…` : c,
          })
        : t("过滤表格");
    }
  ),
  table_sort: tableTransformPreset(
    "table_sort",
    "sort",
    "排序表格",
    [columnField("排序列", "列名要与表头完全一致；数字文本按数值排"), { key: "ascending", label: "升序", kind: "bool" }],
    (d) =>
      t("{source} 按 {column} {order}", {
        source: `$${String(d.source ?? "rows")}`,
        column: String(d.column ?? "?"),
        order: d.ascending === false ? t("降序") : t("升序"),
      })
  ),
  table_dedupe: tableTransformPreset(
    "table_dedupe",
    "dedupe",
    "去重表格",
    [columnField("去重列", "同一列值只保留第一次出现的那行")],
    (d) =>
      t("{source} 按 {column} 去重", {
        source: `$${String(d.source ?? "rows")}`,
        column: String(d.column ?? "?"),
      })
  ),
  table_select: tableTransformPreset(
    "table_select",
    "select",
    "选择列",
    [
      {
        key: "columns",
        label: "保留列",
        kind: "text",
        placeholder: "姓名,金额",
        hint: "逗号分隔；列名要与表头完全一致",
      },
    ],
    (d) => t("{source} → {columns}", { source: `$${String(d.source ?? "rows")}`, columns: String(d.columns ?? "?") })
  ),
  table_group: tableTransformPreset(
    "table_group",
    "group",
    "分组汇总",
    [
      columnField("分组列", "相同的值归成一组"),
      { key: "agg", label: "聚合方式", kind: "select", options: TABLE_AGGS },
      {
        key: "value_column",
        label: "聚合列",
        kind: "text",
        placeholder: "金额",
        hint: "求和 / 平均 / 极值要填；计数可以留空",
      },
    ],
    (d) => {
      const agg = TABLE_AGGS.find((a) => a.value === d.agg)?.label ?? "计数";
      return t("{source} 按 {column} {agg}", {
        source: `$${String(d.source ?? "rows")}`,
        column: String(d.column ?? "?"),
        agg: t(agg),
      });
    }
  ),
  table_join: tableTransformPreset(
    "table_join",
    "join",
    "连接表格",
    [
      columnField("左表键列", "两张表按这一列对齐"),
      {
        key: "other",
        label: "右表变量",
        kind: "text",
        placeholder: "depts",
        hint: "另一张表格变量名（如 $depts.rows）",
      },
      {
        key: "right_column",
        label: "右表键列",
        kind: "text",
        placeholder: "留空 = 与左表同名",
      },
      {
        key: "columns",
        label: "右表要带的列",
        kind: "text",
        placeholder: "留空 = 除键列外全部",
        hint: "重名列会自动加 _2，避免取 $row.列名 时取错表",
      },
    ],
    (d) =>
      t("{source} + {other} 按 {column}", {
        source: `$${String(d.source ?? "rows")}`,
        other: `$${String(d.other ?? "?")}`,
        column: String(d.column ?? "?"),
      })
  ),
  /**
   * 表格变换的**基础项**：拆成下面 6 个预设后从面板隐藏。
   * 历史流程或手写 JSON 里出现裸 `table_transform` 时，靠它渲染属性面板。
   */
  table_transform: {
    type: "table_transform",
    label: "表格变换",
    category: "data",
    hidden: true,
    destructive: false,
    defaults: {
      source: "rows",
      op: "filter",
      condition: "",
      column: "",
      columns: "",
      ascending: true,
      agg: "count",
      value_column: "",
      other: "",
      right_column: "",
      into: "result",
    },
    fields: [
      { key: "source", label: "表格变量", kind: "text", placeholder: "rows" },
      {
        key: "op",
        label: "变换方式",
        kind: "select",
        options: [
          { value: "filter", label: "过滤（条件为真的行留下）" },
          { value: "sort", label: "排序" },
          { value: "dedupe", label: "去重" },
          { value: "select", label: "选择列" },
          { value: "group", label: "分组汇总" },
          { value: "join", label: "连接两张表" },
        ],
      },
      {
        key: "condition",
        label: "过滤条件",
        kind: "text",
        placeholder: "$row.金额 > 1000",
        hint: "仅过滤用；$row.列名 取当前行",
      },
      columnField("主列", "排序 / 去重 / 分组的列名；连接时是左表键列"),
      {
        key: "columns",
        label: "列清单",
        kind: "text",
        hint: "选择列时是要保留的列；连接时是右表要带的列；逗号分隔",
      },
      { key: "ascending", label: "升序", kind: "bool" },
      { key: "agg", label: "聚合方式", kind: "select", options: TABLE_AGGS },
      { key: "value_column", label: "聚合列", kind: "text", placeholder: "金额" },
      { key: "other", label: "右表变量", kind: "text", placeholder: "depts" },
      {
        key: "right_column",
        label: "右表键列",
        kind: "text",
        placeholder: "留空 = 与左表同名",
      },
      { key: "into", label: "结果存入变量", kind: "text", placeholder: "result" },
    ],
    summary: (d) => t("{source} {op}", { source: `$${String(d.source ?? "rows")}`, op: String(d.op ?? "filter") }),
  },
  json_parse: {
    type: "json_parse",
    label: "JSON 解析 / 取值",
    category: "data",
    destructive: false,
    defaults: { source: "api_resp", path: "", table: false, into: "json_value" },
    fields: [
      {
        key: "source",
        label: "JSON 变量",
        kind: "text",
        placeholder: "api_resp",
        hint: "HTTP / 免费 API / AI 节点的响应变量；也接受已经是对象或列表的变量",
      },
      {
        key: "path",
        label: "取值路径（留空 = 整个 JSON）",
        kind: "text",
        placeholder: "data.items",
        hint: "点分路径；数组下标写数字段，如 data.items.0.title 或 data.items[0].title",
      },
      {
        key: "table",
        label: "对象数组转成表格",
        kind: "bool",
        hint: "勾上后结果为表格，可直接接「表格变换 / 循环 / excel_write」",
      },
      { key: "into", label: "结果存入变量", kind: "text", placeholder: "json_value" },
    ],
    summary: (d) => {
      const src = `$${String(d.source ?? "")}`;
      const p = String(d.path ?? "").trim();
      return p ? `${src} → ${p}${d.table ? t("（转表格）") : ""}` : `${src}${d.table ? t("（转表格）") : ""}`;
    },
  },
  database: {
    type: "database",
    label: "数据库",
    category: "data",
    destructive: false,
    defaults: {
      kind: "sqlite",
      conn: "",
      user: null,
      password: null,
      action: "query",
      sql: "",
      into: "rows",
    },
    fields: [
      {
        key: "kind",
        label: "类型",
        kind: "select",
        options: [
          { value: "sqlite", label: "SQLite" },
          { value: "mysql", label: "MySQL" },
          { value: "postgres", label: "PostgreSQL" },
          { value: "mongo", label: "MongoDB" },
        ],
      },
      {
        key: "conn",
        label: "连接",
        kind: "text",
        // placeholder 只放最短的一行示例：这句话本身有 30 多个字，
        // 输入框宽度放不下就会被截断成"SQLite 填 /path/a.d…"，
        // 用户反而要猜后面写了什么。完整说明放 hint，输入框下面能换行显示。
        placeholder: "/path/a.db 或 127.0.0.1:3306/shop",
        hint: "SQLite 填数据库文件路径（如 /tmp/a.db、~/data/a.db，文件不存在会自动创建）；MySQL / PostgreSQL / MongoDB 填 host:port/库名（如 127.0.0.1:3306/shop）。支持 $变量",
      },
      {
        key: "user",
        label: "用户名（可空）",
        kind: "text",
        hint: "SQLite 忽略",
      },
      {
        key: "password",
        label: "密码（可空）",
        kind: "text",
        hint: "不进命令行参数，走安全配置",
      },
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "query", label: "查询（SELECT）" },
          { value: "exec", label: "执行（INSERT/UPDATE/DELETE）" },
        ],
      },
      { key: "sql", label: "SQL", kind: "textarea", placeholder: "select * from users", hint: "MongoDB 填 mongosh 表达式（如 db.users.find({age:{$gt:18}})）" },
      {
        key: "into",
        label: "结果存入变量",
        kind: "text",
        placeholder: "rows",
        hint: "仅查询动作需要",
      },
    ],
    summary: (d) => {
      const a = String(d.action ?? "query");
      const sql = String(d.sql ?? "").replace(/\s+/g, " ").slice(0, 28);
      return a === "query"
        ? t("查 {sql} → ${into}", { sql: sql || "…", into: String(d.into ?? "") })
        : t("执行 {sql}", { sql: sql || "…" });
    },
  },

  // ---- 控制流 ----
  condition: {
    type: "condition",
    label: "条件",
    category: "control",
    branch: true,
    defaults: { left: "", op: "eq", right: "" },
    fields: [
      { key: "left", label: "左值", kind: "text", placeholder: "$result" },
      { key: "op", label: "比较", kind: "select", options: COMPARE_OPS },
      { key: "right", label: "右值", kind: "text", placeholder: "期望值" },
      {
        key: "expr",
        label: "或写表达式",
        kind: "text",
        placeholder: '$金额 > 1000 and $状态 != "已付"',
        hint: "填了就以它为准，上面三个字段忽略；不填就是普通比较",
      },
    ],
    summary: (d) => {
      const e = String(d.expr ?? "").trim();
      if (e) return e.length > 30 ? `${e.slice(0, 30)}…` : e;
      return `${d.left || "?"} ${t(labelOf(COMPARE_OPS, d.op))} ${d.right || "?"}`;
    },
  },
  loop: {
    type: "loop",
    label: "循环",
    category: "control",
    hasBody: true,
    defaults: { count: 1, over: null, body_entry: "" },
    fields: [
      { key: "count", label: "次数", kind: "number", min: 1, hint: "留空则按 over 指定的变量长度" },
      { key: "over", label: "遍历变量", kind: "text", placeholder: "$rows" },
    ],
    summary: (d) =>
      d.over
        ? t("遍历 ${name}", { name: String(d.over).replace(/^\$/, "") })
        : t("{n} 次", { n: Number(d.count ?? 1) }),
  },

  /** 跳出最内层循环。以前只能靠 condition 绕开剩余轮次，嵌套循环里做不到。 */
  break: {
    type: "break",
    label: "跳出循环",
    category: "control",
    defaults: {},
    fields: [],
    summary: () => t("跳出最内层循环"),
  },

  /** 直接进入下一轮，跳过循环体剩下的节点 */
  continue: {
    type: "continue",
    label: "下一轮",
    category: "control",
    defaults: {},
    fields: [],
    summary: () => t("跳到下一轮"),
  },

  // ---- 系统 ----
  open_app: {
    type: "open_app",
    label: "打开 App",
    category: "system",
    destructive: false,
    defaults: {
      bundle_id: "",
      path: null,
      wait_ms: 8000,
      wait_window_secs: 10,
      into: "app_pid",
    },
    fields: [
      { key: "bundle_id", label: "应用", kind: "app" },
      {
        key: "wait_ms",
        label: "等待启动（毫秒）",
        kind: "number",
        min: 0,
        hint: "等到进程出现为止；0 = 只发启动命令不等",
      },
      {
        key: "wait_window_secs",
        label: "等待窗口就绪（秒）",
        kind: "number",
        min: 0,
        hint: "进程出现不等于窗口画好了；等到窗口出现再继续（0 = 不等）。超时不报错，无窗口应用也能跑",
      },
      {
        key: "into",
        label: "pid 存入变量",
        kind: "text",
        hint: "后续节点可以用 $app_pid 引用",
      },
    ],
    summary: (d) => String(d.bundle_id || t("未选择应用")),
  },
  http: {
    type: "http",
    label: "HTTP 请求",
    category: "system",
    destructive: false,
    defaults: {
      method: "GET",
      url: "",
      body: null,
      headers: [],
      into: "resp",
      timeout_secs: 30,
      save_to: null,
      mode: "request",
      max_events: 20,
    },
    fields: [
      {
        key: "mode",
        label: "模式",
        kind: "select",
        options: [
          { value: "request", label: "普通请求" },
          { value: "sse", label: "SSE 流式订阅" },
        ],
        hint: "SSE：GET 订阅事件流，收满「最多事件数」或到超时预算为止",
      },
      {
        key: "method",
        label: "方法",
        kind: "select",
        options: [
          { value: "GET", label: "GET" },
          { value: "POST", label: "POST" },
          { value: "PUT", label: "PUT" },
          { value: "PATCH", label: "PATCH" },
          { value: "DELETE", label: "DELETE" },
        ],
      },
      {
        key: "url",
        label: "URL",
        kind: "text",
        placeholder: "https://api.example.com/items",
        hint: "支持 $变量；必须是 http:// 或 https://",
      },
      {
        key: "headers",
        label: "请求头（每行一个 Name: Value）",
        kind: "lines",
        placeholder: "Authorization: Bearer $token",
      },
      {
        key: "body",
        label: "请求体",
        kind: "textarea",
        placeholder: '{"name": "$row.姓名"}',
        hint: "留空表示不带 body；不给 Content-Type 时按 application/json 发",
      },
      {
        key: "timeout_secs",
        label: "超时（秒）",
        kind: "number",
        min: 1,
        max: 3600,
        hint: "默认 30；下载大文件或慢接口时加大。SSE 模式下是订阅总预算。自动跟随重定向、解压 gzip/brotli",
      },
      {
        key: "max_events",
        label: "最多收事件数（SSE）",
        kind: "number",
        min: 1,
        hint: "SSE 模式收到这个数就提前收手，默认 20",
      },
      {
        key: "save_to",
        label: "存文件（可选）",
        kind: "text",
        picker: "save",
        placeholder: "~/Downloads/报告.pdf",
        hint: "填了就把响应字节存成文件（变量里存路径），适合下载图片/视频/附件；留空则响应文本进变量",
      },
      { key: "into", label: "响应存入变量", kind: "text" },
    ],
    summary: (d) =>
      d.mode === "sse"
        ? `SSE ${String(d.url || t("未填 URL"))}${t("（≤{n} 条）", { n: Number(d.max_events ?? 20) })}`
        : `${d.method ?? "GET"} ${String(d.url || t("未填 URL"))}${d.save_to ? t(" → 存文件") : ""}`,
  },
  /** WebSocket 一次会话：连接 → 可选发送 → 收 N 条 → 断开 */
  websocket: {
    type: "websocket",
    label: "WebSocket",
    category: "system",
    destructive: false,
    defaults: {
      url: "",
      message: null,
      max_messages: 1,
      timeout_secs: 10,
      into: "ws_msgs",
    },
    fields: [
      {
        key: "url",
        label: "地址",
        kind: "text",
        placeholder: "ws://127.0.0.1:8080/echo 或 wss://…",
        hint: "支持 $变量；wss 走系统 TLS",
      },
      {
        key: "message",
        label: "连接后发送（可选）",
        kind: "textarea",
        placeholder: '{"op":"subscribe","channel":"ticks"}',
        hint: "留空 = 只收不发；支持 $变量",
      },
      {
        key: "max_messages",
        label: "最多收几条",
        kind: "number",
        min: 1,
        hint: "默认 1；对端主动关闭也会提前收手",
      },
      {
        key: "timeout_secs",
        label: "总预算（秒）",
        kind: "number",
        min: 1,
        max: 3600,
        hint: "连接 + 等消息都在这个时间内，默认 10；一条没收会报错",
      },
      {
        key: "into",
        label: "消息存入变量",
        kind: "text",
        hint: '存成 JSON 数组 [{"kind":"text","text":"…"}]，$变量 取最后一条消息文本',
      },
    ],
    summary: (d) => `WS ${String(d.url || t("未填地址")).slice(0, 26)} ×${d.max_messages ?? 1}`,
  },

  /** m3u8（HLS）下载：解析播放列表、并发拉分片、AES-128 解密、拼成单文件 */
  m3u8: {
    type: "m3u8",
    label: "M3U8 下载",
    category: "tool",
    destructive: false,
    defaults: {
      url: "",
      output: "~/Downloads/",
      quality: "best",
      concurrency: 4,
      headers: [],
      remux: false,
      timeout_secs: 30,
      into: "video_path",
    },
    fields: [
      {
        key: "url",
        label: "m3u8 地址",
        kind: "text",
        placeholder: "https://…/index.m3u8",
        hint: "master 或媒体播放列表都行；支持 $变量",
      },
      {
        key: "output",
        label: "保存到",
        kind: "text",
        picker: "save",
        pickerName: "视频.mp4",
        placeholder: "~/Downloads/",
        hint: "给目录就按时间自动命名（.ts / .mp4）；给文件就用这个名字",
      },
      {
        key: "quality",
        label: "清晰度",
        kind: "select",
        options: [
          { value: "best", label: "最高" },
          { value: "720p", label: "不超过 720p" },
          { value: "smallest", label: "最低" },
        ],
        hint: "只在地址是 master 播放列表时生效",
      },
      {
        key: "concurrency",
        label: "并发数",
        kind: "number",
        min: 1,
        max: 16,
        hint: "同时下几片，默认 4；过高容易被源站限流",
      },
      {
        key: "headers",
        label: "请求头（每行一个 Name: Value）",
        kind: "lines",
        placeholder: "Referer: https://example.com/\nUser-Agent: Mozilla/5.0",
        hint: "很多站点要求 Referer 或 Cookie，不带就 403",
      },
      {
        key: "remux",
        label: "转封装成 mp4",
        kind: "bool",
        hint: "用本机 ffmpeg 无损转封装（-c copy），需要先装 ffmpeg",
      },
      {
        key: "timeout_secs",
        label: "单片超时（秒）",
        kind: "number",
        min: 1,
        hint: "单个分片的请求超时，默认 30；失败会重试 3 次",
      },
      {
        key: "into",
        label: "文件路径存入变量",
        kind: "text",
      },
    ],
    summary: (d) =>
      `${String(d.url || t("未填地址")).slice(0, 24)} → ${String(d.output || "").slice(0, 18) || t("未填路径")}`,
  },

  ssh: {
    type: "ssh",
    label: "SSH 远程执行",
    category: "system",
    destructive: true,
    defaults: {
      host: "",
      port: 22,
      user: null,
      password: null,
      command: "",
      timeout_secs: 30,
      into: "ssh_out",
    },
    fields: [
      {
        key: "host",
        label: "主机",
        kind: "text",
        placeholder: "118.25.23.213 或 example.com",
        hint: "支持 $变量；走系统 ssh，继承 ~/.ssh/config",
      },
      { key: "port", label: "端口", kind: "number", min: 1, max: 65535, hint: "默认 22" },
      { key: "user", label: "用户名（可选）", kind: "text", placeholder: "root", hint: "留空 = 当前用户；支持 $变量" },
      {
        key: "password",
        label: "密码（可选）",
        kind: "text",
        placeholder: "留空走密钥 / agent 认证",
        hint: "密码经 SSH_ASKPASS 注入，不进进程列表、用完即删；支持 $变量",
      },
      {
        key: "command",
        label: "要执行的命令",
        kind: "textarea",
        placeholder: "df -h && free -m",
        hint: "支持 $变量；退出码非 0 视为节点失败",
      },
      {
        key: "timeout_secs",
        label: "总预算（秒）",
        kind: "number",
        min: 1,
        max: 3600,
        hint: "连接 + 远端执行都在这个时间内，默认 30；到点中止本地 ssh",
      },
      { key: "into", label: "stdout 存入变量", kind: "text" },
    ],
    summary: (d) =>
      `SSH ${String(d.user || "").replace(/ $/, "")}${d.user ? "@" : ""}${String(d.host || t("未填主机"))}:${d.port ?? 22} $ ${String(d.command || "").slice(0, 20)}`,
  },

  /** 免费 API 的**基础项**：被拆成下面 10 个预设后从面板隐藏，
   *  只保留给 specOf() 按流程 type="free_api" 找到它、渲染属性面板 */
  free_api: {
    type: "free_api",
    label: "免费API",
    category: "tool",
    hidden: true,
    destructive: false,
    defaults: {
      api: "hash",
      params: [],
      into: "api_resp",
      save_to: null,
      token: null,
      url_into: null,
      timeout_secs: 30,
    },
    fields: [
      {
        key: "api",
        label: "接口",
        kind: "select",
        options: [
          { value: "hash", label: "字符串加密" },
          { value: "captcha", label: "中文数字运算验证码" },
          { value: "qrcode", label: "二维码生成（出图片）" },
          { value: "password", label: "随机密码" },
          { value: "mock", label: "测试数据 Mock" },
          { value: "picsum", label: "随机图片（出图片）" },
          { value: "ping", label: "网站连通检测" },
          { value: "mgc", label: "敏感词检测" },
          { value: "bing", label: "必应每日壁纸" },
          { value: "video_parse", label: "短视频聚合解析（需会员）" },
        ],
        hint: "10 个接口：9 个免费接口无需鉴权，短视频解析需要 ALAPI Token（会员接口还需会员）",
      },
      {
        key: "params",
        label: "参数（每行 name=value）",
        kind: "lines",
        placeholder: "text=你好\nsize=300",
        hint: "按接口填：hash→type/text；qrcode→text（frame/e/size 默认已带）；picsum→width/height；ping→url；mgc→msg；video_parse→url。支持 $变量",
      },
      { key: "save_to", label: "图片保存到（图片类必填）", kind: "text", picker: "save", pickerName: "图片.png", placeholder: "/tmp/qr.png", hint: "二维码 / Picsum 这类图片接口必须填；JSON 接口留空" },
      { key: "token", label: "ALAPI Token（ALAPI 接口用）", kind: "text", placeholder: "留空则读环境变量 ALAPI_TOKEN", hint: "到 alapi.cn 控制台获取；会明文写进流程文件，分享前清空" },
      { key: "into", label: "结果存入变量", kind: "text", hint: "JSON 响应原文 / 图片落盘路径 / 译文" },
      { key: "url_into", label: "直链存入变量（可选）", kind: "text", hint: "短视频解析会把 data.video_url 存到这里" },
      { key: "timeout_secs", label: "超时（秒）", kind: "number", min: 1, max: 3600 },
    ],
    summary: (d) => {
      const api = String(d.api ?? "");
      const def = t(FREE_API_LABELS[api] ?? api);
      const n = Array.isArray(d.params) ? d.params.length : 0;
      return def + (n ? t(" · {n} 参数", { n }) : "") + (d.save_to ? t(" · 存图") : "");
    },
  },

  // ---- 免费 API（拆成 10 个独立节点，api 各自锁死）----
  // 2026-10-24 实测：原来 14 个里 6 个已失效（整站不通 / 522 / 端口不通），
  // 删掉 5 个（图片转 base64 改成本地节点 img_base64），剩下的换源后保留。
  free_api_hash: freeApiPreset("free_api_hash", "hash", "字符串加密", {
    hint: "type(加密算法 md5/md4/sha1/sha256/sha512)、text(要加密的字符串)。支持 $变量",
    // 预填一行 type=md5，改算法就在这一行里改。
    // 注意不能写成 defaults: { type: "md5" }——节点的 `type` 是判别字段，
    // 展开 defaults 时会把 type 覆盖成 "md5"，存进流程文件后直接解析失败。
    params: ["type=md5"],
  }),
  free_api_captcha: freeApiPreset("free_api_captcha", "captcha", "中文运算验证码", {
    hint: "无必填参数；返回 data.id 与 data.url(base64 图片)",
  }),
  free_api_qrcode: freeApiPreset("free_api_qrcode", "qrcode", "二维码生成", {
    binary: true,
    pickerName: "二维码.png",
    hint: "text(二维码内容)；size/e/frame 默认已带全（实测均必填）",
  }),
  free_api_password: freeApiPreset("free_api_password", "password", "随机密码", {
    hint: "ss_sz(数字 1/0)、ss_xx(小写)、ss_dx(大写)、ss_fh(符号)、ss_cd(长度)、ss_sl(数量)",
    defaults: { ss_sz: "1" },
  }),
  free_api_mock: freeApiPreset("free_api_mock", "mock", "测试数据 Mock", {
    hint: "resource(users/posts/comments/photos/todos/albums)，路径参数",
  }),
  free_api_picsum: freeApiPreset("free_api_picsum", "picsum", "随机图片", {
    binary: true,
    pickerName: "随机图片.jpg",
    hint: "width/height(路径参数，像素)；grayscale(灰度)、blur(模糊 1-10)；图片落盘需配「保存到」",
  }),
  free_api_ping: freeApiPreset("free_api_ping", "ping", "网站连通检测", {
    hint: "url(要检测的完整网址，如 https://www.baidu.com)；返回 ip / server / 耗时",
  }),
  free_api_mgc: freeApiPreset("free_api_mgc", "mgc", "敏感词检测", {
    hint: "msg(要检测的语句)；返回 num=1 表示存在敏感词",
  }),
  free_api_bing: freeApiPreset("free_api_bing", "bing", "必应每日壁纸", {
    hint: "无需参数；返回 data 为图片地址（下载图片用 HTTP 节点 + 保存到）",
  }),

  // ---- ALAPI（POST + Token；短视频那条是会员接口，名称里已标注）----
  free_api_video_parse: freeApiPreset(
    "free_api_video_parse",
    "video_parse",
    "短视频聚合解析（需会员）",
    {
      token: true,
      into: "video_json",
      intoHint: "完整 JSON（title / cover_url / type / pics）",
      urlInto: "video_url",
      hint: "url(短视频分享链接)；返回 data.video_url 直链、data.title、data.cover_url、data.type(1 视频 2 图集)、data.pics。ALAPI 会员接口",
      note:
        "这个接口需要 ALAPI Token，而且属于会员接口（要先开通会员才能调）。" +
        "Token 获取：登录 alapi.cn → 右上角头像「控制台」→ 个人管理「个人中心」→ 复制 Token；" +
        "也可以走「数据中心 → Token 管理 → 创建 Token」（可顺带设 IP / 接口白名单）。" +
        "官方图文教程：blog.alapi.cn 搜「创建 Token 以及使用教程」。会员在 alapi.cn「产品定价」页开通。",
    }
  ),

  // ---- 百度翻译（APPID + 密钥在「设置 → AI → 百度翻译」里配，节点里不存凭证）----
  baidu_translate: baiduTranslatePreset(
    "baidu_translate",
    "nmt",
    "百度翻译·通用文本",
    {
      hint: "走百度通用文本翻译接口：快、便宜，适合日常文本。单次建议 2000 字以内（上限 6000 字/字节），超长请先拆分",
    }
  ),
  baidu_llm_translate: baiduTranslatePreset(
    "baidu_llm_translate",
    "llm",
    "百度翻译·大模型",
    {
      hint: "走百度大模型文本翻译接口：上下文更准、可加翻译指令，适合长句/专业内容。同样限制 6000 字以内",
      note:
        "大模型翻译要先在百度翻译开放平台「开通大模型文本翻译API服务」，并在「管理控制台 → API Key 管理」建一个 API Key 填到设置里（也可以用 APPID + 密钥走签名鉴权，但需同一账号已开通该服务）。",
    }
  ),

  /** 图片转 base64（**本地算**，不经过第三方接口）。
   *  原来是个免费 API（test.harumoe.cn），2026-10 实测整站不通；
   *  改成本地实现后反而更稳：图片不出本机、不受接口寿命影响、大图不被限速。 */
  img_base64: {
    type: "img_base64",
    label: "图片转 base64",
    category: "tool",
    destructive: false,
    defaults: { source: "", data_uri: false, into: "b64" },
    fields: [
      {
        key: "source",
        label: "图片来源",
        kind: "text",
        picker: "open",
        placeholder: "~/Desktop/a.png 或 https://example.com/a.jpg",
        hint: "本地路径或 http(s) 网址，支持 $变量与 ~",
      },
      {
        key: "data_uri",
        label: "加 data URI 前缀",
        kind: "bool",
        hint: "勾选后结果形如 data:image/png;base64,…，可直接放进 <img src> 或 Markdown",
      },
      {
        key: "into",
        label: "结果存入变量",
        kind: "text",
        hint: "base64 字符串（默认存进 $b64）",
      },
    ],
    summary: (d) => String(d.source ?? t("未选图片")),
  },
  shell: {
    type: "shell",
    label: "Shell",
    category: "system",
    destructive: true,
    defaults: { program: "/bin/echo", args: [], into: null },
    fields: [
      {
        key: "program",
        label: "可执行文件",
        kind: "text",
        picker: "open",
        placeholder: "/bin/echo",
      },
      { key: "args", label: "参数（每行一个）", kind: "lines" },
      { key: "into", label: "stdout 存入变量", kind: "text" },
    ],
    summary: (d) => String(d.program ?? ""),
  },
  apple_script: {
    type: "apple_script",
    label: "AppleScript",
    category: "system",
    destructive: true,
    defaults: { script: "", into: null },
    fields: [
      { key: "script", label: "脚本", kind: "textarea", placeholder: 'tell application "Finder" to ...' },
      { key: "into", label: "结果存入变量", kind: "text" },
    ],
    summary: (d) => (d.script ? String(d.script).slice(0, 28) : t("未填写脚本")),
  },
  file_op: {
    type: "file_op",
    label: "文件操作",
    category: "system",
    destructive: true,
    defaults: { op: "copy", from: "", to: null },
    fields: [
      {
        key: "op",
        label: "操作",
        kind: "select",
        options: [
          { value: "copy", label: "复制" },
          { value: "move", label: "移动" },
          { value: "rename", label: "重命名" },
          { value: "delete", label: "移到废纸篓" },
          { value: "mkdir", label: "建目录" },
        ],
      },
      {
        key: "from",
        label: "源路径",
        kind: "text",
        picker: "open",
        placeholder: "~/Downloads/a.pdf",
      },
      {
        key: "to",
        label: "目标路径",
        kind: "text",
        picker: "save",
        pickerName: "a.pdf",
        placeholder: "~/Downloads/a.pdf",
        hint: "复制 / 移动 / 重命名填新文件名；建目录填目录路径",
      },
    ],
    summary: (d) => `${d.op ?? "?"} ${String(d.from ?? "").slice(-18)}`,
  },
  /**
   * 局域网共享。
   *
   * 从独立页面改成节点：共享的价值在于「流程跑完，文件已经在手机上」，
   * 而独立页面得手动再点一次，断掉了自动化。节点跑完会话仍然留在进程里，
   * 所以链接一直有效，直到再跑一个 stop 或退出应用。
   */
  lan_share: {
    type: "lan_share",
    label: "局域网共享",
    category: "system",
    defaults: { action: "start", paths: [], into: "share_url" },
    fields: [
      {
        key: "action",
        label: "操作",
        kind: "select",
        options: [
          { value: "start", label: "开始共享" },
          { value: "stop", label: "停止共享" },
        ],
      },
      {
        key: "paths",
        label: "要共享的文件 / 文件夹",
        kind: "paths",
        placeholder: "~/Downloads/报告.pdf\n$保存路径",
        hint: "每行一个路径，支持 $变量；文件夹会开放整个目录浏览",
      },
      {
        key: "into",
        label: "访问地址存入变量",
        kind: "text",
        hint: "共享成功后 http://<局域网IP>:<端口>/s/<token> 存进这个变量",
      },
    ],
    summary: (d) => {
      const n = Array.isArray(d.paths) ? d.paths.length : 0;
      return d.action === "stop" ? t("停止共享") : t("共享 {n} 项文件", { n });
    },
  },
  screenshot: {
    type: "screenshot",
    label: "截图",
    category: "system",
    note:
      "macOS 26（Tahoe）上系统截图接口有变更，截图可能只截到桌面壁纸和菜单栏，" +
      "看不到应用窗口——文件照样生成、尺寸也正常，只是内容是空的。这是已知问题，暂未修复。" +
      "遇到时：先在「系统设置 → 隐私与安全性 → 屏幕录制」确认本 App 已勾选并重启；" +
      "仍然不行就改用「浏览器截图」节点，或在 macOS 15 及以下系统上运行。",
    defaults: {
      into: "shot",
      path: "",
      region: null,
      delay_secs: 0,
      display: null,
      cursor: false,
      target: "file",
    },
    fields: [
      {
        key: "into",
        label: "路径存入变量",
        kind: "text",
        hint: "选「复制到剪贴板」时不产生文件，这个变量不会写入",
      },
      {
        key: "target",
        label: "输出方式",
        kind: "select",
        options: [
          { value: "file", label: "保存为文件" },
          { value: "clipboard", label: "复制到剪贴板" },
        ],
      },
      {
        key: "path",
        label: "保存到",
        kind: "text",
        picker: "save",
        pickerName: "截图.png",
        placeholder: "留空 = 临时目录（~/Library/Caches/…）",
        hint:
          "留空就落到临时目录，靠「路径存入变量」往下游传；要长期保留就选个位置。" +
          "支持 $变量 与 ~，父目录不存在会自动建。只填一个目录也可以，会自动起名",
        visibleWhen: { key: "target", equals: "file" },
      },
      {
        key: "delay_secs",
        label: "延迟（秒）",
        kind: "number",
        min: 0,
        max: 60,
        hint: "等菜单展开、动画结束再截；0 = 立即截",
      },
      {
        key: "display",
        label: "显示器序号",
        kind: "number",
        min: 1,
        hint: "1 = 主屏；留空 = 全部显示器合成一张",
      },
      { key: "cursor", label: "包含鼠标指针", kind: "bool" },
    ],
    summary: (d) =>
      d.target === "clipboard" ? t("复制到剪贴板") : `→ $${String(d.into ?? "")}`,
  },
  shortcuts: {
    type: "shortcuts",
    label: "快捷指令",
    category: "system",
    destructive: true,
    defaults: {
      action: "run",
      name: "",
      input: null,
      output: null,
      into: null,
      timeout_secs: 300,
    },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "run", label: "运行快捷指令" },
          { value: "list", label: "列出全部快捷指令" },
        ],
      },
      {
        key: "name",
        label: "快捷指令名称",
        kind: "text",
        placeholder: "与「快捷指令」App 里显示的名字完全一致",
        hint: "支持 $变量；不确定名字时先用「列出」动作查一遍",
      },
      {
        key: "input",
        label: "传入输入",
        kind: "text",
        picker: "open",
        placeholder: "文件路径或一段文本",
        hint: "走 shortcuts run -i；留空 = 不给输入",
      },
      {
        key: "output",
        label: "输出到文件",
        kind: "text",
        picker: "save",
        pickerName: "结果.txt",
        placeholder: "~/Desktop/result.txt",
        hint: "走 shortcuts run -o；留空 = 只要标准输出",
      },
      { key: "into", label: "结果存入变量", kind: "text", hint: "标准输出内容，或指令名列表" },
      {
        key: "timeout_secs",
        label: "超时（秒）",
        kind: "number",
        min: 0,
        max: 3600,
        hint: "0 = 一直等；快捷指令里可能有下载、等待",
      },
    ],
    summary: (d) => {
      if (String(d.action ?? "run") === "list") return t("列出快捷指令");
      const n = String(d.name ?? "");
      return n ? t("运行「{name}」", { name: n }) : t("运行快捷指令");
    },
  },
  spotlight: {
    type: "spotlight",
    label: "Spotlight 搜索",
    category: "system",
    defaults: { query: "", mode: "name", scope: null, limit: 50, into: "files" },
    fields: [
      {
        key: "query",
        label: "搜索内容",
        kind: "text",
        placeholder: "季度报表",
        hint: "支持 $变量",
      },
      {
        key: "mode",
        label: "搜索方式",
        kind: "select",
        options: [
          { value: "name", label: "按文件名" },
          { value: "content", label: "按文件内容" },
          { value: "tag", label: "按 Finder 标签" },
          { value: "raw", label: "Spotlight 表达式（进阶）" },
        ],
      },
      {
        key: "scope",
        label: "限定目录",
        kind: "text",
        picker: "dir",
        placeholder: "~/Downloads",
        hint: "留空 = 搜整台机器；支持 ~ 与 $变量",
      },
      { key: "limit", label: "最多返回", kind: "number", min: 1, max: 500 },
      { key: "into", label: "结果存入变量", kind: "text", hint: "文件路径列表" },
    ],
    summary: (d) => {
      const q = String(d.query ?? "");
      return q ? t("搜索「{q}」", { q }) : t("Spotlight 搜索");
    },
  },
  say: {
    type: "say",
    label: "语音朗读",
    category: "system",
    defaults: { text: "", voice: null, rate: null },
    fields: [
      {
        key: "text",
        label: "朗读内容",
        kind: "textarea",
        placeholder: "流程已完成",
        hint: "支持 $变量；纯本地合成，不消耗 API 额度",
      },
      {
        key: "voice",
        label: "音色",
        kind: "text",
        placeholder: "留空 = 系统默认",
        hint: "终端执行 say -v '?' 可以看到全部音色名",
      },
      {
        key: "rate",
        label: "语速（词/分钟）",
        kind: "number",
        min: 80,
        max: 400,
        hint: "留空 = 系统默认（约 180）",
      },
    ],
    summary: (d) => {
      const txt = String(d.text ?? "");
      return txt ? t("朗读 {text}", { text: txt.length > 12 ? txt.slice(0, 12) + "…" : txt }) : t("语音朗读");
    },
  },
  clipboard: {
    type: "clipboard",
    label: "剪贴板",
    category: "system",
    defaults: { action: "get", text: null, into: "clipboard" },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "get", label: "读取" },
          { value: "set", label: "写入" },
          { value: "clear", label: "清空" },
        ],
      },
      {
        key: "text",
        label: "写入内容",
        kind: "textarea",
        hint: "只在「写入」时有效，支持 $变量",
      },
      { key: "into", label: "读取存入变量", kind: "text" },
    ],
    summary: (d) => {
      const a = String(d.action ?? "get");
      if (a === "set") {
        const txt = String(d.text ?? "");
        return t("写入 {text}", { text: txt.length > 10 ? txt.slice(0, 10) + "…" : txt || "…" });
      }
      return a === "clear" ? t("清空剪贴板") : `读取 → $${String(d.into ?? "")}`;
    },
  },
  sys_control: {
    type: "sys_control",
    label: "系统控制",
    category: "system",
    defaults: { action: "volume_get", value: null, into: "volume" },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "volume_get", label: "读取音量" },
          { value: "volume_set", label: "设置音量（0–100）" },
          { value: "mute_on", label: "静音" },
          { value: "mute_off", label: "取消静音" },
          { value: "brightness_up", label: "亮度 +" },
          { value: "brightness_down", label: "亮度 −" },
          { value: "lock", label: "锁屏" },
          { value: "dark_on", label: "深色外观" },
          { value: "dark_off", label: "浅色外观" },
        ],
      },
      {
        key: "value",
        label: "数值",
        kind: "text",
        hint: "设音量填 0–100；亮度填格数（默认 1）；其他动作留空",
      },
      { key: "into", label: "读取音量存入变量", kind: "text" },
    ],
    summary: (d) => {
      const a = String(d.action ?? "");
      if (a === "volume_set") return t("设音量 {v}", { v: String(d.value ?? "") });
      const names: Record<string, string> = {
        volume_get: "读取音量",
        mute_on: "静音",
        mute_off: "取消静音",
        brightness_up: "亮度 +",
        brightness_down: "亮度 −",
        lock: "锁屏",
        dark_on: "深色外观",
        dark_off: "浅色外观",
      };
      return t(names[a] ?? a);
    },
  },
  window: {
    type: "window",
    label: "窗口管理",
    category: "system",
    destructive: true,
    defaults: {
      action: "activate",
      app: "",
      x: null,
      y: null,
      w: null,
      h: null,
      title: null,
      into: null,
    },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "activate", label: "激活应用（切到前台）" },
          { value: "raise", label: "置于最前" },
          { value: "move", label: "移动到（X / Y）" },
          { value: "resize", label: "调整大小（宽 / 高）" },
          { value: "move_resize", label: "移动并调整大小" },
          { value: "maximize", label: "最大化（系统缩放）" },
          { value: "fullscreen", label: "进入全屏" },
          { value: "unfullscreen", label: "退出全屏" },
          { value: "minimize", label: "最小化" },
          { value: "close", label: "关闭窗口" },
          { value: "info", label: "读取窗口信息" },
        ],
      },
      {
        key: "app",
        label: "应用",
        kind: "text",
        placeholder: "com.apple.Safari 或 Safari",
        hint: "bundle id / 应用名 / pid 都行；支持 $变量",
      },
      { key: "x", label: "X", kind: "text", placeholder: "0", hint: "屏幕坐标（点）" },
      { key: "y", label: "Y", kind: "text", placeholder: "25" },
      { key: "w", label: "宽", kind: "text", placeholder: "1440" },
      { key: "h", label: "高", kind: "text", placeholder: "900" },
      {
        key: "title",
        label: "窗口标题包含",
        kind: "text",
        placeholder: "留空 = 该应用的聚焦窗口",
        hint: "同一应用开了多个窗口时用它挑",
      },
      { key: "into", label: "信息存入变量", kind: "text", hint: "title / x / y / w / h / fullscreen" },
    ],
    summary: (d) => {
      const names: Record<string, string> = {
        activate: "激活",
        raise: "置前",
        move: "移动",
        resize: "缩放",
        move_resize: "移动并缩放",
        maximize: "最大化",
        fullscreen: "全屏",
        unfullscreen: "退出全屏",
        minimize: "最小化",
        close: "关闭",
        info: "读信息",
      };
      const a = t(names[String(d.action ?? "")] ?? String(d.action ?? ""));
      const app = String(d.app ?? "").trim();
      return app ? `${a} ${app}` : a;
    },
  },
  sys_info: {
    type: "sys_info",
    label: "系统信息",
    category: "system",
    defaults: { what: "all", into: "sys" },
    fields: [
      {
        key: "what",
        label: "读取",
        kind: "select",
        options: [
          { value: "all", label: "全部（能读到的都读）" },
          { value: "front_app", label: "前台应用" },
          { value: "battery", label: "电池" },
          { value: "disk", label: "磁盘" },
          { value: "memory", label: "内存" },
          { value: "wifi", label: "Wi-Fi" },
          { value: "screen", label: "屏幕尺寸" },
        ],
      },
      {
        key: "into",
        label: "结果存入变量",
        kind: "text",
        hint: "键值对，如 $sys.battery.percent、$sys.disk.free_gb",
      },
    ],
    summary: (d) => {
      const names: Record<string, string> = {
        all: "全部信息",
        front_app: "前台应用",
        battery: "电池",
        disk: "磁盘",
        memory: "内存",
        wifi: "Wi-Fi",
        screen: "屏幕尺寸",
      };
      return t("读 {what}", { what: t(names[String(d.what ?? "all")] ?? String(d.what)) });
    },
  },
  keep_awake: {
    type: "keep_awake",
    label: "桌面唤醒",
    category: "system",
    defaults: { seconds: "1800", keep_display: true },
    fields: [
      {
        key: "seconds",
        label: "保持唤醒（秒）",
        kind: "text",
        placeholder: "1800",
        hint: "300=5分钟，1800=30分钟，7200=2小时；上限 24 小时，支持 $变量",
      },
      {
        key: "keep_display",
        label: "只保持屏幕亮（否则同时阻止系统睡眠）",
        kind: "bool",
      },
    ],
    summary: (d) => {
      const s = Number(d.seconds ?? 0);
      const text =
        s >= 3600
          ? t("{n} 小时", { n: (s / 3600).toFixed(s % 3600 ? 1 : 0) })
          : s >= 60
            ? t("{n} 分钟", { n: Math.round(s / 60) })
            : t("{n} 秒", { n: s });
      return t("保持唤醒 {text}{mode}", {
        text,
        mode: d.keep_display ? t("（仅屏幕）") : t("（屏幕+系统）"),
      });
    },
  },
  /** Mac 原生操作的**基础项**：拆成下面 7 个预设后从面板隐藏 */
  mac_util: {
    type: "mac_util",
    label: "Mac 原生操作",
    category: "system",
    hidden: true,
    destructive: true,
    defaults: { action: "empty_trash", input: null, output: null, into: null },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "empty_trash", label: "清倒废纸篓" },
          { value: "trash", label: "移入废纸篓（可恢复）" },
          { value: "zip", label: "压缩成 ZIP" },
          { value: "unzip", label: "解压 ZIP" },
          { value: "tar_gz", label: "打包 tar.gz" },
          { value: "untar_gz", label: "解包 tar.gz" },
          { value: "reveal", label: "在 Finder 中显示" },
        ],
      },
      {
        key: "input",
        label: "输入路径",
        kind: "text",
        picker: "open",
        placeholder: "~/Downloads/report.pdf",
        hint: "清倒废纸篓不用填；支持 $变量与 ~",
      },
      {
        key: "output",
        label: "输出路径",
        kind: "text",
        picker: "save",
        placeholder: "留空 = 与输入同目录自动推断",
        hint: "压缩填 .zip 路径，解压填目标目录",
      },
      { key: "into", label: "结果存入变量", kind: "text", hint: "输出路径 / 操作摘要" },
    ],
    summary: (d) => {
      const a = String(d.action ?? "empty_trash");
      const input = String(d.input ?? "");
      const names: Record<string, () => string> = {
        empty_trash: () => t("清倒废纸篓"),
        trash: () => t("废纸篓 {path}", { path: input }),
        zip: () => t("压缩 {path}", { path: input }),
        unzip: () => t("解压 {path}", { path: input }),
        tar_gz: () => t("打包 {path}", { path: input }),
        untar_gz: () => t("解包 {path}", { path: input }),
        reveal: () => t("显示 {path}", { path: input }),
      };
      return (names[a] ?? (() => a))();
    },
  },

  /** 电源动作的**基础项**：拆成下面 5 个预设后从面板隐藏 */
  power: {
    type: "power",
    label: "电源控制",
    category: "system",
    hidden: true,
    defaults: { action: "display_sleep", delay_secs: "" },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "display_sleep", label: "息屏（系统继续运行）" },
          { value: "sleep", label: "睡眠" },
          { value: "shutdown", label: "关机" },
          { value: "restart", label: "重启" },
          { value: "logout", label: "注销当前用户" },
        ],
      },
      {
        key: "delay_secs",
        label: "延迟（秒）",
        kind: "text",
        placeholder: "0 = 立刻",
        hint: "支持 $变量；延迟执行不阻塞流程，剩下的节点照跑",
      },
    ],
    summary: (d) => String(d.action ?? ""),
  },

  // ---- Mac 原生操作（拆成 7 个独立节点，action 各自锁死）----
  mac_empty_trash: macUtilPreset("mac_empty_trash", "empty_trash", "清倒废纸篓", { input: false, output: false }),
  mac_trash: macUtilPreset("mac_trash", "trash", "移入废纸篓", { input: true, output: false }),
  mac_zip: macUtilPreset("mac_zip", "zip", "压缩成 ZIP", {
    input: true,
    output: "save",
    pickerName: "压缩包.zip",
  }),
  mac_unzip: macUtilPreset("mac_unzip", "unzip", "解压 ZIP", { input: true, output: "dir" }),
  mac_tar_gz: macUtilPreset("mac_tar_gz", "tar_gz", "打包 tar.gz", {
    input: true,
    output: "save",
    pickerName: "压缩包.tar.gz",
  }),
  mac_untar_gz: macUtilPreset("mac_untar_gz", "untar_gz", "解包 tar.gz", { input: true, output: "dir" }),
  mac_reveal: macUtilPreset("mac_reveal", "reveal", "在 Finder 中显示", { input: true, output: false }),

  // ---- 电源（拆成 5 个独立节点，action 各自锁死）----
  power_display_off: powerPreset("power_display_off", "display_sleep", "息屏"),
  power_sleep: powerPreset("power_sleep", "sleep", "睡眠"),
  power_shutdown: powerPreset("power_shutdown", "shutdown", "关机", { destructive: true }),
  power_restart: powerPreset("power_restart", "restart", "重启", { destructive: true }),
  power_logout: powerPreset("power_logout", "logout", "注销", { destructive: true }),
  file_diff: {
    type: "file_diff",
    label: "目录对比",
    category: "system",
    defaults: { action: "snapshot", dir: "", baseline: null, into: "diff" },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "snapshot", label: "记录快照" },
          { value: "compare", label: "与快照比较" },
        ],
      },
      { key: "dir", label: "目录", kind: "text", picker: "dir", placeholder: "~/Downloads/inbox" },
      {
        key: "baseline",
        label: "快照变量",
        kind: "text",
        hint: "只在「比较」时有效：填之前「记录快照」存进去的变量名",
      },
      { key: "into", label: "存入变量", kind: "text" },
    ],
    summary: (d) => {
      const a = String(d.action ?? "snapshot");
      const short = String(d.dir ?? "").replace(/^~/, "");
      return a === "compare"
        ? t("比较 {dir} vs ${base}", { dir: short || "…", base: String(d.baseline ?? "") })
        : t("快照 {dir} → ${into}", { dir: short || "…", into: String(d.into ?? "") });
    },
  },
  ocr: {
    type: "ocr",
    label: "文字识别",
    category: "ai",
    defaults: {
      path: "",
      langs: "zh-Hans,en-US",
      fast: false,
      into: "ocr_text",
      lines_into: null,
    },
    fields: [
      {
        key: "path",
        label: "图片路径",
        kind: "text",
        picker: "open",
        placeholder: "$shot",
        hint: "通常是上游「截图」节点存下的路径，支持 $变量",
      },
      {
        key: "langs",
        label: "识别语言",
        kind: "text",
        placeholder: "zh-Hans,en-US",
        hint: "逗号分隔；留空交给系统判断。中文场景建议保留 zh-Hans",
      },
      {
        key: "fast",
        label: "快速模式（快 2–3 倍，小字更容易错）",
        kind: "bool",
      },
      { key: "into", label: "全文存入变量", kind: "text" },
      {
        key: "lines_into",
        label: "逐行表格存入变量",
        kind: "text",
        placeholder: "留空 = 不存",
        hint: "存成 text / confidence 两列，可循环处理每一行",
      },
    ],
    summary: (d) => {
      const p = String(d.path ?? "").trim();
      return p ? `${p.replace(/^\$/, "$")} → $${String(d.into ?? "")}` : t("未指定图片");
    },
  },

  // ---- 人机协作 ----
  notify: {
    type: "notify",
    // 叫「系统通知」而不是「通知」：设置页有个「通知」页签，同名字在
    // 英文词典里会撞键（EN_NODES 覆盖 EN_UI），两边就都显示成一个词了
    label: "系统通知",
    category: "human",
    defaults: { title: "MacRPA", body: "" },
    fields: [
      { key: "title", label: "标题", kind: "text" },
      { key: "body", label: "内容", kind: "textarea" },
    ],
    summary: (d) => String(d.title ?? ""),
  },
  bark: {
    type: "bark",
    label: "Bark 推送",
    category: "human",
    defaults: {
      key: "",
      title: null,
      body: "",
      group: null,
      url: null,
      level: null,
      sound: null,
    },
    note: "设备 Key 留空就用「设置 → 通知」里的默认值；分组 / 铃声 / 级别同理。适合无人值守流程。",
    fields: [
      {
        key: "key",
        label: "设备 Key（可空）",
        kind: "text",
        placeholder: "留空 = 用设置里的默认设备",
        hint: "推到哪台手机是全局设定，在「设置 → 通知」里配一次即可；这里填了以这里为准",
      },
      { key: "title", label: "标题（可空）", kind: "text" },
      { key: "body", label: "内容", kind: "textarea" },
      { key: "group", label: "分组（可空）", kind: "text", placeholder: "留空 = 用设置里的默认分组" },
      { key: "url", label: "点击跳转（可空）", kind: "text" },
      {
        key: "level",
        label: "通知级别",
        kind: "select",
        options: [
          { value: "", label: "默认" },
          { value: "active", label: "active（正常）" },
          { value: "timeSensitive", label: "timeSensitive（时效）" },
          { value: "passive", label: "passive（静默）" },
        ],
      },
      {
        key: "sound",
        label: "声音（可空）",
        kind: "text",
        placeholder: "留空 = 用设置里的默认铃声",
      },
    ],
    summary: (d) => String(d.body ?? "").slice(0, 24) || t("Bark 推送"),
  },

  webhook: {
    type: "webhook",
    label: "Webhook 推送",
    category: "human",
    defaults: {
      channel: null,
      title: null,
      body: "",
    },
    note: "推送到企业微信 / 飞书 / Slack 的群机器人。地址在「设置 → 通知」里配——webhook 地址本身就是凭证，写进流程文件会跟着导出分享泄露。",
    fields: [
      {
        key: "channel",
        label: "发到哪个群",
        kind: "select",
        source: "webhook_channels",
        hint: "通道在「设置 → 通知」里配，这里只做选择；只配了一个时可留空。配了多个必须选，免得发错群",
      },
      {
        key: "title",
        label: "标题（可空）",
        kind: "text",
        placeholder: "留空 = 只有正文",
      },
      {
        key: "body",
        label: "内容",
        kind: "textarea",
        placeholder: "流程跑完了，共 $count 行",
        hint: "支持 $变量；这几家的纯文本消息没有富文本标题，标题会并成正文第一行",
      },
    ],
    summary: (d) => String(d.body ?? "").slice(0, 24) || t("Webhook 推送"),
  },
  human: {
    type: "human",
    label: "人工接管",
    category: "human",
    defaults: { message: "请完成手动操作后继续", timeout_ms: null },
    fields: [
      { key: "message", label: "提示语", kind: "textarea" },
      { key: "timeout_ms", label: "超时（毫秒，可空）", kind: "number" },
    ],
    summary: (d) => String(d.message ?? "").slice(0, 24),
  },

  // ---- 邮件 ----
  email_send: {
    type: "email_send",
    label: "发送邮件",
    category: "human",
    destructive: true,
    defaults: {
      account: "",
      to: "",
      cc: "",
      subject: "",
      body: "",
      html: false,
      attachments: [],
    },
    fields: [
      {
        key: "account",
        label: "发件账号",
        kind: "email_account",
        hint: "账号与授权码存在本机设置里，不写进流程文件",
      },
      {
        key: "to",
        label: "收件人",
        kind: "text",
        placeholder: "a@example.com, 张三 <b@example.com>",
        hint: "多人用逗号或分号分隔；支持 $变量",
      },
      {
        key: "cc",
        label: "抄送（可空）",
        kind: "text",
        placeholder: "boss@example.com",
      },
      { key: "subject", label: "主题", kind: "text", placeholder: "9 月报表已生成" },
      {
        key: "body",
        label: "正文",
        kind: "textarea",
        placeholder: "支持 $变量，例如：本次共处理 $rows 条记录",
        hint: "默认按纯文本发送；纯文本更不容易被判垃圾邮件",
      },
      { key: "html", label: "按 HTML 发送", kind: "bool" },
      {
        key: "attachments",
        label: "附件",
        kind: "paths",
        placeholder: "/Users/你/Desktop/报表.xlsx",
        hint: "支持 $变量；路径不存在会在发送前报错，不会发出去一半",
      },
    ],
    summary: (d) => {
      const to = String(d.to ?? "").trim();
      const subject = String(d.subject ?? "").trim();
      if (!to) return t("未填收件人");
      return subject ? `${to.slice(0, 18)} · ${subject.slice(0, 14)}` : to.slice(0, 24);
    },
  },

  email_read: {
    type: "email_read",
    label: "收取邮件",
    category: "human",
    defaults: {
      account: "",
      mailbox: "",
      query: "",
      limit: 5,
      into: "mails",
      body_into: "",
    },
    fields: [
      { key: "account", label: "收件账号", kind: "email_account", hint: "账号需要配置 IMAP" },
      {
        key: "mailbox",
        label: "邮件夹",
        kind: "text",
        placeholder: "INBOX",
        hint: "留空 = 收件箱",
      },
      {
        key: "query",
        label: "搜索条件",
        kind: "text",
        placeholder: "unseen",
        hint: "unseen（默认，未读）/ all / subject:验证码 / from:a@b.com / 正文关键词",
      },
      { key: "limit", label: "最多取几封", kind: "number", min: 1, max: 20 },
      {
        key: "into",
        label: "邮件列表存入变量",
        kind: "text",
        hint: "表格：uid / from / subject / date / body",
      },
      {
        key: "body_into",
        label: "最新一封正文存入变量（可空）",
        kind: "text",
        placeholder: "code_text",
        hint: "拿验证码的流程填这里，后面直接 $变量 取全文",
      },
    ],
    summary: (d) => {
      const q = String(d.query ?? "").trim() || "unseen";
      return t("{q} · 最多 {n} 封", { q, n: Number(d.limit ?? 5) });
    },
  },

  // ---- 浏览器（CDP） ----
  browser_open: {
    type: "browser_open",
    label: "打开浏览器",
    category: "browser",
    defaults: {
      browser: null,
      headless: true,
      // 0 = 自动挑空闲端口：两条流程并行时不会因为抢同一个端口而互相踢掉
      port: 0,
      profile: null,
      url: null,
      keep_open: false,
      user_agent: null,
      viewport: null,
      locale: null,
      proxy: null,
    },
    fields: [
      {
        key: "browser",
        label: "浏览器",
        kind: "text",
        placeholder: "留空 = 自动找 Chrome / Edge / Chromium；填 safari 用 Safari",
        hint: "也可填可执行文件的完整路径。填 safari 走系统自带的 safaridriver，首次要先执行一次 sudo safaridriver --enable",
      },
      {
        key: "headless",
        label: "无头模式（不显示窗口）",
        kind: "bool",
        hint: "Safari 没有无头模式，选它时这一项会被忽略",
      },
      {
        key: "port",
        label: "调试端口",
        kind: "number",
        hint: "0 = 自动挑一个空闲端口（推荐，多流程并行互不干扰）；端口上已有调试浏览器时直接接管。Safari 下这是 safaridriver 的端口",
      },
      {
        key: "profile",
        label: "用户数据目录",
        kind: "text",
        picker: "dir",
        placeholder: "留空 = 独立临时目录",
        hint: "默认用独立目录，不碰你日常浏览器的登录态",
      },
      {
        key: "url",
        label: "打开后导航到",
        kind: "text",
        placeholder: "https://example.com（可留空）",
      },
      {
        key: "keep_open",
        label: "流程结束后保留浏览器",
        kind: "bool",
        hint: "只对 MacRPA 自己启动的浏览器生效",
      },
      {
        key: "user_agent",
        label: "User-Agent",
        kind: "text",
        placeholder: "留空 = 浏览器默认；支持 $变量",
        hint: "采集移动版页面、绕过简单的 UA 判断时用",
      },
      {
        key: "viewport",
        label: "视口大小",
        kind: "text",
        placeholder: "1280x800（留空 = 1366x900）",
        hint: "决定响应式布局；视觉回归比对时务必固定",
      },
      {
        key: "locale",
        label: "语言",
        kind: "text",
        placeholder: "zh-CN / en-US",
      },
      {
        key: "proxy",
        label: "代理",
        kind: "text",
        placeholder: "http://127.0.0.1:7890",
        hint: "只在启动新实例时生效（接管已有浏览器时忽略）",
      },
    ],
    summary: (d) => {
      const u = String(d.url ?? "").trim();
      if (u) return u;
      // Safari 没有无头/有界面的选择，直接说清楚用哪个浏览器
      if (String(d.browser ?? "").trim().toLowerCase() === "safari") return "Safari";
      return d.headless ? t("无头模式") : t("有界面");
    },
    note: "填 safari 时走 Safari 自带的 safaridriver（W3C WebDriver），首次使用要先在终端执行一次 sudo safaridriver --enable，并在 Safari 设置里勾选「显示网页开发者功能」→「允许远程自动化」。Safari 没有无头模式，也不支持用户目录 / UA / 视口 / 语言 / 代理、网络抓包、请求拦截和 iframe；用到这些能力的节点在 Safari 下会明确报错，需要时把浏览器改回 Chrome。",
  },
  browser_tab: {
    type: "browser_tab",
    label: "切换标签页",
    category: "browser",
    defaults: { by: "first", value: "" },
    fields: [
      {
        key: "by",
        label: "定位方式",
        kind: "select",
        options: [
          { value: "first", label: "最近打开的（列表第一个）" },
          { value: "last", label: "最早打开的（列表最后一个）" },
          { value: "index", label: "第 N 个（按调试列表）" },
          { value: "title", label: "标题包含" },
          { value: "url", label: "网址包含" },
          { value: "new", label: "新建一个" },
        ],
        hint: "浏览器按创建时间倒序报标签，顺序≠标签栏左右；要精确请用标题 / 网址",
      },
      {
        key: "value",
        label: "匹配内容",
        kind: "text",
        placeholder: "序号（从 1 开始）/ 标题片段 / 网址片段 / 新标签的网址",
        hint: "「最近打开」「最早打开」不用填；支持 $变量",
      },
    ],
    summary: (d) => {
      const by = String(d.by ?? "first");
      const v = String(d.value ?? "").trim();
      const short = v.length > 22 ? `${v.slice(0, 22)}…` : v;
      if (by === "new") return short ? t("新建 · {v}", { v: short }) : t("新建标签页");
      if (by === "index") return short ? t("第 {n} 个", { n: short }) : t("未填序号");
      if (by === "title") return short ? t("标题含「{v}」", { v: short }) : t("未填标题");
      if (by === "url") return short ? t("网址含「{v}」", { v: short }) : t("未填网址");
      return by === "last" ? t("最早打开的") : t("最近打开的");
    },
  },
  browser_navigate: {
    type: "browser_navigate",
    label: "打开网页",
    category: "browser",
    defaults: { url: "", timeout_ms: 15000 },
    fields: [
      {
        key: "url",
        label: "网址",
        kind: "text",
        placeholder: "https://example.com",
        hint: "支持 $变量；等到页面加载完才继续",
      },
      {
        key: "timeout_ms",
        label: "等待加载（毫秒）",
        kind: "number",
        min: 1000,
        hint: "慢站点调大它",
      },
    ],
    summary: (d) => String(d.url ?? "").slice(0, 30) || t("未填写网址"),
  },
  browser_click: {
    type: "browser_click",
    label: "网页点击",
    category: "browser",
    destructive: true,
    defaults: { selector: "" },
    fields: [
      {
        key: "selector",
        label: "CSS 选择器",
        kind: "text",
        placeholder: "#submit / .btn-primary",
        hint: "浏览器 F12 → 选中元素 → Copy selector",
      },
    ],
    summary: (d) => String(d.selector ?? "") || t("未指定选择器"),
  },
  browser_type: {
    type: "browser_type",
    label: "网页输入",
    category: "browser",
    destructive: true,
    defaults: { selector: "", text: "", captcha: null },
    fields: [
      {
        key: "selector",
        label: "输入框选择器",
        kind: "text",
        placeholder: "#username",
      },
      {
        key: "text",
        label: "文本",
        kind: "textarea",
        placeholder: "支持 $变量名",
      },
      {
        key: "captcha",
        label: "验证码元素（可选）",
        kind: "text",
        placeholder: ".sy-vercode canvas / img#captcha",
        hint: "填了就忽略上面的文本：先截取这个元素，用「设置 → AI → 验证码模型」识别，再把结果自动填进输入框（没配模型时用 macOS 自带 OCR）",
      },
    ],
    summary: (d) => {
      if (d.captcha) return `${t("验证码")} ${String(d.captcha)} → ${String(d.selector)}`;
      const txt = String(d.text ?? "");
      const short = txt.length > 12 ? `${txt.slice(0, 12)}…` : txt;
      return d.selector ? `"${short}" → ${String(d.selector)}` : t("未指定选择器");
    },
  },
  browser_key: {
    type: "browser_key",
    label: "网页按键",
    category: "browser",
    destructive: true,
    defaults: { combo: "Enter", selector: null, text: "", delay_ms: 0 },
    fields: [
      {
        key: "combo",
        label: "按键",
        kind: "text",
        placeholder: "Enter / Tab / Escape / Meta+A / Control+Enter",
        hint: "修饰键：Meta / Control / Shift / Alt；方向键写 ArrowUp 等",
      },
      {
        key: "selector",
        label: "先聚焦元素",
        kind: "text",
        placeholder: "留空 = 当前焦点",
        hint: "先点输入框再按回车，和真人顺序一样",
      },
      {
        key: "text",
        label: "逐字输入（可选）",
        kind: "textarea",
        placeholder: "需要触发 keydown/keypress 的搜索框可以用它代替「网页输入」",
        hint: "走真实键盘事件；中文走插入文本，不会丢字",
      },
      {
        key: "delay_ms",
        label: "每字间隔（毫秒）",
        kind: "number",
        min: 0,
        hint: "0 = 不限速；有些站点会检测打字速度",
      },
    ],
    summary: (d) => {
      const c = String(d.combo ?? "").trim();
      const txt = String(d.text ?? "").trim();
      if (txt && c) return t("输入 {n} 字后按 {key}", { n: txt.length, key: c });
      if (txt) return t("逐字输入 {n} 字", { n: txt.length });
      return c ? t("按 {key}", { key: c }) : t("未填按键");
    },
  },
  browser_read: {
    type: "browser_read",
    label: "读取网页",
    category: "browser",
    defaults: { selector: null, into: "web_text" },
    fields: [
      {
        key: "selector",
        label: "CSS 选择器",
        kind: "text",
        placeholder: "留空 = 读取整页正文",
      },
      { key: "into", label: "存入变量", kind: "text" },
    ],
    summary: (d) => (d.into ? `→ $${String(d.into)}` : t("未指定变量")),
  },
  browser_eval: {
    type: "browser_eval",
    label: "执行 JS",
    category: "browser",
    defaults: { js: "", into: "js_result" },
    fields: [
      {
        key: "js",
        label: "JavaScript",
        kind: "textarea",
        placeholder: "document.title",
        hint: "返回值按结构存进变量（$x.字段 可用）；支持 $变量替换",
      },
      { key: "into", label: "结果存入变量", kind: "text" },
    ],
    summary: (d) => {
      const js = String(d.js ?? "").trim();
      const short = js.length > 18 ? `${js.slice(0, 18)}…` : js;
      return short ? `${short} → $${String(d.into ?? "")}` : t("未填写脚本");
    },
  },
  browser_screenshot: {
    type: "browser_screenshot",
    label: "网页截图",
    category: "browser",
    defaults: { path: "" },
    fields: [
      {
        key: "path",
        label: "保存路径",
        kind: "text",
        picker: "save",
        placeholder: "~/Pictures/网页.png",
        // 不给默认名的话，另存为面板会预填 "untitled" 且不带扩展名，
        // 存出来的文件就不是图片了
        pickerName: "网页截图.png",
        hint: "目录不存在会自动创建；路径存进同名变量供下游使用",
      },
    ],
    summary: (d) => String(d.path ?? "") || t("未指定保存路径"),
  },

  browser_wait: {
    type: "browser_wait",
    label: "等待",
    category: "browser",
    defaults: { selector: "", state: "visible", timeout_ms: 10000, idle_ms: 500 },
    fields: [
      {
        key: "selector",
        label: "选择器 / 响应网址片段",
        kind: "text",
        placeholder: "#panel / /api/list",
        hint: "等网络空闲时可留空；等响应时填网址的一部分",
      },
      {
        key: "state",
        label: "等到什么状态",
        kind: "select",
        options: [
          { value: "visible", label: "元素可见" },
          { value: "exists", label: "元素存在" },
          { value: "hidden", label: "元素不可见" },
          { value: "gone", label: "元素消失" },
          { value: "idle", label: "网络空闲" },
          { value: "response", label: "收到指定响应" },
        ],
        hint: "接口返回到页面渲染有延迟时，等 idle 比等元素更稳",
      },
      { key: "timeout_ms", label: "超时（毫秒）", kind: "number", min: 100 },
      {
        key: "idle_ms",
        label: "空闲判定（毫秒）",
        kind: "number",
        min: 100,
        hint: "只在「网络空闲」时有意义：连续这么久没有请求才算安静",
      },
    ],
    summary: (d) => {
      const st = String(d.state ?? "visible");
      if (st === "idle") return t("等网络空闲");
      if (st === "response") {
        return t("等响应「{v}」", { v: String(d.selector ?? "") || "…" });
      }
      return t("等 {selector} 变为{state}", {
        selector: String(d.selector ?? "") || "…",
        state: t(
          { visible: "可见", exists: "存在", hidden: "不可见", gone: "消失" }[st] ?? "可见",
        ),
      });
    },
  },
  browser_assert: {
    type: "browser_assert",
    label: "网页断言",
    category: "browser",
    defaults: {
      kind: "text",
      selector: "",
      attr: "",
      expect: "",
      js: "",
      contains: false,
      screenshot: null,
    },
    fields: [
      {
        key: "kind",
        label: "断言什么",
        kind: "select",
        options: [
          { value: "text", label: "元素文本" },
          { value: "count", label: "元素个数" },
          { value: "attr", label: "元素属性" },
          { value: "value", label: "输入框的值" },
          { value: "url", label: "当前网址" },
          { value: "title", label: "页面标题" },
          { value: "js", label: "JS 表达式" },
        ],
        hint: "失败即流程失败；这是自动化测试闭环的关键",
      },
      {
        key: "selector",
        label: "选择器",
        kind: "text",
        placeholder: "#result / .toast",
        hint: "断言网址 / 标题 / JS 时可以留空",
      },
      {
        key: "attr",
        label: "属性名（kind=attr）",
        kind: "text",
        placeholder: "href / class / data-id",
      },
      {
        key: "expect",
        label: "期望值",
        kind: "text",
        placeholder: "留空 = 只要求存在 / 非空；支持 $变量",
      },
      {
        key: "contains",
        label: "按「包含」比较",
        kind: "bool",
        hint: "不勾 = 必须完全相等",
      },
      {
        key: "js",
        label: "JS 表达式（kind=js）",
        kind: "textarea",
        placeholder: "document.querySelectorAll('li').length",
      },
      {
        key: "screenshot",
        label: "失败时截图到",
        kind: "text",
        placeholder: "~/Desktop/fail.png（留空 = 不截图）",
        hint: "CI 里失败截图是最有用的证据",
      },
    ],
    summary: (d) => {
      const kind = String(d.kind ?? "text");
      const want = String(d.expect ?? "").trim();
      const sel = String(d.selector ?? "").trim();
      const name = t(
        {
          text: "文本",
          count: "个数",
          attr: "属性",
          value: "值",
          url: "网址",
          title: "标题",
          js: "JS",
        }[kind] ?? kind,
      );
      const target = kind === "url" || kind === "title" || kind === "js" ? name : `${name} ${sel || "…"}`;
      return want ? t("{target} = {want}", { target, want }) : t("{target} 存在", { target });
    },
  },
  browser_extract: {
    type: "browser_extract",
    label: "抽取表格",
    category: "browser",
    defaults: {
      row: "",
      columns: "",
      into: "rows",
      limit: 0,
      next: "",
      max_pages: 1,
      dedupe: false,
      append: false,
    },
    fields: [
      {
        key: "row",
        label: "行选择器（每条记录）",
        kind: "text",
        placeholder: ".search-result-item",
        hint: "页面上每个匹配到的元素算一行",
      },
      {
        key: "columns",
        label: "列定义（每行一条）",
        kind: "textarea",
        placeholder: "标题: h3\n链接: a @href\n价格: .price",
        hint: "格式「列名: 选择器」，可加 @href/@src/@html 取属性或 HTML；选择器留空 = 整行文本",
      },
      { key: "into", label: "存入变量", kind: "text" },
      {
        key: "limit",
        label: "最多行数（0=5000）",
        kind: "number",
        min: 0,
      },
      {
        key: "next",
        label: "「下一页」选择器",
        kind: "text",
        placeholder: ".pagination .next（留空 = 只抽当前页）",
        hint: "填了就会自动翻页；等第一行内容变化才算翻成功",
      },
      {
        key: "max_pages",
        label: "最多翻几页",
        kind: "number",
        min: 1,
        hint: "下一页点了没反应会自动停，不会死循环",
      },
      { key: "dedupe", label: "跨页去重", kind: "bool", hint: "整行内容完全相同才算重复" },
      {
        key: "append",
        label: "追加到已有表格",
        kind: "bool",
        hint: "同一变量被多条采集链写入时勾上，覆盖会丢掉前面的结果",
      },
    ],
    summary: (d) => {
      if (!d.row) return t("未指定行选择器");
      const pages = Number(d.max_pages ?? 1);
      const extra = String(d.next ?? "").trim() && pages > 1 ? t(" · {n} 页", { n: pages }) : "";
      return `${String(d.row)} → $${String(d.into ?? "rows")}${extra}`;
    },
  },
  browser_route: {
    type: "browser_route",
    label: "请求拦截",
    category: "browser",
    defaults: { action: "mock", pattern: "", status: 200, body: "", content_type: "application/json; charset=utf-8" },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "mock", label: "打桩（返回假响应）" },
          { value: "block", label: "拦截（让请求失败）" },
          { value: "clear", label: "撤掉全部拦截" },
        ],
        hint: "测试「接口失败 / 空数据」时不必真等后端配合",
      },
      {
        key: "pattern",
        label: "网址通配",
        kind: "text",
        placeholder: "*/api/user*",
        hint: "支持 * 通配；不含通配符时按「包含」匹配",
      },
      { key: "status", label: "HTTP 状态码", kind: "number", min: 200, max: 599 },
      {
        key: "body",
        label: "响应体",
        kind: "textarea",
        placeholder: "{\"code\":0,\"data\":[]}",
        hint: "支持 $变量",
      },
      { key: "content_type", label: "Content-Type", kind: "text" },
    ],
    summary: (d) => {
      const a = String(d.action ?? "mock");
      if (a === "clear") return t("撤掉全部拦截");
      const p = String(d.pattern ?? "").trim();
      const name = a === "block" ? t("拦截") : t("打桩");
      return p ? `${name} ${p}` : t("未填网址通配");
    },
  },
  browser_record: {
    type: "browser_record",
    label: "网页录制",
    category: "browser",
    defaults: { action: "start", path: "", into: "" },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "start", label: "开始录制" },
          { value: "stop", label: "结束并生成流程" },
        ],
        hint: "开始后在页面上点几下、输几个字，结束时就得到一条流程",
      },
      {
        key: "path",
        label: "生成的流程保存到",
        kind: "text",
        picker: "save",
        placeholder: "~/Desktop/录制.flownode.json",
      },
      { key: "into", label: "路径存入变量", kind: "text" },
    ],
    summary: (d) => {
      if (String(d.action ?? "start") === "start") return t("开始录制");
      const p = String(d.path ?? "").trim();
      return p ? t("结束 → {v}", { v: p }) : t("结束录制（未填路径）");
    },
  },
  browser_visual: {
    type: "browser_visual",
    label: "视觉回归",
    category: "browser",
    defaults: { baseline: "", path: "", threshold: 0.5, into: "visual_diff" },
    fields: [
      {
        key: "baseline",
        label: "基线截图",
        kind: "text",
        picker: "save",
        placeholder: "~/Pictures/home-baseline.png",
        hint: "第一次运行时文件不存在，会把当前画面自动存成基线",
      },
      {
        key: "path",
        label: "当前截图保存到",
        kind: "text",
        picker: "save",
        pickerName: "当前截图.png",
        placeholder: "留空 = 临时文件",
        hint: "失败时用这张图和基线对比",
      },
      {
        key: "threshold",
        label: "允许变化（%）",
        kind: "number",
        min: 0,
        hint: "0.5 = 允许 0.5% 的像素变化（抗锯齿、光标闪烁）",
      },
      { key: "into", label: "差异比例存入变量", kind: "text" },
    ],
    summary: (d) => {
      const b = String(d.baseline ?? "").trim();
      return b ? t("比对 {v}", { v: b }) : t("未填基线");
    },
  },
  browser_network: {
    type: "browser_network",
    label: "网络抓包",
    category: "browser",
    defaults: {
      action: "read",
      wait_ms: 1500,
      into: "net",
      filter: "",
    },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "start", label: "开始记录" },
          { value: "read", label: "读取（边等边收）" },
          { value: "stop", label: "停止记录" },
        ],
      },
      { key: "wait_ms", label: "读取等待（毫秒）", kind: "number", min: 0 },
      {
        key: "filter",
        label: "网址过滤",
        kind: "text",
        placeholder: "留空 = 全部；填 api 则只看网址含 api 的",
      },
      { key: "into", label: "存入变量", kind: "text" },
    ],
    summary: (d) => {
      const a = String(d.action ?? "read");
      const name = t({ start: "开始记录", read: "读取响应", stop: "停止记录" }[a] ?? a);
      const f = String(d.filter ?? "");
      return f
        ? t("{name}（含 {f}）→ ${into}", { name, f, into: String(d.into ?? "") })
        : t("{name} → ${into}", { name, into: String(d.into ?? "") });
    },
  },
  browser_download: {
    type: "browser_download",
    label: "下载文件",
    category: "browser",
    defaults: {
      trigger: "",
      dir: "",
      into: "download",
      timeout_ms: 60000,
    },
    fields: [
      {
        key: "trigger",
        label: "触发下载的选择器",
        kind: "text",
        placeholder: "a[download] / #export-btn",
        hint: "留空 = 只设置下载目录不等待",
      },
      {
        key: "dir",
        label: "保存目录",
        kind: "text",
        picker: "dir",
        placeholder: "~/Downloads/macrpa",
      },
      { key: "into", label: "文件路径存入变量", kind: "text" },
      { key: "timeout_ms", label: "超时（毫秒）", kind: "number", min: 1000 },
    ],
    summary: (d) =>
      `${d.trigger ? t("点 {sel}", { sel: String(d.trigger) }) : t("只设目录")} → ${
        String(d.dir ?? "") || "…"
      }`,
  },
  browser_form: {
    type: "browser_form",
    label: "表单细节",
    category: "browser",
    defaults: { action: "select", selector: "", value: "" },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "select", label: "下拉选择" },
          { value: "upload", label: "上传文件" },
          { value: "hover", label: "悬停" },
          { value: "iframe", label: "进入子框架" },
          { value: "main", label: "回主框架" },
        ],
      },
      {
        key: "selector",
        label: "选择器",
        kind: "text",
        hint: "iframe 时填网址片段或序号；回主框架时留空",
      },
      {
        key: "value",
        label: "值",
        kind: "text",
        hint: "select=选项值；upload=文件路径；iframe=网址片段或序号",
      },
    ],
    summary: (d) => {
      const a = String(d.action ?? "select");
      const name = t(
        { select: "选中", upload: "上传", hover: "悬停", iframe: "进框架", main: "回主框架" }[a] ?? a,
      );
      if (a === "main") return t("回到主框架");
      return `${name} ${String(d.selector ?? "") || "…"}`;
    },
  },
  /**
   * Cookie 读写：导出登录态、灌回去、或者清干净。
   *
   * 「每次跑都要重新登录」是网页自动化最常见的抱怨。Cookie 导出来存一次，
   * 之后每条流程开头 `set` 一下就是登录态，省掉扫码 / 验证码那一整段。
   *
   * **Cookie 里有会话凭证**，等价于密码：变量会被写进运行历史，
   * 别把它 notify 出来，也别把导出的 JSON 传到不该传的地方。
   */
  browser_cookie: {
    type: "browser_cookie",
    label: "Cookie",
    category: "browser",
    destructive: true,
    defaults: { op: "get", domain: null, source: null, into: "cookies" },
    fields: [
      {
        key: "op",
        label: "操作",
        kind: "select",
        options: [
          { value: "get", label: "导出到变量" },
          { value: "set", label: "从变量写入" },
          { value: "clear", label: "清除" },
        ],
      },
      {
        key: "domain",
        label: "域名",
        kind: "text",
        placeholder: "example.com",
        hint: "留空 = 当前浏览器全部域名。填了就只处理它和它的子域",
      },
      {
        key: "source",
        label: "来源变量（写入时用）",
        kind: "text",
        placeholder: "cookies",
        hint: "填导出时的那个变量名即可，原样传回",
      },
      {
        key: "into",
        label: "存入变量（导出时用）",
        kind: "text",
        hint: "一个数组，元素是 {name, value, domain, path, …}",
      },
    ],
    summary: (d) => {
      const op = String(d.op ?? "get");
      const dom = String(d.domain ?? "").trim() || t("全部域名");
      if (op === "set") return t("写入 Cookie ← ${v}", { v: String(d.source ?? "?") });
      if (op === "clear") return t("清除 Cookie（{d}）", { d: dom });
      return t("导出 Cookie（{d}）→ ${v}", { d: dom, v: String(d.into ?? "cookies") });
    },
  },

  // ---- 扩展 ----
  parallel: {
    type: "parallel",
    label: "并行执行",
    category: "control",
    destructive: false,
    defaults: { flows: [] },
    fields: [
      {
        key: "flows",
        label: "并行流程（每行一个）",
        kind: "lines",
        placeholder: "清理下载目录\n同步笔记到表格",
        hint: "每行填一条已保存的流程，写流程名或流程 id 都行，最多 8 条。全部同时开跑，都结束后才继续。变量各跑各的副本，结束后按这里的顺序合并（同名以后面的为准）；分支里要用自己的「打开浏览器」",
      },
    ],
    summary: (d) => {
      const n = Array.isArray(d.flows) ? d.flows.length : 0;
      return n > 0 ? t("并行 {n} 条流程", { n: String(n) }) : t("未选择流程");
    },
  },

  sub_flow: {
    type: "sub_flow",
    label: "子流程",
    category: "ext",
    defaults: { flow_id: "" },
    fields: [
      {
        key: "flow_id",
        label: "调用哪条流程",
        kind: "flow",
        hint: "子流程与当前流程共享变量：它读得到上游的 $x，写下的变量下游也能用",
      },
    ],
    summary: (d) => String(d.flow_id ?? "") || t("未选择流程"),
  },
  ai: {
    type: "ai",
    label: "AI 对话",
    category: "ai",
    defaults: {
      system: null,
      prompt: "",
      input: null,
      json: false,
      model: null,
      temperature: null,
      max_tokens: null,
      into: "ai_result",
      extra: null,
    },
    fields: [
      {
        key: "system",
        label: "系统提示词",
        kind: "textarea",
        placeholder: "你是一个严谨的发票信息抽取助手，只输出 JSON。",
        hint: "定角色和输出格式；留空则只用下面的提示词",
      },
      {
        key: "prompt",
        label: "提示词",
        kind: "textarea",
        placeholder: "从下面的文本里提取：金额、日期、开票方",
        hint: "支持 $变量 / ${变量}，可以夹在句子里：$Result 请根据以上内容回答",
      },
      {
        key: "input",
        label: "附带内容",
        kind: "textarea",
        placeholder: "$kb_hits",
        hint: "上游结果直接写 $变量：知识库检索的 $kb_hits、excel_read 的 $sheet.rows 会自动展开成一段段正文（不是 [对象]）",
      },
      {
        key: "json",
        label: "要求返回 JSON（可按 $变量.字段 取值）",
        kind: "bool",
      },
      {
        key: "model",
        label: "模型",
        kind: "text",
        placeholder: "留空 = 用设置里的默认模型",
        hint: "便宜模型跑分类，强模型跑抽取",
      },
      { key: "temperature", label: "温度（留空=0.2）", kind: "number", min: 0, max: 2 },
      { key: "max_tokens", label: "输出上限 token（留空=模型默认）", kind: "number", min: 0 },
      {
        key: "extra",
        label: "自定义参数（可选）",
        kind: "json_object",
        placeholder: "top_p",
        hint: "一行一个参数，值支持 $变量；数字、true/false 会自动识别，复杂结构可切到「原始 JSON」",
      },
      { key: "into", label: "结果存入变量", kind: "text" },
    ],
    summary: (d) => {
      const p = String(d.prompt ?? "").trim();
      const short = p.length > 22 ? `${p.slice(0, 22)}…` : p;
      return short ? `${short} → $${String(d.into ?? "")}` : t("未填写提示词");
    },
  },
  ai_image: {
    type: "ai_image",
    label: "AI 生图",
    category: "ai",
    destructive: true,
    defaults: { prompt: "", model: null, size: null, into: "ai_pic.png", extra: null },
    fields: [
      {
        key: "prompt",
        label: "画面描述",
        kind: "textarea",
        placeholder: "一张简洁的产品海报，浅蓝背景，中间放手机",
        hint: "支持 $变量，比如把表格里的商品名拼进描述",
      },
      {
        key: "model",
        label: "模型",
        kind: "text",
        placeholder: "留空 = 设置里的生图模型",
        hint: "留空时优先用设置页「生图模型」档配置的模型；再留空则走内置默认 dall-e-3",
      },
      {
        key: "size",
        label: "尺寸",
        kind: "text",
        placeholder: "1024x1024（留空 = 端点默认）",
      },
      {
        key: "into",
        label: "保存路径",
        kind: "text",
        placeholder: "~/Pictures/海报/1.png",
        hint: "目录不存在会自动创建；路径存进变量供下游节点使用",
        picker: "save",
        pickerName: "图片.png",
      },
      {
        key: "extra",
        label: "自定义参数（可选）",
        kind: "json_object",
        placeholder: "seed",
        hint: "一行一个参数，值支持 $变量；数字、true/false 会自动识别，复杂结构可切到「原始 JSON」",
      },
    ],
    summary: (d) => {
      const p = String(d.prompt ?? "").trim();
      const short = p.length > 18 ? `${p.slice(0, 18)}…` : p;
      return short ? `🖼 ${short} → ${String(d.into ?? "")}` : t("未填写画面描述");
    },
  },
  ai_video: {
    type: "ai_video",
    label: "AI 文生视频",
    category: "ai",
    destructive: true,
    defaults: {
      prompt: "",
      model: null,
      duration: null,
      size: null,
      poll_secs: 600,
      into: "ai_clip.mp4",
      extra: null,
    },
    fields: [
      {
        key: "prompt",
        label: "画面描述",
        kind: "textarea",
        placeholder: "清晨的海面，阳光洒在波浪上，镜头缓慢推进",
        hint: "支持 $变量；描述越具体（主体/动作/镜头）效果越稳",
      },
      {
        key: "model",
        label: "模型",
        kind: "text",
        placeholder: "留空 = 设置里的视频模型",
        hint: "留空时优先用设置页「视频模型」档配置的模型；环境变量 MACRPA_AI_VIDEO_MODEL 可再全局覆盖",
      },
      {
        key: "duration",
        label: "时长（秒）",
        kind: "number",
        min: 1,
        max: 60,
        placeholder: "留空 = 端点默认",
      },
      {
        key: "size",
        label: "分辨率",
        kind: "select",
        options: [
          { value: "", label: "留空 = 端点默认" },
          { value: "480p", label: "480p（按端点默认比例）" },
          { value: "720p", label: "720p（按端点默认比例）" },
          { value: "1080p", label: "1080p（按端点默认比例）" },
          { value: "1280x720", label: "1280×720（16:9 · 720p 横屏）" },
          { value: "720x1280", label: "720×1280（9:16 · 720p 竖屏）" },
          { value: "1920x1080", label: "1920×1080（16:9 · 1080p 横屏）" },
          { value: "1080x1920", label: "1080×1920（9:16 · 1080p 竖屏）" },
          { value: "1024x1024", label: "1024×1024（1:1 · 方形）" },
        ],
        hint: "有的端点收像素尺寸（1280x720），有的只收清晰度（720p），按端点的文档选；被拒就先换回「留空」看默认出什么",
      },
      {
        key: "poll_secs",
        label: "最长等待（秒）",
        kind: "number",
        min: 30,
        hint: "视频普遍 1–5 分钟，默认 600；超时后任务还在端点侧跑着，重跑节点多数能接上",
      },
      {
        key: "into",
        label: "保存路径",
        kind: "text",
        placeholder: "~/Movies/AI/1.mp4",
        hint: "目录不存在会自动创建；路径存进变量供下游节点使用",
        picker: "save",
        pickerName: "视频.mp4",
      },
      {
        key: "extra",
        label: "自定义参数（可选）",
        kind: "json_object",
        placeholder: "parameters",
        hint: "一行一个参数，值支持 $变量；百炼的可选参数放 parameters（值填 {\"prompt_extend\": false}）。数字、true/false 会自动识别",
      },
    ],
    summary: (d) => {
      const p = String(d.prompt ?? "").trim();
      const short = p.length > 18 ? `${p.slice(0, 18)}…` : p;
      return short ? `🎬 ${short} → ${String(d.into ?? "")}` : t("未填写画面描述");
    },
  },
  ai_batch: {
    type: "ai_batch",
    label: "AI 批量处理表格",
    category: "ai",
    destructive: true,
    defaults: {
      source: "rows",
      prompt: "",
      system: null,
      column: "AI结果",
      model: null,
      limit: null,
      skip_errors: false,
      into: "rows_ai",
    },
    fields: [
      {
        key: "source",
        label: "来源表格变量",
        kind: "text",
        placeholder: "rows",
        hint: "先用 excel_read 或「JSON 解析（转表格）」拿到表格",
      },
      {
        key: "prompt",
        label: "每行的提示词",
        kind: "textarea",
        placeholder: "请给这条标题写一句 20 字以内的摘要：$row.标题",
        hint: "每行渲染一次；$row.列名 取当前行字段，$其他变量 也能用",
      },
      {
        key: "system",
        label: "系统提示（可选）",
        kind: "textarea",
        placeholder: "你是一名严谨的电商文案助手",
      },
      {
        key: "column",
        label: "结果写入列",
        kind: "text",
        placeholder: "AI结果",
        hint: "已有同名列就覆盖，否则追加到末尾",
      },
      {
        key: "model",
        label: "模型",
        kind: "text",
        placeholder: "留空 = 设置里的默认模型",
      },
      {
        key: "limit",
        label: "最多处理前 N 行（留空 = 全部）",
        kind: "number",
        min: 0,
        hint: "先填 3 行试跑确认提示词，再放开处理全表",
      },
      {
        key: "skip_errors",
        label: "单行失败时继续",
        kind: "bool",
        hint: "失败行写「[失败] 原因」，其余行照常处理；不勾则整批中断",
      },
      {
        key: "into",
        label: "处理后表格存入变量",
        kind: "text",
        placeholder: "rows_ai",
        hint: "原表格不变，结果是一张新表格",
      },
    ],
    summary: (d) => {
      const src = `$${String(d.source ?? "")}`;
      const col = String(d.column ?? "").trim() || "AI结果";
      const n = d.limit ? `前 ${String(d.limit)} 行` : "全表";
      return `🤖 ${src} ${n} → ${col}`;
    },
  },
  agent: {
    type: "agent",
    label: "Agent 智能体",
    category: "ai",
    destructive: true,
    defaults: {
      goal: "",
      context: null,
      tools: [],
      max_steps: 8,
      allow_destructive: false,
      model: null,
      temperature: null,
      json: false,
      into: "agent_result",
      trace_into: null,
    },
    fields: [
      {
        key: "goal",
        label: "任务目标",
        kind: "textarea",
        placeholder: "查一下今天的汇率，算出 100 美元能换多少人民币",
        hint: "写成「要什么结果」而不是「先点哪、再点哪」；模型自己决定调用哪些工具",
      },
      {
        key: "context",
        label: "已知信息（可选）",
        kind: "textarea",
        placeholder: "$page_text",
        hint: "支持 $变量；通常是上游抓到的正文、用户问题或历史结论",
      },
      {
        key: "tools",
        label: "可用工具（每行一个）",
        kind: "lines",
        placeholder: "filesystem.read_file\nhttp.fetch\nbuiltin.ax_query\nbuiltin.click",
        hint: "填「服务ID.工具名」；服务在「插件市场 → 已安装」里，server.* 表示该服务全部工具。内置：builtin.http_get / file_read / ax_query / screenshot 只读，builtin.click / type_text / key / open_app 需勾下面的开关",
      },
      {
        key: "max_steps",
        label: "最多几步",
        kind: "number",
        min: 1,
        max: 30,
        hint: "一步 = 一次模型调用。到上限还没结论会报错，提示你调大或把目标写具体",
      },
      {
        key: "allow_destructive",
        label: "允许破坏性操作",
        kind: "bool",
        hint: "默认拒绝「可能修改外部状态」的工具（写文件、发消息、下单）；确认安全再勾",
      },
      {
        key: "model",
        label: "模型",
        kind: "text",
        placeholder: "留空 = 设置里的默认模型",
        hint: "必须支持 tools / function calling",
      },
      {
        key: "temperature",
        label: "温度（可空）",
        kind: "number",
        min: 0,
        max: 2,
        hint: "Agent 建议 0～0.3，减少随意换工具",
      },
      {
        key: "json",
        label: "最终答案按 JSON 解析",
        kind: "bool",
        hint: "勾上后 $结果.字段 可直接取值；解析失败会明确报错",
      },
      {
        key: "into",
        label: "结果存入变量",
        kind: "text",
        placeholder: "agent_result",
      },
      {
        key: "trace_into",
        label: "执行轨迹存入变量（可选）",
        kind: "text",
        placeholder: "agent_trace",
        hint: "一张表：步数 / 思考 / 调用 / 参数 / 观察 / 成败 / 耗时，便于排查",
      },
    ],
    summary: (d) => {
      const g = String(d.goal ?? "").trim();
      const short = g.length > 16 ? `${g.slice(0, 16)}…` : g;
      const n = Array.isArray(d.tools) ? d.tools.length : 0;
      return short ? `🤖 ${short}（${n} 个工具）→ ${String(d.into ?? "")}` : t("未填写任务目标");
    },
  },
  agent_start: {
    type: "agent_start",
    label: "Agent 启动",
    category: "ai",
    destructive: false,
    defaults: {
      goal: "",
      context: null,
      tools: [],
      max_steps: 8,
      allow_destructive: false,
      into: "agent",
      trace_into: "agent_trace",
    },
    fields: [
      {
        key: "goal",
        label: "任务目标",
        kind: "textarea",
        placeholder: "把这三封邮件归类并给出处理建议",
        hint: "支持 $变量；写在循环外面时只渲染一次",
      },
      {
        key: "context",
        label: "已知信息（可选）",
        kind: "textarea",
        placeholder: "$mail_text",
      },
      {
        key: "tools",
        label: "可用工具（每行一个）",
        kind: "lines",
        placeholder: "filesystem.read_file\nbuiltin.ax_query\nbuiltin.click",
        hint: "「服务ID.工具名」或 server.*；内置：http_get / file_read / ax_query / screenshot 只读，click / type_text / key / open_app 需要「允许破坏性操作」",
      },
      {
        key: "max_steps",
        label: "最多几步",
        kind: "number",
        min: 1,
        max: 30,
        hint: "循环体里每圈都会消耗步数，按「一轮工具 + 一次决策」估算",
      },
      {
        key: "allow_destructive",
        label: "允许破坏性操作",
        kind: "bool",
        hint: "默认拒绝写操作类工具",
      },
      {
        key: "into",
        label: "草稿本存入变量",
        kind: "text",
        placeholder: "agent",
        hint: "决策 / 观察节点都读写它，别在循环里改名",
      },
      {
        key: "trace_into",
        label: "轨迹表存入变量",
        kind: "text",
        placeholder: "agent_trace",
        hint: "留空则不记录",
      },
    ],
    summary: (d) => {
      const n = Array.isArray(d.tools) ? d.tools.length : 0;
      return `🧠 启动 · ${n} 个工具 · ≤${String(d.max_steps ?? 8)} 步 → ${String(d.into ?? "agent")}`;
    },
  },
  agent_decide: {
    type: "agent_decide",
    label: "Agent 决策",
    category: "ai",
    destructive: false,
    defaults: { agent: "agent", model: null, temperature: null, into: "agent_decision" },
    fields: [
      {
        key: "agent",
        label: "草稿本变量",
        kind: "text",
        placeholder: "agent",
        hint: "接无限循环时，这里保持不变；由「Agent 观察」把结果写回去",
      },
      { key: "model", label: "模型", kind: "text", placeholder: "留空 = 默认模型" },
      {
        key: "temperature",
        label: "温度（可空）",
        kind: "number",
        min: 0,
        max: 2,
      },
      { key: "into", label: "决策存入变量", kind: "text", placeholder: "agent_decision" },
    ],
    summary: (d) => `🤔 决策 · $${String(d.agent ?? "agent")} → $${String(d.into ?? "")}`,
  },
  agent_route: {
    type: "agent_route",
    label: "Agent 路由",
    category: "control",
    destructive: false,
    defaults: { decision: "agent_decision", done_label: "done" },
    fields: [
      { key: "decision", label: "决策变量", kind: "text", placeholder: "agent_decision" },
      {
        key: "done_label",
        label: "完成时走哪条边",
        kind: "text",
        placeholder: "done",
        hint: "其它工具调用按「服务ID.工具名」匹配出边标签；缺边会报错并列出已有标签",
      },
    ],
    summary: (d) =>
      `🔀 $${String(d.decision ?? "agent_decision")} → ${String(d.done_label ?? "done")}`,
  },
  agent_observe: {
    type: "agent_observe",
    label: "Agent 观察",
    category: "ai",
    destructive: false,
    defaults: {
      agent: "agent",
      decision: "agent_decision",
      observation: "",
      ok: true,
      ms: null,
    },
    fields: [
      { key: "agent", label: "草稿本变量", kind: "text", placeholder: "agent" },
      { key: "decision", label: "决策变量", kind: "text", placeholder: "agent_decision" },
      {
        key: "observation",
        label: "工具结果变量",
        kind: "text",
        placeholder: "tool_result",
        hint: "填工具分支节点写入的变量名（不用写 $）",
      },
      {
        key: "ok",
        label: "这次调用成功",
        kind: "bool",
        hint: "失败时也照样喂给模型，让它换条路；只是轨迹里记为失败",
      },
      {
        key: "ms",
        label: "耗时毫秒（可空）",
        kind: "number",
        min: 0,
        hint: "手填或上游计时节点给值，只用于轨迹统计",
      },
    ],
    summary: (d) =>
      `👀 观察 $${String(d.observation ?? "")} → $${String(d.agent ?? "agent")}`,
  },
  agent_finish: {
    type: "agent_finish",
    label: "Agent 交付",
    category: "ai",
    destructive: false,
    defaults: { decision: "agent_decision", agent: null, json: false, into: "agent_answer" },
    fields: [
      { key: "decision", label: "决策变量", kind: "text", placeholder: "agent_decision" },
      {
        key: "agent",
        label: "草稿本变量（可选）",
        kind: "text",
        placeholder: "agent",
        hint: "填了就把最终答案也写回草稿本的 final 字段",
      },
      {
        key: "json",
        label: "按 JSON 解析",
        kind: "bool",
        hint: "要求模型最后输出的就是 JSON 对象",
      },
      { key: "into", label: "最终答案存入变量", kind: "text", placeholder: "agent_answer" },
    ],
    summary: (d) => `📦 交付 → $${String(d.into ?? "agent_answer")}`,
  },
  agent_handoff: {
    type: "agent_handoff",
    label: "子 Agent",
    category: "ai",
    destructive: true,
    defaults: { flow_id: "", input: "", output: "", into: "sub_result" },
    fields: [
      {
        key: "flow_id",
        label: "调用哪条流程",
        kind: "flow",
        hint: "把一条独立流程当作「专家」：它可以是另一个 Agent，也可以只是几个固定步骤",
      },
      {
        key: "input",
        label: "输入（每行 name=value）",
        kind: "textarea",
        placeholder: "question=$user_question\ncontext=$page_text",
        hint: "整行写一个 $变量 时保留原类型（表格 / 列表）；留空则共享当前全部变量",
      },
      {
        key: "output",
        label: "从哪个变量取结果",
        kind: "text",
        placeholder: "agent_answer",
        hint: "子流程跑完后读这个变量，填错会列出它实际有哪些变量",
      },
      { key: "into", label: "结果存入变量", kind: "text", placeholder: "sub_result" },
    ],
    summary: (d) => {
      const f = String(d.flow_id ?? "").trim();
      return f ? `🧩 ${f} → $${String(d.into ?? "")}` : t("未选择流程");
    },
  },
  agent_memory: {
    type: "agent_memory",
    label: "Agent 记忆",
    category: "data",
    destructive: true,
    defaults: {
      action: "get",
      path: "~/.macrpa/agent-memory.json",
      key: "",
      value: null,
      into: null,
    },
    fields: [
      {
        key: "action",
        label: "动作",
        kind: "select",
        options: [
          { value: "get", label: "读取" },
          { value: "set", label: "写入（覆盖）" },
          { value: "append", label: "追加到列表" },
          { value: "delete", label: "删除" },
        ],
        hint: "跨流程保留偏好、上次结果、已处理的 ID；同一条 JSON 文件可被多条流程共用",
      },
      {
        key: "path",
        label: "记忆文件",
        kind: "text",
        picker: "save",
        placeholder: "~/.macrpa/agent-memory.json",
        hint: "支持 ~；顶层是 JSON 对象，键名自定",
      },
      { key: "key", label: "键名", kind: "text", placeholder: "已处理订单", hint: "支持 $变量" },
      {
        key: "value",
        label: "值（写入 / 追加时用）",
        kind: "textarea",
        placeholder: "$order_id",
        hint: "整行 $变量 保留原类型；像 JSON 就按 JSON 存，否则存文本",
      },
      {
        key: "into",
        label: "读取结果存入变量",
        kind: "text",
        placeholder: "memory_value",
        hint: "读取时留空则用键名当变量名",
      },
    ],
    summary: (d) => {
      const a = String(d.action ?? "get");
      const k = String(d.key ?? "").trim() || "?";
      if (a === "get") return `🧾 记忆读「${k}」→ $${String(d.into ?? k)}`;
      if (a === "delete") return `🧹 记忆删「${k}」`;
      return `${a === "append" ? "＋" : "✎"} 记忆 ${a === "append" ? "追加" : "写入"}「${k}」`;
    },
  },
  vector_store: {
    type: "vector_store",
    label: "向量知识库",
    category: "ai",
    defaults: { mode: "write", kb: "", text: "", into: "kb_hits", top_k: 4 },
    fields: [
      {
        key: "mode",
        label: "模式",
        kind: "select",
        options: [
          { value: "write", label: "写入（文本入库）" },
          { value: "query", label: "检索（按语义找最相关的几条）" },
        ],
        hint: "先把产品手册 / FAQ 分段写入，运行时再用用户的问题检索",
      },
      {
        key: "kb",
        label: "知识库名",
        kind: "text",
        placeholder: "产品手册",
        hint: "同一名字就是同一个库——多个流程可以共用；文件存本机，不进流程文件",
      },
      {
        key: "text",
        label: "文本内容",
        kind: "textarea",
        placeholder: "写入：要入库的一段文字　检索：用户的提问",
        hint: "支持 $变量——检索模式通常填 $user_input 这类运行期变量",
      },
      {
        key: "top_k",
        label: "返回条数",
        kind: "number",
        min: 1,
        max: 20,
        hint: "检索模式返回最相关的几条（默认 4）",
      },
      {
        key: "into",
        label: "结果变量",
        kind: "text",
        placeholder: "kb_hits",
        hint: "检索结果存成 [{text, score}]；在 AI 对话的「附带内容」写 $kb_hits，正文会自动拼进提示词",
      },
    ],
    summary: (d) => {
      const kb = String(d.kb ?? "").trim() || "?";
      if (String(d.mode) === "query") {
        return `🔎 ${kb} ← ${String(d.text ?? "").slice(0, 16) || "?"}`;
      }
      const p = String(d.text ?? "").trim();
      const short = p.length > 16 ? `${p.slice(0, 16)}…` : p;
      return short ? `📚 ${kb} ← ${short}` : t("未填写文本内容");
    },
  },
  vision: {
    type: "vision",
    label: "AI 看图",
    category: "ai",
    destructive: true,
    defaults: {
      prompt: "",
      image: null,
      into: "vision",
      click: false,
      model: null,
      timeout_secs: 60,
    },
    fields: [
      {
        key: "prompt",
        label: "要找什么",
        kind: "textarea",
        placeholder: "找到「提交」按钮",
        hint: "用自然语言描述；返回 {found, x, y, text}，坐标为屏幕点（已按 Retina 折算）",
      },
      {
        key: "image",
        label: "图片路径",
        kind: "text",
        picker: "open",
        placeholder: "留空 = 现截一张全屏",
        hint: "支持 $变量；填了就分析这张图，不再截屏",
      },
      {
        key: "click",
        label: "找到后直接点击",
        kind: "bool",
        hint: "省一个点击节点；算写操作，演练模式下不点",
      },
      {
        key: "into",
        label: "结果存入变量",
        kind: "text",
        hint: "found / x / y / text，x 和 y 是屏幕点（和点击日志一致），如 $vision.x",
      },
      {
        key: "model",
        label: "模型（需支持图片输入）",
        kind: "text",
        placeholder: "留空 = 设置里的默认模型",
        hint: "如 gpt-4o-mini / qwen-vl-max；不支持图片的模型会直接报错",
      },
      {
        key: "timeout_secs",
        label: "超时（秒）",
        kind: "number",
        min: 10,
        hint: "多模态比纯文本慢，默认 60",
      },
    ],
    summary: (d) => {
      const p = String(d.prompt ?? "").trim();
      const short = p.length > 16 ? `${p.slice(0, 16)}…` : p;
      if (!short) return t("未填写要找什么");
      const shot = !String(d.image ?? "").trim();
      const click = d.click ? t(" → 点击") : "";
      return `👁 ${t(shot ? "截屏找「{v}」{click}" : "找「{v}」{click}", { v: short, click })}`;
    },
  },
  // ---- 插件（MCP） ----
  //
  // 一个节点覆盖所有插件：具体调哪个服务的哪个工具由字段决定。
  // 不为每个工具生成一种节点类型 —— 工具列表是运行时才知道的，
  // 装一个新插件就重新生成节点清单，画布上的旧流程会全部对不上。
  mcp_call: {
    type: "mcp_call",
    label: "插件调用",
    category: "ext",
    destructive: true,
    defaults: { server: "", tool: "", args: "{}", into: "result", save_to: null },
    fields: [
      // 不单独选「插件」：插件本身不该出现在节点参数里。
      // 左侧「已安装插件」里每个工具一行，拖出来就自带 server；
      // 手动加的「插件调用」节点，在「工具」里直接选「服务 · 工具」即可。
      {
        key: "tool",
        label: "工具",
        kind: "mcp_tool",
        hint: "已填好时只显示结果；手动加的「插件调用」节点才需要在这里挑一个",
      },
      {
        key: "args",
        label: "参数（JSON 对象）",
        kind: "textarea",
        placeholder: '{"path": "$dir/报告.txt"}',
        hint: "支持 $变量；留空等于 {}。变量值里的引号不会破坏 JSON",
      },
      {
        key: "into",
        label: "结果存入变量",
        kind: "text",
        hint: "结果是 JSON 时可用 $变量.字段 取值",
      },
      {
        key: "save_to",
        label: "结果保存到（可选）",
        kind: "text",
        picker: "save",
        pickerName: "转换结果.md",
        placeholder: "留空 = 只存进变量",
        hint: "把工具返回的文本写到这个文件（markitdown 这类转换工具用）；目录会自动创建",
      },
    ],
    summary: (d) => {
      const server = String(d.server ?? "").trim();
      if (!server) return t("未选择插件");
      return `${server}.${String(d.tool ?? "").trim() || "?"}`;
    },
  },

  // ---- 用户自定义节点 ----
  /**
   * 兜底条目。真正的面板条目是**运行时**注册进来的（`registerCustomSpecs`），
   * 每个自定义节点一条，`type` 就是它的 id、`flowType` 固定 `custom`。
   *
   * 这一条负责的是"清单被删了 / 换了台机器"：旧流程里那个节点还能渲染出来，
   * 并明确显示它引用的是哪个 id，而不是变成一个 `placeholder` 让人无从下手。
   */
  custom: {
    type: "custom",
    label: "自定义节点",
    category: "ext",
    hidden: true,
    defaults: { node: "" },
    fields: [
      {
        key: "node",
        label: "节点 id",
        kind: "text",
        hint: "清单里的 id。到「设置 → 自定义节点」里补定义，或者把这里改成已有的 id",
      },
    ],
    summary: (d) => String(d.node ?? "") || t("未定义"),
  },

  placeholder: {
    type: "placeholder",
    label: "占位",
    category: "ext",
    defaults: { note: "" },
    fields: [{ key: "note", label: "备注", kind: "text" }],
    summary: (d) => String(d.note ?? ""),
  },
};

export const NODE_TYPES = Object.keys(NODE_SPECS);

/**
 * 面板里真正可以添加的节点数（不含 placeholder 兜底项、隐藏的基础项和未实现的节点）。
 * 面板底部那行 "N 个节点" 用它，而不是 NODE_TYPES.length ——
 * 否则用户数来数去对不上，会以为漏了节点。
 */
export function addableCount(): number {
  return Object.values(NODE_SPECS).filter(
    (s) => s.type !== "placeholder" && !s.unimplemented && !s.hidden
  ).length;
}

/** 按分类分组，供左侧面板渲染 */
export function groupedSpecs(): { category: Category; label: string; color: string; items: NodeSpec[] }[] {
  return CATEGORIES.map((c) => ({
    category: c.key,
    label: c.label,
    color: c.color,
    // placeholder 是 specOf() 的兜底，hidden 是被拆成预设的基础项——都不进面板
    items: Object.values(NODE_SPECS).filter(
      (s) => s.category === c.key && s.type !== "placeholder" && !s.hidden
    ),
  })).filter((g) => g.items.length > 0);
}

/**
 * 「常用」页签：一条流程里最高频的十来种节点。
 * 按实际搭建顺序挑的——先定位界面、再填数据、偶尔分支循环。
 * 不是按类型数量平均摊，所以新增节点时这里要人工过一遍。
 */
export const POPULAR_TYPES: string[] = [
  "click",
  "type_text",
  "key",
  "wait_for",
  "read_text",
  "condition",
  "loop",
  "open_app",
  "browser_open",
  "http",
  "ai",
  "set_var",
  "notify",
  "assert",
];

export function specOf(type: string): NodeSpec {
  return NODE_SPECS[type] ?? NODE_SPECS.placeholder;
}

// ---------------------------------------------------------------- 自定义节点

/** 已注册的自定义节点 key（重新注册时先清掉，否则删掉的节点会留在面板里） */
const CUSTOM_KEYS = new Set<string>();

/** 字段类型不认识时退回 text：清单是用户手写的，别让一个拼错的 kind 让整份清单不可用 */
function emptyOfKind(kind: string | undefined): unknown {
  if (kind === "bool") return false;
  if (kind === "number") return 0;
  if (kind === "lines") return [];
  return "";
}

/**
 * 把清单注册成面板条目。
 *
 * 复用「预设节点」那套：`type` 用 id（面板点它时把这个 id 传出去）、
 * `flowType: "custom"`（写进流程文件的真实类型）、`defaults.node = id`
 * （属性面板按它找回这条清单）。于是画布、属性面板、卡片摘要
 * 全都不需要为自定义节点写第二套逻辑。
 */
export function registerCustomSpecs(list: CustomNodeDef[]): void {
  for (const key of CUSTOM_KEYS) delete NODE_SPECS[key];
  CUSTOM_KEYS.clear();

  for (const def of list) {
    if (!def?.id || !def.label) continue;
    // 和内置节点撞名时不覆盖：内置节点有引擎分支和文档，被顶掉会很难查
    if (NODE_SPECS[def.id] && !CUSTOM_KEYS.has(def.id)) {
      console.warn(`[macrpa] 自定义节点 id「${def.id}」和内置节点重名，已忽略`);
      continue;
    }
    const defaults: Record<string, unknown> = { node: def.id };
    for (const f of def.fields ?? []) {
      defaults[f.key] = f.default ?? emptyOfKind(f.kind);
    }
    const cat = (def.category ?? "ext") as Category;
    NODE_SPECS[def.id] = {
      type: def.id,
      flowType: "custom",
      label: def.label,
      category: CATEGORIES.some((c) => c.key === cat) ? cat : "ext",
      // 与 Rust `CustomNode::is_destructive()` 一一对应：清单里勾了算写；
      // 没勾但跑命令 / 发非 GET 请求也算——用户很容易忘记勾那个开关，
      // 而徽标缺失的代价是"面板说只读，助手却按写操作要求审批"
      destructive:
        def.destructive === true ||
        def.exec?.kind === "shell" ||
        (def.exec?.kind === "http" &&
          String(def.exec.method ?? "GET").trim().toUpperCase() !== "GET"),
      defaults,
      fields: (def.fields ?? []).map((f) => ({
        key: f.key,
        label: f.label,
        kind: (["text", "textarea", "number", "bool", "select", "lines"].includes(
          f.kind ?? "text"
        )
          ? f.kind ?? "text"
          : "text") as FieldKind,
        options: f.options?.map((o) => ({ value: o, label: o })),
        hint: f.hint,
        picker: f.picker,
      })),
      note: def.description?.trim() ? def.description : undefined,
      // 卡片上一行摘要：先看必填字段（那才是"这个节点在干什么"），
      // 再看其它填了的字段，都没有就退回清单里的说明。
      // 顺序反过来的话，一个"存到变量"字段就会把摘要占掉，卡片上全是变量名。
      summary: (d) => {
        const fields = def.fields ?? [];
        const filled = (f: { key: string }) => String(d[f.key] ?? "").trim();
        for (const f of fields) {
          if (f.required && filled(f)) return filled(f);
        }
        for (const f of fields) {
          if (filled(f)) return filled(f);
        }
        return def.description ?? "";
      },
    };
    CUSTOM_KEYS.add(def.id);
  }
}

/**
 * 按「流程里的真实节点」解析 spec：预设节点（free_api_hash 之类）序列化后
 * type 变成了 flowType（free_api），判别字段（api / action）写进了节点本身。
 * 这里反过来——根据 type + 判别字段找到对应的预设 spec，让属性面板显示
 * 「锁死字段 + 正确标签」而不是基础项的大而全表单。
 * 找不到匹配预设（如用户手改过 api 或旧流程）就退回基础 spec。
 */
export function specOfFlowNode(node: { type: string } & Record<string, unknown>): NodeSpec {
  const base = specOf(node.type);
  const disc = discriminatorOf(node.type);
  if (!disc) return base;
  const val = node[disc.field];
  if (val === undefined || val === null || val === "") return base;
  const hit = Object.values(NODE_SPECS).find(
    (s) => s.flowType === node.type && s.defaults[disc.field] === val
  );
  return hit ?? base;
}

/** 哪些基础类型用哪个字段做预设判别（api / action / op） */
function discriminatorOf(type: string): { field: string } | null {
  if (type === "free_api") return { field: "api" };
  if (type === "mac_util") return { field: "action" };
  if (type === "power") return { field: "action" };
  // 表格变换的六个预设靠 op 区分：属性面板据此只显示该动作要填的字段
  if (type === "table_transform") return { field: "op" };
  // 百度翻译两档（通用 / 大模型）序列化后都是 baidu_translate，靠 mode 区分。
  // 少了这一行，大模型节点会套用通用档的面板——标题错、翻译指令字段也不显示
  if (type === "baidu_translate") return { field: "mode" };
  // 自定义节点：所有条目序列化后 type 都是 custom，靠 node 找回是哪一条
  if (type === "custom") return { field: "node" };
  return null;
}

/**
 * 这个**具体节点**（而不是这个节点类型）是否算写操作。
 *
 * 与 Rust 侧 `NodeKind::is_destructive()` 一一对应——两边不一致的后果是：
 * 属性面板打着「写操作」的徽标、运行时却从不要求审批，用户会以为审批坏了。
 * 目前只有四处按字段细化：
 * - `window`：只有「关闭」动的是外部状态，激活 / 移动 / 读信息都不算
 * - `vision`：只有 `click` 为真才点下去；只看不点没有副作用
 * - `find_image`：同上，只定位不点不算写
 * - `browser_cookie`：导出只是读，写入 / 清除才动外部状态
 * - 自定义节点：在 `registerCustomSpecs` 注册时按清单判定（对齐 Rust 的
 *   `CustomNode::is_destructive()`：shell / 非 GET 默认算写），这里只看结果
 *
 * 面板列表（NodePalette）仍然按类型给「写」标记——那里还没有具体字段，
 * 提示的是"这类节点可能改东西"。
 */
export function isDestructive(spec: NodeSpec, data: Record<string, unknown>): boolean {
  if (!spec.destructive) return false;
  if (spec.type === "window") {
    const a = String(data.action ?? "").trim().toLowerCase();
    return a === "close" || a === "关闭";
  }
  if (spec.type === "vision") return data.click === true;
  // Agent 记忆：读取不动文件，写入 / 追加 / 删除才改本机状态
  if (spec.type === "agent_memory") {
    return String(data.action ?? "get").trim().toLowerCase() !== "get";
  }
  // 找图：只看不点没有副作用（和 vision 同理）
  if (spec.type === "find_image") return data.click === true;
  // Cookie：只有写入 / 清除算写操作，导出只是读
  if (spec.type === "browser_cookie") {
    return String(data.op ?? "get").trim().toLowerCase() !== "get";
  }
  return true;
}

/** 创建一个带默认值的节点 */
export function makeNode(type: string, id: string, position: { x: number; y: number }): FlowNode {
  const spec = specOf(type);
  // 预设节点：序列化的 type 用 flowType（free_api / mac_util），
  // 判别字段（api / action）已经写在 defaults 里了
  const flowType = spec.flowType ?? type;
  return {
    id,
    label: spec.label,
    type: flowType,
    position: [position.x, position.y],
    retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
    on_error: "abort",
    ...structuredClone(spec.defaults),
  };
}

// ---------------------------------------------------------------- 工具

function str(obj: Record<string, unknown>, key: string, sub: string): string {
  const v = obj[key];
  if (v && typeof v === "object" && sub in (v as Record<string, unknown>)) {
    return String((v as Record<string, unknown>)[sub] ?? "");
  }
  return "";
}

function labelOf(options: { value: string; label: string }[], v: unknown): string {
  return options.find((o) => o.value === v)?.label ?? String(v ?? "");
}

/** 屏幕点 → "（x, y）"，坐标只留整数，日志和卡片上都不需要小数 */
function formatPoint(p: unknown): string {
  if (!p || typeof p !== "object") return "";
  const { x, y } = p as { x?: unknown; y?: unknown };
  if (typeof x !== "number" || typeof y !== "number") return "";
  return `(${Math.round(x)}, ${Math.round(y)})`;
}

function valuePreview(v: unknown): string {
  if (!v || typeof v !== "object") return "?";
  const o = v as { type?: string; value?: unknown };
  if (o.type === "null") return "空";
  return String(o.value ?? "");
}
