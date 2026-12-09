// 浏览器端 Mock 后端。
//
// 用途：不启动 Tauri（不编译 Rust）也能打开界面、拖拽画布、编辑属性、
// 保存流程、跑一遍「演练」。所有数据存在 localStorage，刷新不丢。
//
// 设计约束：Mock 的返回结构必须与 Rust 端 serde 输出**完全一致**，
// 否则前端会在两套环境下表现不同，掩盖真实 bug。

import type {
  AiSettingsView,
  AppInfo,
  BarkView,
  BaiduSettingsView,
  CustomNodeDef,
  CustomNodesView,
  ElementSnapshot,
  EmailAccountInput,
  EmailAccountView,
  EndpointView,
  EmailPreset,
  EmailServerView,
  EmailTestResult,
  EmailView,
  DraftStep,
  Flow,
  FlowSummary,
  FlowTree,
  FlowTreeNode,
  HotkeyBindingInfo,
  HotkeyFireInfo,
  HotkeyServiceInfo,
  LogEntry,
  LoginItemStatus,
  NetworkView,
  TemplateMeta,
  MailSecurity,
  McpCatalogEntry,
  McpCatalogInput,
  McpMarket,
  McpOption,
  McpServer,
  McpTool,
  McpTransport,
  PickResult,
  RunReport,
  SnapshotMeta,
  Trigger,
  WebhookKind,
  WebhookView,
} from "./types";

const LS_KEY = "macrpa.mock.flows.v5";

/** 浏览器预览用的"已安装 App"：真实扫描只在桌面端有，这里给一份像样的样本。 */
const MOCK_INSTALLED_APPS = [
  { name: "Finder", bundle_id: "com.apple.finder", path: "/System/Library/CoreServices/Finder.app" },
  { name: "Safari", bundle_id: "com.apple.Safari", path: "/Applications/Safari.app", version: "17.0" },
  { name: "Google Chrome", bundle_id: "com.google.Chrome", path: "/Applications/Google Chrome.app", version: "128.0" },
  { name: "终端", bundle_id: "com.apple.Terminal", path: "/System/Applications/Utilities/Terminal.app", version: "2.14" },
  { name: "备忘录", bundle_id: "com.apple.Notes", path: "/System/Applications/Notes.app", version: "4.11" },
  { name: "计算器", bundle_id: "com.apple.calculator", path: "/System/Applications/Calculator.app", version: "10.16" },
  { name: "邮件", bundle_id: "com.apple.mail", path: "/System/Applications/Mail.app", version: "16.0" },
  { name: "微信", bundle_id: "com.tencent.xinWeChat", path: "/Applications/WeChat.app", version: "4.0.6" },
  { name: "企业微信", bundle_id: "com.tencent.WeWorkMac", path: "/Applications/WeCom.app", version: "4.1.20" },
  { name: "Microsoft Excel", bundle_id: "com.microsoft.Excel", path: "/Applications/Microsoft Excel.app", version: "16.88" },
  { name: "Visual Studio Code", bundle_id: "com.microsoft.VSCode", path: "/Applications/Visual Studio Code.app", version: "1.93" },
  { name: "Figma", bundle_id: "com.figma.Desktop", path: "/Applications/Figma.app", version: "124.0" },
];
const LS_RUNS = "macrpa.mock.runs.v1";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

// ---------------------------------------------------------------- 种子流程

function seedFlows(): Flow[] {
  return [
    {
      id: "demo-hello",
      name: "示例：第一条流程",
      version: 1,
      description: "演示变量与通知节点。不需要辅助功能权限即可运行。",
      variables: [],
      entry: "set_var",
      triggers: [{ type: "schedule", cron: "0 9 * * 1-5" }],
      nodes: [
        {
          id: "set_var",
          label: "设置变量",
          type: "set_var",
          name: "who",
          value: "MacRPA",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [80, 60],
        },
        {
          id: "notify",
          label: "发送通知",
          type: "notify",
          title: "MacRPA 已就绪",
          body: "$who 的第一个流程跑通了",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [364, 60],
        },
      ],
      edges: [{ from: "set_var", to: "notify" }],
    },
    {
      id: "demo-condition",
      name: "示例：条件分支",
      version: 1,
      description: "演示条件节点如何按 true/false 边分流。",
      variables: [],
      entry: "init",
      triggers: [{ type: "manual" }],
      nodes: [
        {
          id: "init",
          label: "初始化计数",
          type: "set_var",
          name: "count",
          value: 3,
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [80, 60],
        },
        {
          id: "check",
          label: "count > 2 ?",
          type: "condition",
          left: "$count",
          op: "gt",
          right: "2",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [364, 70],
        },
        {
          id: "yes",
          label: "走 true 分支",
          type: "notify",
          title: "分支命中",
          body: "count 大于 2",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [648, 70],
        },
        {
          id: "no",
          label: "走 false 分支",
          type: "notify",
          title: "分支未命中",
          body: "count 不大于 2",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [648, 226],
        },
      ],
      edges: [
        { from: "init", to: "check" },
        { from: "check", to: "yes", label: "true" },
        { from: "check", to: "no", label: "false" },
      ],
    },
    {
      id: "demo-table",
      name: "示例：读表格 → 逐行填单",
      version: 1,
      description:
        "国内最常见的场景：把 Excel 的每一行填进网页/客户端表单。读表走内置的 Excel 插件（先在插件市场装上），把文件路径和目标元素改掉就能用。",
      variables: [],
      entry: "read",
      triggers: [
        { type: "schedule", cron: "30 8 * * *" },
        { type: "file_watch", path: "/Users/me/data/客户名单.xlsx" },
      ],
      nodes: [
        {
          id: "read",
          label: "读取客户名单",
          type: "mcp_call",
          server: "office-excel",
          tool: "excel_read",
          args: '{"path": "/Users/me/data/客户名单.xlsx", "sheet": "客户"}',
          into: "sheet",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [80, 70],
        },
        {
          id: "loop",
          label: "遍历表格行",
          type: "loop",
          count: null,
          over: "sheet.records",
          body_entry: "click_row",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [364, 70],
        },
        {
          id: "click_row",
          label: "点击「新增」",
          type: "click",
          target: {
            description: "新增按钮",
            app: { name: "Safari", pid: null },
            selector: { candidates: [], min_score: 0.75, min_margin: 0.15 },
          },
          button: "left",
          count: 1,
          retry: { max_attempts: 2, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [648, 70],
        },
        {
          id: "type_name",
          label: "填入姓名",
          type: "type_text",
          target: {
            description: "姓名输入框",
            app: { name: "Safari", pid: null },
            selector: { candidates: [], min_score: 0.75, min_margin: 0.15 },
          },
          text: "$row.姓名",
          clear_first: true,
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [932, 70],
        },
        {
          id: "done",
          label: "通知完成",
          type: "notify",
          title: "批量录入完成",
          body: "共处理 $__loop_iterations 行",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [648, 226],
        },
      ],
      edges: [
        { from: "read", to: "loop" },
        { from: "loop", to: "click_row", label: "body" },
        { from: "click_row", to: "type_name" },
        { from: "loop", to: "done" },
      ],
    },
    {
      id: "demo-app-http",
      name: "示例：打开 App → 取接口数据 → 提醒",
      version: 1,
      description:
        "「打开 App」+「HTTP 请求」的最小组合。接口返回存进 $resp，后面可以继续读表格/填表。",
      variables: [],
      entry: "open",
      triggers: [{ type: "manual" }],
      nodes: [
        {
          id: "open",
          label: "打开备忘录",
          type: "open_app",
          bundle_id: "com.apple.Notes",
          path: null,
          wait_ms: 8000,
          into: "app_pid",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [80, 60],
        },
        {
          id: "fetch",
          label: "拉取待办",
          type: "http",
          method: "GET",
          url: "https://api.example.com/todos?limit=10",
          body: null,
          headers: ["Accept: application/json"],
          into: "resp",
          retry: { max_attempts: 2, delay_ms: 800, backoff: "linear" },
          on_error: "abort",
          position: [364, 60],
        },
        {
          id: "notify",
          label: "提醒一下",
          type: "notify",
          title: "待办已拉取",
          body: "pid=$app_pid，响应长度见日志",
          retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
          on_error: "abort",
          position: [648, 60],
        },
      ],
      edges: [
        { from: "open", to: "fetch" },
        { from: "fetch", to: "notify" },
      ],
    },
  ];
}

// ---------------------------------------------------------------- 存储

function loadFlows(): Flow[] {
  try {
    const raw = localStorage.getItem(LS_KEY);
    if (!raw) {
      const seeded = seedFlows();
      localStorage.setItem(LS_KEY, JSON.stringify(seeded));
      return seeded;
    }
    const parsed = JSON.parse(raw) as Flow[];
    return Array.isArray(parsed) ? parsed : seedFlows();
  } catch {
    return seedFlows();
  }
}

function storeFlows(flows: Flow[]) {
  try {
    localStorage.setItem(LS_KEY, JSON.stringify(flows));
  } catch {
    /* 忽略配额错误 */
  }
}

function loadRuns(): RunReport[] {
  try {
    const raw = localStorage.getItem(LS_RUNS);
    return raw ? (JSON.parse(raw) as RunReport[]) : [];
  } catch {
    return [];
  }
}

function storeRuns(runs: RunReport[]) {
  try {
    localStorage.setItem(LS_RUNS, JSON.stringify(runs.slice(0, 100)));
  } catch {
    /* 忽略 */
  }
}

// ---- 工作目录（浏览器模拟） ----
//
// 真机上目录结构来自磁盘；浏览器里没有文件系统，就用一份 folders + place
// 的映射模拟同样的形状。返回结构必须和 Rust 完全一致，否则界面在两种环境下
// 会长得不一样。

interface MockTree {
  /** 所有文件夹的相对路径，含中间层 */
  folders: string[];
  /** 流程 id → 所在文件夹（"" = 根） */
  place: Record<string, string>;
  root: string;
}

const LS_TREE = "macrpa.mock.tree.v1";
const MOCK_ROOT = "~/Documents/MacRPA 流程";

function loadTree(): MockTree {
  try {
    const raw = localStorage.getItem(LS_TREE);
    if (raw) return JSON.parse(raw) as MockTree;
  } catch {
    /* 坏数据就重建 */
  }
  return { folders: [], place: {}, root: MOCK_ROOT };
}

function storeTree(t: MockTree) {
  try {
    localStorage.setItem(LS_TREE, JSON.stringify(t));
  } catch {
    /* 忽略 */
  }
}

function treeOf(t: MockTree): FlowTree {
  const flows = loadFlows();

  const node = (rel: string): FlowTreeNode[] => {
    const dirs = t.folders
      .filter((f) => parentOf(f) === rel)
      .sort((a, b) => a.localeCompare(b))
      .map<FlowTreeNode>((f) => ({
        name: leafOf(f),
        rel: f,
        kind: "dir",
        id: null,
        node_count: 0,
        trigger: "",
        error: null,
        children: node(f),
      }));

    const files = flows
      .filter((f) => (t.place[f.id] ?? "") === rel)
      .sort((a, b) => a.name.localeCompare(b.name))
      .map<FlowTreeNode>((f) => ({
        name: f.name,
        rel: rel ? `${rel}/${f.name}.json` : `${f.name}.json`,
        kind: "flow",
        id: f.id,
        node_count: f.nodes.length,
        trigger: f.triggers.length ? triggerSummary(f.triggers[0]) : "手动",
        error: null,
        children: [],
      }));

    return [...dirs, ...files];
  };

  return { root: t.root, count: flows.length, nodes: node("") };
}

function parentOf(rel: string): string {  const i = rel.lastIndexOf("/");
  return i < 0 ? "" : rel.slice(0, i);
}

function leafOf(rel: string): string {
  const i = rel.lastIndexOf("/");
  return i < 0 ? rel : rel.slice(i + 1);
}


// ---- AI 设置（浏览器模拟） ----

interface MockAi {
  base_url: string | null;
  model: string | null;
  api_key: string | null;
  timeout_secs: number | null;
  image?: MockEndpoint;
  video?: MockEndpoint;
  embed?: MockEndpoint;
  ocr?: MockEndpoint;
  /** 小助手可切换的模型（结构与后端 ModelPreset 对齐；key 明文只存在浏览器里） */
  assistant_models?: { id: string; name: string; base_url: string | null; model: string; api_key: string | null }[];
}

const LS_AI = "macrpa.mock.ai.v1";
const AI_DEFAULTS = {
  base_url: "https://api.openai.com/v1",
  model: "gpt-4o-mini",
  timeout_secs: 120,
};

function loadAi(): MockAi {
  try {
    const raw = localStorage.getItem(LS_AI);
    return raw
      ? (JSON.parse(raw) as MockAi)
      : { base_url: null, model: null, api_key: null, timeout_secs: null };
  } catch {
    return { base_url: null, model: null, api_key: null, timeout_secs: null };
  }
}

/** 和后端一样：只回掩码，不回明文 Key */
function mockAiView(): AiSettingsView {
  const s = loadAi();
  const key = s.api_key?.trim() || "";
  const hint =
    key.length > 8 ? `${key.slice(0, 3)}…${key.slice(-4)}` : key ? "…" : "";
  const epView = (ep?: MockEndpoint): EndpointView => {
    const own = ep?.api_key?.trim() || "";
    const inherit = !own && !ep?.base_url?.trim() && !ep?.model?.trim();
    const ohint =
      own.length > 8 ? `${own.slice(0, 3)}…${own.slice(-4)}` : own ? "…" : "";
    return {
      base_url: ep?.base_url ?? "",
      model: ep?.model ?? "",
      own_key: Boolean(own),
      key_hint: ohint,
      effective_base_url: ep?.base_url?.trim() || AI_DEFAULTS.base_url,
      effective_model: ep?.model?.trim() || AI_DEFAULTS.model,
      has_key: Boolean(own) || Boolean(key),
      inherit,
    };
  };
  return {
    base_url: s.base_url?.trim() || AI_DEFAULTS.base_url,
    model: s.model?.trim() || AI_DEFAULTS.model,
    timeout_secs: s.timeout_secs || AI_DEFAULTS.timeout_secs,
    has_key: Boolean(key),
    key_hint: hint,
    from_env: false,
    heal_with_ai: false,
    image: epView(s.image),
    video: epView(s.video),
    embed: epView(s.embed),
    ocr: epView(s.ocr),
    assistant_models: (s.assistant_models ?? []).map((p) => {
      const k = p.api_key?.trim() || "";
      return {
        id: p.id,
        name: p.name?.trim() || p.model,
        base_url: p.base_url ?? "",
        model: p.model,
        has_key: Boolean(k),
        key_hint: k.length > 8 ? `${k.slice(0, 3)}…${k.slice(-4)}` : k ? "…" : "",
      };
    }),
    defaults: { ...AI_DEFAULTS },
  };
}

// ---- 百度翻译凭证（浏览器模拟） ----

interface MockBaidu {
  appid: string | null;
  secret: string | null;
  api_key: string | null;
}

const LS_BAIDU = "macrpa.mock.baidu.v1";

function loadBaidu(): MockBaidu {
  try {
    const raw = localStorage.getItem(LS_BAIDU);
    return raw
      ? (JSON.parse(raw) as MockBaidu)
      : { appid: null, secret: null, api_key: null };
  } catch {
    return { appid: null, secret: null, api_key: null };
  }
}

/** 与后端一致：密钥只回掩码；`ready` 要求 APPID + 至少一个凭证 */
function mockBaiduView(): BaiduSettingsView {
  const s = loadBaidu();
  const hint = (v: string | null | undefined) => {
    const k = v?.trim() || "";
    return k.length > 8 ? `${k.slice(0, 3)}…${k.slice(-4)}` : k ? "…" : "";
  };
  const appid = s.appid?.trim() || "";
  const secret = s.secret?.trim() || "";
  const key = s.api_key?.trim() || "";
  return {
    appid,
    has_secret: Boolean(secret),
    secret_hint: hint(secret),
    has_api_key: Boolean(key),
    api_key_hint: hint(key),
    ready: Boolean(appid) && Boolean(secret || key),
  };
}

/** mock 里的一档模型端点（浏览器预览用，结构与后端 ModelEndpoint 对齐） */
interface MockEndpoint {
  base_url?: string | null;
  model?: string | null;
  api_key?: string | null;
}

/** 三态语义与后端一致：字段缺省 = 不变，"" = 清除，"x" = 覆盖 */
function applyEp(cur: MockEndpoint | undefined, patch: unknown): MockEndpoint {
  const p = (patch ?? {}) as { base_url?: string | null; model?: string | null; api_key?: string | null };
  const one = (oldVal: string | null | undefined, v: string | null | undefined): string | null => {
    if (v === undefined || v === null) return oldVal ?? null;
    const t = String(v).trim();
    return t === "" ? null : t;
  };
  return {
    base_url: one(cur?.base_url, p.base_url),
    model: one(cur?.model, p.model),
    api_key: one(cur?.api_key, p.api_key),
  };
}

// ---- 快照（浏览器模拟） ----
//
// 存的是 `{ meta, flow }` 成对数据：恢复时要整份覆盖，
// 只留 meta 就没法恢复了。上限 50 份，和后端 KEEP 保持一致。

interface MockSnap {
  meta: SnapshotMeta;
  flow: Flow;
}

const LS_SNAPS = "macrpa.mock.snapshots.v1";
const MOCK_KEEP = 50;

// ---- 全局环境变量（预览模式） ----
const LS_GLOBALS = "macrpa.mock.globals.v1";

function loadGlobals(): Record<string, string> {
  try {
    const raw = localStorage.getItem(LS_GLOBALS);
    const parsed = raw ? (JSON.parse(raw) as unknown) : {};
    return parsed && typeof parsed === "object" ? (parsed as Record<string, string>) : {};
  } catch {
    return {};
  }
}

/** 与后端 `globals::sanitize` 对齐：空名丢弃、非法名/重名报错 */
function saveGlobals(input: Record<string, string>): Record<string, string> {
  const clean: Record<string, string> = {};
  for (const [rawName, value] of Object.entries(input ?? {})) {
    const name = String(rawName).trim();
    if (!name) continue;
    if (!/^[\p{L}\p{N}_]+$/u.test(name) || /^\p{N}/u.test(name)) {
      throw new Error(`变量名「${name}」只能用字母、数字、下划线（中文也可以）`);
    }
    if (name in clean) throw new Error(`变量名「${name}」重复了`);
    clean[name] = String(value ?? "");
  }
  localStorage.setItem(LS_GLOBALS, JSON.stringify(clean));
  return clean;
}

function loadSnapshots(): Record<string, MockSnap[]> {
  try {
    const raw = localStorage.getItem(LS_SNAPS);
    const parsed = raw ? (JSON.parse(raw) as Record<string, MockSnap[]>) : {};
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

function storeSnapshots(all: Record<string, MockSnap[]>) {
  try {
    localStorage.setItem(LS_SNAPS, JSON.stringify(all));
  } catch {
    /* 忽略配额错误 */
  }
}

/** 与后端 `snapshots::create` 对齐：新的在前、超量删最旧、摘要只说数量变化 */
function mockSnapshot(flowId: string, flow: Flow, reason: string | null): SnapshotMeta {
  const all = loadSnapshots();
  const list = all[flowId] ?? [];

  const now = new Date();
  const p = (n: number, w = 2) => String(n).padStart(w, "0");
  const id = `${now.getFullYear()}${p(now.getMonth() + 1)}${p(now.getDate())}-${p(
    now.getHours()
  )}${p(now.getMinutes())}${p(now.getSeconds())}-${p(now.getMilliseconds(), 3)}`;
  const at = `${now.getFullYear()}-${p(now.getMonth() + 1)}-${p(now.getDate())} ${p(
    now.getHours()
  )}:${p(now.getMinutes())}:${p(now.getSeconds())}`;

  const prev = list[0]?.flow;
  let summary = "初始快照";
  if (prev) {
    const parts: string[] = [];
    if (prev.name !== flow.name) parts.push(`改名「${prev.name}」→「${flow.name}」`);
    const dn = flow.nodes.length - prev.nodes.length;
    if (dn > 0) parts.push(`新增 ${dn} 个节点`);
    if (dn < 0) parts.push(`删除 ${-dn} 个节点`);
    const de = flow.edges.length - prev.edges.length;
    if (de > 0) parts.push(`新增 ${de} 条连线`);
    if (de < 0) parts.push(`删除 ${-de} 条连线`);
    if (!parts.length) {
      summary =
        JSON.stringify(prev) === JSON.stringify(flow) ? "内容无变化" : "修改了节点配置";
    } else {
      summary = parts.join("、");
    }
  }

  const meta: SnapshotMeta = {
    id,
    at,
    node_count: flow.nodes.length,
    edge_count: flow.edges.length,
    summary,
    reason,
    bytes: JSON.stringify(flow).length,
  };

  all[flowId] = [{ meta, flow: JSON.parse(JSON.stringify(flow)) as Flow }, ...list].slice(
    0,
    MOCK_KEEP
  );
  storeSnapshots(all);
  return meta;
}

// ---------------------------------------------------------------- 假数据

const FAKE_APPS: AppInfo[] = [
  { pid: 1001, name: "Safari", bundle_id: "com.apple.Safari", is_frontmost: true },
  { pid: 1002, name: "Finder", bundle_id: "com.apple.finder", is_frontmost: false },
  { pid: 1003, name: "Notes", bundle_id: "com.apple.Notes", is_frontmost: false },
  { pid: 1004, name: "Excel", bundle_id: "com.microsoft.Excel", is_frontmost: false },
];

function fakeSnapshot(): ElementSnapshot {
  return {
    handle: 42,
    role: "AXButton",
    subrole: "AXCloseButton",
    title: "保存",
    description: null,
    identifier: "save-button",
    value: null,
    enabled: true,
    position: { x: 640, y: 320 },
    size: { width: 88, height: 32 },
    actions: ["AXPress"],
    path: [
      { role: "AXApplication", index: 0 },
      { role: "AXWindow", index: 0 },
      { role: "AXButton", index: 3 },
    ],
    children: [],
  };
}

function fakePick(): PickResult {
  const el = fakeSnapshot();
  return {
    element: el,
    window_rect: { origin: { x: 100, y: 100 }, size: { width: 1280, height: 800 } },
    pid: 1001,
    candidates: [
      {
        kind: "identifier",
        role: "AXButton",
        subrole: "AXCloseButton",
        title: "保存",
        description: null,
        identifier: "save-button",
        path: [],
        geometry: null,
        weight: 0.95,
      },
      {
        kind: "role_and_title",
        role: "AXButton",
        subrole: null,
        title: "保存",
        description: null,
        identifier: null,
        path: [],
        geometry: null,
        weight: 0.8,
      },
      {
        kind: "structural_path",
        role: "AXButton",
        subrole: null,
        title: null,
        description: null,
        identifier: null,
        path: el.path,
        geometry: null,
        weight: 0.45,
      },
    ],
    hits: [1, 2, 5],
  };
}

// ---------------------------------------------------------------- 演练执行

const OP_TEXT: Record<string, string> = {
  eq: "等于",
  ne: "不等于",
  gt: "大于",
  ge: "大于等于",
  lt: "小于",
  le: "小于等于",
  contains: "包含",
  starts_with: "以…开头",
  is_empty: "为空",
  is_not_empty: "非空",
};

/** 极简表达式求值：支持 $var、数字、字符串字面量。 */
function evalOperand(raw: unknown, vars: Record<string, unknown>): string {
  const s = String(raw ?? "");
  if (s.startsWith("$")) {
    const name = s.slice(1).split(".")[0];
    return String(vars[name] ?? "");
  }
  return s;
}

function compare(left: string, op: string, right: string): boolean {
  const ln = Number(left);
  const rn = Number(right);
  const numeric = Number.isFinite(ln) && Number.isFinite(rn) && left !== "" && right !== "";
  switch (op) {
    case "eq":
      return numeric ? ln === rn : left === right;
    case "ne":
      return numeric ? ln !== rn : left !== right;
    case "gt":
      return numeric ? ln > rn : left > right;
    case "ge":
      return numeric ? ln >= rn : left >= right;
    case "lt":
      return numeric ? ln < rn : left < right;
    case "le":
      return numeric ? ln <= rn : left <= right;
    case "contains":
      return left.includes(right);
    case "starts_with":
      return left.startsWith(right);
    case "is_empty":
      return left === "";
    case "is_not_empty":
      return left !== "";
    default:
      return false;
  }
}

function describeNode(n: Record<string, unknown>): string {
  const t = String(n.type ?? "");
  switch (t) {
    case "click":
      return `点击「${(n.target as { description?: string })?.description || "未设置目标"}」`;
    case "type_text":
      return `输入「${String(n.text ?? "")}」`;
    case "read_text":
      return `读取到 $${String(n.into ?? "")}`;
    case "notify":
      return `通知：${String(n.title ?? "")}`;
    case "bark":
      return `Bark 推送：${String(n.body ?? "").slice(0, 20) || "…"}`;
    case "database": {
      const a = String(n.action ?? "query");
      const sql = String(n.sql ?? "").replace(/\s+/g, " ").slice(0, 20);
      return a === "query" ? `查询 ${sql || "…"}` : `执行 ${sql || "…"}`;
    }
    case "set_var":
      return `$${String(n.name ?? "")} = ${JSON.stringify(n.value ?? "")}`;
    case "condition":
      return `判断 ${String(n.left)} ${OP_TEXT[String(n.op)] ?? n.op} ${String(n.right)}`;
    case "loop":
      return n.over ? `遍历 ${String(n.over)}` : `循环 ${String(n.count ?? 1)} 次`;
    case "key":
      return `发送按键 ${String(n.combo ?? "")}${Number(n.count ?? 1) > 1 ? ` ×${n.count}` : ""}`;
    case "shell":
      return `执行 ${String(n.program ?? "")}`;
    case "open_app":
      return `打开 ${String(n.bundle_id || "未选择应用")}`;
    case "http":
      return `${String(n.method ?? "GET")} ${String(n.url || "未填 URL")}`;
    case "wait_for":
      return `等待元素出现（上限 ${String(n.timeout_ms ?? 0)}ms）`;
    case "human":
      return "暂停，等待人工确认";
    case "ai": {
      const p = String(n.prompt ?? "").trim();
      const short = p.length > 18 ? `${p.slice(0, 18)}…` : p || "未填写提示词";
      return `AI：${short} → $${String(n.into ?? "")}`;
    }
    case "ocr":
      return `识别 ${String(n.path || "未指定图片")} → $${String(n.into ?? "")}`;
    case "ai_image": {
      const p = String(n.prompt ?? "").trim();
      const short = p.length > 16 ? `${p.slice(0, 16)}…` : p || "未填写描述";
      return `生图：${short} → ${String(n.into ?? "")}`;
    }
    case "ai_video": {
      const p = String(n.prompt ?? "").trim();
      const short = p.length > 16 ? `${p.slice(0, 16)}…` : p || "未填写描述";
      return `生视频：${short} → ${String(n.into ?? "")}`;
    }
    case "browser_open": {
      // Safari 走 safaridriver：没有无头模式，"端口"的含义也变了
      const name = String(n.browser ?? "").trim().toLowerCase();
      if (name === "safari" || name.includes("safari.app")) {
        const p = String(n.port ?? "0");
        return `打开 Safari（safaridriver 端口 ${p === "0" ? "自动" : p}）`;
      }
      return `打开浏览器（端口 ${String(n.port ?? 9222)}${n.headless ? "，无头" : ""}）`;
    }
    case "clipboard": {
      const a = String(n.action ?? "get");
      if (a === "set") {
        const t = String(n.text ?? "");
        return `写入剪贴板 ${t.length > 10 ? t.slice(0, 10) + "…" : t || "…"}`;
      }
      return a === "clear" ? "清空剪贴板" : `读取剪贴板 → $${String(n.into ?? "")}`;
    }
    case "sys_control": {
      const a = String(n.action ?? "");
      const names: Record<string, string> = {
        volume_get: "读取音量",
        volume_set: `设音量 ${String(n.value ?? "")}`,
        mute_on: "静音",
        mute_off: "取消静音",
        brightness_up: "亮度 +1 格",
        brightness_down: "亮度 −1 格",
        lock: "锁屏",
        dark_on: "切换到深色外观",
        dark_off: "切换到浅色外观",
      };
      return names[a] ?? a;
    }
    case "file_diff": {
      const a = String(n.action ?? "snapshot");
      const short = String(n.dir ?? "").replace(/^~/, "");
      return a === "compare"
        ? `比较 ${short || "…"} vs $${String(n.baseline ?? "")}`
        : `记录 ${short || "…"} 的快照 → $${String(n.into ?? "")}`;
    }
    case "browser_tab": {
      const by = String(n.by ?? "first");
      const v = String(n.value ?? "").trim();
      if (by === "new") return v ? `新建标签页 ${v}` : "新建标签页";
      if (by === "title") return `切到标题含「${v}」的标签页`;
      if (by === "url") return `切到网址含「${v}」的标签页`;
      if (by === "index") return `切到第 ${v || "?"} 个标签页`;
      return by === "last" ? "切到最早打开的标签页" : "切到最近打开的标签页";
    }
    case "browser_navigate":
      return `打开 ${String(n.url || "未填写网址")}`;
    case "browser_click":
      return `点击 ${String(n.selector || "未指定选择器")}`;
    case "browser_type":
      return `输入 → ${String(n.selector || "未指定选择器")}`;
    case "browser_read":
      return `读取网页 → $${String(n.into ?? "")}`;
    case "browser_eval":
      return `执行 JS → $${String(n.into ?? "")}`;
    case "browser_screenshot":
      return `网页截图 → ${String(n.path || "未指定路径")}`;
    case "browser_wait":
      return `等 ${String(n.selector || "…")} → ${
        { visible: "可见", exists: "存在", hidden: "不可见", gone: "消失" }[
          String(n.state ?? "visible")
        ] ?? "可见"
      }`;
    case "browser_extract":
      return `抽取表格 ${String(n.row || "未指定行选择器")} → $${String(n.into ?? "rows")}`;
    case "browser_network": {
      const a = String(n.action ?? "read");
      const name =
        { start: "开始记录网络请求", read: "读取网络响应", stop: "停止记录网络请求" }[a] ?? a;
      return `${name} → $${String(n.into ?? "")}`;
    }
    case "browser_download":
      return `下载文件 → ${String(n.dir || "未指定目录")}`;
    case "browser_form": {
      const a = String(n.action ?? "select");
      if (a === "main") return "回到主框架";
      const name =
        { select: "选中", upload: "上传文件", hover: "悬停", iframe: "进入子框架" }[a] ?? a;
      return `${name} ${String(n.selector || "未指定选择器")}`;
    }
    case "hover": {
      const who = (n.target as { description?: string })?.description || "未指定目标";
      return `悬停「${who}」${String(n.dwell_ms ?? 400)}ms`;
    }
    case "drag": {
      const from = (n.from as { description?: string })?.description || "未指定起点";
      const to = (n.to as { description?: string } | null)?.description;
      const p = n.to_point as { x?: number; y?: number } | null | undefined;
      const end =
        to ||
        (p && typeof p.x === "number" && typeof p.y === "number"
          ? `(${Math.round(p.x)}, ${Math.round(p.y)})`
          : "未指定终点");
      return `拖拽「${from}」→ ${end}`;
    }
    case "find_image": {
      const tpl = String(n.template ?? "").split("/").pop() || "未选模板";
      return `找图 ${tpl}${n.click ? " 并点击" : ""} → $${String(n.into ?? "hit")}`;
    }
    case "regex_extract": {
      const p = String(n.pattern ?? "");
      const short = p.length > 16 ? `${p.slice(0, 16)}…` : p || "未填正则";
      return `正则 /${short}/${n.all ? "g" : ""} → $${String(n.into ?? "")}`;
    }
    case "browser_cookie": {
      const op = String(n.op ?? "get");
      const dom = String(n.domain ?? "").trim() || "全部域名";
      if (op === "set") return `写入 Cookie ← $${String(n.source ?? "")}`;
      if (op === "clear") return `清除 Cookie（${dom}）`;
      return `导出 Cookie（${dom}）→ $${String(n.into ?? "cookies")}`;
    }
    case "img_base64": {
      const src = String(n.source ?? "").trim();
      const name = src.split("/").pop() || "未选图片";
      return `图片 ${name} → base64${n.data_uri ? "（data URI）" : ""} → $${String(n.into ?? "b64")}`;
    }
    default:
      return String(n.label ?? t);
  }
}

/**
 * 从中间起跑时给用户的一句交代：跳过了多少节点、哪些变量会缺。
 *
 * 逐行对齐 Rust 的 `start_from_note()`：可达集合走 BFS，
 * 引用的变量从所有字符串里抓 `$name`，产出的变量看 `into` / `name` 字段，
 * 循环节点额外产出 row / __index / __loop_iterations。
 * 两边算法必须一致，否则预览模式和真机行为不同，会掩盖真实问题。
 */
function startFromNote(flow: Flow, startId: string): string {
  const reach = new Set<string>();
  const stack = [startId];
  while (stack.length) {
    const id = stack.pop() as string;
    if (reach.has(id)) continue;
    reach.add(id);
    for (const e of flow.edges) if (e.from === id) stack.push(e.to);
  }

  const refs = new Set<string>();
  const produced = new Set<string>();
  for (const n of flow.nodes) {
    if (!reach.has(n.id)) continue;
    const rec = n as unknown as Record<string, unknown>;
    for (const [k, v] of Object.entries(rec)) {
      if (typeof v !== "string") continue;
      if (k === "into" || k === "name") {
        const t = v.trim();
        if (t && !t.startsWith("$")) produced.add(t);
      }
      for (const m of v.matchAll(/\$([\p{L}\p{N}_]+)/gu)) refs.add(m[1]);
    }
    if (rec.type === "loop") {
      produced.add("row");
      produced.add("__index");
      produced.add("__loop_iterations");
    }
  }

  const missing = [...refs].filter((v) => !produced.has(v)).sort();
  const skipped = flow.nodes.length - reach.size;
  if (missing.length === 0) return `从中间起跑：跳过上游 ${skipped} 个节点`;
  return (
    `从中间起跑：跳过上游 ${skipped} 个节点；` +
    `${missing.map((v) => `$${v}`).join("、")} 由上游节点产生，本次运行取不到（会当作空值）`
  );
}

/**
 * 运行中的流程 id 与"已请求中止"的流程 id。
 *
 * 真机由 Rust 的 `CancelRegistry` 管，这里只是为了让浏览器预览也能演练
 * 「执行 → 停止」这条路径（见 `run_flow` / `cancel_flow`）。
 */
const MOCK_RUNNING = new Set<string>();
const MOCK_CANCEL = new Set<string>();

/**
 * 预览模式下的"暂停在断点"。
 *
 * 真机上引擎是**阻塞**在调试器里的（见 `crates/macrpa-core/src/debug.rs`），
 * 浏览器里没有那个线程，所以这里把"还没 resolve 的这次运行"存在表里：
 * `debug_resume` 负责把它跑完并 resolve。
 *
 * 一处语义差异：预览里点「继续」是**从起点重跑**，不是从断点接着跑。
 * 浏览器里所有节点都没有副作用，重跑不会点两次按钮；真机绝不会这么做，
 * 所以这个近似只影响预览观感，不影响任何结论。
 */
interface MockPause {
  nodeId: string;
  variables: Record<string, unknown>;
  /** 放行后跑完并 resolve 那次 run_flow */
  finish: () => void;
  /** 直接收尾成"已中止" */
  abort: () => void;
}
const MOCK_PAUSE = new Map<string, MockPause>();

/** 运行进度（浏览器里模拟"跑到哪个节点了"）。真机由 Rust 侧的 Progress 提供 */
const MOCK_PROGRESS = new Map<
  string,
  { current: string | null; done: string[]; failed: string | null; finished: boolean }
>();

/** 中止后的报告。字段与 Rust 引擎的收尾一致：一行"已中止"的 skipped 步骤。 */
function cancelledReport(flow: Flow): RunReport {
  return {
    flow_id: flow.id,
    flow_name: flow.name,
    status: "cancelled",
    steps: [
      {
        at: new Date().toISOString(),
        node_id: "-",
        label: "已中止",
        node_type: "cancel",
        status: "skipped",
        message: "用户点了停止，未执行的节点全部跳过",
        duration_ms: 0,
        tier: null,
      },
    ],
    duration_ms: 0,
    error: "已按用户请求中止",
    variables: {},
  };
}

/**
 * 取变量，支持 `a.b.c` 路径。
 *
 * 和后端 `Value::get_path` 对齐：表格变量现在常常来自插件调用
 * （`$sheet.records`），按整名取会永远取不到。
 */
function pickVar(vars: Record<string, unknown>, path: string): unknown {
  const segs = path.split(".");
  let cur: unknown = vars[segs[0]];
  for (const seg of segs.slice(1)) {
    if (cur === null || typeof cur !== "object") return undefined;
    cur = Array.isArray(cur)
      ? cur[Number(seg)]
      : (cur as Record<string, unknown>)[seg];
  }
  return cur;
}

function simulateRun(
  flow: Flow,
  startFrom?: string | null,
  dryRun?: boolean,
  opts: {
    stopBefore?: string;
    stopAfter?: string;
    depth?: number;
    params?: Record<string, string> | null;
  } = {}
): RunReport {
  const started = performance.now();
  const byId = new Map(flow.nodes.map((n) => [n.id, n]));
  const vars: Record<string, unknown> = {};
  const steps: LogEntry[] = [];

  // 流程入参：声明的是初始值，opts.params 只覆盖声明过的名字（与 Rust 引擎一致）
  for (const v of flow.variables ?? []) {
    vars[v.name] = opts.params?.[v.name] ?? v.value ?? "";
  }

  // 循环栈：和 Rust 引擎同语义——循环体走到"没有出边"就回到栈顶下一轮
  const loops: { node: string; body: string; index: number; remaining: number; source?: string }[] =
    [];

  let cursor: string | undefined = flow.entry;
  let guard = 0;
  let error: string | null = null;
  /** 因「试跑此节点」提前收尾：状态是 paused，不是 completed */
  let stoppedAfter = false;

  // 演练模式：真实引擎在写操作分支里逐节点返回 "[演练] 将…"，
  // 这里用统一前缀模拟同样的语义——预览模式本来就不真的操作，
  // 但必须让用户看见"这一趟是演练"，否则他会以为真跑过了。
  if (dryRun) {
    steps.push({
      at: new Date().toISOString(),
      node_id: "-",
      label: "演练模式",
      node_type: "dry_run",
      status: "skipped",
      message: "只解析目标，不会真的点击 / 输入 / 写文件",
      duration_ms: 0,
      tier: null,
    });
  }

  // 从中间起跑：和 Rust 引擎同一套语义——先确认节点存在，再把"跳过了什么、
  // 缺什么变量"写进日志。静默跳过上游会让人在几步之后才看到"变量不存在"。
  if (startFrom) {
    if (!byId.has(startFrom)) {
      steps.push({
        at: new Date().toISOString(),
        node_id: "-",
        label: "起跑点",
        node_type: "start_from",
        status: "failed",
        message: `起跑节点 ${startFrom} 不存在`,
        duration_ms: 0,
        tier: null,
      });
      return {
        flow_id: flow.id,
        flow_name: flow.name,
        status: "failed",
        steps,
        duration_ms: Math.round(performance.now() - started),
        error: `起跑节点 ${startFrom} 不存在`,
        variables: vars,
      };
    }
    steps.push({
      at: new Date().toISOString(),
      node_id: "-",
      label: "起跑点",
      node_type: "start_from",
      status: "skipped",
      message: startFromNote(flow, startFrom),
      duration_ms: 0,
      tier: null,
    });
    cursor = startFrom;
  }

  const bindRow = () => {
    const f = loops[loops.length - 1];
    if (!f) return;
    vars["__index"] = f.index;
    if (!f.source) return;
    const src = pickVar(vars, f.source);
    if (Array.isArray(src)) {
      vars["row"] = src[f.index];
    } else if (src && typeof src === "object" && "rows" in (src as object)) {
      const rows = (src as { rows: Record<string, unknown>[] }).rows;
      vars["row"] = rows[f.index] ?? {};
    }
  };

  while (cursor && guard < 400) {
    guard += 1;
    const node = byId.get(cursor);
    if (!node) {
      error = `找不到节点 ${cursor}`;
      break;
    }
    // 断点停在**执行前**：这个节点还没产生任何副作用，变量也只有上游的
    if (opts.stopBefore && cursor === opts.stopBefore) {
      steps.push({
        at: new Date().toISOString(),
        node_id: cursor,
        label: node.label,
        node_type: "breakpoint",
        status: "paused",
        message: `在「${node.label}」执行前停下（预览模式，点「继续」会从这里跑完）`,
        duration_ms: 0,
        tier: null,
      });
      break;
    }
    const rec = node as unknown as Record<string, unknown>;
    const type = String(rec.type ?? "");
    const t0 = performance.now();

    let next: string | undefined;
    let status: LogEntry["status"] = "ok";
    let message = describeNode(rec);
    let jump: string | undefined;

    if (type === "break") {
      const f = loops.pop();
      if (!f) {
        status = "failed";
        message = "「跳出循环」只能放在循环体里";
        error = message;
      } else {
        next = flow.edges.find((e) => e.from === f.node && !e.label)?.to;
        message = `跳出循环（第 ${f.index + 1} 轮）`;
      }
    } else if (type === "continue") {
      const f = loops[loops.length - 1];
      if (!f) {
        status = "failed";
        message = "「进入下一轮」只能放在循环体里";
        error = message;
      } else if (f.remaining > 0) {
        f.remaining -= 1;
        f.index += 1;
        bindRow();
        next = f.body;
        message = `跳到第 ${f.index + 1} 轮`;
      } else {
        loops.pop();
        next = flow.edges.find((e) => e.from === f.node && !e.label)?.to;
        message = "已是最后一轮，退出循环";
      }
    } else if (type === "parallel") {
      // 预览：mock 里没有真线程，按声明顺序模拟跑一遍（真机是真并行）
      const ids = Array.isArray(rec.flows) ? (rec.flows as string[]) : [];
      if (ids.length === 0) {
        status = "failed";
        message = "没有填要并行的流程";
        error = message;
      } else if (ids.length > 8) {
        status = "failed";
        message = "并行分支最多 8 条";
        error = message;
      } else {
        const names: string[] = [];
        let failed: string | null = null;
        for (const id of ids) {
          const target = loadFlows().find((x) => x.id === id || x.name === id);
          if (!target) {
            failed = `并行分支「${id}」不存在`;
            break;
          }
          names.push(target.name);
          const sub = simulateRun(target, null, dryRun, {
            depth: (opts.depth ?? 0) + 1,
          });
          Object.assign(vars, sub.variables);
          steps.push(...sub.steps);
        }
        if (failed) {
          status = "failed";
          message = failed;
          error = failed;
        } else {
          status = "ok";
          message = `${names.length} 条分支全部完成（mock 里按顺序模拟）`;
        }
      }
    } else if (type === "sub_flow") {
      // 预览：子流程和父流程共享一份变量（真机由引擎嵌套执行实现，语义相同）
      const depth = opts.depth ?? 0;
      const target = loadFlows().find((x) => x.id === String(rec.flow_id ?? ""));
      if (!String(rec.flow_id ?? "").trim()) {
        status = "failed";
        message = "没有选择子流程";
        error = message;
      } else if (!target) {
        status = "failed";
        message = `子流程「${rec.flow_id}」不存在`;
        error = message;
      } else if (depth >= 8) {
        status = "failed";
        message = "子流程嵌套超过 8 层，很可能是间接调用了自己";
        error = message;
      } else {
        const sub = simulateRun(target, null, dryRun, { depth: depth + 1 });
        Object.assign(vars, sub.variables);
        steps.push(...sub.steps);
        message = `子流程「${target.name}」执行完成（${sub.steps.length} 步）`;
        if (sub.status === "failed") status = "failed";
        else if (sub.status === "paused") status = "paused";
        if (!error && sub.error) error = sub.error;
      }
    } else if (type === "set_var") {
      vars[String(rec.name ?? "")] = rec.value;
    } else if (type === "mcp_call") {
      const into = String(rec.into ?? "").trim();
      const tool = String(rec.tool ?? "");
      if (!String(rec.server ?? "").trim() || !tool) {
        status = "failed";
        message = "没有选择插件工具";
        error = message;
      } else if (tool === "excel_read") {
        // 浏览器里没有文件系统：用 3 行假数据把流程跑通，方便看效果
        const header = ["姓名", "电话"];
        const body = [
          ["张三", "13800000001"],
          ["李四", "13800000002"],
          ["王五", "13800000003"],
        ];
        if (into) {
          vars[into] = {
            rows: [header, ...body],
            records: body.map((r) => ({ [header[0]]: r[0], [header[1]]: r[1] })),
            row_count: body.length,
          };
        }
        message = `${message}（预览用 3 行假数据）`;
      } else {
        if (into) vars[into] = { preview: true };
        message = `${message}（预览模式未真的调用插件）`;
      }
    } else if (type === "open_app") {
      const into = String(rec.into ?? "").trim();
      if (into) vars[into] = 9999;
      message = `${message}（预览模式未真的启动）`;
    } else if (type === "http") {
      const into = String(rec.into ?? "").trim();
      if (into) vars[into] = '{"preview":true,"items":[]}';
      message = `${message} → 200（预览模式未真的发请求）`;
    } else if (type === "loop") {
      const f = loops[loops.length - 1];
      if (f && f.node === cursor) {
        // 循环体显式连回循环节点
        if (f.remaining > 0) {
          f.remaining -= 1;
          f.index += 1;
          bindRow();
          jump = f.body;
          message = `进入第 ${f.index + 1} 轮`;
        } else {
          loops.pop();
          message = "循环结束";
        }
      } else {
        const source = rec.over ? String(rec.over).replace(/^\$/, "") : undefined;
        const src = source ? pickVar(vars, source) : undefined;
        const total = source
          ? Array.isArray(src)
            ? src.length
            : src && typeof src === "object" && "rows" in (src as object)
            ? ((src as { rows: unknown[] }).rows?.length ?? 0)
            : 1
          : Number(rec.count ?? 1);

        if (total === 0) {
          message = "0 轮，跳过循环体";
        } else {
          loops.push({
            node: cursor,
            body: String(rec.body_entry ?? ""),
            index: 0,
            remaining: Math.max(0, total - 1),
            source,
          });
          bindRow();
          jump = String(rec.body_entry ?? "");
          message = `循环 ${total} 轮，开始第 1 轮`;
        }
      }
    } else if (type === "condition") {
      const ok = compare(
        evalOperand(rec.left, vars),
        String(rec.op ?? "eq"),
        evalOperand(rec.right, vars)
      );
      const branch = ok ? "true" : "false";
      message = `${message} → ${ok ? "是" : "否"}`;
      next = flow.edges.find((e) => e.from === cursor && e.label === branch)?.to;
    } else if (type === "human") {
      status = "paused";
      message = "已暂停，等待人工接管（浏览器预览模式不会真的阻塞）";
    } else if (type === "click" || type === "type_text") {
      message = `${message}（预览模式未真的操作界面）`;
    }

    steps.push({
      at: new Date().toISOString(),
      node_id: cursor,
      label: node.label,
      node_type: type,
      status,
      message: dryRun ? `[演练] ${message}` : message,
      duration_ms: Math.round(performance.now() - t0),
      tier: null,
    });

    if (status === "paused") break;

    // 「试跑此节点」：跑完这一个就收尾
    if (opts.stopAfter && cursor === opts.stopAfter) {
      stoppedAfter = true;
      steps.push({
        at: new Date().toISOString(),
        node_id: "-",
        label: "试跑结束",
        node_type: "stop_after",
        status: "skipped",
        message: `「${node.label}」执行完毕，按「试跑此节点」在这里停下`,
        duration_ms: 0,
        tier: null,
      });
      break;
    }

    if (jump) {
      cursor = jump;
      continue;
    }

    if (!next) {
      const outs = flow.edges.filter((e) => e.from === cursor);
      const plain = outs.find((e) => !e.label);
      next = (plain ?? outs[0])?.to;
    }

    if (!next) {
      // 死路：先看循环栈
      const f = loops[loops.length - 1];
      if (f) {
        if (f.remaining > 0) {
          f.remaining -= 1;
          f.index += 1;
          bindRow();
          cursor = f.body;
          continue;
        }
        loops.pop();
        const outs = flow.edges.filter((e) => e.from === f.node);
        cursor = outs.find((e) => !e.label)?.to;
        continue;
      }
    }
    cursor = next;
  }

  const report: RunReport = {
    flow_id: flow.id,
    flow_name: flow.name,
    status: error
      ? "failed"
      : stoppedAfter || steps.some((s) => s.status === "paused")
      ? "paused"
      : "completed",
    steps,
    duration_ms: Math.round(performance.now() - started),
    error,
    variables: vars,
  };
  return report;
}

// ---------------------------------------------------------------- 热键
//
// 浏览器里没有 CGEventTap，所以这里只模拟两件事：「开关状态」和「注册结果」。
// 校验规则与 Rust 端 `macrpa_core::hotkey` 逐条对齐 —— 两边不一致的话，
// 预览模式里能保存的热键在真机上会静默失效，那比直接报错更难查。

/** 规范化键名。与 Rust 端 `keys::keycode_of` 接受的写法保持一致。 */
const NAMED_KEYS = new Set([
  "return", "tab", "space", "delete", "escape", "forwarddelete",
  "left", "right", "up", "down", "home", "end", "pageup", "pagedown",
  "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12",
]);

const PUNCT_KEYS = new Set(["-", "=", "[", "]", "\\", ";", "'", ",", ".", "/", "`"]);

const KEY_ALIASES: Record<string, string> = {
  enter: "return",
  backspace: "delete",
  back: "delete",
  esc: "escape",
  del: "forwarddelete",
};

const KEY_LABELS: Record<string, string> = {
  return: "↩",
  tab: "⇥",
  space: "␣",
  delete: "⌫",
  escape: "⎋",
  forwarddelete: "⌦",
  left: "←",
  right: "→",
  up: "↑",
  down: "↓",
  home: "↖",
  end: "↘",
  pageup: "⇞",
  pagedown: "⇟",
};

function keyLabel(name: string): string {
  if (name.length === 1) return name.toUpperCase();
  return KEY_LABELS[name] ?? name.toUpperCase();
}

function normalizeKey(token: string): string | null {
  const low = token.toLowerCase();
  const alias = KEY_ALIASES[low] ?? low;
  if (alias.length === 1) {
    if (/[a-z0-9]/.test(alias) || PUNCT_KEYS.has(alias)) return alias;
    return null;
  }
  return NAMED_KEYS.has(alias) ? alias : null;
}

/** 与 Rust 端 `hotkey::parse` 对齐：符号/全名修饰键、唯一主键、必须有 ⌘/⌃/⌥。 */
function parseHotkey(raw: string): {
  ok: boolean;
  combo: string;
  display: string;
  error: string | null;
} {
  const src = (raw ?? "").trim();
  if (!src) {
    return { ok: false, combo: "", display: "", error: "请输入组合键，例如 cmd+shift+r 或 ⌘⇧R" };
  }

  let cmd = false;
  let ctrl = false;
  let alt = false;
  let shift = false;

  let rest = src;
  // 开头的修饰键符号可以连写（⌘⇧R）
  for (;;) {
    const c = rest[0];
    if (c === "⌘") cmd = true;
    else if (c === "⌃") ctrl = true;
    else if (c === "⌥") alt = true;
    else if (c === "⇧") shift = true;
    else break;
    rest = rest.slice(1);
  }

  let key: string | null = null;
  for (const rawTok of rest.split("+")) {
    const tok = rawTok.trim();
    if (!tok) continue;
    const low = tok.toLowerCase();
    if (low === "cmd" || low === "command" || tok === "⌘") cmd = true;
    else if (low === "ctrl" || low === "control" || tok === "⌃") ctrl = true;
    else if (low === "alt" || low === "option" || low === "opt" || tok === "⌥") alt = true;
    else if (low === "shift" || tok === "⇧") shift = true;
    else {
      if (key) {
        return { ok: false, combo: src, display: "", error: `只能有一个主键，多了 ${tok}` };
      }
      const name = normalizeKey(tok);
      if (!name) {
        return { ok: false, combo: src, display: "", error: `无法识别的按键名 ${tok}` };
      }
      key = name;
    }
  }

  if (!key) {
    return { ok: false, combo: src, display: "", error: "缺少主键，例如 cmd+shift+r" };
  }
  if (!cmd && !ctrl && !alt) {
    return {
      ok: false,
      combo: src,
      display: "",
      error: shift
        ? `只有 ⇧ 的组合等于普通大写输入，系统不会当成快捷键：${src}`
        : `全局热键必须带 ⌘ / ⌃ / ⌥ 之一：${src} 会在每次打字时触发流程`,
    };
  }

  const parts: string[] = [];
  if (cmd) parts.push("cmd");
  if (ctrl) parts.push("ctrl");
  if (alt) parts.push("alt");
  if (shift) parts.push("shift");
  parts.push(key);

  const display =
    (ctrl ? "⌃" : "") + (alt ? "⌥" : "") + (shift ? "⇧" : "") + (cmd ? "⌘" : "") + keyLabel(key);

  return { ok: true, combo: parts.join("+"), display, error: null };
}

interface MockHotkeyState {
  running: boolean;
  autostart: boolean;
  fired: number;
  skipped: number;
  recent: HotkeyFireInfo[];
}

const HOTKEY_STORE = "macrpa.hotkeys";

function loadHotkeyState(): MockHotkeyState {
  try {
    const raw = localStorage.getItem(HOTKEY_STORE);
    if (raw) return JSON.parse(raw) as MockHotkeyState;
  } catch {
    /* 存储损坏就当没开过 */
  }
  return { running: false, autostart: false, fired: 0, skipped: 0, recent: [] };
}

function storeHotkeyState(s: MockHotkeyState) {
  localStorage.setItem(HOTKEY_STORE, JSON.stringify(s));
}

function mockHotkeyStatus(flows: Flow[]): HotkeyServiceInfo {
  const st = loadHotkeyState();

  const entries = flows.flatMap((f) =>
    f.triggers
      .map((t, i) => ({ f, t, i }))
      .filter((x) => x.t.type === "hotkey")
      .map((x) => ({ ...x, p: parseHotkey(x.t.combo ?? "") }))
  );

  // 撞车整组都不注册，和 Rust 端 `Registry::build` 一致
  const counts = new Map<string, number>();
  for (const e of entries) {
    if (e.p.ok) counts.set(e.p.combo, (counts.get(e.p.combo) ?? 0) + 1);
  }

  const bindings: HotkeyBindingInfo[] = entries.map((e) => {
    let state: HotkeyBindingInfo["state"] = "active";
    let detail: string | null = null;
    if (!e.p.ok) {
      state = "invalid";
      detail = e.p.error;
    } else if ((counts.get(e.p.combo) ?? 0) > 1) {
      state = "conflict";
      detail = `同一个组合键被 ${counts.get(e.p.combo)} 处使用，全部不注册`;
    }
    return {
      id: `${e.f.id}#${e.i}`,
      flow_id: e.f.id,
      flow_name: e.f.name,
      index: e.i,
      combo: e.p.ok ? e.p.combo : e.t.combo ?? "",
      display: e.p.ok ? e.p.display : e.t.combo ?? "",
      state,
      detail,
    };
  });

  return {
    running: st.running,
    // 浏览器里没有权限概念，返回 true 才能让界面走"正常"分支
    accessibility: true,
    autostart: st.autostart,
    active: bindings.filter((b) => b.state === "active").length,
    fired: st.fired,
    skipped: st.skipped,
    last_error: null,
    bindings,
    recent: st.recent,
  };
}

/**
 * 预览模式下的登录项状态。
 *
 * 浏览器里没有 launchd，用 `localStorage` 模拟"那个 plist 装没装"。
 * `dev: true` 让提醒文案照常显示 —— 预览模式本来就跑在开发环境。
 */
function loginItemStatus(): LoginItemStatus {
  return {
    enabled: localStorage.getItem("macrpa.mock.loginItem") === "1",
    plist: "~/Library/LaunchAgents/com.macrpa.app.login.plist",
    // 与 dev: true 对应：开发构建直接跑二进制，不走 open -a
    target: "target/debug/macrpa-app",
    dev: true,
    error: null,
  };
}

// ---------------------------------------------------------------- 插件市场（MCP）
//
// 预览模式没有子进程可跑，所以"测试连接"返回一份**与真实服务同形**的假工具列表。
// 目录条目、校验规则、默认值都必须与 Rust 端 `macrpa_core::mcp::catalog()` 对齐：
// 两边不一致的话，用户在预览里装好的流程，到桌面端会找不到服务。

const MCP_STORE = "macrpa.mcp.servers";

function mcpEntry(
  id: string,
  name: string,
  publisher: string,
  category: string,
  summary: string,
  runtime: string,
  transport: McpTransport,
  inputs: McpCatalogInput[] = [],
  tags: string[] = [],
  // 内置插件没有外部主页，传空串
  homepage = "https://github.com/modelcontextprotocol/servers"
): McpCatalogEntry {
  return {
    id,
    name,
    publisher,
    category,
    summary,
    tags,
    homepage,
    runtime,
    transport,
    inputs,
    // 预览模式下不检测运行时：当作都有，否则界面全是"未就绪"的红字
    ready: true,
  };
}

const MOCK_MCP_CATALOG: McpCatalogEntry[] = [
  mcpEntry(
    "filesystem",
    "文件系统",
    "官方参考实现",
    "files",
    "读写、检索、移动本地文件。给流程加一个「自己找文件」的能力。",
    "node",
    {
      kind: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-filesystem", "{{dir}}"],
    },
    [
      {
        key: "dir",
        label: "允许访问的目录",
        placeholder: "/Users/你/Documents",
        hint: "服务只能在这个目录以内读写；给一个专门的目录比给主目录安全",
        required: true,
        secret: false,
      },
    ],
    ["文件", "读写"]
  ),
  mcpEntry(
    "everything",
    "Everything（自测）",
    "官方参考实现",
    "dev",
    "官方测试服务，工具齐全。装它是为了先确认「连接这件事本身」能跑通。",
    "node",
    {
      kind: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-everything", "stdio"],
    },
    [],
    ["测试", "示例"]
  ),
  mcpEntry(
    "memory",
    "持久记忆",
    "官方参考实现",
    "data",
    "知识图谱式的键值记忆，跨流程保存「上次跑到哪了」这类状态。",
    "node",
    {
      kind: "stdio",
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-memory"],
      env: { MEMORY_FILE_PATH: "{{file}}" },
    },
    [
      {
        key: "file",
        label: "记忆文件（可留空）",
        placeholder: "/Users/你/Documents/macrpa-memory.json",
        hint: "留空则用服务默认位置",
        required: false,
        secret: false,
      },
    ],
    ["记忆", "状态"]
  ),
  mcpEntry(
    "git",
    "Git 仓库",
    "官方参考实现",
    "dev",
    "查提交、看 diff、读文件历史。给「改完代码自动提交」这类流程用。",
    "uv",
    { kind: "stdio", command: "uvx", args: ["mcp-server-git", "--repository", "{{repo}}"] },
    [
      {
        key: "repo",
        label: "仓库路径",
        placeholder: "/Users/你/code/my-project",
        hint: "留空则用当前目录",
        required: false,
        secret: false,
      },
    ],
    ["git", "版本控制"]
  ),
  mcpEntry(
    "office-excel",
    "Excel 表格",
    "MacRPA 内置",
    "data",
    "读写 .xlsx / .xls / .csv：看结构、读区域、新建、追加、改指定单元格。不用装 Node、Python 或 Office。",
    "",
    { kind: "stdio", command: "{{macrpa}}", args: ["--mcp", "excel"] },
    [],
    ["Excel", "xlsx", "CSV", "表格"],
    ""
  ),
  mcpEntry(
    "office-word",
    "Word 文档",
    "MacRPA 内置",
    "data",
    "读写 .docx：解析成 Markdown 交给 AI、按 Markdown 生成文档、按模板替换文字。",
    "",
    { kind: "stdio", command: "{{macrpa}}", args: ["--mcp", "word"] },
    [],
    ["Word", "docx", "文档"],
    ""
  ),
  mcpEntry(
    "office-pdf",
    "PDF 文档",
    "MacRPA 内置",
    "data",
    "读页数与尺寸、按页提取文字、拼合、拆页、从 Markdown 生成 PDF（嵌入系统中文字体）。",
    "",
    { kind: "stdio", command: "{{macrpa}}", args: ["--mcp", "pdf"] },
    [],
    ["PDF", "提取", "合并"],
    ""
  ),
  mcpEntry(
    "fetch",
    "网页抓取",
    "官方参考实现",
    "search",
    "抓网页并转成干净文本。比 HTTP 节点多一步正文提取和格式转换。",
    "uv",
    { kind: "stdio", command: "uvx", args: ["mcp-server-fetch"] },
    [],
    ["网页", "正文"]
  ),
  // 与 Rust 端目录对齐：Tavily 是"参数全可选"的典型，tavily-search 只填 query 也能跑
  mcpEntry(
    "tavily",
    "Tavily 搜索",
    "Tavily",
    "search",
    "面向 AI 的网页搜索：一次调用返回摘要与来源链接。适合「先查资料，再按结果决定下一步」的流程。",
    "node",
    {
      kind: "stdio",
      command: "npx",
      args: ["-y", "tavily-mcp@latest"],
      env: { TAVILY_API_KEY: "{{key}}" },
    },
    [
      {
        key: "key",
        label: "Tavily API Key",
        placeholder: "tvly-...",
        hint: "在 tavily.com 控制台申请（有免费额度）",
        required: true,
        secret: true,
      },
    ],
    ["搜索", "API", "AI"]
  ),
  mcpEntry(
    "markitdown",
    "网页转 Markdown",
    "微软 MarkItDown",
    "search",
    "把网址或本地文件（PDF / Word / PPT / 图片）转成 Markdown，交给 AI 节点读。",
    "uv",
    { kind: "stdio", command: "uvx", args: ["markitdown-mcp"] },
    [],
    ["Markdown", "网页", "PDF"]
  ),
  mcpEntry(
    "playwright",
    "Playwright 浏览器",
    "微软",
    "browser",
    "带无障碍快照的浏览器操作。比裸 CDP 更适合「按语义点按钮」的流程。",
    "node",
    { kind: "stdio", command: "npx", args: ["-y", "@playwright/mcp@latest"] },
    [],
    ["浏览器", "自动化"]
  ),
];

/** 假工具表：名字与真实服务对齐，够用来验证节点属性面板的选择器 */
const MOCK_MCP_TOOLS: Record<string, McpTool[]> = {
  filesystem: [
    // 名字与官方 server-filesystem 一致，才能对上文档里的参数示例
    { name: "read_text_file", description: "读一个文件的内容", input_schema: {} },
    { name: "write_file", description: "写入文件", input_schema: {} },
    { name: "list_directory", description: "列目录", input_schema: {} },
    { name: "search_files", description: "按名字找文件", input_schema: {} },
  ],
  everything: [
    { name: "echo", description: "原样返回输入", input_schema: {} },
    { name: "add", description: "两数相加", input_schema: {} },
    { name: "longRunningOperation", description: "演示进度通知", input_schema: {} },
  ],
  memory: [
    { name: "create_entities", description: "创建实体", input_schema: {} },
    { name: "search_nodes", description: "按关键词搜节点", input_schema: {} },
  ],
  git: [
    { name: "git_status", description: "工作区状态", input_schema: {} },
    { name: "git_log", description: "提交历史", input_schema: {} },
    { name: "git_diff", description: "查看差异", input_schema: {} },
  ],
  fetch: [{ name: "fetch", description: "抓取网址并转成 markdown", input_schema: {} }],
  tavily: [
    {
      name: "tavily_search",
      description: "搜索并返回摘要 + 来源",
      // 与真实 tavily-mcp 的 inputSchema 保持同形：预览里也能看到参数表单和默认值
      input_schema: {
        type: "object",
        properties: {
          query: { type: "string", description: "Search query" },
          search_depth: {
            type: "string",
            enum: ["basic", "advanced", "fast", "ultra-fast"],
            default: "basic",
          },
          topic: { type: "string", enum: ["general"], default: "general" },
          max_results: { type: "number", default: 5 },
          include_domains: { type: "array", items: { type: "string" }, default: [] },
          exclude_domains: { type: "array", items: { type: "string" }, default: [] },
          include_raw_content: { type: "boolean", default: false },
        },
        required: ["query"],
      },
    },
    { name: "tavily_extract", description: "按 URL 提取正文", input_schema: {} },
    { name: "tavily_crawl", description: "爬取站点", input_schema: {} },
    { name: "tavily_map", description: "列出站点链接", input_schema: {} },
    { name: "tavily_research", description: "深入检索并给出报告", input_schema: {} },
  ],
  // 三个内置办公插件：工具名必须与 macrpa-office 里注册的一致
  "office-excel": [
    {
      name: "excel_info",
      description: "看工作表清单与尺寸",
      input_schema: {
        type: "object",
        properties: { path: { type: "string", description: "工作簿路径" } },
        required: ["path"],
      },
    },
    {
      name: "excel_read",
      description: "读工作表内容（rows 二维数组 + records 对象数组）",
      input_schema: {
        type: "object",
        properties: {
          path: { type: "string" },
          sheet: { type: "string" },
          max_rows: { type: "number", default: 2000 },
        },
        required: ["path"],
      },
    },
    {
      name: "excel_write",
      description: "整本写新工作簿（或 CSV）",
      input_schema: {
        type: "object",
        properties: { path: { type: "string" }, sheet: { type: "string" }, rows: { type: "array" } },
        required: ["path", "rows"],
      },
    },
    {
      name: "excel_append",
      description: "追加行，保留原格式",
      input_schema: {
        type: "object",
        properties: { path: { type: "string" }, sheet: { type: "string" }, rows: { type: "array" } },
        required: ["path", "rows"],
      },
    },
    {
      name: "excel_set_cells",
      description: "改指定单元格",
      input_schema: {
        type: "object",
        properties: { path: { type: "string" }, sheet: { type: "string" }, cells: { type: "object" } },
        required: ["path", "cells"],
      },
    },
  ],
  "office-word": [
    { name: "word_info", description: "段落/表格/字数统计", input_schema: {} },
    { name: "word_read", description: "读成 Markdown", input_schema: {} },
    { name: "word_write", description: "按 Markdown 生成 .docx", input_schema: {} },
    { name: "word_replace", description: "替换文字（填模板）", input_schema: {} },
  ],
  "office-pdf": [
    { name: "pdf_info", description: "页数 / 尺寸 / 元数据", input_schema: {} },
    { name: "pdf_extract", description: "按页提取文字", input_schema: {} },
    { name: "pdf_merge", description: "按顺序拼合", input_schema: {} },
    { name: "pdf_split", description: "抽出指定页", input_schema: {} },
    { name: "pdf_create", description: "从 Markdown 生成 PDF", input_schema: {} },
  ],
  markitdown: [
    { name: "convert_to_markdown", description: "把网址或文件转成 Markdown", input_schema: {} },
  ],
  github: [
    { name: "create_issue", description: "建 issue", input_schema: {} },
    { name: "list_pull_requests", description: "列 PR", input_schema: {} },
  ],
  playwright: [
    { name: "browser_navigate", description: "打开网址", input_schema: {} },
    { name: "browser_click", description: "按语义点击", input_schema: {} },
    { name: "browser_snapshot", description: "无障碍快照", input_schema: {} },
  ],
};

function loadMcpServers(): McpServer[] {
  try {
    const raw = localStorage.getItem(MCP_STORE);
    if (raw) {
      const list = JSON.parse(raw) as McpServer[];
      // 预览数据的工具表跟着 MOCK_MCP_TOOLS 走：老 localStorage 里可能存着
      // 改名前/改名后的旧工具（例如 tavily-search），这里对齐一次，
      // 免得界面上显示"工具不存在"。
      return list.map((s) => {
        const canned = MOCK_MCP_TOOLS[s.catalog_id ?? ""];
        return canned && s.tools.length ? { ...s, tools: canned } : s;
      });
    }
  } catch {
    /* 存储损坏当没装过 */
  }
  return [];
}

function storeMcpServers(servers: McpServer[]) {
  localStorage.setItem(MCP_STORE, JSON.stringify(servers));
}

/** 占位符替换 + 丢掉空值。规则与 Rust 端 `fill` / `expand_args` 一致。 */
function fillTransport(t: McpTransport, values: Record<string, string>): McpTransport {
  const fill = (s: string) =>
    s.replace(/\{\{(\w+)\}\}/g, (_, k: string) => (values[k] ?? "").trim());

  if (t.kind === "http") {
    return { kind: "http", url: fill(t.url), headers: (t.headers ?? []).map(fill) };
  }
  const args: string[] = [];
  const src = t.args ?? [];
  for (let i = 0; i < src.length; i++) {
    const a = src[i];
    if (/^\{\{\w+\}\}$/.test(a)) {
      const v = fill(a);
      if (v) args.push(v);
      continue;
    }
    if (i + 1 < src.length && /^\{\{\w+\}\}$/.test(src[i + 1])) {
      const v = fill(src[i + 1]);
      if (v) {
        args.push(a, v);
      }
      i += 1;
      continue;
    }
    args.push(fill(a));
  }
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(t.env ?? {})) {
    const filled = fill(v);
    if (filled) env[k] = filled;
  }
  return { kind: "stdio", command: fill(t.command), args, env };
}

/** 与 Rust 端一致：交给界面的 transport 里，密钥只留占位符 */
function maskedServer(s: McpServer): McpServer {
  const t = s.transport;
  if (t.kind === "stdio") {
    const env: Record<string, string> = {};
    for (const [k, v] of Object.entries(t.env ?? {})) env[k] = v ? "••••••" : "";
    return { ...s, transport: { ...t, env } };
  }
  return {
    ...s,
    transport: {
      ...t,
      headers: (t.headers ?? []).map((h) => {
        const at = h.indexOf(":");
        return at > 0 ? `${h.slice(0, at)}: ••••••` : h;
      }),
    },
  };
}

function mockMcpMarket(): McpMarket {
  return {
    entries: MOCK_MCP_CATALOG,
    servers: loadMcpServers().map(maskedServer),
    runtime: { node: "预览模式", uv: "预览模式" },
  };
}

function newServer(
  id: string,
  name: string,
  description: string,
  transport: McpTransport,
  catalogId: string | null
): McpServer {
  return {
    id,
    name,
    description,
    transport,
    enabled: true,
    catalog_id: catalogId,
    installed_at: new Date().toISOString(),
    tools: [],
    server_name: "",
    server_version: "",
    protocol_version: "",
    probed_at: "",
    probe_ms: 0,
    last_error: null,
  };
}

function probeServer(s: McpServer): McpServer {
  const tools = MOCK_MCP_TOOLS[s.catalog_id ?? ""] ?? [
    { name: "run", description: "这个服务在预览模式下没有登记工具样例", input_schema: {} },
  ];
  return {
    ...s,
    tools,
    server_name: s.id,
    server_version: "1.0.0",
    protocol_version: "2025-06-18",
    probed_at: new Date().toTimeString().slice(0, 8),
    probe_ms: 42,
    last_error: null,
  };
}

// ---------------------------------------------------------------- 分发

// ---------------------------------------------------------------- 邮件（mock）

const MAIL_STORE = "macrpa.mock.mail";

interface MockMailServer {
  host: string;
  port: number;
  security: MailSecurity;
  username: string;
  password: string;
}

interface MockMailAccount {
  id: string;
  name: string;
  email: string;
  display_name: string;
  smtp: MockMailServer;
  imap: MockMailServer | null;
}

const MOCK_MAIL_PRESETS: EmailPreset[] = [
  {
    key: "qq",
    label: "QQ 邮箱",
    smtp_host: "smtp.qq.com",
    smtp_port: 465,
    smtp_security: "ssl",
    imap_host: "imap.qq.com",
    imap_port: 993,
    imap_security: "ssl",
    note: "密码要填「授权码」：QQ 邮箱 → 设置 → 账号 → 开启 IMAP/SMTP 后生成",
  },
  {
    key: "163",
    label: "网易 163",
    smtp_host: "smtp.163.com",
    smtp_port: 465,
    smtp_security: "ssl",
    imap_host: "imap.163.com",
    imap_port: 993,
    imap_security: "ssl",
    note: "密码要填「客户端授权密码」，不是网页登录密码",
  },
  {
    key: "126",
    label: "网易 126",
    smtp_host: "smtp.126.com",
    smtp_port: 465,
    smtp_security: "ssl",
    imap_host: "imap.126.com",
    imap_port: 993,
    imap_security: "ssl",
    note: "密码要填「客户端授权密码」，不是网页登录密码",
  },
  {
    key: "gmail",
    label: "Gmail",
    smtp_host: "smtp.gmail.com",
    smtp_port: 465,
    smtp_security: "ssl",
    imap_host: "imap.gmail.com",
    imap_port: 993,
    imap_security: "ssl",
    note: "需要「应用专用密码」（账号开了两步验证才有），普通密码会被拒",
  },
  {
    key: "outlook",
    label: "Outlook / Hotmail",
    smtp_host: "smtp-mail.outlook.com",
    smtp_port: 587,
    smtp_security: "start_tls",
    imap_host: "outlook.office365.com",
    imap_port: 993,
    imap_security: "ssl",
    note: "企业租户可能关掉了 SMTP AUTH，需要在管理员后台开",
  },
  {
    key: "icloud",
    label: "iCloud",
    smtp_host: "smtp.mail.me.com",
    smtp_port: 587,
    smtp_security: "start_tls",
    imap_host: "imap.mail.me.com",
    imap_port: 993,
    imap_security: "ssl",
    note: "必须在 Apple ID 里生成「App 专用密码」",
  },
  {
    key: "custom",
    label: "自定义 / 企业邮箱",
    smtp_host: "",
    smtp_port: 465,
    smtp_security: "ssl",
    imap_host: "",
    imap_port: 993,
    imap_security: "ssl",
    note: "问 IT 要 SMTP/IMAP 地址与端口；465 是 SSL，587 是 STARTTLS",
  },
];

function loadMail(): MockMailAccount[] {
  try {
    const raw = localStorage.getItem(MAIL_STORE);
    if (raw) return JSON.parse(raw) as MockMailAccount[];
  } catch {
    /* 存储坏了当没有 */
  }
  return [];
}

// ---------------------------------------------------------------- 通知（Bark）

const BARK_STORE = "macrpa.mock.bark";

interface MockBark {
  server: string;
  key: string;
  group: string;
  sound: string;
  level: string;
}

function loadBark(): MockBark {
  try {
    const raw = localStorage.getItem(BARK_STORE);
    if (raw) return JSON.parse(raw) as MockBark;
  } catch {
    /* 存储损坏当没配过 */
  }
  return { server: "", key: "", group: "", sound: "", level: "" };
}

/** 与 Rust 的 `mask()` 保持一致，否则预览和真机看到的掩码不一样 */
function maskKey(k: string): string {
  const chars = Array.from(k.trim());
  if (chars.length <= 8) return "…";
  return `${chars.slice(0, 3).join("")}…${chars.slice(-4).join("")}`;
}

function barkView(): BarkView {
  const b = loadBark();
  const key = b.key.trim();
  return {
    server: b.server,
    default_server: "https://api.day.app",
    has_key: key.length > 0,
    key_hint: key ? maskKey(key) : "",
    group: b.group,
    sound: b.sound,
    level: b.level,
  };
}

// ---------------------------------------------------------------- 群机器人

const WEBHOOK_STORE = "macrpa.mock.webhooks";

interface MockWebhook {
  id: string;
  kind: WebhookKind;
  name: string;
  url: string;
}

function loadWebhooks(): MockWebhook[] {
  try {
    const raw = localStorage.getItem(WEBHOOK_STORE);
    if (raw) return JSON.parse(raw) as MockWebhook[];
  } catch {
    /* 存储损坏当没配过 */
  }
  return [];
}

function storeWebhooks(list: MockWebhook[]) {
  localStorage.setItem(WEBHOOK_STORE, JSON.stringify(list));
}

const KIND_LABEL: Record<WebhookKind, string> = {
  wecom: "企业微信群机器人",
  feishu: "飞书自定义机器人",
  slack: "Slack Incoming Webhook",
};

/**
 * 掩码规则与 Rust 端 `settings::mask_url` 逐字符对齐：
 * 主机名 + `/…` + 尾部 4 位。两边不一致的话，预览和真机看到的
 * 掩码不同，排查时会以为是两个 bug。
 */
function maskUrl(url: string): string {
  const u = url.trim();
  if (!u) return "";
  const host = (u.split("://")[1] ?? u).split("/")[0] ?? "";
  const tail = Array.from(u).slice(-4).join("");
  return host ? `${host}/…${tail}` : `…${tail}`;
}

function webhookView(c: MockWebhook): WebhookView {
  return {
    id: c.id,
    kind: c.kind,
    kind_label: KIND_LABEL[c.kind] ?? c.kind,
    // 没起名就用平台名，和 Rust 的 `display_name()` 一致
    name: c.name.trim() || KIND_LABEL[c.kind] || c.kind,
    url_hint: maskUrl(c.url),
    has_url: c.url.trim().length > 0,
  };
}

function storeMail(accounts: MockMailAccount[]) {
  localStorage.setItem(MAIL_STORE, JSON.stringify(accounts));
}

function mailServerView(s: MockMailServer, isSmtp: boolean): EmailServerView {
  const port = s.port || (s.security === "ssl" ? (isSmtp ? 465 : 993) : isSmtp ? 587 : 143);
  return {
    host: s.host,
    port: s.port,
    security: s.security,
    security_label: s.security === "ssl" ? "SSL/TLS" : s.security === "start_tls" ? "STARTTLS" : "不加密",
    username: s.username,
    has_password: !!s.password,
    effective_port: port,
  };
}

/** 视图里绝不出现密码，规则与 Rust 端 `account_view` 一致 */
function mailViews(): EmailAccountView[] {
  return loadMail().map((a) => ({
    id: a.id,
    name: a.name,
    email: a.email,
    display_name: a.display_name,
    smtp: mailServerView(a.smtp, true),
    imap: a.imap ? mailServerView(a.imap, false) : null,
  }));
}

function mailView(): EmailView {
  return { accounts: mailViews(), presets: MOCK_MAIL_PRESETS };
}

function mailSlug(emailAddr: string): string {
  const out = emailAddr
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return out || "mail";
}

function saveMail(input: EmailAccountInput): EmailView {
  const email = (input.email ?? "").trim();
  if (!/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(email)) {
    throw new Error(`发件地址不合法：${email}`);
  }
  const checkHost = (h: string, proto: string) => {
    const host = (h ?? "").trim();
    if (!host) throw new Error(`${proto} 服务器地址不能为空`);
    if (host.includes(":") || host.includes("/")) {
      throw new Error(`服务器地址只要主机名，不要带端口或路径：${host}`);
    }
    return host;
  };

  const accounts = loadMail();
  const existing = input.id ? accounts.find((a) => a.id === input.id) : undefined;

  const merge = (
    srv: { host: string; port: number; security: MailSecurity; username: string },
    pw: string | null | undefined,
    old: MockMailServer | null | undefined,
    proto: string
  ): MockMailServer => {
    const password = pw && pw.length > 0 ? pw : old?.password ?? "";
    if (!password) throw new Error(`${proto} 的密码/授权码不能为空`);
    return {
      host: checkHost(srv.host, proto),
      port: Number(srv.port) || 0,
      security: srv.security,
      username: (srv.username ?? "").trim() || email,
      password,
    };
  };

  const smtp = merge(input.smtp, input.smtp_password, existing?.smtp, "SMTP");
  const imap = input.imap
    ? merge(input.imap, input.imap_password, existing?.imap, "IMAP")
    : null;

  const id = existing?.id ?? (() => {
    const base = mailSlug(email);
    if (!accounts.some((a) => a.id === base)) return base;
    for (let n = 2; n < 100; n++) {
      if (!accounts.some((a) => a.id === `${base}-${n}`)) return `${base}-${n}`;
    }
    return `${base}-${accounts.length + 1}`;
  })();

  if (accounts.some((a) => a.email.toLowerCase() === email.toLowerCase() && a.id !== id)) {
    throw new Error(`邮箱 ${email} 已经有账号了`);
  }

  const next: MockMailAccount = {
    id,
    name: (input.name ?? "").trim(),
    email,
    display_name: (input.display_name ?? "").trim(),
    smtp,
    imap,
  };
  const idx = accounts.findIndex((a) => a.id === id);
  if (idx >= 0) accounts[idx] = next;
  else accounts.push(next);
  storeMail(accounts);
  return mailView();
}

/** 预览模式不真连服务器：密码像授权码就给通过，短密码判失败 */
function testMail(id: string): EmailTestResult {
  const a = loadMail().find((x) => x.id === id);
  if (!a) throw new Error(`没有 id 为 ${id} 的账号`);
  const ok = a.smtp.password.length >= 6;
  return {
    smtp: {
      ok,
      ms: 180,
      message: ok
        ? `已连上 ${a.smtp.host}:${mailServerView(a.smtp, true).effective_port} 并完成登录`
        : "认证失败：多数邮箱要填「授权码 / 应用专用密码」，不是网页登录密码",
    },
    imap: a.imap
      ? {
          ok,
          ms: 220,
          message: ok
            ? `已连上 ${a.imap.host}:${mailServerView(a.imap, false).effective_port} 并打开收件箱`
            : "IMAP 登录被拒：确认已开启 IMAP 服务",
        }
      : null,
  };
}

/**
 * 浏览器预览里的「走系统代理」开关。
 *
 * 真实开关存在 `settings.json`（`use_system_proxy`），这里只在内存里保持，
 * 刷新页面回到默认值——预览模式本来就没有真网络请求，不需要持久化。
 */
let mockUseProxy = true;

/** 假装系统里配了 Clash 那一套，好让设置页的检测区有内容可显示 */
function mockNetwork(): NetworkView {
  return {
    use_system_proxy: mockUseProxy,
    proxy: {
      http: "http://127.0.0.1:7897",
      https: "http://127.0.0.1:7897",
      socks5: "socks5://127.0.0.1:7897",
      pac_url: null,
      auto_discovery: false,
      exceptions: ["127.0.0.1", "192.168.0.0/16", "10.0.0.0/8", "*.local"],
    },
    env_proxy: "http://127.0.0.1:56411",
    note: mockUseProxy
      ? "已开启：跟随系统代理"
      : "已关闭：所有出网请求直连，环境变量里的代理也不会用",
  };
}

/**
 * 给参数补上 snake_case 别名。
 *
 * Tauri v2 在真实后端按 `flowId` → `flow_id` 的规则映射命令参数，
 * 而 Mock 里各分支历史上两种写法混着用。统一在这里补一层，
 * 前端无论传 `flowId` 还是 `flow_id` 都能命中，也不会再出现
 * 「浏览器里好好的、打包后参数丢了」这种只在一边复现的问题。
 */
function withSnakeAliases(args: Record<string, unknown>): Record<string, unknown> {
  const out: Record<string, unknown> = { ...args };
  for (const [k, v] of Object.entries(args)) {
    const snake = k.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
    if (snake !== k && !(snake in out)) out[snake] = v;
    const camel = k.replace(/_([a-z])/g, (_, c: string) => c.toUpperCase());
    if (camel !== k && !(camel in out)) out[camel] = v;
  }
  return out;
}

export function mockInvoke<T>(cmd: string, rawArgs: Record<string, unknown> = {}): T {
  const args = withSnakeAliases(rawArgs);
  const flows = loadFlows();

  switch (cmd) {
    case "android_devices":
      return [] as unknown as T;
    case "permission_status":
      return {
        accessibility: false,
        screen_recording: false,
        screen_preflight: false,
        screen_probe: false,
        automation: false,
      } as unknown as T;

    case "request_permission":
      return { accessibility: false, screen_recording: false, automation: false } as unknown as T;

    case "permission_detail":
      // 浏览器里没有 TCC，给一份"诚实说明"而不是伪造一个已授权
      return {
        accessibility: false,
        ax_api: false,
        ax_probe: false,
        screen_recording: false,
        screen_preflight: false,
        screen_probe: false,
        automation: false,
        automation_state: "undetermined",
        automation_label: "尚未申请",
        executable: "（浏览器预览，没有进程级权限）",
        app_bundle: "",
        translocated: false,
        signature: "unknown",
        cdhash: "",
        hint: "浏览器预览模式拿不到系统权限，权限相关功能请用 npm run tauri:dev 或打包后的 App 验证。",
      } as unknown as T;

    case "request_automation":
      return "unknown" as unknown as T;

    case "repair_permission":
      throw new Error("浏览器预览模式下无法申请系统权限，请用桌面端");

    case "restart_app":
      // 浏览器里刷新一下就是"重启"，方便走这条交互
      if (typeof location !== "undefined") location.reload();
      return undefined as unknown as T;

    case "open_privacy_pane":
      throw new Error("浏览器预览模式下无法打开系统设置面板，请用 npm run tauri:dev 启动桌面端");

    case "list_apps":
      return FAKE_APPS as unknown as T;

    case "list_installed_apps":
      return MOCK_INSTALLED_APPS as unknown as T;

    case "app_meta":
      return {
        version: "1.0.0",
        data_dir: "（浏览器预览：localStorage）",
        flows_dir: "（浏览器预览：localStorage）",
        os_version: "预览模式",
      } as unknown as T;

    case "cursor_position":
      return { x: 640, y: 400 } as unknown as T;

    // 浏览器预览里假装系统配了 Clash 那套代理，好让设置页的检测区有东西可显示
    case "get_network_settings":
    case "refresh_system_proxy":
      return mockNetwork() as unknown as T;

    case "save_network_settings":
      mockUseProxy = Boolean(args.useSystemProxy ?? args.use_system_proxy);
      return mockNetwork() as unknown as T;

    case "open_external": {
      const url = String(args.url ?? "");
      if (!/^https?:\/\//i.test(url)) throw new Error(`只支持 http/https 链接：${url}`);
      window.open(url, "_blank", "noopener,noreferrer");
      return undefined as unknown as T;
    }

    case "snapshot_app":
    case "snapshot_at":
      return fakeSnapshot() as unknown as T;

    case "pick":
      return fakePick() as unknown as T;

    case "list_flows":
      return flows.map<FlowSummary>((f) => ({
        id: f.id,
        name: f.name,
        description: f.description,
        node_count: f.nodes.length,
        // 与 Rust 端 list_flows 一致：取第一个触发器的描述，没有则「手动」
        trigger: f.triggers.length ? triggerSummary(f.triggers[0]) : "手动",
      })) as unknown as T;

    case "get_flow": {
      const f = flows.find((x) => x.id === args.id);
      if (!f) throw new Error(`流程不存在：${String(args.id)}`);
      return structuredClone(f) as unknown as T;
    }

    case "create_flow": {
      const id = `flow-${Math.random().toString(16).slice(2, 10)}`;
      const flow: Flow = {
        id,
        name: String(args.name ?? "未命名流程"),
        version: 1,
        description: "",
        variables: [],
        entry: "start",
        triggers: [],
        nodes: [
          {
            id: "start",
            label: "开始",
            type: "set_var",
            name: "value",
            value: "",
            retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
            on_error: "abort",
            position: [80, 60],
          },
        ],
        edges: [],
      };
      storeFlows([...flows, flow]);
      return structuredClone(flow) as unknown as T;
    }

    case "save_flow": {
      const flow = args.flow as Flow;
      const idx = flows.findIndex((x) => x.id === flow.id);
      // 与后端一致：内容真的变了才存档，避免"运行前保存"把编辑历史挤掉
      const changed = idx < 0 || JSON.stringify(flows[idx]) !== JSON.stringify(flow);
      if (idx >= 0) flows[idx] = flow;
      else flows.push(flow);
      storeFlows(flows);
      if (changed) mockSnapshot(flow.id, flow, null);
      return undefined as unknown as T;
    }

    case "save_flow_layout": {
      // 与后端一致：只改坐标、不建快照、节点不存在就跳过
      const f = flows.find((x) => x.id === args.id);
      if (!f) throw new Error(`流程不存在：${String(args.id)}`);
      const layout = (args.layout as { id: string; x: number; y: number }[]) ?? [];
      let hit = 0;
      for (const l of layout) {
        const n = f.nodes.find((x) => x.id === l.id);
        if (!n) continue;
        n.position = [l.x, l.y];
        hit += 1;
      }
      if (hit > 0) storeFlows(flows);
      return hit as unknown as T;
    }

    case "delete_flow": {
      storeFlows(flows.filter((f) => f.id !== args.id));
      const t = loadTree();
      delete t.place[String(args.id)];
      storeTree(t);
      return undefined as unknown as T;
    }

    // ---- 流程工作目录（目录树）----
    case "flow_tree":
      return treeOf(loadTree()) as unknown as T;

    case "create_folder": {
      const t = loadTree();
      const name = String(args.name ?? "").trim();
      if (!name) throw new Error("文件夹名不能为空");
      const parent = String(args.parent ?? "");
      const rel = parent ? `${parent}/${name}` : name;
      if (t.folders.includes(rel)) throw new Error(`「${name}」已经存在`);
      t.folders.push(rel);
      storeTree(t);
      return treeOf(t) as unknown as T;
    }

    case "delete_folder": {
      const t = loadTree();
      const rel = String(args.rel ?? "");
      const inside = Object.entries(t.place).filter(([, v]) => v === rel || v.startsWith(`${rel}/`));
      if (inside.length && !args.recursive) {
        throw new Error(`「${rel}」里还有 ${inside.length} 条流程`);
      }
      for (const [id] of inside) delete t.place[id];
      storeFlows(flows.filter((f) => !inside.some(([id]) => id === f.id)));
      t.folders = t.folders.filter((f) => f !== rel && !f.startsWith(`${rel}/`));
      storeTree(t);
      return treeOf(t) as unknown as T;
    }

    case "move_flow": {
      const t = loadTree();
      const id = String(args.flowId ?? args.flow_id ?? "");
      const target = String(args.targetDir ?? args.target_dir ?? "");
      if (target && !t.folders.includes(target)) throw new Error(`目标文件夹不存在：${target}`);
      t.place[id] = target;
      storeTree(t);
      return treeOf(t) as unknown as T;
    }

    // ---- 目录树右键菜单 ----
    case "create_flow_in": {
      const t = loadTree();
      const parent = String(args.parent ?? "");
      if (parent && !t.folders.includes(parent)) throw new Error(`文件夹不存在：${parent}`);
      const base = String(args.name ?? "").trim() || "未命名流程";
      let name = base;
      for (let n = 2; flows.some((f) => f.name === name) && n < 999; n += 1) name = `${base} ${n}`;
      const id = `flow-${Math.random().toString(16).slice(2, 10)}`;
      const flow: Flow = {
        id,
        name,
        version: 1,
        description: "",
        variables: [],
        entry: "start",
        triggers: [],
        nodes: [
          {
            id: "start",
            label: "开始",
            type: "set_var",
            name: "value",
            value: "",
            retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
            on_error: "abort",
            position: [80, 60],
          },
        ],
        edges: [],
      };
      storeFlows([...flows, flow]);
      if (parent) t.place[id] = parent;
      storeTree(t);
      return structuredClone(flow) as unknown as T;
    }

    case "duplicate_flow": {
      const src = flows.find((x) => x.id === args.flowId);
      if (!src) throw new Error(`流程不存在：${String(args.flowId)}`);
      const t = loadTree();
      const target = String(args.targetDir ?? "");
      if (target && !t.folders.includes(target)) throw new Error(`目标文件夹不存在：${target}`);
      const base = `${src.name} 副本`;
      let name = base;
      for (let n = 2; flows.some((f) => f.name === name) && n < 999; n += 1) name = `${base} ${n}`;
      const copy: Flow = {
        ...structuredClone(src),
        id: `flow-${Math.random().toString(16).slice(2, 10)}`,
        name,
      };
      storeFlows([...flows, copy]);
      if (target) t.place[copy.id] = target;
      storeTree(t);
      return structuredClone(copy) as unknown as T;
    }

    case "rename_flow": {
      const id = String(args.flowId ?? "");
      const name = String(args.name ?? "").trim();
      if (!name) throw new Error("名字不能为空");
      const idx = flows.findIndex((f) => f.id === id);
      if (idx < 0) throw new Error(`流程不存在：${id}`);
      if (flows.some((f) => f.id !== id && f.name === name)) {
        throw new Error(`已经有叫「${name}」的流程了`);
      }
      flows[idx] = { ...flows[idx], name };
      storeFlows(flows);
      return undefined as unknown as T;
    }

    case "rename_folder": {
      const t = loadTree();
      const rel = String(args.rel ?? "");
      const name = String(args.name ?? "").trim();
      if (!rel) throw new Error("不能重命名工作目录本身");
      if (!name) throw new Error("文件夹名不能为空");
      const parent = rel.includes("/") ? rel.slice(0, rel.lastIndexOf("/")) : "";
      const next = parent ? `${parent}/${name}` : name;
      if (t.folders.includes(next)) throw new Error(`「${name}」已经存在`);
      t.folders = t.folders.map((f) => {
        if (f === rel) return next;
        if (f.startsWith(`${rel}/`)) return `${next}${f.slice(rel.length)}`;
        return f;
      });
      for (const [id, place] of Object.entries(t.place)) {
        if (place === rel) t.place[id] = next;
        else if (place.startsWith(`${rel}/`)) t.place[id] = `${next}${place.slice(rel.length)}`;
      }
      storeTree(t);
      return treeOf(t) as unknown as T;
    }

    case "set_workspace_root": {
      const p = args.path;
      // 浏览器里没有系统目录选择器：说清楚，别让按钮看起来是坏的
      if (typeof p !== "string" || !p.trim()) {
        throw new Error("浏览器预览模式下无法打开系统目录选择器，请用 npm run tauri:dev 启动桌面端");
      }
      const t = loadTree();
      t.root = p.trim();
      storeTree(t);
      return treeOf(t) as unknown as T;
    }

    case "reveal_path":
      throw new Error("浏览器预览模式下无法打开访达，请用 npm run tauri:dev 启动桌面端");

    case "export_flow": {
      const f = flows.find((x) => x.id === args.id);
      if (!f) throw new Error(`流程不存在：${String(args.id)}`);
      // 浏览器里不能真的写盘，只把"会写到哪"如实回给界面。
      // 真机上是后端落盘后返回真实路径。
      return String(args.path ?? `~/Downloads/${f.name.replace(/[/\\:*?"<>|]/g, "-")}.macrpa.json`) as unknown as T;
    }

    case "import_flow": {
      let f: Flow;
      try {
        f = JSON.parse(String(args.json)) as Flow;
      } catch (e) {
        throw new Error(`不是合法的流程 JSON：${(e as Error).message}`);
      }
      if (!f || typeof f.id !== "string" || !Array.isArray(f.nodes)) {
        throw new Error("不是合法的流程 JSON：缺少 id / nodes");
      }
      // 与后端一致：id 撞了就换 id 并改名，绝不覆盖已有流程
      if (flows.some((x) => x.id === f.id)) {
        const base = f.id;
        let n = 2;
        while (flows.some((x) => x.id === f.id)) {
          f.id = `${base}-import${n}`;
          n += 1;
        }
        f.name = `${f.name}（导入）`;
      }
      storeFlows([...flows, f]);
      mockSnapshot(f.id, f, "导入");
      return structuredClone(f) as unknown as T;
    }

    case "validate_flow": {
      const flow = args.flow as Flow;
      return validate(flow) as unknown as T;
    }

    case "run_flow": {
      const f = flows.find((x) => x.id === args.id);
      if (!f) throw new Error(`流程不存在：${String(args.id)}`);
      const startFrom = args.start_from as string | null | undefined;
      const dryRun = Boolean(args.dry_run);
      const stopAfter = (args.stop_after as string | null | undefined) ?? null;
      // 断点现在是规格对象（条件/计数/日志），mock 只关心停在哪个节点
      const breakpoints = ((args.breakpoints as { node_id: string }[] | undefined) ?? []).map(
        (b) => b.node_id
      );
      const debugMode = Boolean(args.debug);
      const runParams = (args.params as Record<string, string> | null | undefined) ?? null;

      // 断点：真机停在节点**执行前**，所以这里的"暂停变量"= 跑到它之前为止的变量
      const firstBp = debugMode ? f.entry : breakpoints[0] ?? null;

      // 浏览器里所有节点都是瞬时返回，运行会在一帧内结束——「停止」按钮
      // 根本来不及出现，也就没法验证中止链路。所以这里留一个 400ms 的模拟窗口，
      // 期间 cancel_flow 可以把这次运行提前收尾成 cancelled。
      // 真机上中止由引擎在节点边界协作式检查，语义一致。
      MOCK_RUNNING.add(f.id);
      MOCK_CANCEL.delete(f.id);
      MOCK_PAUSE.delete(f.id);
      MOCK_PROGRESS.set(f.id, {
        current: f.entry,
        done: [],
        failed: null,
        finished: false,
      });
      return new Promise<T>((resolve) => {
        const finish = (report: RunReport) => {
          MOCK_RUNNING.delete(f.id);
          MOCK_CANCEL.delete(f.id);
          MOCK_PAUSE.delete(f.id);
          MOCK_PROGRESS.set(f.id, {
            current: null,
            done: report.steps.filter((s) => s.status === "ok").map((s) => s.node_id),
            failed: report.steps.find((s) => s.status === "failed")?.node_id ?? null,
            finished: true,
          });
          storeRuns([report, ...loadRuns()]);
          resolve(report as unknown as T);
        };
        const timer = setTimeout(() => {
          clearInterval(tick);
          if (firstBp) {
            // 停下来等指令：这次 run_flow 先不 resolve
            const partial = simulateRun(f, startFrom, dryRun, { stopBefore: firstBp, params: runParams });
            MOCK_PAUSE.set(f.id, {
              nodeId: firstBp,
              variables: partial.variables,
              finish: () =>
                finish(simulateRun(f, startFrom, dryRun, { stopAfter: stopAfter ?? undefined, params: runParams })),
              abort: () => finish(cancelledReport(f)),
            });
            return;
          }
          finish(simulateRun(f, startFrom, dryRun, { stopAfter: stopAfter ?? undefined, params: runParams }));
        }, 400);
        const tick = setInterval(() => {
          if (!MOCK_CANCEL.has(f.id)) return;
          clearInterval(tick);
          clearTimeout(timer);
          finish(cancelledReport(f));
        }, 40);
      }) as unknown as T;
    }

    case "cancel_flow": {
      // 返回 false = 这条流程没在跑（真机上对应"刚跑完"，界面据此提示"已经结束了"）
      const id = String(args.flow_id);
      // 卡在断点上时也要能停：真机上由 debug.cancel 放出阻塞的线程
      const paused = MOCK_PAUSE.get(id);
      if (paused) {
        MOCK_PAUSE.delete(id);
        paused.abort();
        return true as unknown as T;
      }
      if (!MOCK_RUNNING.has(id)) return false as unknown as T;
      MOCK_CANCEL.add(id);
      return true as unknown as T;
    }

    case "debug_state": {
      const id = String(args.flow_id);
      const p = MOCK_PAUSE.get(id);
      if (!p) {
        return { paused: false, node_id: null, variables: {} } as unknown as T;
      }
      return { paused: true, node_id: p.nodeId, variables: p.variables } as unknown as T;
    }

    case "debug_set_var": {
      // 浏览器 mock：改到暂停快照上，让界面能看到"改完的样子"
      const flowId = String(args.flow_id ?? "");
      const p = MOCK_PAUSE.get(flowId);
      if (!p) return false as unknown as T;
      const name = String(args.name ?? "");
      const raw = args.value;
      p.variables[name] =
        typeof raw === "number" || typeof raw === "boolean" ? raw : String(raw ?? "");
      return true as unknown as T;
    }

    case "debug_resume": {
      const id = String(args.flow_id);
      const p = MOCK_PAUSE.get(id);
      if (!p) return false as unknown as T;
      MOCK_PAUSE.delete(id);
      p.finish();
      return true as unknown as T;
    }

    case "run_progress": {
      const id = String(args.flow_id);
      return (MOCK_PROGRESS.get(id) ?? {
        current: null,
        done: [],
        failed: null,
        finished: false,
      }) as unknown as T;
    }

    case "list_runs":
      return loadRuns() as unknown as T;

    // ---- AI 设置：浏览器里用 localStorage 模拟，行为与后端保持一致 ----
    case "get_ai_settings":
      return mockAiView() as unknown as T;

    case "save_ai_settings": {
      const cur = loadAi();
      // 三态与后端一致：undefined/null = 保持原样，"" = 清除，其它 = 覆盖；
      // timeout_secs 0 = 恢复默认。
      const one = (oldVal: string | null | undefined, v: unknown): string | null => {
        if (v === undefined || v === null) return oldVal ?? null;
        const t = String(v).trim();
        return t === "" ? null : t;
      };
      const t = args.timeout_secs;
      const next = {
        base_url: one(cur.base_url, args.base_url),
        model: one(cur.model, args.model),
        timeout_secs:
          t === undefined || t === null
            ? cur.timeout_secs
            : Number(t) === 0
              ? null
              : Number(t),
        api_key:
          args.api_key === undefined || args.api_key === null
            ? cur.api_key
            : String(args.api_key).trim() || null,
        image: applyEp(cur.image, withSnakeAliases((args.image ?? {}) as Record<string, unknown>)),
        video: applyEp(cur.video, withSnakeAliases((args.video ?? {}) as Record<string, unknown>)),
        embed: applyEp(cur.embed, withSnakeAliases((args.embed ?? {}) as Record<string, unknown>)),
        ocr: applyEp(cur.ocr, withSnakeAliases((args.ocr ?? {}) as Record<string, unknown>)),
        assistant_models: cur.assistant_models,
      };
      localStorage.setItem(LS_AI, JSON.stringify(next));
      return mockAiView() as unknown as T;
    }

    case "save_assistant_models": {
      const cur = loadAi();
      const old = cur.assistant_models ?? [];
      // 与后端一致：缺省 apiKey = 保留原值，"" = 清除，其它 = 覆盖
      const models = ((args.models ?? []) as Array<Record<string, unknown>>)
        .filter((m) => String(m.model ?? "").trim() !== "")
        .map((m) => {
          const id = String(m.id ?? "");
          const key =
            m.apiKey === undefined || m.apiKey === null
              ? old.find((p) => p.id === id)?.api_key ?? null
              : String(m.apiKey).trim() || null;
          return {
            id,
            name: String(m.name ?? ""),
            base_url: String(m.baseUrl ?? "").trim() || null,
            model: String(m.model ?? "").trim(),
            api_key: key,
          };
        });
      localStorage.setItem(LS_AI, JSON.stringify({ ...cur, assistant_models: models }));
      return mockAiView() as unknown as T;
    }

    case "test_ai_connection": {
      const cfg = loadAi();
      if (!cfg.api_key) {
        throw new Error(
          "未配置 AI API Key：打开「设置 → AI」填写，或设置环境变量 OPENAI_API_KEY"
        );
      }
      return {
        model: cfg.model || "gpt-4o-mini",
        latency_ms: 420,
        reply: "可用",
      } as unknown as T;
    }

    // ---- 百度翻译：三态与后端一致 ----
    case "get_baidu_settings":
      return mockBaiduView() as unknown as T;

    case "save_baidu_settings": {
      const cur = loadBaidu();
      const one = (oldVal: string | null, v: unknown): string | null => {
        if (v === undefined || v === null) return oldVal;
        const t = String(v).trim();
        return t === "" ? null : t;
      };
      const next: MockBaidu = {
        appid: one(cur.appid, args.appid),
        secret: one(cur.secret, args.secret),
        api_key: one(cur.api_key, args.apiKey),
      };
      localStorage.setItem(LS_BAIDU, JSON.stringify(next));
      return mockBaiduView() as unknown as T;
    }

    case "test_baidu_translate": {
      const cfg = loadBaidu();
      if (!cfg.appid?.trim() || (!cfg.secret?.trim() && !cfg.api_key?.trim())) {
        throw new Error("未配置百度翻译 APPID / 密钥：在「设置 → AI → 百度翻译」里填写");
      }
      return {
        text: "Hello",
        latency_ms: 380,
        mode: cfg.secret?.trim() ? "nmt" : "llm",
      } as unknown as T;
    }

    // ---- AI小助手：预览模式下返回演示数据，验证界面交互 ----
    case "assistant_chat": {
      const msg = String(args.message ?? "");
      const imgs = (args.images ?? []) as string[];
      // 选中的模型：预览里用来验证"下拉确实传到了后端"
      const picked = (loadAi().assistant_models ?? []).find((p) => p.id === args.modelId);
      const model = picked?.model ?? "mock-model";
      const sawImages =
        imgs.length > 0 ? `\n\n（收到 ${imgs.length} 张图片，已按多模态消息解析）` : "";
      // 演示：需求里带"流程/自动"字样时给一个 build_flow 动作卡片
      if (/流程|自动|搭建/.test(msg)) {
        return {
          text: `好的，我来帮你搭一条流程：先打开访达，再发一条通知确认跑完。点下方按钮生成。${sawImages}`,
          action: {
            type: "build_flow",
            requirement: msg,
          },
          model,
        } as unknown as T;
      }
      // 真机返回的是 Markdown，预览也照这个格式回，才看得出渲染效果
      return {
        text: [
          "（预览模式）我是 **MacRPA AI小助手**，可以做三件事：",
          "",
          "- 按需求**搭流程**：直接生成可编辑的节点和连线",
          "- **修流程**：贴上报错，我改 JSON 并解释原因",
          "- **讲用法**：节点参数、插件工具怎么填",
          "",
          "比如：",
          "",
          "```json",
          '{ "type": "notify", "title": "跑完了", "body": "共处理 $count 行" }',
          "```",
          "",
          "> 想要哪一步，直接说需求就行。",
        ].join("\n") + sawImages,
        action: { type: "chat" },
        model,
      } as unknown as T;
    }

    case "assistant_build_flow": {
      return {
        explanation: "（预览模式演示）两步：打开访达 → 发通知。",
        issues: [],
        saved_path: null,
        saved_note: null,
        model: "Qwen/Qwen2.5-7B-Instruct",
        model_switched_from: null,
        flow: {
          id: "ai-mock",
          name: "AI 演示流程",
          version: 1,
          description: "AI小助手生成的演示流程",
          variables: [],
          entry: "n1",
          nodes: [
            { id: "n1", label: "打开访达", type: "open_app", bundle_id: "com.apple.finder", wait_ms: 3000 },
            { id: "n2", label: "通知", type: "notify", title: "MacRPA", body: "演示流程跑完了" },
          ],
          edges: [{ from: "n1", to: "n2" }],
          triggers: [{ type: "manual" }],
        },
      } as unknown as T;
    }

    case "assistant_fix_flow": {
      const f = args.flow as Flow;
      return {
        explanation: "（预览模式演示）看起来是目标元素没定位到，建议加一个「等待元素」。",
        issues: [],
        saved_path: null,
        saved_note: null,
        model: "Qwen/Qwen2.5-7B-Instruct",
        model_switched_from: null,
        flow: f,
      } as unknown as T;
    }

    case "assistant_diagnose": {
      return {
        diagnosis:
          "（预览模式演示）最可能的原因：目标窗口还没画出来就去找元素。\n建议：在点击节点前加一个「等待元素」，超时给 5000ms。",
      } as unknown as T;
    }

    // ---- 版本快照：浏览器里用 localStorage 模拟，恢复行为与后端一致 ----
    case "list_snapshots": {
      const all = loadSnapshots();
      return (all[String(args.flow_id)] ?? []).map((s) => s.meta) as unknown as T;
    }

    case "create_snapshot": {
      const flowId = String(args.flow_id);
      const f = flows.find((x) => x.id === flowId);
      if (!f) throw new Error(`流程不存在：${flowId}`);
      const meta = mockSnapshot(flowId, f, (args.reason as string | null) ?? null);
      return meta as unknown as T;
    }

    case "restore_snapshot": {
      const flowId = String(args.flow_id);
      const snapId = String(args.snapshot_id);
      const all = loadSnapshots();
      const found = (all[flowId] ?? []).find((s) => s.meta.id === snapId);
      if (!found) throw new Error(`快照 ${snapId} 不存在`);

      // 和后端一样：覆盖之前先把当前状态存一份，让"恢复错了"也能退回去
      const current = flows.find((x) => x.id === flowId);
      if (current) mockSnapshot(flowId, current, "恢复前自动存档");

      const restored = found.flow;
      const idx = flows.findIndex((x) => x.id === flowId);
      if (idx >= 0) flows[idx] = restored;
      else flows.push(restored);
      storeFlows(flows);
      return restored as unknown as T;
    }

    // ---- 定时任务：浏览器里只模拟"已安装"状态，不碰 launchd ----
    case "describe_cron":
      return describeCron(String(args.expr ?? "")) as unknown as T;

    case "list_schedules": {
      const installed = loadInstalled();
      const out = flows.flatMap((f) =>
        f.triggers.map((t, i) => {
          const schedulable = t.type !== "manual" && t.type !== "hotkey";
          const label = schedLabel(f.id, i);
          return {
            flow_id: f.id,
            flow_name: f.name,
            index: i,
            kind: t.type,
            summary: triggerSummary(t),
            summary_en: triggerSummaryEn(t),
            schedulable,
            reason: schedulable
              ? null
              : t.type === "manual"
              ? "手动触发不需要安装定时任务"
              : "热键由应用常驻监听，不能装成 launchd 任务（在「热键服务」里打开开关即可生效）",
            reason_en: schedulable
              ? null
              : t.type === "manual"
              ? "Manual triggers need no launchd job"
              : "Hotkeys are watched by the running app, not by launchd (flip the switch under Hotkey service)",
            label,
            plist_path: schedulable ? `~/Library/LaunchAgents/${label}.plist` : "",
            plist_exists: installed.includes(`${f.id}#${i}`),
            installed: installed.includes(`${f.id}#${i}`),
          };
        })
      );
      return out as unknown as T;
    }

    case "preview_schedule": {
      const f = flows.find((x) => x.id === args.flowId);
      if (!f) throw new Error("流程不存在");
      const t = f.triggers[Number(args.index)];
      if (!t) throw new Error("触发器不存在");
      return mockPlist(f.id, Number(args.index), t) as unknown as T;
    }

    case "install_schedule": {
      const key = `${args.flowId}#${args.index}`;
      const list = loadInstalled();
      if (!list.includes(key)) {
        list.push(key);
        storeInstalled(list);
      }
      const f = flows.find((x) => x.id === args.flowId);
      if (!f) throw new Error("流程不存在");
      const t = f.triggers[Number(args.index)];
      const label = schedLabel(f.id, Number(args.index));
      return {
        flow_id: f.id,
        flow_name: f.name,
        index: Number(args.index),
        kind: t?.type ?? "manual",
        summary: t ? triggerSummary(t) : "",
        summary_en: t ? triggerSummaryEn(t) : "",
        schedulable: true,
        reason: null,
        reason_en: null,
        label,
        plist_path: `~/Library/LaunchAgents/${label}.plist`,
        plist_exists: true,
        installed: true,
      } as unknown as T;
    }

    case "uninstall_schedule": {
      const key = `${args.flowId}#${args.index}`;
      storeInstalled(loadInstalled().filter((k) => k !== key));
      return undefined as unknown as T;
    }

    case "run_schedule_now": {
      const f = flows.find((x) => x.id === args.flowId);
      if (!f) throw new Error("流程不存在");
      const report = simulateRun(f);
      storeRuns([report, ...loadRuns()]);
      const failed = report.steps.filter((s) => s.status === "failed").length;
      const status =
        report.status === "completed" ? "成功" : report.status === "paused" ? "已暂停" : "失败";
      return `${status} · ${report.steps.length} 步（失败 ${failed}）· ${report.duration_ms} ms` as unknown as T;
    }

    // ---- 热键：只模拟开关与注册结果（没有 CGEventTap，按不出真实事件） ----
    case "describe_hotkey":
      return parseHotkey(String(args.combo ?? "")) as unknown as T;

    case "hotkey_status":
      return mockHotkeyStatus(flows) as unknown as T;

    case "set_hotkeys_enabled": {
      const st = loadHotkeyState();
      const next = Boolean(args.enabled);
      if (next) {
        const info = mockHotkeyStatus(flows);
        if (!info.bindings.length) {
          throw new Error("没有任何热键触发器。先在下面给某个流程加一个「热键」触发器。");
        }
        if (!info.active) {
          throw new Error(
            `没有可用的热键：${info.bindings[0]?.detail ?? "组合键不可用"}`
          );
        }
      }
      st.running = next;
      st.autostart = next;
      storeHotkeyState(st);
      return mockHotkeyStatus(flows) as unknown as T;
    }

    case "reload_hotkeys":
      return mockHotkeyStatus(flows) as unknown as T;

    // ---- 登录项：预览模式用 localStorage 模拟那一个 plist ----
    case "login_item_status":
      return loginItemStatus() as unknown as T;

    case "set_login_item": {
      const on = Boolean(args.enabled);
      localStorage.setItem("macrpa.mock.loginItem", on ? "1" : "0");
      return loginItemStatus() as unknown as T;
    }

    // ---- 邮件：校验规则与 Rust 端逐条对齐 ----
    case "email_accounts":
      return mailView() as unknown as T;

    case "save_email_account":
      return saveMail(args.input as EmailAccountInput) as unknown as T;

    case "remove_email_account": {
      const id = String(args.id ?? "");
      const accounts = loadMail();
      const next = accounts.filter((a) => a.id !== id);
      if (next.length === accounts.length) throw new Error(`没有 id 为 ${id} 的账号`);
      storeMail(next);
      return mailView() as unknown as T;
    }

    case "test_email_account":
      return testMail(String(args.id ?? "")) as unknown as T;

    case "send_test_email": {
      const id = String(args.id ?? "");
      const a = loadMail().find((x) => x.id === id);
      if (!a) throw new Error(`没有 id 为 ${id} 的账号`);
      // 预览模式不真发信，只把"如果发了会怎样"说清楚
      return `250 OK queued（预览模式，未真发）→ ${String(args.to || a.email)}` as unknown as T;
    }

    // ---- 通知（Bark 推送）----
    // 掩码规则与 Rust 端 `settings::mask` 一致：前 3 位 + … + 后 4 位
    case "bark_view":
      return barkView() as unknown as T;

    case "save_bark": {
      const cur = loadBark();
      const key = args.key as string | null | undefined;
      const next: MockBark = {
        server: String(args.server ?? "").trim().replace(/\/+$/, ""),
        // null / undefined = 保留原来的（界面只有掩码，回传不了明文）
        key: key === null || key === undefined ? cur.key : String(key).trim(),
        group: String(args.group ?? "").trim(),
        sound: String(args.sound ?? "").trim(),
        level: String(args.level ?? "").trim(),
      };
      localStorage.setItem(BARK_STORE, JSON.stringify(next));
      return barkView() as unknown as T;
    }

    case "test_bark": {
      const b = loadBark();
      if (!b.key.trim()) {
        throw new Error("Bark 没配设备 Key：到「设置 → 通知」填一次，或在节点里单独填");
      }
      // 预览模式不真发，但把"发到哪台"说清楚，方便确认配置对了
      return `已送达（预览模式，未真发）→ ${b.server || "https://api.day.app"}` as unknown as T;
    }

    // ---- 群机器人（企业微信 / 飞书 / Slack）----
    case "webhooks_view":
      return loadWebhooks().map(webhookView) as unknown as T;

    case "save_webhook": {
      const list = loadWebhooks();
      const id = String(args.id ?? "").trim();
      const url = args.url === null || args.url === undefined ? null : String(args.url).trim();
      const name = String(args.name ?? "").trim();
      const kind = String(args.kind ?? "wecom") as WebhookKind;

      if (!id) {
        if (!url) throw new Error("新建通道必须填 Webhook 地址");
        list.push({ id: `wh-${Date.now().toString(36)}`, kind, name, url });
      } else {
        const cur = list.find((c) => c.id === id);
        if (!cur) throw new Error(`找不到通道「${id}」`);
        cur.kind = kind;
        cur.name = name;
        if (url !== null) cur.url = url;
        if (!cur.url.trim()) throw new Error("Webhook 地址不能为空");
      }
      storeWebhooks(list);
      return list.map(webhookView) as unknown as T;
    }

    case "delete_webhook": {
      const id = String(args.id ?? "");
      const list = loadWebhooks();
      const next = list.filter((c) => c.id !== id);
      if (next.length === list.length) throw new Error(`找不到通道「${id}」`);
      storeWebhooks(next);
      return next.map(webhookView) as unknown as T;
    }

    case "test_webhook": {
      const id = String(args.id ?? "");
      const ch = loadWebhooks().find((c) => c.id === id);
      if (!ch) throw new Error(`找不到通道「${id}」`);
      if (!ch.url.trim()) throw new Error("这个通道还没填地址");
      // 预览模式不真发，但把"发到哪个群"说清楚
      return `已推送（预览模式，未真发）→ ${ch.name || ch.kind}` as unknown as T;
    }

    // ---- 插件市场（MCP）：校验规则与 Rust 端逐条对齐 ----
    case "mcp_market":
      return mockMcpMarket() as unknown as T;

    case "install_mcp_server": {
      const catalogId = String(args.catalogId ?? "");
      const values = (args.values ?? {}) as Record<string, string>;
      const entry = MOCK_MCP_CATALOG.find((e) => e.id === catalogId);
      if (!entry) throw new Error(`市场里没有 ${catalogId} 这个插件`);
      for (const i of entry.inputs) {
        if (i.required && !(values[i.key] ?? "").trim()) {
          throw new Error(`缺少必填项：${i.label}`);
        }
      }
      const servers = loadMcpServers();
      if (servers.some((s) => s.id === entry.id)) {
        throw new Error(`「${entry.name}」已经装过了（${entry.id}）`);
      }
      const fresh = probeServer(
        newServer(
          entry.id,
          entry.name,
          entry.summary,
          fillTransport(entry.transport, values),
          entry.id
        )
      );
      storeMcpServers([...servers, fresh]);
      return mockMcpMarket() as unknown as T;
    }

    case "add_mcp_server": {
      const s = (args.server ?? {}) as Record<string, string>;
      const name = (s.name ?? "").trim();
      if (!name) throw new Error("给这个插件起个名字");
      const lines = (t?: string) =>
        (t ?? "")
          .split("\n")
          .map((x) => x.trim())
          .filter(Boolean);

      let transport: McpTransport;
      if (s.kind === "http") {
        const url = (s.url ?? "").trim();
        if (!/^https?:\/\//.test(url)) {
          throw new Error(`远端 MCP 地址必须以 http:// 或 https:// 开头：${url}`);
        }
        transport = { kind: "http", url, headers: lines(s.headers) };
      } else {
        const command = (s.command ?? "").trim();
        if (!command) throw new Error("没有填启动命令（例如 npx / uvx）");
        const env: Record<string, string> = {};
        for (const line of lines(s.env)) {
          const at = line.indexOf("=");
          if (at < 0) throw new Error(`环境变量要写成 KEY=VALUE：${line}`);
          env[line.slice(0, at).trim()] = line.slice(at + 1).trim();
        }
        transport = {
          kind: "stdio",
          command,
          args: (s.args ?? "").split(/\s+/).filter(Boolean),
          env,
        };
      }

      const servers = loadMcpServers();
      let id =
        name
          .toLowerCase()
          .replace(/[^a-z0-9]+/g, "-")
          .replace(/^-+|-+$/g, "") || "mcp";
      if (servers.some((x) => x.id === id)) {
        let n = 2;
        while (servers.some((x) => x.id === `${id}-${n}`)) n += 1;
        id = `${id}-${n}`;
      }
      storeMcpServers([
        ...servers,
        probeServer(newServer(id, name, "", transport, null)),
      ]);
      return mockMcpMarket() as unknown as T;
    }

    case "remove_mcp_server": {
      const id = String(args.id ?? "");
      const servers = loadMcpServers();
      if (!servers.some((s) => s.id === id)) throw new Error(`没有 id 为 ${id} 的插件`);
      storeMcpServers(servers.filter((s) => s.id !== id));
      return mockMcpMarket() as unknown as T;
    }

    case "set_mcp_enabled": {
      const id = String(args.id ?? "");
      const servers = loadMcpServers();
      const hit = servers.find((s) => s.id === id);
      if (!hit) throw new Error(`没有 id 为 ${id} 的插件`);
      hit.enabled = Boolean(args.enabled);
      storeMcpServers(servers);
      return mockMcpMarket() as unknown as T;
    }

    case "probe_mcp_server": {
      const id = String(args.id ?? "");
      const servers = loadMcpServers();
      const idx = servers.findIndex((s) => s.id === id);
      if (idx < 0) throw new Error(`没有 id 为 ${id} 的插件`);
      servers[idx] = probeServer(servers[idx]);
      storeMcpServers(servers);
      return mockMcpMarket() as unknown as T;
    }

    case "mcp_options": {
      const options: McpOption[] = loadMcpServers()
        .filter((s) => s.enabled)
        .map((s) => ({
          id: s.id,
          name: s.name,
          tools: s.tools.map((t) => ({
            name: t.name,
            description: t.description ?? "",
            schema: (t.input_schema ?? { type: "object" }) as Record<string, unknown>,
            read_only: Boolean(t.annotations?.readOnlyHint),
            destructive: Boolean(t.annotations?.destructiveHint),
          })),
          probed: !s.last_error && s.tools.length > 0,
        }));
      return options as unknown as T;
    }

    // ---- 录制器：浏览器里没有 CGEventTap，用一段示例脚本模拟 ----
    case "recorder_status":
      return mockRecorderStatus() as unknown as T;

    case "start_recording":
      recorderStart = Date.now();
      return undefined as unknown as T;

    case "stop_recording": {
      const started = recorderStart;
      recorderStart = null;
      if (args.discard || started === null) {
        return { steps: [], notes: [] } as unknown as T;
      }
      const elapsed = Date.now() - started;
      const done = DEMO_STEPS.filter((s) => s.at <= elapsed);
      return {
        steps: done.map(demoStep),
        notes: done.length ? [MOCK_RECORDER_NOTE] : [],
      } as unknown as T;
    }

    case "commit_recording": {
      const steps = (args.steps ?? []) as DraftStep[];
      if (!steps.length) throw new Error("没有可生成的步骤");
      const name = String(args.name ?? "").trim() || `录制 ${localStamp()}`;
      const flow = flowFromDraft(steps, name);
      storeFlows([...flows, flow]);
      return flow as unknown as T;
    }

    // ---- 模板库：用户另存的排前面，内置的跟在后面 ----
    case "list_templates":
      return [
        ...loadUserTemplates()
          .sort((a, b) => a.stem.localeCompare(b.stem))
          .map(userTemplateMeta),
        ...MOCK_TEMPLATES,
      ] as unknown as T;

    case "create_from_template": {
      const id = String(args.id ?? "");
      let flow: Flow;
      if (id.startsWith(USER_TPL_PREFIX)) {
        const tpl = loadUserTemplates().find(
          (x) => x.stem === id.slice(USER_TPL_PREFIX.length)
        );
        if (!tpl) throw new Error(`没有 id 为 ${id} 的模板`);
        flow = {
          ...structuredClone(tpl.flow),
          id: `flow-${Math.random().toString(16).slice(2, 10)}`,
          version: 1,
          // 与 Rust 侧一致：模板里的触发器不带走
          triggers: [{ type: "manual" }],
        };
      } else {
        const tpl = MOCK_TEMPLATES.find((x) => x.id === id);
        if (!tpl) throw new Error(`没有 id 为 ${id} 的模板`);
        flow = flowFromTemplate(tpl);
      }
      // 真机落盘走 unique_path，同名会自动加后缀；预览里也得这样，
      // 否则同一个模板用两次就会出现两个同名文件（文件树 key 重复、渲染出双胞胎）
      const base = flow.name;
      let name = base;
      for (let n = 2; flows.some((f) => f.name === name) && n < 999; n += 1) {
        name = `${base} ${n}`;
      }
      flow.name = name;
      storeFlows([...flows, flow]);
      return flow as unknown as T;
    }

    case "save_flow_as_template": {
      const src = flows.find((x) => x.id === args.flowId);
      if (!src) throw new Error(`流程不存在：${String(args.flowId)}`);
      const name = String(args.name ?? "").trim();
      if (!name) throw new Error("模板名称不能为空");
      const description = String(args.description ?? "").trim();
      const list = loadUserTemplates();
      // 与 Rust 的 unique_path 一致：同名加序号，绝不覆盖
      const stem = templateStem(name);
      let finalStem = stem;
      for (let n = 2; list.some((x) => x.stem === finalStem) && n < 999; n += 1) {
        finalStem = `${stem} ${n}`;
      }
      const tpl: MockUserTemplate = {
        stem: finalStem,
        flow: {
          ...structuredClone(src),
          name,
          description,
          triggers: [{ type: "manual" }],
        },
      };
      storeUserTemplates([...list, tpl]);
      return userTemplateMeta(tpl) as unknown as T;
    }

    // ---- 局域网共享：浏览器里没有原生选择器，回几个假路径 ----
    case "pick_share_paths":
      return (args.kind === "folder"
        ? ["/Users/me/Downloads/待整理"]
        : ["/Users/me/Documents/季度报告.pdf", "/Users/me/Pictures/截图 2026-10-23.png"]) as unknown as T;

    // 保存路径选择器：浏览器没有「存储」对话框，回一个带默认文件名的假路径
    case "pick_save_path":
      return ("/Users/me/Downloads/" + String(args.defaultName ?? "output.png")) as unknown as T;

    case "get_global_vars":
      return { vars: loadGlobals() } as unknown as T;

    // ---- 自定义节点：浏览器里用 localStorage 存清单，规则与 Rust 侧一致 ----
    case "custom_nodes_view":
      return mockCustomNodesView() as unknown as T;

    case "custom_nodes_save": {
      const raw = String(args.raw ?? "");
      const list = parseMockCustomNodes(raw); // 解析不过就抛，和 Rust 一样"坏清单不落盘"
      localStorage.setItem(CUSTOM_NODES_KEY, raw);
      return { nodes: list, raw, error: null, path: "~/Library/Application Support/MacRPA/custom-nodes.json" } as unknown as T;
    }

    case "custom_nodes_test": {
      const id = String(args.id ?? "");
      const list = parseMockCustomNodes(localStorage.getItem(CUSTOM_NODES_KEY) ?? "");
      const def = list.find((n) => n.id === id);
      if (!def) throw new Error(`自定义节点「${id}」不在清单里`);
      // 浏览器里不能真跑命令，只回一句"会做什么"，够验证界面链路
      return `[Mock] 将执行「${def.label}」（${def.exec?.kind ?? "?"}）` as unknown as T;
    }

    // macrpa:// 深链只在桌面端有意义：浏览器里永远没有待办
    case "take_pending_url_actions":
      return [] as unknown as T;

    // ---- Webhook 触发：浏览器里没有本地端口，回一个"没在跑"的状态 ----
    case "webhook_trigger_status": {
      const flows = loadFlows();
      const endpoints = flows
        .filter((f) => (f.triggers ?? []).some((t) => t.type === "webhook"))
        .map((f) => ({
          flow_id: f.id,
          flow_name: f.name,
          token: (f.triggers ?? []).find((t) => t.type === "webhook")?.token ?? "",
        }));
      return {
        running: false,
        port: 8787,
        lan: false,
        error: null,
        endpoints,
        example: "",
      } as unknown as T;
    }
    case "webhook_trigger_set_lan":
      return args as unknown as T;
    case "webhook_trigger_restart":
      return {
        running: false,
        port: 8787,
        lan: false,
        error: null,
        endpoints: [],
        example: "",
      } as unknown as T;

    // ---- 邮件触发：浏览器里没有守护，回一个"没在跑"的状态 ----
    case "email_trigger_status": {
      const flows = loadFlows();
      return {
        running: false,
        poll_secs: 120,
        triggers: flows
          .filter((f) => (f.triggers ?? []).some((t) => t.type === "email"))
          .map((f) => {
            const t = (f.triggers ?? []).find((x) => x.type === "email");
            return {
              flow_id: f.id,
              flow_name: f.name,
              account: t?.account ?? "",
              query: t?.query ?? "",
            };
          }),
      } as unknown as T;
    }
    case "email_trigger_restart":
      return { running: false, poll_secs: 120, triggers: [] } as unknown as T;

    // ---- AI 自愈开关：浏览器里 mock 成即时成功 ----
    case "set_heal_with_ai":
      return Boolean(args.on) as unknown as T;

    // ---- 失败自动告警：浏览器里存 localStorage ----
    case "failure_notify_view": {
      const raw = localStorage.getItem("macrpa.mock.failureNotify") ?? "{}";
      return {
        enabled: false,
        bark: false,
        webhook_ids: [],
        email_account: "",
        ...JSON.parse(raw),
      } as unknown as T;
    }
    case "save_failure_notify": {
      const cfg = args.cfg as Record<string, unknown>;
      localStorage.setItem("macrpa.mock.failureNotify", JSON.stringify(cfg));
      return cfg as unknown as T;
    }

    case "save_global_vars":
      return { vars: saveGlobals((args.vars ?? {}) as Record<string, string>) } as unknown as T;

    // 菜单栏重建：浏览器里没有原生菜单，记一下当前语言就够（方便调试）
    case "set_menu_language":
      try {
        localStorage.setItem("macrpa.mock.menuLang", String(args.lang ?? "zh"));
      } catch {
        /* 忽略 */
      }
      return undefined as unknown as T;

    default:
      throw new Error(`Mock 未实现命令：${cmd}`);
  }
}

// ---------------------------------------------------------------- 录制器辅助

const MOCK_RECORDER_NOTE =
  "浏览器预览模式没有 CGEventTap，步骤为示例数据；真实录制请在桌面端运行。";

let recorderStart: number | null = null;

const DEMO_STEPS: { at: number; label: string; kind: string }[] = [
  { at: 800, label: "点击 「登录」", kind: "click" },
  { at: 2200, label: "输入「admin@corp.com」", kind: "type_text" },
  { at: 4200, label: "按键 return", kind: "key" },
  { at: 5200, label: "点击 「查询」", kind: "click" },
  { at: 7000, label: "向下滚动 3 行 · 列表", kind: "scroll" },
];

function mockRecorderStatus() {
  if (recorderStart === null) {
    return { running: false, steps: [], notes: [], events: 0, elapsed_ms: 0 };
  }
  const elapsed = Date.now() - recorderStart;
  const steps = DEMO_STEPS.filter((s) => s.at <= elapsed).map((s, i) => ({
    index: i + 1,
    label: s.label,
    kind: s.kind,
    at_ms: s.at,
  }));
  return {
    running: true,
    steps,
    notes: [MOCK_RECORDER_NOTE],
    events: steps.length * 3 + 1,
    elapsed_ms: elapsed,
  };
}

/** 本地时间 MM-DD HH:mm（与 Rust 端 chrono 的格式一致） */
function localStamp(): string {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** 演示用的目标（选择器随便写，浏览器里不跑真实 AX） */
function demoTarget(title: string) {
  return {
    description: `「${title}」`,
    app: { pid: 1234, name: "Demo" },
    selector: {
      candidates: [
        { kind: "role_and_title", role: "AXButton", title, weight: 1 },
        {
          kind: "geometry",
          role: "AXButton",
          geometry: { x: 0.42, y: 0.31, width: 0.08, height: 0.03 },
          weight: 1,
        },
      ],
      min_score: 0.75,
      min_margin: 0.15,
    },
  };
}

/** 把一条演示步骤变成草稿项（结构与 Rust 端的 DraftStep 一致） */
function demoStep(s: { at: number; label: string; kind: string }): DraftStep {
  const node =
    s.kind === "type_text"
      ? { type: "type_text", target: demoTarget("用户名"), text: "admin@corp.com", clear_first: true }
      : s.kind === "key"
        ? { type: "key", combo: "return", count: 1 }
        : s.kind === "scroll"
          ? { type: "scroll", target: demoTarget("列表"), delta: -3 }
          : { type: "click", target: demoTarget("登录"), button: "left", count: 1 };
  return { node: node as DraftStep["node"], label: s.label, at_ms: s.at };
}

/** 用草稿装配流程 —— 与 Rust 的 `flow_from_steps` 同一套规则 */
function flowFromDraft(steps: DraftStep[], name: string): Flow {
  const nodes = steps.map((s, i) => ({
    ...s.node,
    id: `step${i + 1}`,
    label: s.label,
    retry: { max_attempts: 1, delay_ms: 500, backoff: "linear" },
    on_error: "abort",
    position: [80 + (i % 4) * 272, 70 + Math.floor(i / 4) * 120] as [number, number],
  })) as unknown as Flow["nodes"];
  const edges = nodes.slice(1).map((n, i) => ({ from: nodes[i].id, to: n.id }));
  return {
    id: `flow-${Math.random().toString(16).slice(2, 10)}`,
    name,
    version: 1,
    description: `由录制器生成，共 ${nodes.length} 步。`,
    variables: [],
    entry: nodes[0]?.id ?? "",
    triggers: [{ type: "manual" }],
    nodes,
    edges,
  };
}

/**
 * 浏览器预览用的官方模板。
 *
 * 内容与 Rust 侧 `crates/macrpa-core/templates/*.json` 对齐（17 条、同名同分类），
 * 否则浏览器里看到的和桌面端不一致，验收时容易以为漏了模板。
 * 真正的流程 JSON 在 Rust 那边，这里只用于列表展示。
 */
const MOCK_TEMPLATES: TemplateMeta[] = [
  {
    id: "tpl-web-table",
    name: "网页表格采集 → CSV",
    category: "网页",
    description:
      "打开网页，把列表里的标题和链接抽成表格存到下载目录。换成你要的网址和 CSS 选择器就能复用到别的站点。",
    node_count: 5,
    needs: ["辅助功能"],
  },
  {
    id: "tpl-api-field",
    name: "接口取字段 → 通知",
    category: "监控",
    description:
      "请求一个 JSON 接口，用 json_get 取出字段再通知。适合做「价格变了 / 数字到阈值了」这类轻量监控。",
    node_count: 3,
    needs: [],
  },
  {
    id: "tpl-disk-guard",
    name: "磁盘余量巡检",
    category: "系统",
    description:
      "读磁盘占用，超过 85% 就提醒清理，否则安静通过。接上「定时任务」可以每天早上自动查一次。",
    node_count: 5,
    needs: [],
  },
  {
    id: "tpl-screenshot-ocr",
    name: "截图识字 → 通知",
    category: "文字",
    description:
      "截一张全屏，用系统自带的 Vision 离线识别中文英文，把结果发通知。图片不出本机。",
    node_count: 3,
    needs: ["屏幕录制"],
  },
  {
    id: "tpl-vision-click",
    name: "看图找按钮 → 点击",
    category: "AI",
    description:
      "AX 认不出的自绘界面（游戏、Electron、Canvas）用 AI 看图兜底：截图交给多模态模型，找到就点下去。",
    node_count: 4,
    needs: ["屏幕录制", "辅助功能", "AI 模型（需支持图片）"],
  },
  {
    id: "tpl-window-arrange",
    name: "双窗口左右并排",
    category: "系统",
    description:
      "把 Safari 和备忘录摆成左右两半，开会或对照资料时省得手动拖。把 app 换成你常用的两个应用即可。",
    node_count: 3,
    needs: ["辅助功能"],
  },
  {
    id: "tpl-wait-file",
    name: "等文件生成再通知",
    category: "文件",
    description:
      "盯一个路径，文件一出现就往下走，最多等 5 分钟。比固定 sleep 稳：快机器不白等，慢机器不超时。",
    node_count: 3,
    needs: [],
  },
  {
    id: "tpl-folder-backup",
    name: "每日打包备份",
    category: "文件",
    description:
      "把工作目录压成「工作-日期.zip」放进 ~/Backups，文件名带日期不会互相覆盖。接定时任务就是每日自动备份。",
    node_count: 6,
    needs: [],
  },
  {
    id: "tpl-kb-qa",
    name: "知识库问答（入库 → 检索 → AI 回答）",
    category: "AI",
    description:
      "先把几段资料写进向量知识库，再用用户的问题检索，最后让 AI 只根据检索到的内容作答。三个节点通过 $question / $kb_hits 串起来——不是各自独立的。没配向量模型也能跑：会自动按关键词匹配，配好后自动升级成语义检索。",
    node_count: 5,
    needs: ["AI 模型（对话；向量可选）"],
  },
  {
    id: "tpl-desktop-form",
    name: "桌面表单自动填写（备忘录示例）",
    category: "桌面",
    description:
      "打开备忘录 → 等「新备忘录」按钮出现 → 新建 → 把变量内容写进正文 → 通知。等待 / 点击 / 输入三个基础界面节点串起来的样子，把 App、按钮和输入框换成你自己的就是任意软件的自动填表。目标元素是用拾取器采的，换机器后重新采一遍更稳。",
    node_count: 5,
    needs: ["辅助功能"],
  },
  {
    id: "tpl-web-login",
    name: "网页登录并提交表单",
    category: "网页",
    description:
      "以调试模式打开 Chrome → 进登录页 → 等输入框出现 → 填账号密码 → 点提交 → 断言已跳到目标站点。账号密码放流程变量里，敏感场景建议改成从「全局变量」读，别把密码写进会分享的 JSON。",
    node_count: 8,
    needs: ["Chrome / Edge / Chromium"],
  },
  {
    id: "tpl-table-pipeline",
    name: "表格清洗流水线（读 Excel → 过滤排序去重汇总 → 写回）",
    category: "数据",
    description:
      "读一个 Excel，依次做「过滤掉无效行 → 按金额倒序 → 按订单号去重 → 按城市汇总」，最后写成新的 Excel。六个节点共用一条数据流，每个节点的 into 就是下一个节点的 source——想改哪一步，单独换掉那一个节点就行。",
    node_count: 7,
    needs: ["Excel 插件（office-excel）"],
  },
  {
    id: "tpl-ai-table",
    name: "AI 批量处理表格（逐行分类 / 摘要）",
    category: "数据",
    description:
      "读 Excel，把每一行交给 AI 处理一次，结果写进新列，再落成新文件。示例做的是「把评论分成好评 / 差评 / 中性」；把 prompt 换成翻译、摘要、打标签都行，列名改一下即可。行多时用「限制行数」先试十条，确认效果再全量跑。",
    node_count: 4,
    needs: ["Excel 插件（office-excel）", "AI 模型（对话）"],
  },
  {
    id: "tpl-price-watch",
    name: "网页价格监控（低于阈值才通知）",
    category: "监控",
    description:
      "无头浏览器打开商品页，读出价格文本，用正则抠出数字，低于你设的阈值才推送——平时安静，降价才响。接上「定时任务」就是每小时自动查一次。选择器按目标站点改，价格节点支持 CSS / text= / xpath=。",
    node_count: 8,
    needs: ["Chrome / Edge / Chromium"],
  },
  {
    id: "tpl-human-approve",
    name: "人工确认后再执行",
    category: "协作",
    description:
      "把「机器拿不准、必须人点头」的那一步单独拎出来：先提醒，再挂起等人确认，确认后才执行真正有副作用的动作。挂起期间流程会一直等，点「停止」就放弃；适合发布、转账、群发这类不能出错的场景。",
    node_count: 4,
    needs: [],
  },
  {
    id: "tpl-ssh-check",
    name: "远程服务器巡检（磁盘超 85% 告警）",
    category: "系统",
    description:
      "SSH 登上一台服务器查根分区占用，抠出百分比，超过 85% 才推送告警。密码留空就走本机 SSH 密钥（更安全）；接上「定时任务」就是每天早上的巡检。命令换成 uptime、docker ps 之类同样适用。",
    node_count: 5,
    needs: ["SSH 主机"],
  },
  {
    id: "tpl-android-checkin",
    name: "Android 手机签到（启动 → 点按钮 → 读结果）",
    category: "手机",
    description:
      "用 adb 控制已连接的安卓手机：启动应用 → 按文本定位并点击「签到」→ 读回页面上的提示 → 含「成功」才推好消息。手机要先开 USB 调试并在弹窗里授权；设备序列号留空表示「唯一连接的那台」，多台同时连时填进变量。",
    node_count: 6,
    needs: ["Android Platform-Tools", "USB 调试授权"],
  },
];

/** 用模板造一条流程（演示用，只有几个节点） */
function flowFromTemplate(t: TemplateMeta): Flow {
  const draft: DraftStep[] = [
    { node: { type: "notify", title: t.name, body: t.description } as DraftStep["node"], label: "模板说明", at_ms: 0 },
    { node: { type: "notify", title: "完成", body: "这是浏览器预览生成的示例流程" } as DraftStep["node"], label: "通知", at_ms: 1 },
  ];
  return flowFromDraft(draft, t.name);
}

// ---------------------------------------------------------------- 用户模板

/** 用户模板的 id 前缀，与 `src-tauri/src/commands/templates.rs` 的 USER_PREFIX 一致 */
const USER_TPL_PREFIX = "user:";
const LS_USER_TPL = "macrpa.mock.user_templates.v1";

interface MockUserTemplate {
  /** 文件名（不含 .json），同名时带序号 */
  stem: string;
  flow: Flow;
}

function loadUserTemplates(): MockUserTemplate[] {
  try {
    const raw = localStorage.getItem(LS_USER_TPL);
    const parsed = raw ? (JSON.parse(raw) as MockUserTemplate[]) : [];
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function storeUserTemplates(list: MockUserTemplate[]) {
  try {
    localStorage.setItem(LS_USER_TPL, JSON.stringify(list));
  } catch {
    /* 忽略配额错误 */
  }
}

function userTemplateMeta(tpl: MockUserTemplate): TemplateMeta {
  return {
    id: `${USER_TPL_PREFIX}${tpl.stem}`,
    name: tpl.flow.name,
    category: "我的模板",
    description: tpl.flow.description,
    node_count: tpl.flow.nodes.length,
    needs: [],
  };
}

/** 与 Rust 的 file_stem 一致：文件名里不能用的字符换成短横线 */
function templateStem(name: string): string {
  const cleaned = name.replace(/[/\\:*?"<>|]/g, "-").trim().replace(/^\.+|\.+$/g, "");
  return cleaned || "未命名模板";
}

// ---------------------------------------------------------------- 定时任务辅助

const LS_INSTALLED = "macrpa.mock.installed.v1";

function loadInstalled(): string[] {
  try {
    const raw = localStorage.getItem(LS_INSTALLED);
    return raw ? (JSON.parse(raw) as string[]) : [];
  } catch {
    return [];
  }
}

function storeInstalled(list: string[]) {
  try {
    localStorage.setItem(LS_INSTALLED, JSON.stringify(list));
  } catch {
    /* 忽略 */
  }
}

const WEEK_CN = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];

/** 与 Rust 端 weekday_phrase 一致：1-5 → 每个工作日，0,6 → 每个周末 */
function weekdayPhrase(weekdays: number[]): string {
  const v = Array.from(new Set(weekdays)).sort((a, b) => a - b);
  if (v.length === 5 && v.every((n, i) => n === i + 1)) return "每个工作日";
  if (v.length === 2 && v[0] === 0 && v[1] === 6) return "每个周末";
  return `每${v.map((w) => WEEK_CN[w]).join("、")}`;
}

interface CronFields {
  minutes: number[];
  hours: number[];
  days: number[];
  months: number[];
  weekdays: number[];
}

function expandField(field: string, min: number, max: number): number[] {
  if (field === "*") return range(min, max);
  const out: number[] = [];
  for (const part of field.split(",")) {
    if (!part) continue;
    const [r, s] = part.split("/");
    const step = s ? Number(s) : 1;
    if (s && (!Number.isFinite(step) || step <= 0)) throw new Error(`步长非法：${part}`);
    let lo = min;
    let hi = max;
    if (r !== "*") {
      const [a, b] = r.split("-");
      lo = Number(a);
      hi = b === undefined ? (step > 1 ? max : lo) : Number(b);
    }
    if (!Number.isFinite(lo) || !Number.isFinite(hi)) throw new Error(`非法值：${part}`);
    if (lo < min || hi > max) throw new Error(`${part} 超出范围 ${min}..${max}`);
    if (lo > hi) throw new Error(`范围 ${part} 起点大于终点`);
    for (let v = lo; v <= hi; v += step) out.push(v);
  }
  return Array.from(new Set(out)).sort((a, b) => a - b);
}

function expandCron(expr: string): CronFields {
  const f = expr.trim().split(/\s+/);
  if (f.length !== 5) throw new Error("需要 5 个字段（分 时 日 月 周）");
  return {
    minutes: expandField(f[0], 0, 59),
    hours: expandField(f[1], 0, 23),
    days: expandField(f[2], 1, 31),
    months: expandField(f[3], 1, 12),
    weekdays: expandField(f[4], 0, 6),
  };
}

/** 与 Rust 端 CronSpec::describe 保持一致的简化版（浏览器预览用） */
function describeCron(expr: string): string {
  const { minutes, hours, days, months, weekdays } = expandCron(expr);

  const allDays = days.length === 31;
  const allMonths = months.length === 12;
  const allWeekdays = weekdays.length === 7;
  const everyHour = hours.length === 24;

  if (everyHour && allDays && allMonths && allWeekdays) {
    if (minutes.length === 60) return "每分钟";
    const step = uniformStep(minutes);
    if (step && minutes[0] === 0) return `每 ${step} 分钟`;
    if (minutes.length <= 6) return `每小时第 ${minutes.join("、")} 分`;
  }

  if (minutes.length <= 6 && hours.length <= 6) {
    const times: string[] = [];
    for (const h of hours) for (const m of minutes) times.push(`${pad(h)}:${pad(m)}`);
    const t = times.join("、");
    if (allDays && allMonths && allWeekdays) return `每天 ${t}`;
    if (allDays && allMonths) return `${weekdayPhrase(weekdays)} ${t}`;
    if (allDays && allWeekdays) return `每月 ${days.join("、")} 日 ${t}`;
    if (allMonths && allWeekdays) return `每月 ${days.join("、")} 日 ${t}`;
    return `${months.join("、")}月 ${days.join("、")} 日 ${t}`;
  }
  return expr;
}

/** 与 Rust 端 CronSpec::describe_en 保持一致的简化版（浏览器预览用） */
function describeCronEn(expr: string): string {
  const { minutes, hours, days, months, weekdays } = expandCron(expr);

  const allDays = days.length === 31;
  const allMonths = months.length === 12;
  const allWeekdays = weekdays.length === 7;
  const everyHour = hours.length === 24;

  if (everyHour && allDays && allMonths && allWeekdays) {
    if (minutes.length === 60) return "Every minute";
    const step = uniformStep(minutes);
    if (step && minutes[0] === 0) return `Every ${step} min`;
    if (minutes.length <= 6) return `At minute ${minutes.join(", ")} of every hour`;
  }

  if (minutes.length <= 6 && hours.length <= 6) {
    const times: string[] = [];
    for (const h of hours) for (const m of minutes) times.push(`${pad(h)}:${pad(m)}`);
    const t = times.join(", ");
    if (allDays && allMonths && allWeekdays) return `Daily ${t}`;
    if (allDays && allMonths) return `${weekdayPhraseEn(weekdays)} ${t}`;
    if (allDays && allWeekdays) return `Day ${days.join(", ")} of every month ${t}`;
    if (allMonths && allWeekdays) return `Day ${days.join(", ")} of every month ${t}`;
    return `${months.join(", ")}/${days.join(", ")} ${t}`;
  }
  return expr;
}

const WEEK_EN = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/** 与 Rust 端 weekday_phrase_en 一致 */
function weekdayPhraseEn(weekdays: number[]): string {
  const v = Array.from(new Set(weekdays)).sort((a, b) => a - b);
  if (v.length === 5 && v.every((n, i) => n === i + 1)) return "Weekdays";
  if (v.length === 2 && v[0] === 0 && v[1] === 6) return "Weekends";
  return v.map((w) => WEEK_EN[w]).join(", ");
}

function triggerSummaryEn(t: Trigger): string {
  switch (t.type) {
    case "manual":
      return "Manual";
    case "login":
      return "At login";
    case "file_watch":
      return `File change: ${t.path ?? ""}`;
    case "hotkey":
      return `Hotkey ${t.combo ?? ""}`;
    case "webhook":
      return `Webhook ${(t.token ?? "").slice(0, 8)}…`;
    case "email":
      return `Email trigger (${t.query?.trim() || "unseen"})`;
    case "schedule":
      try {
        return describeCronEn(t.cron ?? "");
      } catch {
        return `invalid cron: ${t.cron ?? ""}`;
      }
  }
}

function triggerSummary(t: Trigger): string {
  switch (t.type) {
    case "manual":
      return "手动";
    case "login":
      return "登录时";
    case "file_watch":
      return `文件变化：${t.path ?? ""}`;
    case "hotkey":
      return `热键 ${t.combo ?? ""}`;
    case "webhook":
      return `Webhook（token ${(t.token ?? "").slice(0, 8)}…）`;
    case "email":
      return `邮件触发（${t.query?.trim() || "未读"}）`;
    case "schedule":
      try {
        return describeCron(t.cron ?? "");
      } catch {
        return `cron 非法：${t.cron ?? ""}`;
      }
  }
}

/** label 规则与 Rust 端 `job_for` 一致：首个触发器不带后缀 */
function schedLabel(flowId: string, index: number): string {
  return index === 0 ? `com.macrpa.flow.${flowId}` : `com.macrpa.flow.${flowId}.${index}`;
}

/** 与 Rust 端 `LaunchdJob::render` 结构对齐，便于排查时两边直接对照 */
function mockPlist(flowId: string, index: number, t: Trigger): string {
  const label = schedLabel(flowId, index);
  const lines: string[] = [
    `<?xml version="1.0" encoding="UTF-8"?>`,
    `<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">`,
    `<plist version="1.0">`,
    `<dict>`,
    `  <key>Label</key>`,
    `  <string>${label}</string>`,
    `  <key>ProgramArguments</key>`,
    `  <array>`,
    `    <string>/Applications/MacRPA.app/Contents/MacOS/MacRPA</string>`,
    `    <string>--run-flow</string>`,
    `    <string>${flowId}</string>`,
    `  </array>`,
  ];

  if (t.type === "schedule") {
    const { minutes, hours, days, months, weekdays } = expandCron(t.cron ?? "");
    lines.push(`  <key>StartCalendarInterval</key>`, `  <array>`);
    for (const m of minutes) {
      for (const h of hours) {
        lines.push(`    <dict>`);
        lines.push(`      <key>Minute</key><integer>${m}</integer>`);
        lines.push(`      <key>Hour</key><integer>${h}</integer>`);
        if (days.length !== 31) {
          for (const d of days) lines.push(`      <key>Day</key><integer>${d}</integer>`);
        }
        if (months.length !== 12) {
          for (const mo of months) lines.push(`      <key>Month</key><integer>${mo}</integer>`);
        }
        if (weekdays.length !== 7) {
          for (const w of weekdays) lines.push(`      <key>Weekday</key><integer>${w}</integer>`);
        }
        lines.push(`    </dict>`);
      }
    }
    lines.push(`  </array>`);
  } else if (t.type === "login") {
    lines.push(`  <key>RunAtLoad</key>`, `  <true/>`);
  } else if (t.type === "file_watch") {
    lines.push(`  <key>WatchPaths</key>`, `  <array>`);
    lines.push(`    <string>${t.path ?? ""}</string>`);
    lines.push(`  </array>`);
  }

  lines.push(`  <key>LimitLoadToSessionType</key>`, `  <string>Aqua</string>`);
  lines.push(`  <key>EnvironmentVariables</key>`, `  <dict>`);
  lines.push(`    <key>MACRPA_HEADLESS</key><string>1</string>`);
  lines.push(`  </dict>`);
  lines.push(`  <key>StandardOutPath</key>`);
  lines.push(`  <string>~/Library/Application Support/MacRPA/logs/${flowId}.out.log</string>`);
  lines.push(`  <key>StandardErrorPath</key>`);
  lines.push(`  <string>~/Library/Application Support/MacRPA/logs/${flowId}.err.log</string>`);
  lines.push(`</dict>`, `</plist>`);
  return lines.join("\n");
}

function range(min: number, max: number): number[] {
  const out: number[] = [];
  for (let v = min; v <= max; v += 1) out.push(v);
  return out;
}

function uniformStep(v: number[]): number | null {
  if (v.length < 2) return null;
  const step = v[1] - v[0];
  if (step <= 0) return null;
  return v.every((n, i) => i === 0 || n - v[i - 1] === step) ? step : null;
}

function pad(n: number): string {
  return String(n).padStart(2, "0");
}

/** 与 Rust 端 Flow::validate 保持一致的最小校验集 */
function validate(flow: Flow): string[] {
  const errs: string[] = [];
  if (flow.nodes.length === 0) errs.push("流程没有任何节点");
  const ids = new Set(flow.nodes.map((n) => n.id));
  if (flow.entry && !ids.has(flow.entry)) errs.push(`入口节点 ${flow.entry} 不存在`);
  for (const e of flow.edges) {
    if (!ids.has(e.from)) errs.push(`边引用了不存在的节点：${e.from}`);
    if (!ids.has(e.to)) errs.push(`边引用了不存在的节点：${e.to}`);
  }
  const dup = flow.nodes.map((n) => n.id).filter((id, i, a) => a.indexOf(id) !== i);
  if (dup.length) errs.push(`节点 id 重复：${Array.from(new Set(dup)).join(", ")}`);
  return errs;
}

// ---------------------------------------------------------------- 自定义节点

const CUSTOM_NODES_KEY = "macrpa.mock.customNodes";

/** api.ts 里有同名函数，但 mock 不能反过来 import api（会成环），这里留一份 */
function mockErrText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return JSON.stringify(e);
}

/**
 * 浏览器端的清单校验。
 *
 * 规则与 `crates/macrpa-core/src/custom_node.rs` 保持一致的那几条：
 * id 形状、重复、字段 key 重名、exec 必填项。**Rust 仍是权威**——
 * 这里只是让"不编译 Rust 也能先把界面调通"，两边不一致会立刻在真机上暴露，
 * 所以宁可重复实现，也不要在这里放宽。
 */
function parseMockCustomNodes(text: string): CustomNodeDef[] {
  const raw = text.trim();
  if (!raw) return [];
  let tree: unknown;
  try {
    tree = JSON.parse(raw);
  } catch (e) {
    throw new Error(`自定义节点清单不是合法 JSON：${mockErrText(e)}`);
  }
  const list = Array.isArray(tree)
    ? tree
    : (tree as { nodes?: unknown[] })?.nodes;
  if (!Array.isArray(list)) {
    throw new Error('自定义节点清单要写成数组，或写成 {"nodes": [...]}');
  }

  const RESERVED = ["type", "id", "label", "position", "retry", "on_error", "node", "disabled"];
  const CATS = ["ui", "data", "control", "system", "tool", "human", "ai", "browser", "ext"];
  const KINDS = ["text", "textarea", "number", "bool", "select", "lines"];
  const problems: string[] = [];
  const out: CustomNodeDef[] = [];

  list.forEach((item, i) => {
    const n = item as CustomNodeDef;
    const at = `第 ${i + 1} 条`;
    if (!n || typeof n !== "object") {
      problems.push(`${at}：不是对象`);
      return;
    }
    if (!/^[a-z_][a-z0-9_]*$/.test(String(n.id ?? ""))) {
      problems.push(`${at}：id「${n.id}」只能用小写字母、数字、下划线，且不能以数字开头`);
      return;
    }
    if (!String(n.label ?? "").trim()) problems.push(`${at}：没有填名字`);
    if (n.category && !CATS.includes(n.category)) {
      problems.push(`${at}：分类「${n.category}」不认识`);
    }
    const seen = new Set<string>();
    for (const f of n.fields ?? []) {
      if (RESERVED.includes(f.key)) problems.push(`${at}：字段 key「${f.key}」和节点自带字段重名`);
      else if (seen.has(f.key)) problems.push(`${at}：字段 key「${f.key}」重复`);
      seen.add(f.key);
      if (f.kind && !KINDS.includes(f.kind)) problems.push(`${at}：字段类型「${f.kind}」不认识`);
    }
    if (!n.exec || !n.exec.kind) problems.push(`${at}：没有填 exec.kind（shell / http / mcp）`);
    if (out.some((x) => x.id === n.id)) problems.push(`id「${n.id}」重复了`);
    out.push(n);
  });

  if (problems.length) {
    throw new Error(`自定义节点清单有 ${problems.length} 处问题：\n  - ${problems.join("\n  - ")}`);
  }
  return out;
}

function mockCustomNodesView(): CustomNodesView {
  const raw = localStorage.getItem(CUSTOM_NODES_KEY) ?? "";
  const path = "~/Library/Application Support/MacRPA/custom-nodes.json";
  try {
    return { nodes: parseMockCustomNodes(raw), raw, error: null, path };
  } catch (e) {
    // 文件坏了也要回原文：否则用户在界面上连哪里写错了都看不到
    return { nodes: [], raw, error: mockErrText(e), path };
  }
}
