import { useEffect, useState } from "react";
import { api, errText } from "../lib/api";
import { setSplashEnabled, splashEnabled } from "../lib/splash";
import type {
  AiSettingsView,
  AiTestResult,
  AppMeta,
  AssistantModelView,
  BarkView,
  BaiduSettingsView,
  WebhookKind,
  WebhookView,
  EmailAccountView,
  EmailTestResult,
  EmailView,
  EndpointView,
  FailureNotify,
  LoginItemStatus,
  MailSecurity,
  NetworkView,
  PermissionStatus,
} from "../lib/types";
import Icon, { type IconName } from "../components/Icon";
import Sheet from "../components/Sheet";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { askConfirm } from "../components/Confirm";
import { setLang, useI18n, type Lang } from "../lib/i18n";
import CustomNodesSettings from "./CustomNodesSettings";
import { UpdateCard } from "../components/UpdateCard";

interface Props {
  perm: PermissionStatus | null;
  onRefreshPerm: () => void;
  /** 关掉这一层面板 */
  onClose: () => void;
}

type TabKey = "general" | "network" | "ai" | "notify" | "nodes" | "perm";

/**
 * 设置页的选项卡。
 *
 * 原来所有卡片竖着堆成一长条：找"代理开关"得滚过语言、权限、AI、邮件、
 * 数据、关于六张卡。它们之间没有任何关系，堆在一起只是按写代码的顺序排的。
 * 这里按"用户来这儿想改什么"分组。
 */
const TABS: { key: TabKey; label: string; sub: string; icon: IconName }[] = [
  { key: "general", label: "通用", sub: "语言、启动行为、数据与版本", icon: "settings" },
  { key: "network", label: "网络", sub: "系统代理与出网路由", icon: "plug" },
  { key: "ai", label: "AI", sub: "模型、端点与 API Key", icon: "sparkle" },
  { key: "notify", label: "通知", sub: "手机推送、群机器人与邮件账号", icon: "bell" },
  { key: "nodes", label: "自定义节点", sub: "自己定义的节点（命令 / 接口 / 插件）", icon: "plug" },
  { key: "perm", label: "权限", sub: "macOS 隐私授权状态", icon: "shield" },
];

/** 记住上次看的页签：查完权限关掉、下次再打开还停在权限页 */
const TAB_KEY = "macrpa.settings.tab";

function readTab(): TabKey {
  const v = localStorage.getItem(TAB_KEY);
  return TABS.some((x) => x.key === v) ? (v as TabKey) : "general";
}

export default function Settings({ perm, onRefreshPerm , onClose, inline }: Props & { inline?: boolean }) {
  const { t } = useI18n();
  const [meta, setMeta] = useState<AppMeta | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [tab, setTab] = useState<TabKey>(readTab);
  /** 正在重置哪一项权限（按钮防重入） */
  const [fixing, setFixing] = useState<string | null>(null);
  /** 重置后的一句话说明：系统窗是异步的，得告诉用户下一步做什么 */
  const [permTip, setPermTip] = useState<string | null>(null);

  const fixPermission = async (kind: "accessibility" | "screen" | "automation") => {
    setFixing(kind);
    setPermTip(null);
    try {
      setPermTip(await api.repairPermission(kind));
      onRefreshPerm();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setFixing(null);
    }
  };

  useEffect(() => {
    try {
      localStorage.setItem(TAB_KEY, tab);
    } catch {
      // 隐私模式存不下就算了，页签照样能切
    }
  }, [tab]);

  useEffect(() => {
    api
      .appMeta()
      .then(setMeta)
      .catch((e) => setErr(errText(e)));
  }, []);

  const rows: { key: string; title: string; desc: string; granted: boolean; pane: "accessibility" | "screen" | "automation" }[] = [
    {
      key: "ax",
      title: t("辅助功能（Accessibility）"),
      desc: t("读取其他应用的 UI 树、执行点击、监听全局输入。RPA 的核心权限。"),
      granted: perm?.accessibility ?? false,
      pane: "accessibility",
    },
    {
      key: "screen",
      title: t("屏幕录制（Screen Recording）"),
      desc: t("截图、录制回放、视觉兜底定位。macOS 15 起授权后需重启应用才生效。"),
      granted: perm?.screen_recording ?? false,
      pane: "screen",
    },
    {
      key: "auto",
      title: t("自动化（Apple Events）"),
      desc: t("通过 AppleScript 控制其他应用。首次调用时会弹窗询问。"),
      granted: perm?.automation ?? false,
      pane: "automation",
    },
  ];

  return (
    <Sheet label={t("设置")} width={960} onClose={onClose} rail={false} inline={inline}>
      <div className="topbar">
        <h1>{t("设置")}</h1>
        <span className="topbar-sub">{t(TABS.find((x) => x.key === tab)?.sub ?? "")}</span>
        <div className="spacer" />
        {tab === "perm" && (
          <Button variant="outline" size="sm" onClick={onRefreshPerm}>
            <Icon name="refresh" size={12} />
            {t("重新检测权限")}
          </Button>
        )}
      </div>

      <Tabs
        value={tab}
        onValueChange={(v) => setTab(v as TabKey)}
        className="flex-none gap-0"
      >
        <TabsList
          variant="line"
          aria-label={t("设置")}
          className="group-data-[orientation=horizontal]/tabs:h-[34px] h-[34px] w-full justify-start gap-0 overflow-x-auto border-b border-border px-4 py-0"
        >
          {TABS.map((x) => (
            <TabsTrigger
              key={x.key}
              value={x.key}
              className="h-[34px] flex-none rounded-none px-[11px] text-[12.5px] font-semibold text-[var(--ink-3)] hover:bg-[var(--panel-3)] hover:text-[var(--ink)] data-[state=active]:text-brand-ink after:bg-brand group-data-[orientation=horizontal]/tabs:after:bottom-0"
            >
              <Icon name={x.icon} size={13} strokeWidth={1.8} />
              {t(x.label)}
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>

      <div className="content">
        <div className="col" style={{ gap: 14 }}>
          {err && (
            <Alert variant="destructive">
              <Icon name="alert" size={14} />
              <div className="font-mono text-[12px] whitespace-pre-wrap">{err}</div>
            </Alert>
          )}

          {tab === "general" && (
            <>
              <LanguageCard />
              <UpdateCard />
              <LoginCard />
              <SplashCard />
              <Card className="gap-0 border-border py-0 shadow-none">
                <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
                  <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
                    {t("数据")}
                  </CardTitle>
                </CardHeader>
                <CardContent className="border-t border-border px-4 py-4">
                  <dl className="kv">
                    <dt>{t("数据目录")}</dt>
                    <dd className="mono">{meta?.data_dir ?? "—"}</dd>
                    <dt>{t("流程目录")}</dt>
                    <dd className="mono">{meta?.flows_dir ?? "—"}</dd>
                    <dt>{t("系统版本")}</dt>
                    <dd className="mono">macOS {meta?.os_version ?? "—"}</dd>
                    <dt>{t("应用版本")}</dt>
                    <dd className="mono">MacRPA v{meta?.version ?? "—"}</dd>
                  </dl>
                  <div className="muted tiny" style={{ marginTop: 10, lineHeight: 1.7 }}>
                    {t("流程以 JSON 存储，可纳入版本控制。分享给别人：在左侧「文件」页签里右键流程 →「导出 JSON…」，自己选保存位置，对方用「模板库 → 导入 JSON」拿进来即可。")}
                  </div>
                </CardContent>
              </Card>

              <Card className="gap-0 border-border py-0 shadow-none">
                <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
                  <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
                    {t("关于")}
                  </CardTitle>
                </CardHeader>
                <CardContent className="border-t border-border px-4 py-4">
                  <div className="muted small" style={{ lineHeight: 1.8 }}>
                    {t("MacRPA 是一个 macOS 原生自动化工作台，当前 v{version}。", {
                      version: meta?.version ?? "—",
                    })}
                    <br />
                    {t("已实现：AX 引擎（三级降级）、选择器生成、流程引擎、可视化画布、CGEventTap 录制器、按键节点、表格读写、launchd 定时调度、版本快照、AI 节点组（对话 / 生图 / OCR）。")}
                    <br />
                    {t("未实现：选择器自愈、截图原生实现（ScreenCaptureKit）、浏览器 CDP、子流程。")}
                  </div>
                </CardContent>
              </Card>
            </>
          )}

          {tab === "network" && <ProxyCard />}

          {tab === "ai" && (
            <>
              <AiCard />
              <BaiduTranslateCard />
            </>
          )}

          {tab === "notify" && (
            <>
              <BarkCard />
              <WebhookCard />
              <FailureNotifyCard />
              <EmailCard />
            </>
          )}

          {tab === "nodes" && <CustomNodesSettings />}

          {tab === "perm" && (
            <Card className="gap-0 border-border py-0 shadow-none">
              <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
                <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
                  {t("权限")}
                </CardTitle>
                <div className="spacer" />
                <span className="muted small">{t("三个权限都无法绕过，必须用户手动授予")}</span>
              </CardHeader>
              {permTip && (
                <div className="px-4 py-2.5">
                  <Alert className="text-[12px] leading-[1.6]">
                    <Icon name="alert" size={14} />
                    <div>{permTip}</div>
                  </Alert>
                </div>
              )}
              <CardContent className="border-t border-border p-0">
                {rows.map((r) => (
                  <div
                    key={r.key}
                    className="row border-b border-border"
                    style={{
                      padding: "12px 14px",
                      alignItems: "flex-start",
                    }}
                  >
                    <div style={{ flex: 1, minWidth: 0 }}>
                      <div style={{ fontWeight: 500 }}>{r.title}</div>
                      <div className="muted small" style={{ marginTop: 3, lineHeight: 1.6 }}>
                        {r.desc}
                      </div>
                    </div>
                    <Badge
                      variant="outline"
                      className={
                        r.granted
                          ? "h-[20px] rounded-full border-[var(--ok)]/25 bg-[var(--ok-soft)] px-2 text-[11px] font-semibold text-[var(--ok)]"
                          : "h-[20px] rounded-full border-[var(--warn)]/25 bg-[var(--warn-soft)] px-2 text-[11px] font-semibold text-[var(--warn)]"
                      }
                    >
                      <span className="size-[6px] rounded-full bg-current" />
                      {r.granted ? t("已授权") : t("未授权")}
                    </Badge>
                    {/* 未授权时先给「重置并授权」：旧签名留下的记录光打开面板勾不上，
                        必须 tccutil reset 之后重新申请。授权过的才只留「打开」。 */}
                    {!r.granted && (
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={fixing === r.key}
                        onClick={() => void fixPermission(r.key as "accessibility" | "screen" | "automation")}
                      >
                        {fixing === r.key ? t("正在申请…") : t("重置并授权")}
                      </Button>
                    )}
                    <Button variant="ghost" size="sm" onClick={() => api.openPrivacyPane(r.pane)}>
                      {t("打开")}
                    </Button>
                    {/* 辅助功能和屏幕录制都要重启：前者是因为 tccutil reset 之后
                        运行中的进程仍沿用旧的否决结论，后者是 TCC 在进程启动时
                        就缓存了判定。只有自动化不用重启。 */}
                    {!r.granted && r.key !== "automation" && (
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() => api.restartApp().catch((e) => setErr(errText(e)))}
                      >
                        <Icon name="refresh" size={11} />
                        {t("重启 App")}
                      </Button>
                    )}
                  </div>
                ))}
              </CardContent>
            </Card>
          )}
        </div>
      </div>
    </Sheet>
  );
}

// ---------------------------------------------------------------- 语言

/**
 * 语言切换。
 *
 * 就两个选项，所以不用下拉框——下拉框要点两下才看得到当前值和备选项，
 * 两个胶囊按钮一眼就能看出"现在是哪个、另一个是什么"。
 */
function LanguageCard() {
  const { t, lang } = useI18n();
  const options: { value: Lang; label: string; sub: string }[] = [
    { value: "zh", label: "简体中文", sub: "Chinese" },
    { value: "en", label: "English", sub: "英语" },
  ];

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">{t("语言")}</CardTitle>
        <Badge
          variant="secondary"
          className="h-[20px] rounded-full px-2 text-[11px] font-semibold"
        >
          {lang === "en" ? "EN" : "中文"}
        </Badge>
        <div className="spacer" />
        <span className="muted small">{t("切换后立即生效，不需要重启。")}</span>
      </CardHeader>
      <CardContent className="border-t border-border px-4 py-4">
        <ToggleGroup
          type="single"
          value={lang}
          onValueChange={(v) => {
            if (v) setLang(v as Lang);
          }}
          className="w-full flex-wrap gap-2.5"
        >
          {options.map((o) => (
            <ToggleGroupItem
              key={o.value}
              value={o.value}
              className="group h-auto flex-1 basis-[160px] items-start justify-between gap-2 border border-border bg-panel px-[13px] py-[11px] text-left hover:bg-[var(--panel-2)] data-[spacing=0]:rounded-[8px] data-[state=on]:border-brand-line data-[state=on]:bg-brand-soft"
            >
              <span className="flex flex-col items-start gap-0.5">
                <span className="text-[13px] font-medium">{o.label}</span>
                <span className="text-[11px] text-[var(--ink-3)]">{o.sub}</span>
              </span>
              <span className="ml-auto inline-grid size-[18px] shrink-0 place-items-center rounded-full border border-[var(--line-2)] bg-panel">
                <Icon
                  name="check"
                  size={11}
                  strokeWidth={2.8}
                  className={lang === o.value ? "opacity-100" : "opacity-0"}
                />
              </span>
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
        <div className="muted tiny" style={{ marginTop: 9, lineHeight: 1.7 }}>
          {t("界面语言")} · Interface language
        </div>
      </CardContent>
    </Card>
  );
}

// ---------------------------------------------------------------- 开机自启动

/**
 * 登录 macOS 后自动打开 MacRPA。
 *
 * 后端落在 `~/Library/LaunchAgents/com.macrpa.app.login.plist`（`RunAtLoad`），
 * 不用 `SMAppService`——本项目不签名分发，那条路在用户机器上只会以含糊的
 * `requiresApproval` 收场。代价是它出现在「登录项与扩展 → 允许在后台」里，
 * 而不是"登录时打开"列表，界面上得说清楚。
 *
 * 为什么值得放在通用页最上面：定时任务、热键、菜单栏图标全都依赖"应用在跑"。
 * 用户关掉窗口重启机器之后发现定时任务没执行，很难联想到是这个开关。
 */
function LoginCard() {
  const { t } = useI18n();
  const [login, setLogin] = useState<LoginItemStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    api
      .loginItemStatus()
      .then((v) => {
        setLogin(v);
        // 读状态本身失败（launchctl 不可用）也要说出来，别显示成"未开启"就完事
        if (v.error) setErr(v.error);
      })
      .catch((e) => setErr(errText(e)));
  }, []);

  const on = login?.enabled ?? false;

  const toggle = async () => {
    setBusy(true);
    setErr(null);
    try {
      const next = await api.setLoginItem(!on);
      setLogin(next);
      setErr(next.error);
    } catch (e) {
      setErr(errText(e));
      // 失败时以后端为准重新读一次，避免界面停在一个错的状态上
      try {
        setLogin(await api.loginItemStatus());
      } catch {
        /* ignore */
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
          {t("开机自启动")}
        </CardTitle>
        <Badge
          variant="outline"
          className={
            on
              ? "h-[20px] rounded-full border-[var(--ok)]/25 bg-[var(--ok-soft)] px-2 text-[11px] font-semibold text-[var(--ok)]"
              : "h-[20px] rounded-full px-2 text-[11px] font-semibold"
          }
        >
          <span className="size-[6px] rounded-full bg-current" />
          {on ? t("已开启") : t("已关闭")}
        </Badge>
        <div className="spacer" />
        <span className="muted small">{t("登录 macOS 后自动打开 MacRPA")}</span>
      </CardHeader>

      <CardContent className="border-t border-border px-4 py-4">
        <div className="row" style={{ gap: 12, alignItems: "flex-start" }}>
          <Switch
            checked={on}
            onCheckedChange={() => toggle()}
            disabled={busy || !login}
            aria-label={t("开机自启动")}
          />
          <div style={{ flex: 1, minWidth: 0 }}>
            <div style={{ fontWeight: 500 }}>{t("开机自启动")}</div>
            <div className="muted small" style={{ marginTop: 3, lineHeight: 1.65 }}>
              {t("定时任务、热键和菜单栏图标都依赖应用在运行。关掉它，重启后这些都不会自己回来——要等你手动打开 MacRPA。")}
            </div>
          </div>
        </div>

        <div className="muted tiny" style={{ marginTop: 10, lineHeight: 1.7 }}>
          {t("加入后可以在「系统设置 → 通用 → 登录项与扩展」里看到并随时关掉。")}
        </div>

        {login?.dev && on && (
          <Alert variant="warning" className="mt-2.5">
            <Icon name="alert" size={14} />
            <div className="text-[12px]">
              {t("当前是开发构建，登录时直接跑二进制：")}
              <span className="font-mono text-[11px]"> {login.target}</span>
              <div className="faint text-[11px]" style={{ marginTop: 4 }}>
                {t("辅助功能权限会归因到这个路径，删掉")} <span className="font-mono">target/</span>{" "}
                {t("后失效。打包成 .app 后会自动改成")} <span className="font-mono">open -a</span>{" "}
                {t("启动，权限跟随 App 包。")}
              </div>
            </div>
          </Alert>
        )}

        {err && (
          <Alert variant="destructive" className="mt-2.5">
            <Icon name="alert" size={14} />
            <div className="font-mono text-[12px]">{err}</div>
          </Alert>
        )}
      </CardContent>
    </Card>
  );
}

// ---------------------------------------------------------------- 启动动画

/**
 * 开屏动画开关（默认播放）。
 *
 * 值存在 localStorage 而不是 settings.json：`index.html` 的启动画面要
 * 在 React 甚至 Tauri 设置加载之前就决定去留，只有同步的本地存储赶得上。
 * 因此这里改完是**下次启动**生效，文案里必须写清楚。
 */
function SplashCard() {
  const { t } = useI18n();
  const [on, setOn] = useState(() => splashEnabled());

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
          {t("启动动画")}
        </CardTitle>
        <Badge
          variant="outline"
          className={
            on
              ? "h-[20px] rounded-full border-[var(--ok)]/25 bg-[var(--ok-soft)] px-2 text-[11px] font-semibold text-[var(--ok)]"
              : "h-[20px] rounded-full px-2 text-[11px] font-semibold"
          }
        >
          <span className="size-[6px] rounded-full bg-current" />
          {on ? t("已开启") : t("已关闭")}
        </Badge>
        <div className="spacer" />
        <span className="muted small">{t("开屏时播放猫咪动画")}</span>
      </CardHeader>

      <CardContent className="border-t border-border px-4 py-4">
        <div className="row" style={{ gap: 12, alignItems: "flex-start" }}>
          <Switch
            checked={on}
            onCheckedChange={(v: boolean) => {
              setOn(v);
              setSplashEnabled(v);
            }}
            aria-label={t("显示开屏动画")}
          />
          <div style={{ flex: 1, minWidth: 0 }}>
            <div style={{ fontWeight: 500 }}>{t("显示开屏动画")}</div>
            <div className="muted small" style={{ marginTop: 3, lineHeight: 1.65 }}>
              {t("启动时播放约 4 秒的开屏动画，点击任意处可跳过。关掉后直接进入工作台，下次启动生效。")}
            </div>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}

// ---------------------------------------------------------------- 网络

/**
 * 走不走系统代理。
 *
 * 为什么值得一个显式开关：MacRPA 所有出网请求（HTTP 节点、AI 节点、MCP、
 * 插件市场）共用同一个 reqwest 客户端，而它默认读 `HTTP_PROXY` 环境变量。
 * 从终端 `npm run tauri:dev` 启动时那是终端里的变量，从 Finder 双击启动时
 * 又完全没有——同一份流程两种启动方式表现不同，是最难查的一类问题。
 * 所以把路由收成一句话：**开 = 跟随系统设置，关 = 确定直连**。
 *
 * 卡片上必须显示"检测到了什么"，否则用户没法判断"开关开着怎么还是连不上"
 * 是因为系统里根本没配代理、配的是 PAC、还是配在别的网络服务上。
 */
function ProxyCard() {
  const { t } = useI18n();
  const [view, setView] = useState<NetworkView | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    api
      .networkSettings()
      .then(setView)
      .catch((e) => setErr(errText(e)));
  }, []);

  const run = async (fn: () => Promise<NetworkView>) => {
    setBusy(true);
    setErr(null);
    try {
      setView(await fn());
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const on = view?.use_system_proxy ?? false;
  const p = view?.proxy ?? null;
  const found = p
    ? ([
        p.http && `HTTP ${p.http}`,
        p.https && `HTTPS ${p.https}`,
        p.socks5 && `SOCKS ${p.socks5}`,
        p.pac_url && `PAC ${p.pac_url}`,
        p.auto_discovery && t("自动发现（WPAD）"),
      ].filter(Boolean) as string[])
    : [];

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">{t("网络")}</CardTitle>
        <Badge
          variant="outline"
          className={
            on
              ? "h-[20px] rounded-full border-[var(--ok)]/25 bg-[var(--ok-soft)] px-2 text-[11px] font-semibold text-[var(--ok)]"
              : "h-[20px] rounded-full px-2 text-[11px] font-semibold"
          }
        >
          <span className="size-[6px] rounded-full bg-current" />
          {on ? t("走系统代理") : t("直连")}
        </Badge>
        <div className="spacer" />
        <Button
          variant="outline"
          size="sm"
          onClick={() => run(api.refreshSystemProxy)}
          disabled={busy || !view}
          title={t("在代理工具里换了端口/节点之后，点这里重新读一次")}
        >
          <Icon name="refresh" size={12} />
          {busy ? t("读取中…") : t("重新读取")}
        </Button>
      </CardHeader>

      <CardContent className="border-t border-border px-4 py-4">
        <div className="row" style={{ gap: 12, alignItems: "flex-start" }}>
          <Switch
            checked={on}
            onCheckedChange={() => run(() => api.saveNetworkSettings(!on))}
            disabled={busy || !view}
            aria-label={t("走系统代理")}
          />
          <div style={{ flex: 1, minWidth: 0 }}>
            <div style={{ fontWeight: 500 }}>{t("走系统代理")}</div>
            <div className="muted small" style={{ marginTop: 3, lineHeight: 1.65 }}>
              {t("影响所有出网请求：HTTP 节点、AI 节点、MCP、插件市场。关掉是完全直连，连环境变量里的 HTTP_PROXY 也不看——这样流程在哪台机器、用什么方式启动，行为都一样。")}
            </div>
          </div>
        </div>

        <div className="proxy-facts">
          <div className="proxy-fact">
            <span className="proxy-fact-k">{t("系统代理")}</span>
            <span
              className="font-mono text-[12px]"
              title={p && p.exceptions.length > 0 ? p.exceptions.join("\n") : undefined}
            >
              {!p
                ? t("未配置")
                : found.length > 0
                  ? found.join(" · ")
                  : t("配了 PAC，但没有可直接转发的地址")}
            </span>
          </div>

          {p && p.exceptions.length > 0 && (
            <div className="proxy-fact">
              <span className="proxy-fact-k">{t("例外")}</span>
              <span className="font-mono text-[12px]" title={p.exceptions.join("\n")}>
                {t("{n} 条", { n: p.exceptions.length })} ·{" "}
                {p.exceptions.slice(0, 4).join("  ")}
                {p.exceptions.length > 4 ? " …" : ""}
              </span>
            </div>
          )}

          {view?.env_proxy && (
            <div className="proxy-fact">
              <span className="proxy-fact-k">{t("环境变量")}</span>
              <span className="font-mono text-[12px]">
                {view.env_proxy}
                {!on && <span className="faint"> · {t("已关闭，不会使用")}</span>}
              </span>
            </div>
          )}

          <div className="proxy-fact">
            <span className="proxy-fact-k">{t("当前")}</span>
            <span className="text-[12px]" style={{ color: "var(--ink-2)" }}>
              {view?.note ?? t("读取中…")}
            </span>
          </div>
        </div>

        {err && (
          <Alert variant="destructive" className="mt-2.5">
            <Icon name="alert" size={14} />
            <div className="font-mono text-[12px]">{err}</div>
          </Alert>
        )}
      </CardContent>
    </Card>
  );
}

// ---------------------------------------------------------------- AI 设置

/** 常见服务商预设：选中即填端点 + 默认模型，全部走 OpenAI 兼容协议。 */
const AI_PROVIDERS = [
  { name: "OpenAI", baseUrl: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  { name: "智谱 GLM", baseUrl: "https://open.bigmodel.cn/api/paas/v4", model: "glm-4-flash" },
  { name: "DeepSeek", baseUrl: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  { name: "Ollama（本地）", baseUrl: "http://localhost:11434/v1", model: "qwen2.5:7b" },
  { name: "月之暗面 Kimi", baseUrl: "https://api.moonshot.cn/v1", model: "moonshot-v1-8k" },
];

/**
 * AI 端点 / 模型 / Key。
 *
 * 三个界面决定都是为了"不让用户把 Key 弄丢或弄漏"：
 * 1. 已保存的 Key 只显示掩码，输入框留空 —— 想改就覆盖，不想改就别碰；
 * 2. 单独一个「清除」按钮，因为"留空保存"的语义是"保持不变"，不是"删掉"；
 * 3. 「测试连接」当场验一次，别等跑到流程第 12 步才发现 Key 是错的。
 */
type ModelTab = "chat" | "image" | "video" | "embed" | "ocr";

const MODEL_TABS: { key: ModelTab; label: string }[] = [
  { key: "chat", label: "对话模型" },
  { key: "image", label: "生图模型" },
  { key: "video", label: "视频模型" },
  { key: "embed", label: "向量模型" },
  { key: "ocr", label: "验证码模型" },
];

/** 生图 / 视频 / 向量三档各自的草稿。key 留空 = 不修改 */
interface EpDraft {
  baseUrl: string;
  model: string;
  key: string;
}

const blankEps = (): Record<"image" | "video" | "embed" | "ocr", EpDraft> => ({
  image: { baseUrl: "", model: "", key: "" },
  video: { baseUrl: "", model: "", key: "" },
  embed: { baseUrl: "", model: "", key: "" },
  ocr: { baseUrl: "", model: "", key: "" },
});

function AiCard() {
  const { t } = useI18n();
  const [view, setView] = useState<AiSettingsView | null>(null);
  const [tab, setTab] = useState<ModelTab>("chat");
  const [baseUrl, setBaseUrl] = useState("");
  const [model, setModel] = useState("");
  const [timeout, setTimeoutSecs] = useState("");
  const [keyInput, setKeyInput] = useState("");
  const [eps, setEps] = useState<Record<"image" | "video" | "embed" | "ocr", EpDraft>>(blankEps);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [test, setTest] = useState<AiTestResult | null>(null);
  const [err, setErr] = useState<string | null>(null);

  const adopt = (v: AiSettingsView) => {
    setView(v);
    setBaseUrl(v.base_url);
    setModel(v.model);
    setTimeoutSecs(String(v.timeout_secs));
    const d = (e: EndpointView): EpDraft => ({ baseUrl: e.base_url, model: e.model, key: "" });
    setEps({ image: d(v.image), video: d(v.video), embed: d(v.embed), ocr: d(v.ocr) });
  };

  useEffect(() => {
    api
      .aiSettings()
      .then(adopt)
      .catch((e) => setErr(errText(e)));
  }, []);

  const saveChat = async (apiKey?: string) => {
    setSaving(true);
    setErr(null);
    setTest(null);
    try {
      const v = await api.saveAiSettings({
        baseUrl,
        model,
        timeoutSecs: Number(timeout) || 0, // 0 = 恢复默认超时
        apiKey,
      });
      adopt(v);
      setKeyInput("");
    } catch (e) {
      setErr(errText(e));
    } finally {
      setSaving(false);
    }
  };

  /** 保存生图 / 视频 / 向量档。Key 输入框留空 = 保持原样（和对话档一致） */
  const saveEp = async (kind: "image" | "video" | "embed" | "ocr", clearKey = false) => {
    const d = eps[kind];
    setSaving(true);
    setErr(null);
    try {
      const v = await api.saveAiSettings({
        [kind]: {
          baseUrl: d.baseUrl,
          model: d.model,
          apiKey: clearKey ? "" : d.key.trim() || undefined,
        },
      });
      adopt(v);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setSaving(false);
    }
  };

  const runTest = async () => {
    setTesting(true);
    setErr(null);
    setTest(null);
    try {
      setTest(await api.testAiConnection());
    } catch (e) {
      setErr(errText(e));
    } finally {
      setTesting(false);
    }
  };

  const dirtyChat =
    view !== null &&
    (baseUrl !== view.base_url ||
      model !== view.model ||
      String(view.timeout_secs) !== timeout ||
      keyInput.trim() !== "");

  const dirtyEp =
    view !== null &&
    tab !== "chat" &&
    (() => {
      const d = eps[tab];
      const v = view[tab];
      return d.baseUrl !== v.base_url || d.model !== v.model || d.key.trim() !== "";
    })();

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">AI</CardTitle>
        <Badge
          variant="secondary"
          className="h-[20px] rounded-full px-2 text-[11px] font-semibold"
        >
          {t("可选")}
        </Badge>
        <div className="spacer" />
        {view &&
          (view.has_key ? (
            <Badge
              variant="outline"
              className="h-[20px] rounded-full border-[var(--ok)]/25 bg-[var(--ok-soft)] px-2 text-[11px] font-semibold text-[var(--ok)]"
            >
              <span className="size-[6px] rounded-full bg-current" />
              {view.from_env ? t("来自环境变量") : t("已配置")}
            </Badge>
          ) : (
            <Badge
              variant="outline"
              className="h-[20px] rounded-full border-[var(--warn)]/25 bg-[var(--warn-soft)] px-2 text-[11px] font-semibold text-[var(--warn)]"
            >
              <span className="size-[6px] rounded-full bg-current" />
              {t("未配置")}
            </Badge>
          ))}
      </CardHeader>

      <CardContent className="border-t border-border px-4 py-4">
        {/* 五档模型共用一张卡：对话是主档，其余档留空就沿用对话的端点与 Key；
            验证码档留空则不启用模型，验证码节点回落本机 OCR */}
        <div className="row" style={{ gap: 6, marginBottom: 12 }}>
          <ToggleGroup
            type="single"
            value={tab}
            onValueChange={(v) => {
              if (v) setTab(v as ModelTab);
            }}
            className="gap-1.5"
          >
            {MODEL_TABS.map((m) => (
              <ToggleGroupItem
                key={m.key}
                value={m.key}
                className="h-[26px] border border-border bg-panel px-[11px] text-[12px] hover:bg-[var(--panel-2)] data-[spacing=0]:rounded-[8px] data-[state=on]:border-brand-line data-[state=on]:bg-brand-soft data-[state=on]:text-brand-ink"
              >
                {t(m.label)}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
          <div className="spacer" />
          {tab !== "chat" && tab !== "ocr" && view?.[tab]?.inherit && (
            <Badge
              variant="secondary"
              className="h-[20px] rounded-full px-2 text-[11px] font-semibold"
            >
              {t("完全沿用对话模型")}
            </Badge>
          )}
        </div>

        {/* 这段说明是整页最长的正文，原来铺满 640px 宽，一行 90 多字。
            限到 68ch 之后读起来才是一段话，而不是一条横贯面板的横线。 */}
        <div className="muted small prose" style={{ marginBottom: 12 }}>
          <p>
            {t("只给「AI 节点」和「验证码识别」用。任何 OpenAI 兼容端点都行（OpenAI、DeepSeek、通义、Kimi、Ollama…），改端点即可切换。")}
          </p>
          <p>
            <strong>{t("Key 只存本机")}</strong>
            {t("（权限 0600），不会写进流程文件——流程被分享出去时不会带上它。")}
          </p>
        </div>

        {tab === "chat" ? (
        <div className="row" style={{ gap: 10, alignItems: "flex-start", flexWrap: "wrap" }}>
          <label className="field" style={{ flex: "0 1 170px", minWidth: 0 }}>
            <span className="field-label">{t("服务商预设")}</span>
            <Select
              value="__none__"
              onValueChange={(v) => {
                const p = AI_PROVIDERS.find((x) => x.name === v);
                if (p) {
                  setBaseUrl(p.baseUrl);
                  setModel(p.model);
                }
              }}
            >
              <SelectTrigger className="w-full">
                <SelectValue placeholder={t("选择后自动填端点和模型…")} />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="__none__">{t("选择后自动填端点和模型…")}</SelectItem>
                {AI_PROVIDERS.map((p) => (
                  <SelectItem key={p.name} value={p.name}>
                    {p.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <span className="field-hint">{t("OpenAI 兼容协议，改端点即可换厂商")}</span>
          </label>

          <label className="field" style={{ flex: "1 1 260px", minWidth: 0 }}>
            <span className="field-label">{t("端点")}</span>
            <Input
              className="font-mono"
              value={baseUrl}
              placeholder={view?.defaults.base_url}
              onChange={(e) => setBaseUrl(e.target.value)}
            />
            <span className="field-hint">
              {t("不带 /chat/completions 也行，会自动补")}
              {view && baseUrl !== view.defaults.base_url && (
                <Button
                  variant="ghost"
                  size="xs"
                  className="ml-1.5 h-[18px] px-1 text-[11px]"
                  onClick={() => setBaseUrl(view.defaults.base_url)}
                >
                  {t("恢复默认")}
                </Button>
              )}
            </span>
          </label>

          <label className="field" style={{ flex: "0 1 200px", minWidth: 0 }}>
            <span className="field-label">{t("模型")}</span>
            <Input
              className="font-mono"
              value={model}
              placeholder={view?.defaults.model}
              onChange={(e) => setModel(e.target.value)}
            />
            <span className="field-hint">{t("AI 节点里可单独覆盖")}</span>
          </label>

          <label className="field" style={{ flex: "0 1 110px", minWidth: 0 }}>
            <span className="field-label">{t("超时（秒）")}</span>
            <Input
              type="number"
              min={5}
              value={timeout}
              onChange={(e) => setTimeoutSecs(e.target.value)}
            />
          </label>
        </div>
        ) : (() => {
          const d = eps[tab];
          const ep = view?.[tab];
          return (
            <>
              <div className="row" style={{ gap: 10, alignItems: "flex-start", flexWrap: "wrap" }}>
                <label className="field" style={{ flex: "1 1 260px", minWidth: 0 }}>
                  <span className="field-label">{t("端点")}</span>
                  <Input
                    className="font-mono"
                    value={d.baseUrl}
                    placeholder={ep?.effective_base_url}
                    onChange={(e) =>
                      setEps((s) => ({ ...s, [tab]: { ...s[tab], baseUrl: e.target.value } }))
                    }
                  />
                  <span className="field-hint">
                    {tab === "video"
                      ? t("视频接口路径各家不同，直接填完整地址（OpenAI 兼容 …/videos；百炼 …/video-synthesis）。留空会沿用对话端点，通常不能用于视频")
                      : t("留空 = 沿用对话模型的端点")}
                  </span>
                </label>
                <label className="field" style={{ flex: "0 1 200px", minWidth: 0 }}>
                  <span className="field-label">{t("模型")}</span>
                  <Input
                    className="font-mono"
                    value={d.model}
                    placeholder={tab === "ocr" ? "gpt-4o-mini / qwen-vl-max" : ep?.effective_model}
                    onChange={(e) =>
                      setEps((s) => ({ ...s, [tab]: { ...s[tab], model: e.target.value } }))
                    }
                  />
                  <span className="field-hint">
                    {tab === "embed"
                      ? t("留空 = text-embedding-3-small；向量接口不通时知识库会自动按关键词匹配")
                      : tab === "ocr"
                      ? t("必须填支持图片输入的模型；留空 = 不调用模型，用 macOS 自带 OCR")
                      : t("留空 = 沿用对话模型的模型名")}
                  </span>
                </label>
              </div>
            </>
          );
        })()}

        <label className="field" style={{ marginTop: 4 }}>
          <span className="field-label">API Key</span>
          {tab === "chat" ? (
            <Input
              className="font-mono"
              type="password"
              autoComplete="off"
              value={keyInput}
              placeholder={
                view?.has_key
                  ? t("已保存 {hint}，留空则不修改", { hint: view.key_hint })
                  : t("sk-…（粘贴后点保存）")
              }
              onChange={(e) => setKeyInput(e.target.value)}
            />
          ) : (
            <Input
              className="font-mono"
              type="password"
              autoComplete="off"
              value={eps[tab].key}
              placeholder={
                view?.[tab]?.own_key
                  ? t("已保存 {hint}，留空则不修改", { hint: view[tab].key_hint })
                  : view?.[tab]?.has_key
                  ? t("沿用对话模型的 {hint}，输入则覆盖", { hint: view.key_hint })
                  : t("sk-…（粘贴后点保存）")
              }
              onChange={(e) =>
                setEps((s) => ({ ...s, [tab]: { ...s[tab], key: e.target.value } }))
              }
            />
          )}
          <span className="field-hint">
            {tab === "chat" ? (
              <>
                {t("也可以不填，改用环境变量")} <span className="font-mono">OPENAI_API_KEY</span>。
              </>
            ) : (
              t("各档默认共用对话 Key；要用不同账号才需要单独配")
            )}
          </span>
        </label>

        {err && (
          <Alert variant="destructive" className="mt-2.5">
            <Icon name="alert" size={14} />
            <div className="font-mono text-[12px]">{err}</div>
          </Alert>
        )}

        {test && tab === "chat" && (
          <Alert variant="success" className="mt-2.5">
            <Icon name="check" size={14} />
            <div className="text-[12px]">
              {t("连接成功")} · {test.model} · {test.latency_ms} ms · 「{test.reply}」
            </div>
          </Alert>
        )}

        <div className="row" style={{ gap: 8, marginTop: 12 }}>
          {tab === "chat" ? (
            <>
              <Button
                size="sm"
                onClick={() => saveChat(keyInput.trim() || undefined)}
                disabled={saving || !dirtyChat}
              >
                {saving ? t("保存中") : t("保存")}
              </Button>
              <Button
                variant="outline"
                size="sm"
                onClick={runTest}
                disabled={testing || !view?.has_key}
              >
                {testing ? t("测试中…") : t("测试连接")}
              </Button>
            </>
          ) : (
            <Button
              size="sm"
              onClick={() => saveEp(tab)}
              disabled={saving || !dirtyEp}
            >
              {saving ? t("保存中") : t("保存")}
            </Button>
          )}
          <div className="spacer" />
          {tab === "chat"
            ? view?.has_key && (
                <Button
                  variant="ghost"
                  size="sm"
                  className="text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                  onClick={() => saveChat("")}
                  disabled={saving}
                  title={t("删除本机保存的 Key")}
                >
                  {t("清除 Key")}
                </Button>
              )
            : view?.[tab]?.own_key && (
                <Button
                  variant="ghost"
                  size="sm"
                  className="text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                  onClick={() => saveEp(tab, true)}
                  disabled={saving}
                  title={t("删除本机保存的 Key，改用对话模型的 Key")}
                >
                  {t("清除 Key")}
                </Button>
              )}
        </div>

        {/* 小助手可切换的模型：对话档是默认项，这里配的是"额外几个" */}
        {tab === "chat" && <AssistantModelsEditor />}

        {tab === "chat" && (
          <div style={{ marginTop: 14 }}>
            <label className="field field-inline">
              <Checkbox
                checked={view?.heal_with_ai ?? false}
                onCheckedChange={(checked) => {
                  const on = checked === true;
                  api
                    .setHealWithAi(on)
                    .then((next) => setView((v) => (v ? { ...v, heal_with_ai: next } : v)))
                    .catch((e2) => setErr(errText(e2)));
                }}
              />
              <span className="field-label" style={{ margin: 0 }}>
                {t("AI 语义自愈（选择器失效时让模型认领元素）")}
              </span>
            </label>
            <div className="faint text-[11px]" style={{ marginTop: 4, lineHeight: 1.7 }}>
              {t(
                "默认关：规则自愈是本地毫秒级，AI 自愈要联网、花钱、慢。打开后，四条规则自愈都救不回来时才会问一次模型；没配模型时自动跳过。"
              )}
            </div>
          </div>
        )}
      </CardContent>
    </Card>
  );
}

// ---------------------------------------------------------------- 小助手可选模型

/** 一行的草稿。`key` 留空 = 不修改；`clearKey` = 这次保存把已存的 Key 删掉。 */
interface ModelDraft {
  id: string;
  name: string;
  baseUrl: string;
  model: string;
  key: string;
  hasKey: boolean;
  keyHint: string;
  clearKey: boolean;
}

// ---------------------------------------------------------------- 百度翻译

/** 表单状态。密钥两个框永远从空开始：界面只有掩码，回填等于把掩码当明文存一遍 */
type BaiduForm = { appid: string; secret: string; apiKey: string };

/**
 * 百度翻译凭证。
 *
 * 为什么放在「AI」页签：翻译节点是流程里最常用的"外部智能"之一，和 AI 节点
 * 是一类东西；但凭证完全不同——百度是 APPID + 密钥（签名鉴权），
 * 不是 OpenAI 那种 base_url + Key，所以单独一张卡，不塞进上面的端点表。
 *
 * 两个接口的凭证要求不一样，卡片里直接写清楚：
 * - 通用文本翻译：APPID + 密钥（就用密钥做 MD5 签名）
 * - 大模型翻译：推荐 API Key；没有 Key 时回落用密钥签名（需同一账号已开通该服务）
 */
function BaiduTranslateCard() {
  const { t } = useI18n();
  const [view, setView] = useState<BaiduSettingsView | null>(null);
  const [form, setForm] = useState<BaiduForm | null>(null);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const adopt = (v: BaiduSettingsView) => {
    setView(v);
    setForm({ appid: v.appid, secret: "", apiKey: "" });
  };

  useEffect(() => {
    api
      .baiduSettings()
      .then(adopt)
      .catch((e) => setErr(errText(e)));
  }, []);

  /** `override` 用于"清除"：显式传空串，与"留空 = 不修改"区分开 */
  const save = async (override?: { secret?: string; apiKey?: string }) => {
    if (!form) return;
    setSaving(true);
    setErr(null);
    setNote(null);
    try {
      adopt(
        await api.saveBaiduSettings({
          appid: form.appid,
          secret: override?.secret ?? (form.secret.trim() || undefined),
          apiKey: override?.apiKey ?? (form.apiKey.trim() || undefined),
        })
      );
      setNote(t("已保存"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setSaving(false);
    }
  };

  const test = async () => {
    setTesting(true);
    setErr(null);
    setNote(null);
    try {
      const r = await api.testBaiduTranslate();
      setNote(
        t("试译成功（{mode}）：你好 → {text} · {ms}ms", {
          mode: r.mode === "llm" ? t("大模型") : t("通用文本"),
          text: r.text,
          ms: r.latency_ms,
        })
      );
    } catch (e) {
      setErr(errText(e));
    } finally {
      setTesting(false);
    }
  };

  if (!form) {
    return (
      <Card className="gap-0 border-border py-0 shadow-none">
        <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
          <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
            {t("百度翻译")}
          </CardTitle>
        </CardHeader>
        <CardContent className="border-t border-border px-4 py-4">
          <div className="empty" style={{ padding: "16px 10px" }}>
            {err ?? t("读取中…")}
          </div>
        </CardContent>
      </Card>
    );
  }

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
          {t("百度翻译")}
        </CardTitle>
        <Badge
          variant="secondary"
          className="h-[20px] rounded-full px-2 text-[11px] font-semibold"
        >
          {t("可选")}
        </Badge>
        <div className="spacer" />
        {view?.ready && <span className="muted small">{t("已配置")}</span>}
      </CardHeader>

      <CardContent className="border-t border-border px-4 py-4">
        <div className="muted tiny" style={{ marginBottom: 12, lineHeight: 1.7 }}>
          {t(
            "流程里的「百度翻译·通用文本」和「百度翻译·大模型」两个节点都用这里的凭证。到 fanyi-api.baidu.com 注册开发者，在「开发者信息」页能看到 APPID 和密钥；大模型翻译还需在控制台「API Key 管理」建一个 Key 并开通该服务。凭证只存本机（0600 + 钥匙串），不会写进流程文件。"
          )}
        </div>

        <label className="field">
          <span className="field-label">{t("APPID")}</span>
          <Input
            className="font-mono"
            value={form.appid}
            placeholder={view?.appid ? t("已保存 {v}，留空则清除", { v: view.appid }) : "2015063000000001"}
            onChange={(e) => setForm({ ...form, appid: e.target.value })}
          />
          <span className="field-hint">
            {t("「开发者信息」页那串数字；两个接口都要它")}
          </span>
        </label>

        <label className="field">
          <span className="field-label">{t("密钥（通用文本翻译必填）")}</span>
          <div className="path-save-row">
            <Input
              className="font-mono"
              type="password"
              value={form.secret}
              placeholder={
                view?.has_secret
                  ? t("已保存 {hint}，留空则不修改", { hint: view.secret_hint })
                  : t("平台分配的密钥，用于 MD5 签名")
              }
              onChange={(e) => setForm({ ...form, secret: e.target.value })}
            />
            {view?.has_secret && (
              <Button
                variant="outline"
                size="sm"
                className="shrink-0"
                disabled={saving}
                onClick={() => save({ secret: "" })}
                title={t("清除已保存的密钥")}
              >
                {t("清除")}
              </Button>
            )}
          </div>
          <span className="field-hint">
            {t("APPID 与密钥必须同属一个账号，否则会报 54001 签名错误")}
          </span>
        </label>

        <label className="field">
          <span className="field-label">{t("API Key（大模型翻译，可选）")}</span>
          <div className="path-save-row">
            <Input
              className="font-mono"
              type="password"
              value={form.apiKey}
              placeholder={
                view?.has_api_key
                  ? t("已保存 {hint}，留空则不修改", { hint: view.api_key_hint })
                  : t("控制台「API Key 管理」里创建")
              }
              onChange={(e) => setForm({ ...form, apiKey: e.target.value })}
            />
            {view?.has_api_key && (
              <Button
                variant="outline"
                size="sm"
                className="shrink-0"
                disabled={saving}
                onClick={() => save({ apiKey: "" })}
                title={t("清除已保存的 API Key")}
              >
                {t("清除")}
              </Button>
            )}
          </div>
          <span className="field-hint">
            {t("大模型翻译优先用它；不填则回落到上面的密钥走签名鉴权（需同一账号已开通大模型翻译服务）")}
          </span>
        </label>

        <div className="field-row" style={{ marginTop: 4 }}>
          <Button size="sm" disabled={saving} onClick={() => save()}>
            {saving ? t("保存中…") : t("保存")}
          </Button>
          <Button variant="outline" size="sm" disabled={testing || !view?.ready} onClick={test}>
            {testing ? t("试译中…") : t("试译一句")}
          </Button>
          {note && <span className="muted small">{note}</span>}
          {err && (
            <span className="text-[12px]" style={{ color: "var(--danger)" }}>
              {err}
            </span>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

/**
 * 小助手输入框右下角那个下拉的候选。
 *
 * 对话档永远可用，这里配的是「额外几个」：比如日常用便宜的 flash，
 * 遇到难题临时切到 pro。端点 / Key 留空就沿用对话档，所以只填模型名
 * 也能用——同一个服务商开箱即用。
 */
function AssistantModelsEditor() {
  const { t } = useI18n();
  const [rows, setRows] = useState<ModelDraft[]>([]);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const adopt = (list: AssistantModelView[]) =>
    setRows(
      list.map((m) => ({
        id: m.id,
        name: m.name,
        baseUrl: m.base_url,
        model: m.model,
        key: "",
        hasKey: m.has_key,
        keyHint: m.key_hint,
        clearKey: false,
      }))
    );

  useEffect(() => {
    api
      .aiSettings()
      .then((v) => adopt(v.assistant_models))
      .catch((e) => setErr(errText(e)));
  }, []);

  const patch = (id: string, p: Partial<ModelDraft>) => {
    setSaved(false);
    setRows((s) => s.map((r) => (r.id === id ? { ...r, ...p } : r)));
  };

  const add = () => {
    setSaved(false);
    setRows((s) => [
      ...s,
      {
        id: `m-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
        name: "",
        baseUrl: "",
        model: "",
        key: "",
        hasKey: false,
        keyHint: "",
        clearKey: false,
      },
    ]);
  };

  const remove = (id: string) => {
    setSaved(false);
    setRows((s) => s.filter((r) => r.id !== id));
  };

  const save = async () => {
    setSaving(true);
    setSaved(false);
    setErr(null);
    try {
      const v = await api.saveAssistantModels(
        rows.map((r) => ({
          id: r.id,
          name: r.name.trim(),
          baseUrl: r.baseUrl.trim(),
          model: r.model.trim(),
          apiKey: r.clearKey ? "" : r.key.trim() || undefined,
        }))
      );
      adopt(v.assistant_models);
      setSaved(true);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="assistant-models">
      <div className="row" style={{ gap: 8, alignItems: "baseline" }}>
        <span className="field-label">{t("小助手可选模型")}</span>
        <span className="faint small">{t("配好后可在小助手输入框右下角切换")}</span>
        <div className="spacer" />
        <Button variant="outline" size="sm" onClick={add}>
          <Icon name="plus" size={12} />
          {t("添加模型")}
        </Button>
      </div>

      {rows.length === 0 ? (
        <div className="faint small" style={{ marginTop: 8 }}>
          {t("还没有额外模型，小助手只用上面的对话模型。")}
        </div>
      ) : (
        rows.map((r) => (
          <div key={r.id} className="assistant-model-row">
            <label className="field" style={{ flex: "1 1 110px", minWidth: 0 }}>
              <span className="field-label">{t("显示名")}</span>
              <Input
                value={r.name}
                placeholder={r.model || t("例如 快速模型")}
                onChange={(e) => patch(r.id, { name: e.target.value })}
              />
            </label>
            <label className="field" style={{ flex: "1 1 130px", minWidth: 0 }}>
              <span className="field-label">{t("模型")}</span>
              <Input
                className="font-mono"
                value={r.model}
                placeholder="gpt-4o-mini"
                onChange={(e) => patch(r.id, { model: e.target.value })}
              />
            </label>
            <label className="field" style={{ flex: "2 1 180px", minWidth: 0 }}>
              <span className="field-label">{t("端点")}</span>
              <Input
                className="font-mono"
                value={r.baseUrl}
                placeholder={t("留空沿用对话模型")}
                onChange={(e) => patch(r.id, { baseUrl: e.target.value })}
              />
            </label>
            <label className="field" style={{ flex: "1 1 130px", minWidth: 0 }}>
              <span className="field-label">API Key</span>
              <Input
                className="font-mono"
                type="password"
                autoComplete="off"
                value={r.key}
                placeholder={
                  r.clearKey
                    ? t("保存后清除")
                    : r.hasKey
                      ? t("已保存 {hint}", { hint: r.keyHint })
                      : t("留空沿用对话 Key")
                }
                onChange={(e) => patch(r.id, { key: e.target.value })}
              />
            </label>
            <div className="assistant-model-row-actions">
              {r.hasKey && !r.clearKey && (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => patch(r.id, { clearKey: true })}
                >
                  {t("清除 Key")}
                </Button>
              )}
              <Button
                variant="ghost"
                size="icon-sm"
                className="text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                onClick={() => remove(r.id)}
                title={t("删除这个模型")}
              >
                <Icon name="trash" size={12} />
              </Button>
            </div>
          </div>
        ))
      )}

      {err && (
        <Alert variant="destructive" className="mt-2.5">
          <Icon name="alert" size={14} />
          <div className="font-mono text-[12px]">{err}</div>
        </Alert>
      )}

      <div className="row" style={{ gap: 8, marginTop: 10, alignItems: "center" }}>
        <Button size="sm" onClick={save} disabled={saving}>
          {saving ? t("保存中") : t("保存模型")}
        </Button>
        {saved && <span className="small muted">{t("已保存")}</span>}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- 邮件账号

interface MailForm {
  /** 选中的服务商预设（只用于一键填 host/port，不落盘） */
  preset: string;
  email: string;
  name: string;
  display_name: string;
  smtp_host: string;
  smtp_port: string;
  smtp_security: MailSecurity;
  password: string;
  with_imap: boolean;
  imap_host: string;
  imap_port: string;
  imap_security: MailSecurity;
}

function blankMailForm(): MailForm {
  return {
    preset: "qq",
    email: "",
    name: "",
    display_name: "",
    smtp_host: "smtp.qq.com",
    smtp_port: "465",
    smtp_security: "ssl",
    password: "",
    with_imap: true,
    imap_host: "imap.qq.com",
    imap_port: "993",
    imap_security: "ssl",
  };
}

const SECURITY_OPTIONS: { value: MailSecurity; label: string }[] = [
  { value: "ssl", label: "SSL/TLS（465 / 993）" },
  { value: "start_tls", label: "STARTTLS（587 / 143）" },
  { value: "plain", label: "不加密（仅本机 relay）" },
];

// ---------------------------------------------------------------- 通知（Bark）

/** 表单状态。`key` 是输入框的原始字符串；提交时才翻译成 null（= 不修改） */
type BarkForm = { server: string; key: string; group: string; sound: string; level: string };

const BARK_LEVELS: { value: string; label: string }[] = [
  { value: "", label: "默认" },
  { value: "active", label: "active（正常提示）" },
  { value: "timeSensitive", label: "timeSensitive（时效，可穿透专注模式）" },
  { value: "passive", label: "passive（静默，只进通知中心）" },
];

/**
 * 手机推送（Bark）。
 *
 * **为什么要有这张卡**：`bark` 节点原来必须手填设备 Key——可一台机器只有
 * 一台手机，"推到哪儿"是全局设定，让每条流程抄一遍既啰嗦又容易抄错。
 * 这里存一份默认值，节点里留空的字段自动回落；节点填了仍然以节点为准
 * （临时推给别人、或推到第二台设备）。
 *
 * 设备 Key 和 AI Key 一样**只回掩码**：拿到 Key 的人能给你的手机推任意内容。
 */
function BarkCard() {
  const { t } = useI18n();
  const [view, setView] = useState<BarkView | null>(null);
  const [form, setForm] = useState<BarkForm | null>(null);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const adopt = (v: BarkView) => {
    setView(v);
    // Key 框永远从空开始：界面只有掩码，回填等于把掩码当明文再存一遍
    setForm({
      server: v.server,
      key: "",
      group: v.group,
      sound: v.sound,
      level: v.level,
    });
  };

  useEffect(() => {
    api
      .barkView()
      .then(adopt)
      .catch((e) => setErr(errText(e)));
  }, []);

  const save = async (key: string | null) => {
    if (!form) return;
    setSaving(true);
    setErr(null);
    setNote(null);
    try {
      adopt(await api.saveBark({ ...form, key }));
      setNote(t("已保存"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setSaving(false);
    }
  };

  const test = async () => {
    setTesting(true);
    setErr(null);
    setNote(null);
    try {
      setNote(await api.testBark());
    } catch (e) {
      setErr(errText(e));
    } finally {
      setTesting(false);
    }
  };

  if (!form) {
    return (
      <Card className="gap-0 border-border py-0 shadow-none">
        <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
          <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
            {t("手机推送（Bark）")}
          </CardTitle>
        </CardHeader>
        <CardContent className="border-t border-border px-4 py-4">
          <div className="empty" style={{ padding: "16px 10px" }}>
            {err ?? t("读取中…")}
          </div>
        </CardContent>
      </Card>
    );
  }

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
          {t("手机推送（Bark）")}
        </CardTitle>
        <Badge
          variant="secondary"
          className="h-[20px] rounded-full px-2 text-[11px] font-semibold"
        >
          {t("可选")}
        </Badge>
        <div className="spacer" />
        {view?.has_key && (
          <span className="muted font-mono text-[12px]">
            {t("已保存 {hint}", { hint: view.key_hint })}
          </span>
        )}
      </CardHeader>

      <CardContent className="border-t border-border px-4 py-4">
        <div className="muted tiny" style={{ marginBottom: 12, lineHeight: 1.7 }}>
          {t("在 iPhone 上装 Bark App，首页那串地址里的 key 就是设备 Key。配好后，流程里的「Bark 推送」节点留空就推到这台设备；想推到别处再在节点里单独填。")}
        </div>

        <label className="field">
          <span className="field-label">{t("服务器地址")}</span>
          <Input
            className="font-mono"
            value={form.server}
            placeholder={view?.default_server ?? "https://api.day.app"}
            onChange={(e) => setForm({ ...form, server: e.target.value })}
          />
          <span className="field-hint">
            {t("用官方服务器就留空。自建 bark-server 才需要改，填 http(s)://主机:端口")}
          </span>
        </label>

        <label className="field">
          <span className="field-label">{t("设备 Key")}</span>
          <div className="path-save-row">
            <Input
              className="font-mono"
              type="password"
              value={form.key}
              placeholder={
                view?.has_key
                  ? t("已保存 {hint}，留空则不修改", { hint: view.key_hint })
                  : t("Bark App 首页显示的 key")
              }
              onChange={(e) => setForm({ ...form, key: e.target.value })}
            />
            {view?.has_key && (
              <Button
                variant="outline"
                size="sm"
                className="shrink-0"
                disabled={saving}
                onClick={() => save("")}
                title={t("清除已保存的设备 Key")}
              >
                {t("清除")}
              </Button>
            )}
          </div>
          <span className="field-hint">
            {t("和 API Key 一样只存本机（0600），不会写进流程文件，导出分享不会带出去")}
          </span>
        </label>

        <div className="field-row">
          <label className="field" style={{ flex: 1 }}>
            <span className="field-label">{t("默认分组")}</span>
            <Input
              value={form.group}
              placeholder="MacRPA"
              onChange={(e) => setForm({ ...form, group: e.target.value })}
            />
            <span className="field-hint">{t("手机上按分组折叠，多个流程的通知不会糊成一片")}</span>
          </label>
          <label className="field" style={{ flex: 1 }}>
            <span className="field-label">{t("默认铃声")}</span>
            <Input
              value={form.sound}
              placeholder="alarm"
              onChange={(e) => setForm({ ...form, sound: e.target.value })}
            />
            <span className="field-hint">{t("留空 = 用 Bark 的默认铃声")}</span>
          </label>
        </div>

        <label className="field">
          <span className="field-label">{t("默认级别")}</span>
          <Select
            value={form.level === "" ? "__none__" : form.level}
            onValueChange={(v) => setForm({ ...form, level: v === "__none__" ? "" : v })}
          >
            <SelectTrigger className="w-full">
              <SelectValue placeholder={t("默认")} />
            </SelectTrigger>
            <SelectContent>
              {BARK_LEVELS.map((l) => (
                <SelectItem key={l.value || "__none__"} value={l.value || "__none__"}>
                  {t(l.label)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <span className="field-hint">{t("时效级别能穿透专注模式；静默级别只进通知中心")}</span>
        </label>

        <div className="field-row" style={{ marginTop: 4 }}>
          <Button
            size="sm"
            disabled={saving}
            onClick={() => save(form.key.trim() ? form.key.trim() : null)}
          >
            {saving ? t("保存中…") : t("保存")}
          </Button>
          <Button variant="outline" size="sm" disabled={testing || !view?.has_key} onClick={test}>
            {testing ? t("发送中…") : t("发送测试推送")}
          </Button>
          {note && <span className="muted small">{note}</span>}
          {err && (
            <span className="text-[12px]" style={{ color: "var(--danger)" }}>
              {err}
            </span>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

/** 群机器人平台：值 + 名字 + 「去哪儿拿地址」 */
const WEBHOOK_KINDS: { value: WebhookKind; label: string; where: string }[] = [
  {
    value: "wecom",
    label: "企业微信",
    where: "群设置 → 群机器人 → 添加 → 复制 Webhook 地址",
  },
  {
    value: "feishu",
    label: "飞书",
    where: "群设置 → 群机器人 → 自定义机器人 → 复制 Webhook 地址",
  },
  {
    value: "slack",
    label: "Slack",
    where: "App 目录添加 Incoming Webhooks → 选频道 → 复制 Webhook URL",
  },
];

/** 编辑中的通道。`url` 是输入框原文，空 = 不修改（界面只有掩码） */
type WhDraft = { id: string; kind: WebhookKind; name: string; url: string };

/**
 * 群消息推送（企业微信 / 飞书 / Slack）。
 *
 * 和 Bark 的取舍不同：Bark 只有一个设备，所以是"一组全局默认值"；
 * 这里可能同时有「运维群」「发布群」，所以是**一张表**，流程里按 id 选。
 *
 * 地址一律只回掩码，编辑时留空表示不修改——URL 里带 key/token，
 * 拿到就能往群里发消息，和 AI Key 同等敏感。
 */
function WebhookCard() {
  const { t } = useI18n();
  const [list, setList] = useState<WebhookView[] | null>(null);
  const [draft, setDraft] = useState<WhDraft | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    api
      .webhooksView()
      .then(setList)
      .catch((e) => setErr(errText(e)));
  }, []);

  const whereOf = (k: WebhookKind) =>
    WEBHOOK_KINDS.find((x) => x.value === k)?.where ?? "";

  const save = async () => {
    if (!draft) return;
    setBusy("save");
    setErr(null);
    setNote(null);
    try {
      const url = draft.url.trim();
      const next = await api.saveWebhook({
        id: draft.id,
        kind: draft.kind,
        name: draft.name,
        // 编辑时留空 = 保留原地址；新建时留空会被后端拒绝（这是对的）
        url: url || (draft.id ? null : ""),
      });
      setList(next);
      setDraft(null);
      setNote(t("已保存"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const remove = async (c: WebhookView) => {
    const ok = await askConfirm(
      t("删掉通道「{name}」？用到它的流程会推不出去。", { name: c.name }),
      { ok: "删除" }
    );
    if (!ok) return;
    setBusy(c.id);
    setErr(null);
    setNote(null);
    try {
      setList(await api.deleteWebhook(c.id));
      if (draft?.id === c.id) setDraft(null);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const test = async (c: WebhookView) => {
    setBusy(c.id);
    setErr(null);
    setNote(null);
    try {
      setNote(await api.testWebhook(c.id));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
          {t("群消息推送（Webhook）")}
        </CardTitle>
        <Badge
          variant="secondary"
          className="h-[20px] rounded-full px-2 text-[11px] font-semibold"
        >
          {t("可选")}
        </Badge>
        <div className="spacer" />
        {list && list.length > 0 && (
          <span className="muted small">{t("{n} 个通道", { n: list.length })}</span>
        )}
      </CardHeader>

      <CardContent className="border-t border-border px-4 py-4">
        <div className="muted tiny" style={{ marginBottom: 12, lineHeight: 1.7 }}>
          {t(
            "把结果推到团队群：企业微信 / 飞书 / Slack 的自定义机器人。地址里带着 key，所以只存本机、只回掩码，不写进流程文件——流程导出分享时不会把群机器人一起送出去。"
          )}
        </div>

        {list === null && <div className="empty">{err ?? t("读取中…")}</div>}

        {list !== null && list.length === 0 && !draft && (
          <div className="empty" style={{ padding: "10px 0" }}>
            {t("还没配通道。加一个之后，流程里的「Webhook 推送」节点就能选它。")}
          </div>
        )}

        {list !== null &&
          list.map((c) => (
            <div
              key={c.id}
              className="flex items-center gap-2 border-b border-border"
              style={{ padding: "9px 0" }}
            >
              <div style={{ minWidth: 0, flex: 1 }}>
                <div style={{ fontSize: 13 }}>{c.name}</div>
                <div
                  className="muted truncate font-mono text-[11px]"
                  title={c.kind_label}
                >
                  {c.url_hint || t("未填地址")}
                </div>
              </div>
              <Button
                variant="outline"
                size="sm"
                disabled={busy !== null}
                onClick={() => test(c)}
              >
                {busy === c.id ? t("发送中…") : t("测试")}
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={busy !== null}
                onClick={() => {
                  setErr(null);
                  setNote(null);
                  // 地址框从空开始：回填掩码等于把掩码当明文再存一遍
                  setDraft({ id: c.id, kind: c.kind, name: c.name, url: "" });
                }}
              >
                {t("编辑")}
              </Button>
              <Button
                variant="destructive"
                size="sm"
                disabled={busy !== null}
                onClick={() => remove(c)}
              >
                {t("删除")}
              </Button>
            </div>
          ))}

        {draft ? (
          <div style={{ marginTop: 12 }}>
            <div className="field-row">
              <label className="field" style={{ flex: 1 }}>
                <span className="field-label">{t("平台")}</span>
                <Select
                  value={draft.kind}
                  onValueChange={(v) => setDraft({ ...draft, kind: v as WebhookKind })}
                >
                  <SelectTrigger className="w-full">
                    <SelectValue placeholder={t("平台")} />
                  </SelectTrigger>
                  <SelectContent>
                    {WEBHOOK_KINDS.map((k) => (
                      <SelectItem key={k.value} value={k.value}>
                        {t(k.label)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </label>
              <label className="field" style={{ flex: 1 }}>
                <span className="field-label">{t("名字")}</span>
                <Input
                  value={draft.name}
                  placeholder={t("运维群")}
                  onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                />
                <span className="field-hint">{t("只是给你自己认，会显示在节点下拉里")}</span>
              </label>
            </div>

            <label className="field">
              <span className="field-label">{t("Webhook 地址")}</span>
              <Input
                className="font-mono"
                value={draft.url}
                placeholder={
                  draft.id
                    ? t("留空 = 不修改现有地址")
                    : "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=…"
                }
                onChange={(e) => setDraft({ ...draft, url: e.target.value })}
              />
              <span className="field-hint">{t(whereOf(draft.kind))}</span>
            </label>

            <div className="field-row" style={{ marginTop: 4 }}>
              <Button
                size="sm"
                disabled={busy !== null}
                onClick={save}
              >
                {busy === "save" ? t("保存中…") : t("保存")}
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={busy !== null}
                onClick={() => setDraft(null)}
              >
                {t("取消")}
              </Button>
              {note && <span className="muted small">{note}</span>}
              {err && (
                <span className="text-[12px]" style={{ color: "var(--danger)" }}>
                  {err}
                </span>
              )}
            </div>
          </div>
        ) : (
          <div className="field-row" style={{ marginTop: 12 }}>
            <Button
              variant="outline"
              size="sm"
              disabled={list === null}
              onClick={() => {
                setErr(null);
                setNote(null);
                setDraft({ id: "", kind: "wecom", name: "", url: "" });
              }}
            >
              {t("添加通道")}
            </Button>
            {note && <span className="muted small">{note}</span>}
            {err && (
              <span className="text-[12px]" style={{ color: "var(--danger)" }}>
                {err}
              </span>
            )}
          </div>
        )}
      </CardContent>
    </Card>
  );
}

/**
 * 邮件账号。
 *
 * 两个交互决定：
 * 1. **密码框永远空着**，占位显示"已保存，留空不修改" —— 打开面板改个备注名
 *    不该要求用户重新翻一遍授权码；
 * 2. 先选服务商预设再填地址。host 写错（`smtp.qq.com:465` 这种）是这一步
 *    最常见的失败，预设把 host/端口/加密方式一次填好，只剩邮箱和授权码。
 */
function EmailCard() {
  const { t } = useI18n();
  const [view, setView] = useState<EmailView | null>(null);
  const [editing, setEditing] = useState<EmailAccountView | null>(null);
  const [form, setForm] = useState<MailForm | null>(null);
  const [saving, setSaving] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [tests, setTests] = useState<Record<string, EmailTestResult>>({});

  const adopt = (v: EmailView) => {
    setView(v);
    // 后端拒绝保存时不要把账号列表换掉，所以只在成功时调用
  };

  useEffect(() => {
    api
      .emailAccounts()
      .then(adopt)
      .catch((e) => setErr(errText(e)));
  }, []);

  const presetOf = (key: string) => view?.presets.find((p) => p.key === key);

  const applyPreset = (key: string, current: MailForm): MailForm => {
    const p = presetOf(key);
    if (!p) return { ...current, preset: key };
    return {
      ...current,
      preset: key,
      smtp_host: p.smtp_host,
      smtp_port: String(p.smtp_port),
      smtp_security: p.smtp_security,
      imap_host: p.imap_host,
      imap_port: String(p.imap_port),
      imap_security: p.imap_security,
      with_imap: p.key !== "custom",
    };
  };

  const startCreate = () => {
    setEditing(null);
    setErr(null);
    setNote(null);
    setForm(blankMailForm());
  };

  const startEdit = (a: EmailAccountView) => {
    const preset = view?.presets.find(
      (p) => p.smtp_host === a.smtp.host && p.imap_host === (a.imap?.host ?? ""),
    );
    setEditing(a);
    setErr(null);
    setNote(null);
    setForm({
      preset: preset?.key ?? "custom",
      email: a.email,
      name: a.name,
      display_name: a.display_name,
      smtp_host: a.smtp.host,
      smtp_port: String(a.smtp.port || a.smtp.effective_port),
      smtp_security: a.smtp.security,
      password: "",
      with_imap: !!a.imap,
      imap_host: a.imap?.host ?? "",
      imap_port: String(a.imap?.port || a.imap?.effective_port || ""),
      imap_security: a.imap?.security ?? "ssl",
    });
  };

  const save = async () => {
    if (!form) return;
    setSaving(true);
    setErr(null);
    setNote(null);
    try {
      const v = await api.saveEmailAccount({
        id: editing?.id ?? null,
        name: form.name,
        email: form.email,
        display_name: form.display_name,
        smtp: {
          host: form.smtp_host,
          port: Number(form.smtp_port) || 0,
          security: form.smtp_security,
          username: editing?.smtp.username ?? "",
        },
        smtp_password: form.password || null,
        imap: form.with_imap
          ? {
              host: form.imap_host,
              port: Number(form.imap_port) || 0,
              security: form.imap_security,
              username: editing?.imap?.username ?? "",
            }
          : null,
        imap_password: form.with_imap ? form.password || null : null,
      });
      adopt(v);
      setForm(null);
      setEditing(null);
      setNote("已保存。点「测试」确认能连上——连不上多半是授权码填成了登录密码。");
    } catch (e) {
      setErr(errText(e));
    } finally {
      setSaving(false);
    }
  };

  const runTest = async (a: EmailAccountView) => {
    setBusy(`test:${a.id}`);
    setErr(null);
    setNote(null);
    try {
      const r = await api.testEmailAccount(a.id);
      setTests((prev) => ({ ...prev, [a.id]: r }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const sendTest = async (a: EmailAccountView) => {
    setBusy(`send:${a.id}`);
    setErr(null);
    setNote(null);
    try {
      const r = await api.sendTestEmail(a.id);
      setNote(t("测试邮件已发出（{email}）· {r}", { email: a.email, r }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const remove = async (a: EmailAccountView) => {
    // 应用内确认框：WKWebView 没实现 confirm 面板，原生 confirm 永远返回 false
    const ok = await askConfirm(
      t("删除邮箱 {email}？流程里引用它的节点会失效。", { email: a.email }),
      { ok: "删除" }
    );
    if (!ok) return;
    setBusy(`del:${a.id}`);
    setErr(null);
    try {
      adopt(await api.removeEmailAccount(a.id));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const accounts = view?.accounts ?? [];
  const presetNote = form ? presetOf(form.preset)?.note : undefined;

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
          {t("邮件账号")}
        </CardTitle>
        <Badge
          variant="secondary"
          className="h-[20px] rounded-full px-2 text-[11px] font-semibold"
        >
          {t("可选")}
        </Badge>
        <div className="spacer" />
        {accounts.length > 0 && (
          <span className="muted small">{t("{n} 个账号", { n: accounts.length })}</span>
        )}
        {!form && (
          <Button variant="outline" size="sm" className="ml-2" onClick={startCreate}>
            <Icon name="plus" size={12} />
            {t("添加邮箱")}
          </Button>
        )}
      </CardHeader>

      <CardContent className="border-t border-border px-4 py-4">
        {accounts.length === 0 && !form && (
          <div className="empty" style={{ padding: "18px 10px" }}>
            {t("还没有邮箱账号")}
            <div className="faint tiny" style={{ marginTop: 6 }}>
              {t("配好之后，画布上就能加「发送邮件」「收取邮件」节点")}
            </div>
          </div>
        )}

        {accounts.map((a) => {
          const res = tests[a.id];
          return (
            <div
              key={a.id}
              className="border-b border-border"
              style={{ padding: "10px 0" }}
            >
              <div className="row" style={{ gap: 8, flexWrap: "wrap" }}>
                <div style={{ flex: "1 1 220px", minWidth: 0 }}>
                  <div style={{ fontWeight: 600, fontSize: 13 }}>
                    {a.name || a.email}
                    {a.name && <span className="muted small"> · {a.email}</span>}
                  </div>
                  <div className="faint font-mono text-[11px]" style={{ marginTop: 2 }}>
                    SMTP {a.smtp.host}:{a.smtp.effective_port} ·{" "}
                    {a.imap
                      ? `IMAP ${a.imap.host}:${a.imap.effective_port}`
                      : t("未配 IMAP（只能发信）")}
                  </div>
                </div>
                {!a.smtp.has_password && (
                  <Badge
                    variant="outline"
                    className="h-[20px] rounded-full border-[var(--warn)]/25 bg-[var(--warn-soft)] px-2 text-[11px] font-semibold text-[var(--warn)]"
                  >
                    {t("缺密码")}
                  </Badge>
                )}
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => runTest(a)}
                  disabled={busy === `test:${a.id}`}
                >
                  {busy === `test:${a.id}` ? t("连接中…") : t("测试")}
                </Button>
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => sendTest(a)}
                  disabled={busy === `send:${a.id}`}
                >
                  {busy === `send:${a.id}` ? t("发送中…") : t("发测试信")}
                </Button>
                <Button variant="outline" size="sm" onClick={() => startEdit(a)}>
                  {t("编辑")}
                </Button>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  className="text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                  onClick={() => remove(a)}
                  disabled={busy === `del:${a.id}`}
                >
                  <Icon name="trash" size={12} />
                </Button>
              </div>

              {res && (
                <div style={{ marginTop: 8 }}>
                  <SideLine label="SMTP" r={res.smtp} />
                  {res.imap && <SideLine label="IMAP" r={res.imap} />}
                </div>
              )}
            </div>
          );
        })}

        {form && (
          <div className="market-form" style={{ borderTop: accounts.length ? "1px dashed var(--line-2)" : "none" }}>
            <div className="row" style={{ gap: 8, flexWrap: "wrap" }}>
              <label className="field" style={{ flex: "0 1 190px" }}>
                <span className="field-label">{t("服务商")}</span>
                <Select
                  value={form.preset}
                  onValueChange={(v) => setForm(applyPreset(v, form))}
                >
                  <SelectTrigger className="w-full">
                    <SelectValue placeholder={t("服务商")} />
                  </SelectTrigger>
                  <SelectContent>
                    {view?.presets.map((p) => (
                      <SelectItem key={p.key} value={p.key}>
                        {p.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </label>
              <label className="field" style={{ flex: "1 1 220px" }}>
                <span className="field-label">{t("邮箱地址")}</span>
                <Input
                  className="font-mono"
                  value={form.email}
                  placeholder="you@qq.com"
                  onChange={(e) => setForm({ ...form, email: e.target.value })}
                />
              </label>
              <label className="field" style={{ flex: "0 1 150px" }}>
                <span className="field-label">{t("备注名（可空）")}</span>
                <Input
                  value={form.name}
                  placeholder={t("工作邮箱")}
                  onChange={(e) => setForm({ ...form, name: e.target.value })}
                />
              </label>
            </div>

            {presetNote && (
              <div className="muted tiny" style={{ lineHeight: 1.6 }}>
                {presetNote}
              </div>
            )}

            <div className="row" style={{ gap: 8, flexWrap: "wrap" }}>
              <label className="field" style={{ flex: "1 1 240px" }}>
                <span className="field-label">{t("SMTP 服务器")}</span>
                <Input
                  className="font-mono"
                  value={form.smtp_host}
                  placeholder="smtp.qq.com"
                  onChange={(e) => setForm({ ...form, smtp_host: e.target.value })}
                />
              </label>
              <label className="field" style={{ flex: "0 0 90px" }}>
                <span className="field-label">{t("端口")}</span>
                <Input
                  className="font-mono"
                  value={form.smtp_port}
                  onChange={(e) => setForm({ ...form, smtp_port: e.target.value })}
                />
              </label>
              <label className="field" style={{ flex: "1 1 200px" }}>
                <span className="field-label">{t("加密")}</span>
                <Select
                  value={form.smtp_security}
                  onValueChange={(v) =>
                    setForm({ ...form, smtp_security: v as MailSecurity })
                  }
                >
                  <SelectTrigger className="w-full">
                    <SelectValue placeholder={t("加密")} />
                  </SelectTrigger>
                  <SelectContent>
                    {SECURITY_OPTIONS.map((o) => (
                      <SelectItem key={o.value} value={o.value}>
                        {t(o.label)}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </label>
            </div>

            <label className="field">
              <span className="field-label">{t("密码 / 授权码")}</span>
              <Input
                type="password"
                autoComplete="off"
                value={form.password}
                placeholder={
                  editing
                    ? editing.smtp.has_password
                      ? t("已保存，留空不修改")
                      : t("填授权码")
                    : t("QQ/163 填授权码，不是登录密码")
                }
                onChange={(e) => setForm({ ...form, password: e.target.value })}
              />
            </label>

            <label className="field field-inline">
              <Checkbox
                checked={form.with_imap}
                onCheckedChange={(checked) =>
                  setForm({ ...form, with_imap: checked === true })
                }
              />
              <span className="field-label" style={{ margin: 0 }}>
                {t("同时配置收信（IMAP）")}
              </span>
            </label>

            {form.with_imap && (
              <div className="row" style={{ gap: 8, flexWrap: "wrap" }}>
                <label className="field" style={{ flex: "1 1 240px" }}>
                  <span className="field-label">{t("IMAP 服务器")}</span>
                  <Input
                    className="font-mono"
                    value={form.imap_host}
                    placeholder="imap.qq.com"
                    onChange={(e) => setForm({ ...form, imap_host: e.target.value })}
                  />
                </label>
                <label className="field" style={{ flex: "0 0 90px" }}>
                  <span className="field-label">{t("端口")}</span>
                  <Input
                    className="font-mono"
                    value={form.imap_port}
                    onChange={(e) => setForm({ ...form, imap_port: e.target.value })}
                  />
                </label>
                <label className="field" style={{ flex: "1 1 200px" }}>
                  <span className="field-label">{t("加密")}</span>
                  <Select
                    value={form.imap_security}
                    onValueChange={(v) =>
                      setForm({ ...form, imap_security: v as MailSecurity })
                    }
                  >
                    <SelectTrigger className="w-full">
                      <SelectValue placeholder={t("加密")} />
                    </SelectTrigger>
                    <SelectContent>
                      {SECURITY_OPTIONS.map((o) => (
                        <SelectItem key={o.value} value={o.value}>
                          {t(o.label)}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </label>
              </div>
            )}

            <div className="row" style={{ gap: 8, marginTop: 2 }}>
              <Button size="sm" onClick={save} disabled={saving}>
                {saving ? t("保存中") : t("保存")}
              </Button>
              <Button
                variant="outline"
                size="sm"
                onClick={() => {
                  setForm(null);
                  setEditing(null);
                  setErr(null);
                }}
                disabled={saving}
              >
                {t("取消")}
              </Button>
            </div>
          </div>
        )}

        {err && (
          <Alert variant="destructive" className="mt-2.5">
            <Icon name="alert" size={14} />
            <div className="font-mono text-[12px]">{err}</div>
          </Alert>
        )}
        {note && (
          <Alert className="mt-2.5 border-brand-line/40 bg-brand-soft text-brand-ink">
            <Icon name="check" size={14} />
            <div className="text-[12px]">{t(note)}</div>
          </Alert>
        )}
      </CardContent>
    </Card>
  );
}

function SideLine({ label, r }: { label: string; r: { ok: boolean; ms: number; message: string } }) {
  return (
    <div className="row" style={{ gap: 6, alignItems: "flex-start", marginTop: 3 }}>
      <Badge
        variant="outline"
        className={
          r.ok
            ? "h-[20px] rounded-full border-[var(--ok)]/25 bg-[var(--ok-soft)] px-2 text-[11px] font-semibold text-[var(--ok)]"
            : "h-[20px] rounded-full border-[var(--danger)]/25 bg-[var(--danger-soft)] px-2 text-[11px] font-semibold text-[var(--danger)]"
        }
      >
        <span className="size-[6px] rounded-full bg-current" />
        {label}
      </Badge>
      <span className="small" style={{ flex: 1, minWidth: 0, lineHeight: 1.6 }}>
        {r.message}
        <span className="faint tiny"> · {r.ms} ms</span>
      </span>
    </div>
  );
}

// ---------------------------------------------------------------- 失败自动告警

/**
 * 无人值守运行失败时自动推一条。
 *
 * 通道直接勾选，不再单独做一套地址配置：Bark 用上面已配的，
 * 群机器人 / 邮箱用本页已有条目——告警只是"把失败送到你已经在看的地方"。
 */
function FailureNotifyCard() {
  const { t } = useI18n();
  const [cfg, setCfg] = useState<FailureNotify | null>(null);
  const [channels, setChannels] = useState<WebhookView[]>([]);
  const [accounts, setAccounts] = useState<EmailAccountView[]>([]);
  const [bark, setBark] = useState<BarkView | null>(null);
  const [saving, setSaving] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    api.failureNotifyView().then(setCfg).catch((e) => setErr(errText(e)));
    api.webhooksView().then(setChannels).catch(() => setChannels([]));
    api
      .emailAccounts()
      .then((v) => setAccounts(v.accounts))
      .catch(() => setAccounts([]));
    api.barkView().then(setBark).catch(() => setBark(null));
  }, []);

  // 正向提示自动消失；错误保留到用户处理
  useEffect(() => {
    if (!note) return;
    const timer = window.setTimeout(() => setNote(null), 5000);
    return () => window.clearTimeout(timer);
  }, [note]);

  const update = (patch: Partial<FailureNotify>) => {
    if (cfg) setCfg({ ...cfg, ...patch });
  };

  const save = async () => {
    if (!cfg) return;
    setSaving(true);
    setErr(null);
    setNote(null);
    try {
      setCfg(await api.saveFailureNotify(cfg));
      setNote(t("已保存"));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setSaving(false);
    }
  };

  const toggleWebhook = (id: string, on: boolean) => {
    if (!cfg) return;
    const ids = on
      ? [...cfg.webhook_ids.filter((x) => x !== id), id]
      : cfg.webhook_ids.filter((x) => x !== id);
    update({ webhook_ids: ids });
  };

  return (
    <Card className="gap-0 border-border py-0 shadow-none">
      <CardHeader className="flex flex-row items-center gap-2.5 px-4 py-3">
        <CardTitle className="text-[13px] font-semibold tracking-[-0.1px]">
          {t("失败自动告警")}
        </CardTitle>
        <div className="spacer" />
        <Button
          size="sm"
          onClick={save}
          disabled={saving || !cfg}
        >
          {saving ? t("保存中…") : t("保存")}
        </Button>
      </CardHeader>
      <CardContent className="border-t border-border px-4 py-4">
        <div className="muted small" style={{ lineHeight: 1.8, marginBottom: 10 }}>
          {t(
            "定时任务、热键触发的流程跑失败时自动推一条（手动运行不推——你正看着屏幕）。勾选的通道越多，半夜挂掉越多人知道。"
          )}
        </div>

        {cfg && (
          <>
            <label className="field field-inline" style={{ marginBottom: 10 }}>
              <Checkbox
                checked={cfg.enabled}
                onCheckedChange={(checked) => update({ enabled: checked === true })}
              />
              <span className="field-label" style={{ margin: 0 }}>
                {t("启用失败自动告警")}
              </span>
            </label>

            {cfg.enabled && (
              <div className="row" style={{ flexDirection: "column", gap: 8, alignItems: "stretch" }}>
                <label className="field field-inline">
                  <Checkbox
                    checked={cfg.bark}
                    disabled={!bark?.has_key}
                    onCheckedChange={(checked) => update({ bark: checked === true })}
                  />
                  <span className="field-label" style={{ margin: 0 }}>
                    {bark?.has_key
                      ? t("推送到手机（Bark）")
                      : t("推送到手机（Bark，先在上面配置设备 Key）")}
                  </span>
                </label>

                {channels.map((c) => (
                  <label key={c.id} className="field field-inline">
                    <Checkbox
                      checked={cfg.webhook_ids.includes(c.id)}
                      onCheckedChange={(checked) => toggleWebhook(c.id, checked === true)}
                    />
                    <span className="field-label" style={{ margin: 0 }}>
                      {t("推送到{name}", { name: `${c.kind_label}「${c.name}」` })}
                    </span>
                  </label>
                ))}
                {channels.length === 0 && (
                  <div className="muted small">{t("还没有群机器人通道，可先在上面添加")}</div>
                )}

                <label className="field" style={{ maxWidth: 420 }}>
                  <span className="field-label">{t("发邮件到已配的邮箱")}</span>
                  <Select
                    value={cfg.email_account === "" ? "__none__" : cfg.email_account}
                    onValueChange={(v) =>
                      update({ email_account: v === "__none__" ? "" : v })
                    }
                  >
                    <SelectTrigger className="w-full">
                      <SelectValue placeholder={t("不发邮件")} />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="__none__">{t("不发邮件")}</SelectItem>
                      {accounts.map((a) => (
                        <SelectItem key={a.id} value={a.id}>
                          {a.name?.trim() ? a.name : a.email}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </label>
              </div>
            )}
          </>
        )}

        {err && (
          <div className="text-[12px]" style={{ marginTop: 10, color: "var(--danger)" }}>
            {err}
          </div>
        )}
        {note && (
          <div className="text-[12px]" style={{ marginTop: 10, color: "var(--ok)" }}>
            {note}
          </div>
        )}
      </CardContent>
    </Card>
  );
}
