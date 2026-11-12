// 与 Rust 端 serde 输出一一对应的类型定义

export interface PermissionStatus {
  accessibility: boolean;
  screen_recording: boolean;
  automation: boolean;
}

export interface AndroidDevice {
  serial: string;
  state: string;
  model: string | null;
  product: string | null;
}

export interface AppInfo {
  pid: number;
  name: string;
  bundle_id: string | null;
  is_frontmost: boolean;
}

export interface Point {
  x: number;
  y: number;
}

export interface Size {
  width: number;
  height: number;
}

export interface Rect {
  origin: Point;
  size: Size;
}

export interface PathSegment {
  role: string;
  index: number;
}

export interface ElementSnapshot {
  handle: number;
  role: string;
  subrole: string | null;
  title: string | null;
  description: string | null;
  identifier: string | null;
  value: string | null;
  enabled: boolean;
  position: Point | null;
  size: Size | null;
  actions: string[];
  path: PathSegment[];
  children: ElementSnapshot[];
}

export type CandidateKind =
  | "identifier"
  | "role_and_title"
  | "structural_path"
  | "geometry"
  | "template";

export interface SelectorCandidate {
  kind: CandidateKind;
  role: string | null;
  subrole: string | null;
  title: string | null;
  description: string | null;
  identifier: string | null;
  /** 后端对空路径做 `skip_serializing_if`，所以可能整个字段缺省 */
  path?: PathSegment[];
  geometry: { x: number; y: number; width: number; height: number } | null;
  weight: number;
}

export interface PickResult {
  element: ElementSnapshot;
  window_rect: Rect | null;
  pid: number | null;
  candidates: SelectorCandidate[];
  hits: number[];
}

export interface FlowSummary {
  id: string;
  name: string;
  description: string;
  node_count: number;
  trigger: string;
}

/** 目录树里的一项：文件夹或一个流程文件（也可能是解析不出来的坏文件） */
export interface FlowTreeNode {
  /** 显示名。文件夹 = 目录名，流程 = 流程名 */
  name: string;
  /** 相对工作目录的路径（`/` 分隔）；根是空串 */
  rel: string;
  kind: "dir" | "flow" | "bad";
  id: string | null;
  node_count: number;
  trigger: string;
  error: string | null;
  children: FlowTreeNode[];
}

/** 流程工作目录的完整快照。界面拿它一次渲染整棵树。 */
export interface FlowTree {
  root: string;
  count: number;
  nodes: FlowTreeNode[];
}

/**
 * AI 设置视图。
 *
 * **没有 `api_key` 字段**——后端只回掩码。前端拿不到明文，也就不会有人
 * 不小心把它写进日志、URL 或流程文件里。
 */
export interface AiSettingsView {
  base_url: string;
  model: string;
  timeout_secs: number;
  has_key: boolean;
  /** 形如 `sk-…8f2a`；未配置时为空串 */
  key_hint: string;
  /** Key 来自环境变量（用户没在界面里填过） */
  from_env: boolean;
  /** 生图 / 视频 / 向量模型的独立端点（留空 = 沿用对话模型） */
  image: EndpointView;
  video: EndpointView;
  embed: EndpointView;
  /** 验证码 OCR 模型（必须支持图片输入；留空 = 用 macOS 自带 OCR） */
  ocr: EndpointView;
  /** 小助手可切换的额外模型（不含明文 Key） */
  assistant_models: AssistantModelView[];
  /** AI 语义自愈开关 */
  heal_with_ai: boolean;
  defaults: { base_url: string; model: string; timeout_secs: number };
}

/** 小助手可选的一个模型（设置页配置，输入框右下角下拉切换）。 */
export interface AssistantModelView {
  id: string;
  name: string;
  base_url: string;
  model: string;
  has_key: boolean;
  key_hint: string;
}

/** 一类模型端点的视图。`base_url` / `model` 是用户存过的原文（空 = 沿用），
 *  生效值在 `effective_*` 里，供输入框 placeholder 展示。 */
export interface EndpointView {
  base_url: string;
  model: string;
  own_key: boolean;
  key_hint: string;
  effective_base_url: string;
  effective_model: string;
  has_key: boolean;
  inherit: boolean;
}

export interface AiTestResult {
  model: string;
  latency_ms: number;
  reply: string;
}

/** 百度翻译凭证视图。密钥只回掩码，`ready` = APPID + 至少一个凭证。 */
export interface BaiduSettingsView {
  appid: string;
  has_secret: boolean;
  secret_hint: string;
  has_api_key: boolean;
  api_key_hint: string;
  ready: boolean;
}

export interface BaiduTestResult {
  text: string;
  latency_ms: number;
  /** 这次用哪一档测的：`nmt` 通用 / `llm` 大模型 */
  mode: string;
}

/**
 * 一份流程版本快照。
 *
 * 后端存的是**完整 JSON 拷贝**，不是 diff —— 恢复就是整份覆盖，
 * 所以这里不需要任何"补丁链"信息。
 */
export interface SnapshotMeta {
  /** 时间戳，同时是文件名，天然可排序 */
  id: string;
  /** 本地时间 `YYYY-MM-DD HH:MM:SS` */
  at: string;
  node_count: number;
  edge_count: number;
  /** 与上一份相比的人话摘要，例如"新增 2 个节点" */
  summary: string;
  /** 触发原因（恢复前自动存档 等） */
  reason?: string | null;
  bytes: number;
}

/** 全局环境变量：所有流程启动时都会带上的初始 `$变量`。值不进流程文件。 */
export interface GlobalVars {
  vars: Record<string, string>;
}

export interface FlowNode {
  id: string;
  label: string;
  type: string;
  retry?: { max_attempts: number; delay_ms: number; backoff: string };
  on_error?: string | { goto: string };
  position?: [number, number] | null;
  [key: string]: unknown;
}

export interface FlowEdge {
  from: string;
  to: string;
  label?: string | null;
}

/** 权限自诊断（`permission_detail`）。与 Rust 的 `PermissionDetail` 一一对应。 */
export interface PermissionDetail {
  accessibility: boolean;
  /** `AXIsProcessTrusted()` 的原始答案 */
  ax_api: boolean;
  /** 能力探测：真的读到了一个 AX 属性 */
  /** 能力探测：真的读到了别的应用的 AX 属性 */
  ax_probe: boolean;
  /**
   * 探测三态：granted / denied / inconclusive。
   *
   * 只有 granted 才算"确证有权限"；inconclusive 是"没有别的 App 可作样本"，
   * 界面上要写成「判不了」，不能显示成一个含糊的 ✗。
   */
  ax_probe_state: "granted" | "denied" | "inconclusive" | string;
  screen_recording: boolean;
  /** `CGPreflightScreenCaptureAccess()` 的原始答案 */
  screen_preflight: boolean;
  /** 能力探测：真的读到了别的应用的窗口标题 */
  screen_probe: boolean;
  automation: boolean;
  automation_state: "granted" | "denied" | "undetermined" | "unknown";
  automation_label: string;
  executable: string;
  /** 所在 .app；空 = 直接跑的裸二进制（开发模式） */
  app_bundle: string;
  translocated: boolean;
  /** adhoc / developer-id / unsigned / unknown */
  signature: string;
  cdhash: string;
  /** 一句话结论 + 该怎么办 */
  hint: string;
}

/** 一个节点的画布坐标（`save_flow_layout` 的入参单位） */
export interface NodeLayout {
  id: string;
  x: number;
  y: number;
}

export type TriggerKind =
  | "manual"
  | "schedule"
  | "file_watch"
  | "hotkey"
  | "webhook"
  | "email"
  | "login";

/** 与 Rust 的 `Trigger`（`#[serde(tag = "type")]`）对应 */
export interface Trigger {
  type: TriggerKind;
  cron?: string;
  path?: string;
  combo?: string;
  token?: string;
  account?: string;
  query?: string;
}

/** 一个流程入参（与 Rust VarDef 一致；description 当界面标签用） */
export interface FlowParam {
  name: string;
  value?: unknown;
  description?: string;
  required?: boolean;
}

export interface Flow {
  id: string;
  name: string;
  version: number;
  description: string;
  /** 流程入参：运行时弹窗填 / 定时用默认值 / webhook 与深链按名注入 */
  variables: FlowParam[];
  nodes: FlowNode[];
  edges: FlowEdge[];
  entry: string;
  triggers: Trigger[];
}

export interface ScheduleInfo {
  flow_id: string;
  flow_name: string;
  index: number;
  kind: string;
  summary: string;
  /** 英文版计划文案（跟随界面语言切换，后端直接给出） */
  summary_en?: string;
  schedulable: boolean;
  reason: string | null;
  /** 英文版不可安装原因 */
  reason_en?: string | null;
  label: string;
  plist_path: string;
  plist_exists: boolean;
  installed: boolean;
}

// ---------------------------------------------------------------- 热键

/** 一个热键触发器的注册状态（`active` / `conflict` / `invalid`） */
export interface HotkeyBindingInfo {
  /** `flow_id#index`，与触发器行对应 */
  id: string;
  flow_id: string;
  flow_name: string;
  index: number;
  /** 规范化后的 combo，如 `cmd+shift+r` */
  combo: string;
  /** 符号写法，如 `⇧⌘R` */
  display: string;
  state: "active" | "conflict" | "invalid";
  detail: string | null;
}

export interface HotkeyFireInfo {
  at: string;
  flow_id: string;
  flow_name: string;
  ok: boolean;
  summary: string;
  skipped: number;
}

/** 登录项状态（让热键在重启之后依然生效） */
export interface LoginItemStatus {
  enabled: boolean;
  /** launchd plist 路径，给"想手动删"的用户看 */
  plist: string;
  /** 登录时实际执行什么（`open -a /Applications/MacRPA.app` 或二进制路径） */
  target: string;
  /** 开发构建：可执行文件不在 .app 里，权限归因会跟着二进制路径走 */
  dev: boolean;
  error: string | null;
}

export interface HotkeyServiceInfo {
  running: boolean;
  accessibility: boolean;
  autostart: boolean;
  active: number;
  fired: number;
  skipped: number;
  last_error: string | null;
  bindings: HotkeyBindingInfo[];
  recent: HotkeyFireInfo[];
}

export interface HotkeyParse {
  ok: boolean;
  combo: string;
  display: string;
  error: string | null;
}

// ---------------------------------------------------------------- AI 小助手

/** 一轮对话记录。role: "user" | "assistant" */
export interface AssistantTurn {
  role: string;
  content: string;
}

/** 聊一轮的附加项：用哪个模型、带哪些图片（data URL）。 */
export interface AssistantChatOpts {
  /** 设置页配置的模型 id；空 = 对话默认模型 */
  modelId?: string | null;
  /** 本轮要发的图片，`data:image/png;base64,...` */
  images?: string[];
}

/** 助手建议的动作。chat = 纯对话 */
export type AssistantAction =
  | { type: "build_flow"; requirement: string; path?: string | null }
  | { type: "fix_flow"; context: string }
  | { type: "diagnose"; context: string }
  | { type: "chat" };

export interface AssistantChatResult {
  text: string;
  action: AssistantAction;
  model: string;
}

/** 流式增量：reasoning 进折叠的思考区，text 进正文气泡 */
export type AssistantStreamEvent =
  | { kind: "reasoning"; text: string }
  | { kind: "text"; text: string };

export interface FlowProposalResult {
  explanation: string;
  flow: Flow;
  issues: string[];
  /** 生成成功时实际写入工作目录的文件路径 */
  saved_path: string | null;
  /** 落点被改写时的说明（模型给了工作目录外的路径，文件被拉回工作目录） */
  saved_note: string | null;
  /** 这次真正用来生成流程的模型 */
  model: string;
  /** 被自动换掉的模型：选的是推理模型，出 JSON 太慢，生成时换成了快模型 */
  model_switched_from: string | null;
}

export interface DiagnosisResult {
  diagnosis: string;
}

// ---------------------------------------------------------------- 录制器

/** 录制中实时回传的步骤摘要 */
export interface StepPreview {
  index: number;
  label: string;
  kind: string;
  at_ms: number;
}

export interface LiveState {
  running: boolean;
  steps: StepPreview[];
  /** 能力限制提示，比如"⌘ 快捷键未录制" */
  notes: string[];
  /** 收到的原始事件数，用于判断录制是否真的在工作 */
  events: number;
  elapsed_ms: number;
}

/**
 * 录制草稿里的一步。
 *
 * `node` 是节点本身的 JSON（`{type:"click", …}`）——前端只改它关心的几个字段，
 * 其余原样带回后端。这样加新节点类型时这里不用跟着改。
 */
export interface DraftStep {
  node: Record<string, unknown> & { type: string };
  label: string;
  at_ms: number;
}

export interface RecordingDraft {
  steps: DraftStep[];
  notes: string[];
}

/** 官方模板（列表项）。`needs` 是需要的系统权限，空数组 = 开箱即用 */
export interface TemplateMeta {
  id: string;
  name: string;
  category: string;
  description: string;
  node_count: number;
  needs: string[];
}

export type StepStatus = "ok" | "failed" | "skipped" | "paused";
/** cancelled = 用户主动按了停止，和 failed 分开：一眼能看出不是流程坏了 */
export type RunStatus = "completed" | "failed" | "paused" | "cancelled";

export interface LogEntry {
  at: string;
  node_id: string;
  label: string;
  node_type: string;
  status: StepStatus;
  message: string;
  duration_ms: number;
  tier: string | null;
}

export interface RunReport {
  flow_id: string;
  flow_name: string;
  status: RunStatus;
  steps: LogEntry[];
  duration_ms: number;
  error: string | null;
  variables: Record<string, unknown>;
}

/**
 * 一次运行的可选参数。全部可选：不传就是"从头跑一遍"。
 *
 * 拆成对象而不是一路加位置参数：`run_flow` 已经有 5 个可选参数，
 * 位置调用在调用点读起来全是 `undefined, undefined, true`。
 */
export interface RunOptions {
  /** 从该节点起跑，跳过上游 */
  startFrom?: string | null;
  /** 演练：只解析目标，不真的点 / 输入 / 写文件 */
  dryRun?: boolean;
  /** 跑完这个节点就停（配合 startFrom = stopAfter 就是「试跑此节点」） */
  stopAfter?: string | null;
  /** 断点定义（含条件 / 命中计数 / 日志），引擎会在这些节点执行前停下 */
  breakpoints?: BreakpointSpec[];
  /** 第一个节点之前就停（「单步运行」） */
  debug?: boolean;
  /** 流程入参（键 = 流程声明的入参名；引擎丢弃未声明的） */
  params?: Record<string, string>;
}

/** 暂停快照：停在哪个节点**之前**，以及当时的变量 */
export interface DebugPaused {
  paused: boolean;
  node_id: string | null;
  variables: Record<string, unknown>;
}

/**
 * 运行进度：当前跑到哪个节点。
 *
 * 和 `DebugPaused` 回答的是两个问题：那个是"停在哪等我"，这个是"现在走到哪了"。
 * 没在跑的时候后端返回全空（`current: null, finished: false`），
 * 所以界面可以无脑轮询。
 */
export interface RunProgress {
  /** 正在执行的节点 id（两个节点之间的瞬间为空） */
  current: string | null;
  /** 已经跑完的节点 id；循环里同一个节点会出现多次，去重交给界面 */
  done: string[];
  /** 失败在哪个节点（null = 没失败） */
  failed: string | null;
  /** 这次运行已经结束（成功 / 失败 / 中止都算） */
  finished: boolean;
}

export interface AppMeta {
  version: string;
  data_dir: string;
  flows_dir: string;
  os_version: string;
}

export interface InstalledApp {
  name: string;
  bundle_id: string;
  path: string;
  version?: string;
}

export const NODE_LABELS: Record<string, string> = {
  click: "点击",
  type_text: "输入文本",
  read_text: "读取文本",
  press: "按下",
  scroll: "滚动",
  hover: "悬停",
  drag: "拖拽",
  find_image: "找图点击",
  key: "按键",
  wait_for: "等待",
  assert: "断言",
  set_var: "设置变量",
  compute: "计算",
  regex_extract: "正则提取",
  database: "数据库",
  condition: "条件",
  loop: "循环",
  shell: "Shell",
  apple_script: "AppleScript",
  http: "HTTP",
  websocket: "WebSocket",
  ssh: "SSH 远程执行",
  open_app: "打开 App",
  file_op: "文件操作",
  clipboard: "剪贴板",
  sys_control: "系统控制",
  file_diff: "目录对比",
  keep_awake: "桌面唤醒",
  mac_util: "Mac 原生操作",
  screenshot: "截图",
  ocr: "文字识别",
  notify: "通知",
  bark: "Bark 推送",
  human: "人工接管",
  sub_flow: "子流程",
  ai: "AI 对话",
  ai_image: "AI 生图",
  ai_video: "AI 文生视频",
  ai_batch: "AI 批量处理表格",
  json_parse: "JSON 解析 / 取值",
  agent: "Agent 智能体",
  agent_start: "Agent 启动",
  agent_decide: "Agent 决策",
  agent_route: "Agent 路由",
  agent_observe: "Agent 观察",
  agent_finish: "Agent 交付",
  agent_handoff: "子 Agent",
  agent_memory: "Agent 记忆",
  browser_open: "打开浏览器",
  browser_tab: "切换标签页",
  browser_navigate: "打开网页",
  browser_click: "网页点击",
  browser_type: "网页输入",
  browser_read: "读取网页",
  browser_eval: "执行 JS",
  browser_screenshot: "网页截图",
  browser_wait: "等待元素",
  browser_extract: "抽取表格",
  browser_network: "网络抓包",
  browser_download: "下载文件",
  browser_form: "表单细节",
  browser_cookie: "Cookie",
  mcp_call: "插件调用",
  notion: "Notion",
  free_api: "免费API",
  img_base64: "图片转base64",
  email_send: "发送邮件",
  email_read: "收取邮件",
  placeholder: "占位",
};

export const CANDIDATE_LABELS: Record<CandidateKind, string> = {
  identifier: "标识符",
  role_and_title: "角色+标题",
  structural_path: "结构路径",
  geometry: "相对位置",
  template: "视觉模板",
};

export const TRIGGER_LABELS: Record<TriggerKind, string> = {
  manual: "手动",
  schedule: "定时",
  file_watch: "文件变化",
  hotkey: "热键",
  webhook: "Webhook",
  email: "邮件",
  login: "登录时",
};

/** 常用 cron 预设，全部是后端解析器支持的写法 */
export const CRON_PRESETS: { label: string; cron: string }[] = [
  { label: "每天早上 9:00", cron: "0 9 * * *" },
  { label: "每个工作日 8:30", cron: "30 8 * * 1-5" },
  { label: "每小时", cron: "0 * * * *" },
  { label: "每 15 分钟", cron: "*/15 * * * *" },
  { label: "每周一 10:00", cron: "0 10 * * 1" },
  { label: "每月 1 号 9:00", cron: "0 9 1 * *" },
];

// ---------------------------------------------------------------- 插件市场（MCP）

/** MCP 传输：本地子进程（stdin/stdout 走 JSON-RPC）或远程 HTTP 端点 */
export type McpTransport =
  | { kind: "stdio"; command: string; args?: string[]; env?: Record<string, string> }
  | { kind: "http"; url: string; headers?: string[] };

/** 市场条目在安装时需要用户填的一项（目录、Token…） */
export interface McpCatalogInput {
  key: string;
  label: string;
  placeholder: string;
  hint: string;
  required: boolean;
  /** 密钥类：界面用密码框，不回显 */
  secret: boolean;
}

export interface McpCatalogEntry {
  id: string;
  name: string;
  publisher: string;
  /** files / dev / data / search / browser / other */
  category: string;
  summary: string;
  tags: string[];
  homepage: string;
  /** node / uv / 空 */
  runtime: string;
  transport: McpTransport;
  inputs: McpCatalogInput[];
  /** 本机运行时是否就绪（由后端算好，前端不重复判断） */
  ready: boolean;
}

export interface McpTool {
  name: string;
  description: string;
  input_schema: unknown;
  /** 服务端的 annotations（市场页显示「只读」徽标用） */
  annotations?: {
    readOnlyHint?: boolean;
    destructiveHint?: boolean;
    idempotentHint?: boolean;
    openWorldHint?: boolean;
  };
}

/** 已安装的插件。`tools` 为空 = 还没测试连接 */
export interface McpServer {
  id: string;
  name: string;
  description: string;
  transport: McpTransport;
  enabled: boolean;
  catalog_id?: string | null;
  installed_at?: string | null;
  tools: McpTool[];
  server_name: string;
  server_version: string;
  protocol_version: string;
  probed_at: string;
  probe_ms: number;
  last_error: string | null;
}

export interface McpRuntime {
  node?: string;
  uv?: string;
}

export interface McpMarket {
  entries: McpCatalogEntry[];
  servers: McpServer[];
  runtime: McpRuntime;
}

/** 流程节点选择器用（id、名字、工具清单） */
export interface McpOption {
  id: string;
  name: string;
  tools: McpToolOption[];
  probed: boolean;
}

/** 一个工具的可读摘要。schema 用来生成参数表单。 */
export interface McpToolOption {
  name: string;
  description: string;
  /** MCP 的 inputSchema（JSON Schema 子集） */
  schema: Record<string, unknown>;
  /** 服务端声明的只读提示 */
  read_only: boolean;
  destructive: boolean;
}

export const MCP_CATEGORIES: { key: string; label: string }[] = [
  { key: "all", label: "全部" },
  { key: "files", label: "文件" },
  { key: "dev", label: "开发" },
  { key: "data", label: "数据" },
  { key: "search", label: "搜索" },
  { key: "browser", label: "浏览器" },
  { key: "office", label: "办公" },
  { key: "other", label: "其他" },
];

// ---------------------------------------------------------------- 邮件

export type MailSecurity = "ssl" | "start_tls" | "plain";

/** 服务器配置的展示形态：**没有密码**，只有"有没有配" */
export interface EmailServerView {
  host: string;
  port: number;
  security: MailSecurity;
  security_label: string;
  username: string;
  has_password: boolean;
  /** 端口填 0 时由后端算出来的实际端口 */
  effective_port: number;
}

export interface EmailAccountView {
  id: string;
  name: string;
  email: string;
  display_name: string;
  smtp: EmailServerView;
  imap: EmailServerView | null;
}

export interface EmailPreset {
  key: string;
  label: string;
  smtp_host: string;
  smtp_port: number;
  smtp_security: MailSecurity;
  imap_host: string;
  imap_port: number;
  imap_security: MailSecurity;
  note: string;
}

export interface EmailView {
  accounts: EmailAccountView[];
  presets: EmailPreset[];
}

// ---------------------------------------------------------------- 通知（Bark）

/**
 * 全局推送配置的视图。**不含完整设备 Key**——只给掩码，
 * 让用户能对上"这是哪台设备"，又不能把它抄走。
 */
export interface BarkView {
  /** 存过的服务器原文；空 = 用官方服务器 */
  server: string;
  /** 官方服务器地址，界面拿它当 placeholder */
  default_server: string;
  has_key: boolean;
  /** 掩码，例如 `abc…5678` */
  key_hint: string;
  /** 默认分组：手机上按分组折叠 */
  group: string;
  /** 默认铃声 */
  sound: string;
  /** 默认级别：active / timeSensitive / passive */
  level: string;
}

/** 保存 Bark 配置。`key` 为 null = 保留原来的（界面只有掩码） */
export interface BarkInput {
  server: string;
  key: string | null;
  group: string;
  sound: string;
  level: string;
}

/** 群机器人的平台。钉钉没做（加签要 HMAC，关键词模式太残缺）。 */
export type WebhookKind = "wecom" | "feishu" | "slack";

/**
 * 一个群机器人通道。**不含完整地址**——只给主机名和尾部几位，
 * 足够认出是哪个群，又不足以被人抄走往群里发消息。
 */
export interface WebhookView {
  id: string;
  kind: WebhookKind;
  /** 平台全名，例如「企业微信群机器人」 */
  kind_label: string;
  /** 用户起的名字；没起就是平台名 */
  name: string;
  /** 例如 `qyapi.weixin.qq.com/…a91f6` */
  url_hint: string;
  has_url: boolean;
}

/** Webhook 触发服务的一份状态（与 Rust commands::webhook_trigger 一致） */
export interface WebhookEndpoint {
  flow_id: string;
  flow_name: string;
  token: string;
}

export interface WebhookTriggerStatus {
  running: boolean;
  port: number;
  lan: boolean;
  error: string | null;
  endpoints: WebhookEndpoint[];
  example: string;
}

/** 邮件触发守护的状态（与 Rust commands::email_trigger 一致） */
export interface EmailTriggerItem {
  flow_id: string;
  flow_name: string;
  account: string;
  query: string;
}

export interface EmailTriggerStatus {
  running: boolean;
  poll_secs: number;
  triggers: EmailTriggerItem[];
}

/** 无人值守运行失败的自动告警配置（与 Rust settings::FailureNotify 一致） */
export interface FailureNotify {
  enabled: boolean;
  bark: boolean;
  webhook_ids: string[];
  /** 发信邮箱账号 id；空 = 不发邮件 */
  email_account: string;
}

/** 保存通道。`url` 为 null = 保留原地址（界面只有掩码，回传不了明文） */
export interface WebhookInput {
  /** 空 = 新建 */
  id: string;
  kind: WebhookKind;
  name: string;
  url: string | null;
}

/** 提交给后端的账号。密码留空 = 不修改 */
export interface EmailAccountInput {
  id?: string | null;
  name: string;
  email: string;
  display_name: string;
  smtp: { host: string; port: number; security: MailSecurity; username: string };
  smtp_password?: string | null;
  imap?: { host: string; port: number; security: MailSecurity; username: string } | null;
  imap_password?: string | null;
}

export interface EmailSideResult {
  ok: boolean;
  ms: number;
  message: string;
}

export interface EmailTestResult {
  smtp: EmailSideResult;
  imap: EmailSideResult | null;
}

/** 系统里检测到的代理（只用于显示，路由由后端决定） */
export interface DetectedProxy {
  http: string | null;
  https: string | null;
  socks5: string | null;
  pac_url: string | null;
  auto_discovery: boolean;
  exceptions: string[];
}

/**
 * 网络设置视图。
 *
 * `proxy` 为 null = 系统里一个代理都没配；`env_proxy` 是环境变量里的代理，
 * 关掉开关后不会用它——界面要显式说明，否则"我设了 HTTP_PROXY 怎么没生效"很难查。
 */
export interface NetworkView {
  use_system_proxy: boolean;
  proxy: DetectedProxy | null;
  env_proxy: string | null;
  note: string;
}

/**
 * 一条自定义节点的清单（与 Rust 的 `custom_node::CustomNode` 一一对应）。
 *
 * 字段值**平铺**在流程节点上，所以 `fields[].key` 不能和节点自带字段
 * （type / id / label / node …）重名——Rust 侧保存时会拒掉。
 */
export interface CustomNodeDef {
  id: string;
  label: string;
  category?: string;
  icon?: string;
  description?: string;
  destructive?: boolean;
  fields?: CustomNodeField[];
  exec: { kind: string } & Record<string, unknown>;
}

export interface CustomNodeField {
  key: string;
  label: string;
  kind?: string;
  default?: unknown;
  hint?: string;
  options?: string[];
  required?: boolean;
  picker?: "save" | "open" | "dir";
}

/** 清单的一份快照：结构 + 原文 + 解析错误 + 文件路径 */
export interface CustomNodesView {
  nodes: CustomNodeDef[];
  raw: string;
  error: string | null;
  path: string;
}

/** 一个断点的完整定义（与 Rust debug::Breakpoint 一致；字段留空 = 普通断点） */
export interface BreakpointSpec {
  node_id: string;
  /** 条件表达式（$i >= 50 为真才停）；求值报错按命中处理 */
  condition?: string | null;
  /** 第 N 次到达才停 */
  hit_target?: number | null;
  /** 日志断点：到达时写这行进日志，不停 */
  log?: string | null;
}

/** macrpa:// 深链的一个动作（后端 deeplink.rs 解析后登记，前端取走即清空） */
export interface UrlParam {
  name: string;
  value: string;
}

export interface UrlAction {
  /** `run` = 运行流程；`open` = 只打开到画布 */
  action: "run" | "open";
  flow_id: string;
  /** `run` 时 query 里的参数；流程入参功能用它注入初始 $变量 */
  params?: UrlParam[];
}
