import { useEffect, useState } from "react";
import { motion } from "motion/react";
import { api, errText } from "../lib/api";
import { t, useI18n } from "../lib/i18n";
import type { AppMeta, FlowSummary, PermissionDetail, PermissionStatus, RunReport } from "../lib/types";
import Icon, { type IconName } from "../components/Icon";
import Sheet from "../components/Sheet";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

/** 卡片本体：靠描边分层，不带投影（投影只留给浮层）。 */
const CARD_CLS = "gap-0 rounded-xl border-[var(--line)] py-0 shadow-none";
/** 卡片标题栏：一行标题 + 右侧动作，44px 高（工作台密度）。 */
const HEAD_CLS =
  "flex flex-row items-center gap-2.5 border-b border-[var(--line)] px-4 py-3 min-h-[44px]";
/** 卡片标题：13px，与 .card-title 一致。 */
const TITLE_CLS = "text-[13px] font-semibold tracking-[-0.1px]";

interface Props {
  perm: PermissionStatus | null;
  onRefreshPerm: () => void;
  onNavigate: (tab: "flows" | "inspector" | "settings") => void;
  /** 关掉这一层面板 */
  onClose: () => void;
}

export default function Dashboard({ perm, onRefreshPerm, onNavigate , onClose, inline }: Props & { inline?: boolean }) {
  const { t } = useI18n();
  const [meta, setMeta] = useState<AppMeta | null>(null);
  const [flows, setFlows] = useState<FlowSummary[]>([]);
  const [lastRun, setLastRun] = useState<RunReport | null>(null);
  const [running, setRunning] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  /**
   * 权限自诊断。
   *
   * "我明明授权了却显示未授权"这种事，光看一个 false 是查不出来的：
   * 需要知道这次跑的是哪个文件、在不在 .app 里、签名是不是每次重打包都变。
   * 所以权限页要把这些摊开给用户看，而不是让他去猜。
   */
  const [detail, setDetail] = useState<PermissionDetail | null>(null);
  /** 修复动作的返回说明（系统窗口是异步的，得用文字告诉用户下一步） */
  const [tip, setTip] = useState<{ text: string; restart: boolean } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const loadDetail = async () => {
    try {
      setDetail(await api.permissionDetail());
    } catch {
      // 旧版后端没有这条命令：保持 null，界面不显示排查区
    }
  };

  const repair = async (kind: "accessibility" | "screen" | "automation") => {
    setBusy(kind);
    setTip(null);
    try {
      const text = await api.repairPermission(kind);
      // 屏幕录制清掉旧记录之后，系统要等下一次进程启动才会重新弹窗；
      // 辅助功能同样——`tccutil reset` 之后运行中的进程会沿用旧的否决结论。
      // 所以这两项都要给一个「重启 App」，否则用户只会觉得"授权了却还是不行"。
      setTip({ text, restart: kind !== "automation" });
      onRefreshPerm();
      await loadDetail();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const load = async () => {
    try {
      const [m, f, runs] = await Promise.all([api.appMeta(), api.listFlows(), api.listRuns()]);
      setMeta(m);
      setFlows(f);
      setLastRun(runs[0] ?? null);
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  };

  useEffect(() => {
    load();
    void loadDetail();
  }, []);

  /**
   * 权限状态一变就重取一次自诊断。
   *
   * `detail` 是在打开面板时抓的一张快照，而三张卡片读的是 App 每 4 秒轮询的
   * `perm`。两者不同步就会出现"卡片是绿的、下面的排查卡还在指责你没授权"
   * 这种自相矛盾——用户刚点完授权看到这一幕，只会更混乱。
   */
  useEffect(() => {
    if (!perm) return;
    void loadDetail();
  }, [perm?.accessibility, perm?.screen_recording, perm?.automation]);

  const runDemo = async (id: string) => {
    setRunning(id);
    try {
      const report = await api.runFlow(id);
      setLastRun(report);
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setRunning(null);
    }
  };

  const axOk = perm?.accessibility ?? false;

  return (
    <Sheet label={t("概览")} width={900} onClose={onClose} rail={false} inline={inline}>
      <div className="topbar">
        <h1>{t("概览")}</h1>
        <span className="topbar-sub">
          {axOk ? t("一切就绪") : t("需要授权后才能操作界面")}
        </span>
        <div className="spacer" />
        <Button
          size="sm"
          variant="outline"
          onClick={() => { load(); onRefreshPerm(); void loadDetail(); }}
        >
          <Icon name="refresh" size={12} />
          {t("刷新")}
        </Button>
        <Button size="sm" onClick={() => onNavigate("flows")}>
          <Icon name="play" size={11} strokeWidth={2.4} />
          {t("打开画布")}
        </Button>
      </div>

      <div className="content">
        <div className="col" style={{ gap: 14 }}>
          {err && (
            <Alert variant="destructive">
              <Icon name="alert" size={14} />
              <div className="font-mono text-[12px]">{err}</div>
            </Alert>
          )}

          {perm && !perm.accessibility && (
            <Alert variant="warning">
              <Icon name="alert" size={14} />
              <div className="text-[13px] leading-[1.65]">
                <strong>{t("辅助功能权限未授予")}</strong> —— {t("元素拾取、点击、读取文本全部不可用。")}
                <br />
                {t("RPA 的所有 UI 能力都依赖这项权限，请先授权。")}
                <br />
                {t("刚在系统设置里打开开关的话，需要重启 App 才会生效。")}
                <div className="mt-2 flex flex-wrap gap-2">
                  {/* 「重新授权」比「打开系统设置」更管用：旧签名留下的那条记录
                      用户勾了也没用（它绑的是上一个二进制），只能先清掉再重新弹窗 */}
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy === "accessibility"}
                    onClick={() => repair("accessibility")}
                  >
                    {busy === "accessibility" ? t("正在申请…") : t("重置并重新授权")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    className="text-[var(--ink)]"
                    onClick={() => api.restartApp().catch((e) => setErr(errText(e)))}
                  >
                    <Icon name="refresh" size={11} />
                    {t("重启 App")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    className="text-[var(--ink)]"
                    onClick={() => {
                      onRefreshPerm();
                      void loadDetail();
                    }}
                  >
                    {t("重新检测")}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => api.openPrivacyPane("accessibility")}
                  >
                    {t("打开系统设置")}
                  </Button>
                </div>
              </div>
            </Alert>
          )}

          {/* 屏幕录制单独一条：它跟辅助功能是两套独立的 TCC 记录，
              而且授权后**必须重启进程**才生效——这条不说清楚，用户会一直
              以为"我明明授权了，怎么还是不行"。 */}
          {perm && !perm.screen_recording && (
            <Alert variant="warning">
              <Icon name="alert" size={14} />
              <div className="text-[13px] leading-[1.65]">
                <strong>{t("屏幕录制权限未授予")}</strong> ——{" "}
                {t("截图、找图定位、OCR、AI 看图全部不可用。")}
                <br />
                {t("授权后需要重启 App 才会生效（系统只在进程启动时判定一次）。")}
                <div className="mt-2 flex flex-wrap gap-2">
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy === "screen"}
                    onClick={() => repair("screen")}
                  >
                    {busy === "screen" ? t("正在申请…") : t("重置并重新授权")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    className="text-[var(--ink)]"
                    onClick={() => api.restartApp().catch((e) => setErr(errText(e)))}
                  >
                    <Icon name="refresh" size={11} />
                    {t("重启 App")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    className="text-[var(--ink)]"
                    onClick={() => {
                      onRefreshPerm();
                      void loadDetail();
                    }}
                  >
                    {t("重新检测")}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => api.openPrivacyPane("screen")}
                  >
                    {t("打开系统设置")}
                  </Button>
                </div>
              </div>
            </Alert>
          )}

          {tip && (
            <Alert>
              <Icon name="check" size={14} />
              <div className="text-[13px] leading-[1.6]">
                {tip.text}
                {tip.restart && (
                  <div className="mt-2">
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => api.restartApp().catch((e) => setErr(errText(e)))}
                    >
                      <Icon name="refresh" size={11} />
                      {t("重启 App")}
                    </Button>
                  </div>
                )}
              </div>
            </Alert>
          )}

          {/* 权限状态 */}
          <div className="grid grid-3">
            <PermissionCard
              index={0}
              icon="crosshair"
              title={t("辅助功能")}
              desc={t("读取 UI 树、执行点击、监听输入")}
              granted={axOk}
              actionText={t("重置并授权")}
              onAction={() => repair("accessibility")}
              actionDisabled={busy === "accessibility"}
              onOpen={() => api.openPrivacyPane("accessibility")}
            />
            <PermissionCard
              index={1}
              icon="layers"
              title={t("屏幕录制")}
              desc={t("截图、录制回放、视觉兜底定位")}
              granted={perm?.screen_recording ?? false}
              /* 屏幕录制也一样：系统设置里那条记录绑的是旧签名时，光打开面板
                 勾选没用。走 repair 才会先 tccutil reset 再重新申请。 */
              actionText={t("重置并授权")}
              onAction={() => repair("screen")}
              actionDisabled={busy === "screen"}
              onOpen={() => api.openPrivacyPane("screen")}
            />
            <PermissionCard
              index={2}
              icon="wand"
              title={t("自动化")}
              desc={t("通过 AppleScript 控制其他应用")}
              granted={perm?.automation ?? false}
              badge={detail ? automationStateLabel(detail.automation_state) : undefined}
              actionText={t("请求授权")}
              onAction={() => repair("automation")}
              actionDisabled={busy === "automation"}
              onOpen={() => api.openPrivacyPane("automation")}
            />
          </div>

          {/* 权限排查：只在"还有一项没通"时出现。
              三张绿灯时再摆一堆指纹、签名、路径，只会让人以为还要操作什么。 */}
          {detail &&
            (!detail.accessibility ||
              !detail.screen_recording ||
              detail.automation_state !== "granted") && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>{t("权限排查")}</CardTitle>
                <div className="flex-1" />
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => { onRefreshPerm(); void loadDetail(); }}
                >
                  <Icon name="refresh" size={11} />
                  {t("重新检测")}
                </Button>
              </CardHeader>
              <CardContent className="px-4 py-3.5">
                <div className="mb-2.5 text-[12px] leading-[1.7]">
                  {detail.hint}
                </div>
                <div className="flex flex-col gap-1">
                  <FactRow label={t("运行中的文件")} value={detail.executable} mono />
                  <FactRow
                    label={t("所在 App")}
                    value={detail.app_bundle || t("不在 .app 内（开发模式直接跑的二进制）")}
                    mono={Boolean(detail.app_bundle)}
                    warn={!detail.app_bundle}
                  />
                  <FactRow
                    label={t("签名")}
                    value={
                      detail.signature === "adhoc"
                        ? t("ad-hoc（每次重打包指纹都会变，旧授权随之失效）")
                        : detail.signature
                    }
                    warn={detail.signature === "adhoc"}
                  />
                  {detail.cdhash && <FactRow label={t("签名指纹")} value={detail.cdhash} mono />}
                  <FactRow
                    label={t("系统 API 判定")}
                    value={
                      `${t("辅助功能")} ${detail.ax_api ? "✓" : "✗"} · ${t("能力探测")} ${probeLabel(detail)}` +
                      ` · ${t("自动化")} ${automationStateLabel(detail.automation_state)}`
                    }
                  />
                  {/* 屏幕录制单独一行：它有两个来源（系统预检查 / 窗口标题探测），
                      两者结论不一致正是"授权了却显示未授权"的现场证据 */}
                  <FactRow
                    label={t("屏幕录制")}
                    value={
                      `${t("系统预检查")} ${detail.screen_preflight ? "✓" : "✗"}` +
                      ` · ${t("窗口标题探测")} ${detail.screen_probe ? "✓" : "✗"}` +
                      ` → ${detail.screen_recording ? t("可用") : t("不可用")}`
                    }
                    warn={!detail.screen_recording}
                  />
                </div>
                <div className="mt-3 flex flex-wrap gap-2">
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={busy === "accessibility"}
                    onClick={() => repair("accessibility")}
                  >
                    {t("重置辅助功能授权")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={busy === "screen"}
                    onClick={() => repair("screen")}
                  >
                    {busy === "screen" ? t("正在申请…") : t("重置屏幕录制授权")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={busy === "automation"}
                    onClick={() => repair("automation")}
                  >
                    {t("请求自动化授权")}
                  </Button>
                  {/* 屏幕录制的授权在进程启动那一刻就被缓存下来，同一个进程里
                      永远不会翻成已授权——不给重启按钮，用户只能自己想到"要重开" */}
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => api.restartApp().catch((e) => setErr(errText(e)))}
                  >
                    <Icon name="refresh" size={11} />
                    {t("重启 App")}
                  </Button>
                </div>
              </CardContent>
            </Card>
          )}

          {/* 统计。
              只有"最近运行"会因为失败而变红——那是一个真状态；
              其余三个的数字是纯信息，用墨色就够了。
              原来三张卡的数字各染一个颜色（蓝 / 绿 / 紫），其中"系统版本"那串
              macOS 版本号是整页最大最艳的元素，等于把最不重要的信息放在了最高层级。 */}
          <div className="grid grid-3">
            <StatCard
              index={3}
              icon="flow"
              tint="var(--brand-ink)"
              tintSoft="var(--brand-soft)"
              label={t("流程总数")}
              value={String(flows.length)}
              hint={t("本地流程库 · 可在模板库查看")}
            />
            <StatCard
              index={4}
              icon="play"
              tint={lastRun?.status === "failed" ? "var(--danger)" : "var(--ok)"}
              tintSoft={lastRun?.status === "failed" ? "var(--danger-soft)" : "var(--ok-soft)"}
              label={t("最近运行")}
              value={lastRun ? statusText(lastRun.status) : "—"}
              valueTint={
                lastRun?.status === "failed"
                  ? "var(--danger)"
                  : lastRun?.status === "completed"
                    ? "var(--ok)"
                    : undefined
              }
              hint={
                lastRun
                  ? `${lastRun.flow_name} · ${lastRun.duration_ms} ms`
                  : t("还没有运行记录")
              }
            />
            <StatCard
              index={5}
              icon="settings"
              tint="var(--ink-2)"
              tintSoft="var(--panel-3)"
              label={t("系统版本")}
              value={meta ? `macOS ${meta.os_version}` : "—"}
              hint={meta ? `MacRPA v${meta.version}` : ""}
              compact
            />
          </div>

          {/* 快速开始 */}
          <Card className={CARD_CLS}>
            <CardHeader className={HEAD_CLS}>
              <CardTitle className={TITLE_CLS}>{t("快速开始")}</CardTitle>
              <div className="flex-1" />
              <Button size="sm" variant="ghost" onClick={() => onNavigate("flows")}>
                {t("全部流程")}
                <Icon name="arrow-right" size={11} />
              </Button>
            </CardHeader>
            <CardContent className={flows.length ? "px-2 py-2" : "p-4"}>
              {flows.length === 0 ? (
                <div className="empty">
                  {t("还没有流程 —— 去「录制器」录一遍操作，或在画布上手动搭一条")}
                </div>
              ) : (
                <div className="flex flex-col gap-0.5">
                  {flows.slice(0, 4).map((f) => (
                    <div
                      key={f.id}
                      className="flex items-center gap-2.5 rounded-[10px] px-2.5 py-2 transition-colors hover:bg-[var(--panel-2)]"
                    >
                      <span
                        className="grid size-[26px] shrink-0 place-items-center rounded-[9px]"
                        style={{ background: "var(--brand-soft)", color: "var(--brand-ink)" }}
                      >
                        <Icon name="flow" size={13} />
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-[12.5px] font-medium">{f.name}</div>
                        <div className="text-[11px] text-[var(--ink-3)]">
                          {t("{n} 个节点", { n: f.node_count })} · {f.description || t("无描述")}
                        </div>
                      </div>
                      {/* 四个"运行"原来都是实心绿。列表里每条记录都挂一个主按钮，
                          等于宣布"这四个同等重要"，反而没人知道该从哪条开始。
                          现在压成静默档，只有图标是绿的——想跑哪条依然一眼找得到。 */}
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={running === f.id}
                        onClick={() => runDemo(f.id)}
                        title={t("运行这条流程")}
                      >
                        <Icon name="play" size={10} strokeWidth={2.6} style={{ color: "var(--ok)" }} />
                        {running === f.id ? t("运行中") : t("运行")}
                      </Button>
                    </div>
                  ))}
                </div>
              )}
            </CardContent>
          </Card>

          {/* 上次运行 */}
          {lastRun && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>{t("上次运行")}</CardTitle>
                <Badge className={runPill(lastRun.status)}>
                  <span className="size-1.5 rounded-full bg-current" />
                  {statusText(lastRun.status)}
                </Badge>
                <div className="flex-1" />
                <span className="text-[12px] text-[var(--ink-2)]">{lastRun.duration_ms} ms</span>
              </CardHeader>
              <CardContent className="p-0">
                <Table className="text-[12px]">
                  <TableHeader>
                    <TableRow>
                      <TableHead className="w-[96px] bg-[var(--panel-2)] uppercase tracking-[0.06em]">
                        {t("时间")}
                      </TableHead>
                      <TableHead className="bg-[var(--panel-2)] uppercase tracking-[0.06em]">
                        {t("节点")}
                      </TableHead>
                      <TableHead className="w-[76px] bg-[var(--panel-2)] uppercase tracking-[0.06em]">
                        {t("结果")}
                      </TableHead>
                      <TableHead className="bg-[var(--panel-2)] uppercase tracking-[0.06em]">
                        {t("消息")}
                      </TableHead>
                      <TableHead className="w-[64px] bg-[var(--panel-2)] uppercase tracking-[0.06em]">
                        {t("耗时")}
                      </TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {lastRun.steps.map((s, i) => (
                      <TableRow key={i}>
                        <TableCell className="font-mono text-[var(--ink-3)]">{s.at}</TableCell>
                        <TableCell>{s.label}</TableCell>
                        <TableCell>
                          <Badge className={stepPill(s.status)}>{stepText(s.status)}</Badge>
                        </TableCell>
                        <TableCell className="whitespace-normal text-[var(--ink-2)]">
                          {s.message}
                        </TableCell>
                        <TableCell className="font-mono text-[var(--ink-3)]">
                          {s.duration_ms}ms
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </CardContent>
            </Card>
          )}

          {meta && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>{t("环境")}</CardTitle>
              </CardHeader>
              <CardContent className="p-4">
                <dl className="kv">
                  <dt>{t("数据目录")}</dt>
                  <dd className="font-mono">{meta.data_dir}</dd>
                  <dt>{t("流程目录")}</dt>
                  <dd className="font-mono">{meta.flows_dir}</dd>
                  <dt>{t("系统版本")}</dt>
                  <dd className="font-mono">macOS {meta.os_version}</dd>
                </dl>
              </CardContent>
            </Card>
          )}
        </div>
      </div>
    </Sheet>
  );
}

/** 权限卡：左上角彩色图标 + 状态胶囊，比纯表格更像产品 */
function PermissionCard({
  index,
  icon,
  title,
  desc,
  granted,
  badge,
  actionText,
  onAction,
  actionDisabled,
  onOpen,
}: {
  index: number;
  icon: IconName;
  title: string;
  desc: string;
  granted: boolean;
  /** 覆盖右上角的状态文字（比如自动化的"尚未申请 / 已拒绝"） */
  badge?: string;
  /** 卡片底部的主操作。不传就走 onOpen（打开系统设置）。 */
  actionText?: string;
  onAction?: () => void;
  actionDisabled?: boolean;
  onOpen: () => void;
}) {
  /* 未授权是"还差一步"，不是"出错了"。
     用红色会让三张卡同时报警，反而把真正危险的失败信息（比如上次运行崩了）
     淹没掉；琥珀色准确表达"待处理"，也留住了红色。 */
  const tint = granted ? "var(--ok)" : "var(--warn)";
  const soft = granted ? "var(--ok-soft)" : "var(--warn-soft)";
  const action = actionText && onAction ? onAction : onOpen;
  return (
    <motion.div
      className="h-full"
      initial={{ opacity: 0, y: 12 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ delay: 0.03 * index, duration: 0.32, ease: [0.32, 0.72, 0, 1] }}
    >
      <Card
        className={
          "h-full gap-0 rounded-xl border-[var(--line)] p-4 shadow-none transition-colors hover:border-[var(--line-2)]"
        }
      >
        <div className="flex items-center gap-2">
          <span
            className="grid size-[26px] shrink-0 place-items-center rounded-[9px]"
            style={{ background: soft, color: tint }}
          >
            <Icon name={icon} size={14} />
          </span>
          <span className="text-[11.5px] font-medium text-[var(--ink-3)]">{title}</span>
          <div className="flex-1" />
          <Badge
            className={
              granted
                ? "bg-[var(--ok-soft)] text-[var(--ok)]"
                : "bg-[var(--warn-soft)] text-[var(--warn)]"
            }
          >
            <span className="size-1.5 rounded-full bg-current" />
            {granted ? t("已授权") : badge ?? t("未授权")}
          </Badge>
        </div>
        <p className="mt-2.5 text-[11px] leading-[1.6] text-[var(--ink-3)]">{desc}</p>
        {!granted && (
          <Button
            size="sm"
            variant="ghost"
            className="mt-2 -ml-2.5"
            disabled={actionDisabled}
            onClick={action}
          >
            {actionText ?? t("去授权")}
            <Icon name="arrow-right" size={11} />
          </Button>
        )}
      </Card>
    </motion.div>
  );
}

/**
 * 辅助功能能力探测的三种结果要分开写。
 *
 * 只显示 ✓/✗ 会把"判不了"（屏幕上没有别的 App 可作样本）说成"没权限"，
 * 反过来，早先的实现读的是自己进程里的焦点元素，在前台时会假阳性 ——
 * 用户看到的就是"切到别的窗口就变成未授权，切回来又好了"。
 */
/** 自动化状态 → 本地化标签（后端的 automation_label 是中文字符串，
    英文界面下直接显示会混排；按 state 映射，未知值回落到后端原文）。 */
function automationStateLabel(state: PermissionDetail["automation_state"]): string {
  switch (state) {
    case "granted":
      return t("已授权");
    case "denied":
      return t("已拒绝");
    case "undetermined":
      return t("未申请");
    default:
      return t("未知");
  }
}

function probeLabel(d: PermissionDetail): string {
  if (d.ax_probe_state === "granted") return "✓";
  if (d.ax_probe_state === "inconclusive") return t("判不了");
  return "✗";
}

/** 排查区的一行"事实"。标签固定宽度，值允许换行——路径可能很长。 */
function FactRow({
  label,
  value,
  mono,
  warn,
}: {
  label: string;
  value: string;
  mono?: boolean;
  warn?: boolean;
}) {
  return (
    <div className="flex items-baseline gap-2.5">
      <span className="min-w-[78px] shrink-0 text-[11px] text-[var(--ink-3)]">{label}</span>
      <span
        className={`text-[11px] ${mono ? "font-mono" : ""}`}
        style={{
          wordBreak: "break-all",
          color: warn ? "var(--warn)" : undefined,
          lineHeight: 1.55,
        }}
      >
        {value}
      </span>
    </div>
  );
}

function StatCard({
  index,
  icon,
  tint,
  tintSoft,
  label,
  value,
  hint,
  valueTint,
  compact,
}: {
  index: number;
  icon: IconName;
  tint: string;
  tintSoft: string;
  label: string;
  value: string;
  hint: string;
  /** 只有"值本身是个状态"时才染色（比如运行失败变红），普通数字不染 */
  valueTint?: string;
  /** 值是长字符串而不是数字时，用小一号字：版本号撑满 24px 会显得很吵 */
  compact?: boolean;
}) {
  return (
    <motion.div
      className="h-full"
      initial={{ opacity: 0, y: 12 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ delay: 0.03 * index, duration: 0.32, ease: [0.32, 0.72, 0, 1] }}
    >
      <Card
        className={
          "h-full gap-0 rounded-xl border-[var(--line)] p-4 shadow-none transition-colors hover:border-[var(--line-2)]"
        }
      >
        <div className="flex items-center gap-2">
          <span
            className="grid size-[26px] shrink-0 place-items-center rounded-[9px]"
            style={{ background: tintSoft, color: tint }}
          >
            <Icon name={icon} size={14} />
          </span>
          <span className="text-[11.5px] font-medium text-[var(--ink-3)]">{label}</span>
        </div>
        <div
          className="mt-2.5 text-[24px] font-bold leading-[1.15] tracking-[-0.7px] tabular-nums text-[var(--ink)]"
          style={{ color: valueTint, fontSize: compact ? 15 : undefined }}
        >
          {value}
        </div>
        <div className="mt-1 overflow-hidden text-ellipsis whitespace-nowrap text-[11px] text-[var(--ink-3)]">
          {hint}
        </div>
      </Card>
    </motion.div>
  );
}

function statusText(s: string) {
  return s === "completed"
    ? t("成功")
    : s === "paused"
      ? t("已暂停")
      : s === "cancelled"
        ? t("已中止")
        : t("失败");
}

function stepText(s: string) {
  return s === "ok" ? t("成功") : s === "paused" ? t("暂停") : s === "skipped" ? t("跳过") : t("失败");
}

/** 状态胶囊的配色：深字 + 浅底，走语义色 token。 */
function runPill(s: string) {
  return s === "completed"
    ? "bg-[var(--ok-soft)] text-[var(--ok)]"
    : s === "paused"
      ? "bg-[var(--warn-soft)] text-[var(--warn)]"
      : "bg-[var(--danger-soft)] text-[var(--danger)]";
}

function stepPill(s: string) {
  return s === "ok"
    ? "bg-[var(--ok-soft)] text-[var(--ok)]"
    : s === "paused"
      ? "bg-[var(--warn-soft)] text-[var(--warn)]"
      : "bg-[var(--danger-soft)] text-[var(--danger)]";
}
