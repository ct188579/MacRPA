import { Channel, invoke } from "@tauri-apps/api/core";
import { isTauri, mockInvoke } from "./mock";

import type {
  AiSettingsView,
  AndroidDevice,
  AiTestResult,
  AppInfo,
  AppMeta,
  AssistantChatResult,
  AssistantChatOpts,
  AssistantStreamEvent,
  AssistantTurn,
  BarkInput,
  BarkView,
  BaiduSettingsView,
  BaiduTestResult,
  WebhookInput,
  WebhookView,
  FailureNotify,
  WebhookTriggerStatus,
  EmailTriggerStatus,
  DiagnosisResult,
  FlowProposalResult,
  DebugPaused,
  ElementSnapshot,
  EmailAccountInput,
  EmailTestResult,
  EmailView,
  Flow,
  FlowSummary,
  FlowTree,
  GlobalVars,
  HotkeyParse,
  HotkeyServiceInfo,
  CustomNodesView,
  InstalledApp,
  LiveState,
  LoginItemStatus,
  McpMarket,
  McpOption,
  NetworkView,
  NodeLayout,
  PermissionDetail,
  PermissionStatus,
  PickResult,
  Point,
  RecordingDraft,
  DraftStep,
  TemplateMeta,
  RunOptions,
  RunProgress,
  RunReport,
  ScheduleInfo,
  SnapshotMeta,
  UrlAction,
} from "./types";

/** "3"→3、"true"→true，其余原样——调试器改变量时输入框里只有字符串 */
function coerceLoose(s: string): string | number | boolean {
  const t = s.trim();
  if (t === "true") return true;
  if (t === "false") return false;
  if (/^-?\d+$/.test(t)) return Number(t);
  if (/^-?\d+\.\d+$/.test(t)) return Number(t);
  return s;
}

/**
 * 统一的命令调用入口。
 *
 * 在 Tauri 里走真实的 Rust 命令；在浏览器里（`npm run dev`）自动落到
 * Mock 后端，方便不编译 Rust 也能验证界面与画布交互。
 */
function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  if (isTauri()) return invoke<T>(cmd, args);
  try {
    return Promise.resolve(mockInvoke<T>(cmd, args));
  } catch (e) {
    return Promise.reject(e);
  }
}

export const api = {
  // ---- 系统 ----
  permissionStatus: () => call<PermissionStatus>("permission_status"),
  requestPermission: () => call<PermissionStatus>("request_permission"),
  /**
   * 权限自诊断：本次运行的到底是哪个文件、签名稳不稳、系统里那条授权为什么对不上。
   *
   * 会读 codesign 签名指纹，不要放进轮询。
   */
  permissionDetail: () => call<PermissionDetail>("permission_detail"),
  /** 申请自动化授权（会弹系统窗，并在 系统设置 → 自动化 生成 MacRPA 这一行） */
  requestAutomation: () => call<string>("request_automation"),
  /** 清掉旧授权记录并重新申请。kind: accessibility / screen / automation */
  repairPermission: (kind: "accessibility" | "screen" | "automation") =>
    call<string>("repair_permission", { kind }),
  /** 重启自己。屏幕录制授权后必须重启进程才生效。 */
  restartApp: () => call<void>("restart_app"),
  openPrivacyPane: (pane: "accessibility" | "screen" | "automation" | "full_disk") =>
    call<void>("open_privacy_pane", { pane }),

  // ---- 系统通知（notify 节点）----

  /**
   * 系统通知权限是否已授予。
   *
   * 返回 `null` = 当前环境查不了：浏览器 dev 没有后端；未打包的裸二进制
   * 没注册通知插件（UNUserNotificationCenter 一碰就崩）。这两种情况引擎
   * 都走 osascript 兜底，权限无从谈起。
   */
  async notifyPermissionGranted(): Promise<boolean | null> {
    if (!isTauri()) return null;
    try {
      return await invoke<boolean>("plugin:notification|is_permission_granted");
    } catch {
      return null;
    }
  },
  /** 申请系统通知权限（弹系统授权框）。返回 null = 环境不支持。 */
  async requestNotifyPermission(): Promise<boolean | null> {
    if (!isTauri()) return null;
    try {
      return (
        (await invoke<string>("plugin:notification|request_permission")) ===
        "granted"
      );
    } catch {
      return null;
    }
  },
  /** 打开 系统设置 → 通知（权限被拒绝后的手动入口）。 */
  openNotificationSettings: () => call<void>("open_notification_settings"),
  listApps: () => call<AppInfo[]>("list_apps"),
  /** 本机已安装的 App（扫 .app bundle）。refresh=true 重新扫描。 */
  listInstalledApps: (refresh = false) =>
    call<InstalledApp[]>("list_installed_apps", { refresh }),
  appMeta: () => call<AppMeta>("app_meta"),
  /**
   * 重画 macOS 菜单栏里那一组菜单（App 菜单里的「设置…」等）。
   *
   * 原生菜单是后端建好的静态结构，切语言时前端调一次让它按新语言重建；
   * 旧版后端没有这条命令，调用失败直接忽略即可。
   */
  setMenuLanguage: (lang: "zh" | "en") => call<void>("set_menu_language", { lang }),
  cursorPosition: () => call<Point>("cursor_position"),
  androidDevices: () => call<AndroidDevice[]>("android_devices"),

  // ---- 拾取器 ----
  snapshotApp: (pid: number, depth = 12) =>
    call<ElementSnapshot>("snapshot_app", { pid, depth }),
  snapshotAt: (x: number, y: number) => call<ElementSnapshot>("snapshot_at", { x, y }),
  pick: (x: number, y: number) => call<PickResult>("pick", { x, y }),

  // ---- 流程 ----
  listFlows: () => call<FlowSummary[]>("list_flows"),
  getFlow: (id: string) => call<Flow>("get_flow", { id }),
  createFlow: (name: string) => call<Flow>("create_flow", { name }),
  saveFlow: (flow: Flow) => call<void>("save_flow", { flow }),
  /**
   * 只保存节点坐标（拖完就落盘）。
   *
   * 和 `saveFlow` 分开是有意的：坐标是低风险的视觉信息，可以自动保存；
   * 整条流程保存会把属性面板里还没确认的编辑一起写死。
   */
  saveFlowLayout: (id: string, layout: NodeLayout[]) =>
    call<number>("save_flow_layout", { id, layout }),
  deleteFlow: (id: string) => call<void>("delete_flow", { id }),
  validateFlow: (flow: Flow) => call<string[]>("validate_flow", { flow }),
  /**
   * 运行流程。
   * `startFrom` 指定从哪个节点起跑（跳过上游，调试用）；不传 = 从入口跑。
   * `dryRun` 只解析目标、不真的点/输入。
   */
  runFlow: (id: string, opts?: RunOptions) =>
    // 参数名必须是 camelCase：Tauri v2 按 `flow_id` ← `flowId` 的规则映射。
    // 写成 snake_case 时命令不会报错（多出来的键被忽略），但**所有可选项都变成
    // undefined**——演练、断点、单步、试跑会静默失效，比直接报错更难查。
    call<RunReport>("run_flow", {
      id,
      startFrom: opts?.startFrom ?? null,
      dryRun: opts?.dryRun ?? false,
      stopAfter: opts?.stopAfter ?? null,
      breakpoints: opts?.breakpoints ?? [],
      debug: opts?.debug ?? false,
      params: opts?.params ?? null,
    }),
  /** 暂停期间改一个变量，下次放行时生效；false = 当前没在暂停 */
  debugSetVar: (flowId: string, name: string, value: string) =>
    call<boolean>("debug_set_var", {
      flowId,
      name,
      value: coerceLoose(value),
    }),
  listRuns: () => call<RunReport[]>("list_runs"),
  /** 取走 macrpa:// 深链的待办动作（取走即清空；后端 deeplink.rs 负责） */
  takePendingUrlActions: () => call<UrlAction[]>("take_pending_url_actions"),
  /**
   * 请求中止。返回 false = 这条流程已经不在运行（多半刚跑完）。
   * 真正停下发生在下一个节点边界：正在执行的单次系统调用不会被打断。
   */
  cancelFlow: (id: string) => call<boolean>("cancel_flow", { flowId: id }),
  /**
   * 当前暂停在哪。运行期间轮询调用；没在调试时永远返回 `paused: false`。
   * 用轮询而不是事件：不需要处理监听器生命周期，也不会漏掉"刚好在两次事件之间跑完"。
   */
  debugState: (flowId: string) => call<DebugPaused>("debug_state", { flowId }),
  /**
   * 放行暂停中的流程。`step = true` 只走一个节点。
   * 返回 false = 现在没有暂停中的运行（多半刚跑完）。
   */
  debugResume: (flowId: string, step = false) =>
    call<boolean>("debug_resume", { flowId, step }),
  /**
   * 运行进度：当前跑到哪个节点、哪些已经跑完。
   *
   * 和 `debugState` 分开是因为它回答的是另一个问题："让我看见流程走到哪了"，
   * 而不是"停在哪等我"。轮询间隔可以更粗（200ms），失败也无所谓。
   */
  runProgress: (flowId: string) => call<RunProgress>("run_progress", { flowId }),
  /** 导出成 JSON 文件，返回落盘路径（默认 ~/Downloads/名称.macrpa.json）。 */
  exportFlow: (id: string, path: string) => call<string>("export_flow", { id, path }),
  /** 从 JSON 文本导入。id 撞车时后端会自动换 id 并改名，不会覆盖已有流程。 */
  importFlow: (json: string) => call<Flow>("import_flow", { json }),

  // ---- 版本快照 ----
  /** 某流程的全部快照，新的在前。 */
  listSnapshots: (flowId: string) =>
    call<SnapshotMeta[]>("list_snapshots", { flowId }),
  /** 手动存一份（例如"改大改之前"留个后路）。 */
  createSnapshot: (flowId: string, reason?: string) =>
    call<SnapshotMeta>("create_snapshot", { flowId, reason: reason ?? null }),
  /** 恢复到某份快照；后端会先把当前状态存一份再覆盖。 */
  restoreSnapshot: (flowId: string, snapshotId: string) =>
    call<Flow>("restore_snapshot", { flowId, snapshotId }),

  // ---- 网络 ----
  /**
   * 网络设置。读的时候后端会顺手重新读一遍系统代理并应用——
   * 打开设置页就等于"刷新一次"，不用另外点按钮。
   */
  networkSettings: () => call<NetworkView>("get_network_settings"),
  /** 切换「走系统代理」。返回应用后的新状态（含检测到的代理）。 */
  saveNetworkSettings: (useSystemProxy: boolean) =>
    call<NetworkView>("save_network_settings", { useSystemProxy }),
  /** 重新读系统代理（在 Clash 里换了端口之后用） */
  refreshSystemProxy: () => call<NetworkView>("refresh_system_proxy"),
  /** 用系统默认浏览器打开网页。只接受 http/https。 */
  openExternal: (url: string) => call<void>("open_external", { url }),

  // ---- AI ----
  /** AI 设置。**不含完整 Key**，只有掩码与"是否已配置"。 */
  aiSettings: () => call<AiSettingsView>("get_ai_settings"),
  /** AI 语义自愈开关（默认关） */
  setHealWithAi: (on: boolean) => call<boolean>("set_heal_with_ai", { on }),
  /**
   * 保存 AI 设置。对话档 base_url / model / timeoutSecs 与 apiKey 均为三态：
   * `undefined/null` = 保持原样（保存生图档时不带对话档的值），`""`/`0` = 清除，其它 = 覆盖。
   * 前端不需要（也拿不到）明文 Key 来回传，掩码才有意义。
   */
  saveAiSettings: (s: {
    baseUrl?: string | null;
    model?: string | null;
    apiKey?: string;
    timeoutSecs?: number | null;
    /** 生图 / 视频 / 向量端点。字段三态：undefined = 不变，"" = 清除，"x" = 覆盖 */
    image?: { baseUrl?: string; model?: string; apiKey?: string };
    video?: { baseUrl?: string; model?: string; apiKey?: string };
    embed?: { baseUrl?: string; model?: string; apiKey?: string };
    /** 验证码 OCR 端点。同上三态；留空 = 用本机 OCR */
    ocr?: { baseUrl?: string; model?: string; apiKey?: string };
  }) =>
    call<AiSettingsView>("save_ai_settings", {
      baseUrl: s.baseUrl ?? null,
      model: s.model ?? null,
      apiKey: s.apiKey,
      timeoutSecs: s.timeoutSecs ?? null,
      image: s.image && {
        baseUrl: s.image.baseUrl ?? null,
        model: s.image.model ?? null,
        apiKey: s.image.apiKey ?? null,
      },
      video: s.video && {
        baseUrl: s.video.baseUrl ?? null,
        model: s.video.model ?? null,
        apiKey: s.video.apiKey ?? null,
      },
      ocr: s.ocr && {
        baseUrl: s.ocr.baseUrl ?? null,
        model: s.ocr.model ?? null,
        apiKey: s.ocr.apiKey ?? null,
      },
      embed: s.embed && {
        baseUrl: s.embed.baseUrl ?? null,
        model: s.embed.model ?? null,
        apiKey: s.embed.apiKey ?? null,
      },
    }),
  /** 用当前设置真发一次最小请求，验证 Key / 端点 / 模型名。 */
  testAiConnection: () => call<AiTestResult>("test_ai_connection"),
  /** 整表保存小助手可切换的模型。`apiKey` 缺省 = 保留原 Key，"" = 清除。 */
  saveAssistantModels: (
    models: { id: string; name: string; baseUrl: string; model: string; apiKey?: string }[]
  ) => call<AiSettingsView>("save_assistant_models", { models }),

  // ---- 百度翻译 ----
  /** 百度翻译凭证（只回掩码）。 */
  baiduSettings: () => call<BaiduSettingsView>("get_baidu_settings"),
  /**
   * 保存百度翻译凭证。三项都是三态：
   * `undefined` = 保持原样，`""` = 清除，其它 = 覆盖。
   */
  saveBaiduSettings: (s: { appid?: string; secret?: string; apiKey?: string }) =>
    call<BaiduSettingsView>("save_baidu_settings", {
      appid: s.appid,
      secret: s.secret,
      apiKey: s.apiKey,
    }),
  /** 用当前凭证真翻一句「你好」，验证 APPID / 密钥是否配对。 */
  testBaiduTranslate: () => call<BaiduTestResult>("test_baidu_translate"),

  // ---- AI 小助手 ----
  /** 聊一轮（非流式）。history 不含本轮 message；流式失败时前端用它兜底。 */
  assistantChat: (history: AssistantTurn[], message: string, opts?: AssistantChatOpts) =>
    call<AssistantChatResult>("assistant_chat", {
      history,
      message,
      modelId: opts?.modelId ?? null,
      images: opts?.images ?? [],
    }),
  /**
   * 流式聊一轮：思考过程与正文分别回调，最后返回完整结果（含 action）。
   * 浏览器预览模式没有 SSE 通道，降级成非流式后一次性推一条 text 事件。
   */
  assistantChatStream: async (
    history: AssistantTurn[],
    message: string,
    onEvent: (ev: AssistantStreamEvent) => void,
    opts?: AssistantChatOpts
  ): Promise<AssistantChatResult> => {
    if (isTauri()) {
      const channel = new Channel<AssistantStreamEvent>();
      channel.onmessage = onEvent;
      return invoke<AssistantChatResult>("assistant_chat_stream", {
        history,
        message,
        modelId: opts?.modelId ?? null,
        images: opts?.images ?? [],
        onEvent: channel,
      });
    }
    const r = await call<AssistantChatResult>("assistant_chat", {
      history,
      message,
      modelId: opts?.modelId ?? null,
      images: opts?.images ?? [],
    });
    onEvent({ kind: "text", text: r.text });
    return r;
  },
  /** 对话式生成一条新流程（后端自带自愈重试 + JSON 语法复核）。 */
  assistantBuildFlow: (requirement: string, path?: string, modelId?: string) =>
    call<FlowProposalResult>("assistant_build_flow", {
      requirement,
      path: path ?? null,
      modelId: modelId ?? null,
    }),
  /** 让 AI 修复流程；failure 是失败摘要（节点 + 报错）。 */
  assistantFixFlow: (flow: Flow, failure: string, modelId?: string) =>
    call<FlowProposalResult>("assistant_fix_flow", {
      flow,
      failure,
      modelId: modelId ?? null,
    }),
  /** 一键诊断：只解释报错，不改流程。 */
  assistantDiagnose: (flow: Flow, errorText: string) =>
    call<DiagnosisResult>("assistant_diagnose", { flow, errorText }),

  // ---- 定时任务 ----
  listSchedules: () => call<ScheduleInfo[]>("list_schedules"),
  describeCron: (expr: string) => call<string>("describe_cron", { expr }),
  previewSchedule: (flowId: string, index: number) =>
    call<string>("preview_schedule", { flowId, index }),
  installSchedule: (flowId: string, index: number) =>
    call<ScheduleInfo>("install_schedule", { flowId, index }),
  uninstallSchedule: (flowId: string, index: number) =>
    call<void>("uninstall_schedule", { flowId, index }),
  runScheduleNow: (flowId: string) => call<string>("run_schedule_now", { flowId }),

  // ---- 热键（应用常驻） ----
  hotkeyStatus: () => call<HotkeyServiceInfo>("hotkey_status"),
  /** 打开/关闭热键服务；同时记住下次启动是否常驻 */
  setHotkeysEnabled: (enabled: boolean) =>
    call<HotkeyServiceInfo>("set_hotkeys_enabled", { enabled }),
  /** 流程改完之后重建注册表 */
  reloadHotkeys: () => call<HotkeyServiceInfo>("reload_hotkeys"),
  /** 组合键校验 + 规范化，输入框实时调用 */
  describeHotkey: (combo: string) =>
    call<HotkeyParse>("describe_hotkey", { combo }),

  // ---- 登录项 ----
  /** 登录时是否自动打开应用（热键常驻的前提） */
  loginItemStatus: () => call<LoginItemStatus>("login_item_status"),
  setLoginItem: (enabled: boolean) =>
    call<LoginItemStatus>("set_login_item", { enabled }),

  // ---- 插件市场（MCP） ----
  /** 市场目录 + 已安装列表 + 本机运行时。一次拿全，界面单次 setState */
  mcpMarket: () => call<McpMarket>("mcp_market"),
  /** 从市场装一个；`values` 填条目要求的那几项（目录、Token…） */
  installMcpServer: (catalogId: string, values: Record<string, string>) =>
    call<McpMarket>("install_mcp_server", { catalogId, values }),
  /** 自定义服务器：stdio（命令）或 http（URL） */
  addMcpServer: (s: {
    name: string;
    kind: "stdio" | "http";
    command?: string;
    args?: string;
    env?: string;
    url?: string;
    headers?: string;
  }) => call<McpMarket>("add_mcp_server", { server: s }),
  removeMcpServer: (id: string) => call<McpMarket>("remove_mcp_server", { id }),
  setMcpEnabled: (id: string, enabled: boolean) =>
    call<McpMarket>("set_mcp_enabled", { id, enabled }),
  /** 握手 + 列工具。失败信息在视图的 last_error 里 */
  probeMcpServer: (id: string) => call<McpMarket>("probe_mcp_server", { id }),
  /** 节点属性面板用：启用中的服务与它们的工具名 */
  mcpOptions: () => call<McpOption[]>("mcp_options"),

  // ---- 邮件 ----
  /** 账号列表 + 常见服务商预设。**不含密码** */
  emailAccounts: () => call<EmailView>("email_accounts"),
  /** 新增或编辑；密码留空 = 保留原值 */
  saveEmailAccount: (input: EmailAccountInput) =>
    call<EmailView>("save_email_account", { input }),
  removeEmailAccount: (id: string) => call<EmailView>("remove_email_account", { id }),
  /** 真连一次服务器（SMTP 握手 + IMAP 登录） */
  testEmailAccount: (id: string) => call<EmailTestResult>("test_email_account", { id }),
  /** 发一封测试信；to 留空 = 发给自己 */
  sendTestEmail: (id: string, to = "") =>
    call<string>("send_test_email", { id, to }),

  // ---- 通知（Bark 推送）----
  /** 读全局推送配置（设备 Key 只回掩码） */
  barkView: () => call<BarkView>("bark_view"),
  /** 保存配置；key 传 null = 保留原来的，传 "" = 清除 */
  saveBark: (input: BarkInput) => call<BarkView>("save_bark", { ...input }),
  /** 用已保存的配置真发一条测试推送 */
  testBark: () => call<string>("test_bark"),

  // ---- 群机器人（企业微信 / 飞书 / Slack）----
  /** 读通道列表（地址只回掩码） */
  webhooksView: () => call<WebhookView[]>("webhooks_view"),
  /** 新增或修改；`id` 空 = 新建，`url` 为 null = 保留原地址 */
  saveWebhook: (input: WebhookInput) =>
    call<WebhookView[]>("save_webhook", { ...input }),
  deleteWebhook: (id: string) => call<WebhookView[]>("delete_webhook", { id }),
  /** 往指定通道真发一条测试消息 */
  testWebhook: (id: string) => call<string>("test_webhook", { id }),

  // ---- Webhook 触发服务 ----
  webhookTriggerStatus: () => call<WebhookTriggerStatus>("webhook_trigger_status"),
  webhookTriggerSetLan: (on: boolean) =>
    call<WebhookTriggerStatus>("webhook_trigger_set_lan", { on }),
  /** 添加 / 删除触发器后调：服务按当前流程库重新评估"该不该在跑" */
  webhookTriggerRestart: () => call<WebhookTriggerStatus>("webhook_trigger_restart"),

  // ---- 邮件触发守护 ----
  emailTriggerStatus: () => call<EmailTriggerStatus>("email_trigger_status"),
  emailTriggerRestart: () => call<EmailTriggerStatus>("email_trigger_restart"),

  // ---- 失败自动告警（无人值守运行失败时推送）----
  failureNotifyView: () => call<FailureNotify>("failure_notify_view"),
  saveFailureNotify: (cfg: FailureNotify) =>
    call<FailureNotify>("save_failure_notify", { cfg }),

  // ---- 录制器 ----
  recorderStatus: () => call<LiveState>("recorder_status"),
  startRecording: () => call<void>("start_recording"),
  /** 停止录制：返回可编辑的草稿（不再直接生成流程） */
  stopRecording: (discard = false) =>
    call<RecordingDraft>("stop_recording", { discard }),
  /** 把编辑过的草稿落成流程 */
  commitRecording: (steps: DraftStep[], name?: string) =>
    call<Flow>("commit_recording", { steps, name: name ?? null }),

  // ---- 模板库 ----
  listTemplates: () => call<TemplateMeta[]>("list_templates"),
  createFromTemplate: (id: string) => call<Flow>("create_from_template", { id }),
  /** 把当前流程另存为模板（触发器不带走） */
  saveFlowAsTemplate: (flowId: string, name: string, description: string) =>
    call<TemplateMeta>("save_flow_as_template", { flowId, name, description }),

  // ---- 语音输入（系统 Speech.framework）----
  speechStart: () => call<void>("speech_start"),
  speechStop: () => call<void>("speech_stop"),

  // ---- Android 屏幕镜像（scrcpy-server）----
  androidMirrorStart: (serial: string, maxSize?: number) =>
    call<void>("android_mirror_start", { serial, maxSize }),
  androidMirrorStop: () => call<void>("android_mirror_stop"),
  androidMirrorTap: (serial: string, x: number, y: number) =>
    call<void>("android_mirror_tap", { serial, x, y }),
  androidMirrorKey: (serial: string, keycode: string) =>
    call<void>("android_mirror_key", { serial, keycode }),
  androidMirrorSwipe: (
    serial: string,
    x1: number,
    y1: number,
    x2: number,
    y2: number,
    durationMs = 220
  ) => call<void>("android_mirror_swipe", { serial, x1, y1, x2, y2, durationMs }),

  // ---- 流程工作目录（左侧「文件」页签）----
  /**
   * 当前工作目录的目录树。
   *
   * 树就是磁盘结构：用户在访达里建 / 改名 / 删，刷新一下这里就同步。
   * 所有写操作都返回**新的整棵树**，界面不需要自己猜改完长什么样。
   */
  flowTree: () => call<FlowTree>("flow_tree"),
  createFolder: (parent: string, name: string) =>
    call<FlowTree>("create_folder", { parent, name }),
  deleteFolder: (rel: string, recursive = false) =>
    call<FlowTree>("delete_folder", { rel, recursive }),
  /** 把流程移进某个文件夹；`targetDir` 空串 = 根目录 */
  moveFlow: (flowId: string, targetDir: string) =>
    call<FlowTree>("move_flow", { flowId, targetDir }),
  /** 换工作目录。`path` 不给 = 弹系统目录选择框；返回 null = 用户取消 */
  setWorkspaceRoot: (path?: string) =>
    call<FlowTree | null>("set_workspace_root", { path: path ?? null }),
  /** 在访达里定位某条路径（空 = 工作目录本身） */
  revealPath: (rel?: string) => call<void>("reveal_path", { rel: rel ?? null }),

  // ---- 目录树右键菜单 ----
  /** 在某个文件夹里新建流程（parent 空 = 根目录），返回新建的那条 */
  createFlowIn: (parent: string, name?: string) =>
    call<Flow>("create_flow_in", { parent, name: name ?? null }),
  /** 复制一条流程到目标文件夹（粘贴），返回副本 */
  duplicateFlow: (flowId: string, targetDir: string) =>
    call<Flow>("duplicate_flow", { flowId, targetDir }),
  /** 重命名流程（文件名跟着改） */
  renameFlow: (flowId: string, name: string) =>
    call<void>("rename_flow", { flowId, name }),
  /** 重命名文件夹，返回新树 */
  renameFolder: (rel: string, name: string) =>
    call<FlowTree>("rename_folder", { rel, name }),

  // ---- 局域网共享（节点属性面板里的文件选择器）----
  /** 用系统面板选文件（files）或文件夹（folder），返回绝对路径 */
  pickSharePaths: (kind: "files" | "folder") =>
    call<string[]>("pick_share_paths", { kind }),

  // ---- 保存路径选择器（生图 / 视频等要写出新文件的节点）----
  /** 系统原生「存储」对话框；取消返回 null */
  pickSavePath: (title: string, defaultName: string) =>
    call<string | null>("pick_save_path", { title, defaultName }),

  // ---- 自定义节点（用户自己定义的节点）----
  /** 清单 + 原文 + 解析错误。文件坏了也要能看到原文，否则用户没法修 */
  customNodesView: () => call<CustomNodesView>("custom_nodes_view"),
  /** 保存清单。解析不过整份拒绝——坏清单不会覆盖掉原来那份 */
  customNodesSave: (raw: string) =>
    call<CustomNodesView>("custom_nodes_save", { raw }),
  /** 用默认值试跑一条，返回最后一句日志（失败时抛出错误原文） */
  customNodesTest: (id: string) => call<string>("custom_nodes_test", { id }),

  // ---- 全局环境变量 ----
  /** 跨流程共享的初始变量（值存在本机，不进流程文件） */
  globalVars: () => call<GlobalVars>("get_global_vars"),
  saveGlobalVars: (vars: Record<string, string>) =>
    call<GlobalVars>("save_global_vars", { vars }),
};

/** 把 Tauri 的错误对象统一转成可读字符串 */
export function errText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return JSON.stringify(e);
}
