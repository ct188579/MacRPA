import { useEffect, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { api, errText } from "../lib/api";
import { isTauri } from "../lib/mock";
import type { DraftStep, LiveState, PermissionStatus } from "../lib/types";
import Icon from "../components/Icon";
import Sheet from "../components/Sheet";
import { t } from "../lib/i18n";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";

/** 卡片外壳：无内边距、无投影，只有描边分层（工作台密度）。 */
const CARD_CLS = "gap-0 rounded-xl border-[var(--line)] py-0 shadow-none";
/** 卡片标题栏：一行标题 + 右侧动作，44px 高。 */
const HEAD_CLS =
  "flex flex-row items-center gap-2.5 border-b border-[var(--line)] px-4 py-3 min-h-[44px]";
/** 卡片标题：13px，与 .card-title 一致。 */
const TITLE_CLS = "text-[13px] font-semibold tracking-[-0.1px]";
/** 表头：小字 + 大写 + 加宽字距，一眼认出"这是标签不是数据"。 */
const TH_CLS = "bg-[var(--panel-2)] uppercase tracking-[0.06em]";

interface Props {
  perm: PermissionStatus | null;
  /** 重新拉一次权限状态（授权完回来不用关掉面板再重开） */
  onRefreshPerm?: () => void;
  onOpenFlow: (id: string) => void;
  /** 生成流程后让外面刷新流程列表（侧边栏要立刻看到新条目） */
  onCreated?: () => void;
  /** 关掉这一层面板 */
  onClose: () => void;
}

const EMPTY: LiveState = {
  running: false,
  steps: [],
  notes: [],
  events: 0,
  elapsed_ms: 0,
};

/**
 * 草稿里的一步 + 一个稳定的本地 key。
 *
 * 不能拿数组下标当 key：上移/下移会让整行被卸载重建，正在输入的框会失焦，
 * 退出动画也会闪一下。key 只活在前端，提交前会被剥掉。
 */
type EditStep = DraftStep & { key: string };

let stepSeq = 0;
const withKey = (s: DraftStep): EditStep => ({ ...s, key: `st-${++stepSeq}` });

export default function Recorder({ perm, onRefreshPerm, onOpenFlow, onCreated, onClose, inline }: Props & { inline?: boolean }) {
  const [live, setLive] = useState<LiveState>(EMPTY);
  /**
   * 停止后的草稿。
   *
   * `null` = 还没录 / 已丢弃；`[]` = 录了但没抓到东西（单独提示）。
   * 只有用户点「生成流程」才会真正落盘，中间怎么改都不碰后端。
   */
  const [draft, setDraft] = useState<EditStep[] | null>(null);
  const [draftNotes, setDraftNotes] = useState<string[]>([]);
  const [name, setName] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const granted = perm?.accessibility ?? false;
  // 桌面端必须真的有辅助功能权限；浏览器预览模式没有 tap，允许点开始看示例步骤
  const canRecord = isTauri() ? granted : true;

  const refresh = async () => {
    try {
      setLive(await api.recorderStatus());
    } catch (e) {
      setErr(errText(e));
    }
  };

  useEffect(() => {
    refresh();
  }, []);

  // 只在录制中轮询，闲着的时候不打扰后端
  useEffect(() => {
    if (!live.running) return;
    const timer = window.setInterval(refresh, 400);
    return () => window.clearInterval(timer);
  }, [live.running]);

  const start = async () => {
    setErr(null);
    setDraft(null);
    setDraftNotes([]);
    setBusy(true);
    try {
      await api.startRecording();
      await refresh();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  /** 停止录制。`discard` 为真时整段丢掉，不产生草稿。 */
  const stop = async (discard: boolean) => {
    setBusy(true);
    try {
      const r = await api.stopRecording(discard);
      if (!discard) {
        setDraft(r.steps.map(withKey));
        setDraftNotes(r.notes);
        setName(defaultName());
      }
      await refresh();
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  // ---- 草稿编辑：全部只动本地 state，不发请求 ----

  const patchLabel = (i: number, label: string) =>
    setDraft((d) => d && d.map((s, k) => (k === i ? { ...s, label } : s)));

  /** 改节点里的某几个字段，其余原样保留（新节点类型加进来这里不用动） */
  const patchNode = (i: number, fields: Record<string, unknown>) =>
    setDraft(
      (d) =>
        d && d.map((s, k) => (k === i ? { ...s, node: { ...s.node, ...fields } } : s)),
    );

  const move = (i: number, dir: -1 | 1) =>
    setDraft((d) => {
      if (!d) return d;
      const j = i + dir;
      if (j < 0 || j >= d.length) return d;
      const next = d.slice();
      [next[i], next[j]] = [next[j], next[i]];
      return next;
    });

  const remove = (i: number) =>
    setDraft((d) => (d ? d.filter((_, k) => k !== i) : d));

  const commit = async () => {
    if (!draft || draft.length === 0) return;
    setBusy(true);
    setErr(null);
    try {
      // 只把后端认识的三个字段送回去，本地 key 留在前端
      const steps: DraftStep[] = draft.map((s) => ({
        node: s.node,
        label: s.label,
        at_ms: s.at_ms,
      }));
      const f = await api.commitRecording(steps, name);
      setDraft(null);
      setDraftNotes([]);
      onCreated?.();
      onOpenFlow(f.id);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const notes = draftNotes.length ? draftNotes : live.notes;
  const pending = draft !== null && draft.length > 0;

  return (
    <Sheet label={t("录制器")} width={900} onClose={onClose} rail={false} inline={inline}>
      <div className="topbar">
        <h1>{t("录制器")}</h1>
        <span className="topbar-sub">{t("录一遍操作，改完再变成流程")}</span>
        <div className="spacer" />
        {live.running && (
          <Badge variant="destructive" className="h-5 gap-1.5 px-2 text-[11px]">
            <span className="dot" />
            {t("录制中")} {mmss(live.elapsed_ms)}
          </Badge>
        )}
        {!live.running && pending && (
          <Badge
            variant="secondary"
            className="h-5 gap-1.5 bg-[var(--warn-soft)] px-2 text-[11px] text-[var(--warn)]"
          >
            <span className="dot" />
            {t("待确认 {n} 步", { n: draft.length })}
          </Badge>
        )}
      </div>

      <div className="content">
        <div className="col" style={{ gap: 14 }}>
          {err && (
            <Alert variant="destructive">
              <Icon name="alert" size={14} />
              <AlertDescription className="font-mono text-[12px] leading-[1.7]">
                {err}
              </AlertDescription>
            </Alert>
          )}

          {!isTauri() && (
            <Alert variant="warning">
              <Icon name="alert" size={14} />
              <AlertDescription className="text-[12px] leading-[1.7] text-[var(--warn)]">
                <strong>{t("浏览器预览模式无法真实录制。")}</strong>
                {" "}
                {t("全局事件监听需要 CGEventTap 和辅助功能权限，只在桌面端可用。")}
                {" "}
                {t("这里展示的是界面与示例步骤，用来验证交互。")}
              </AlertDescription>
            </Alert>
          )}

          {!granted && isTauri() && (
            <Alert variant="warning">
              <Icon name="alert" size={14} />
              <AlertDescription className="text-[12px] leading-[1.7] text-[var(--warn)]">
                <div>
                  <strong>{t("辅助功能权限未授予")}</strong> —— {t("监听全局事件、读取元素都需要它。")}
                  <br />
                  {t("刚在系统设置里打开开关的话，需要重启 App 才会生效。")}
                  <div style={{ marginTop: 8, display: "flex", gap: 8, flexWrap: "wrap" }}>
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => api.openPrivacyPane("accessibility")}
                    >
                      {t("打开系统设置")}
                    </Button>
                    {onRefreshPerm && (
                      <Button size="sm" variant="outline" onClick={onRefreshPerm}>
                        {t("重新检测")}
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => api.restartApp().catch((e) => setErr(errText(e)))}
                    >
                      {t("重启 App")}
                    </Button>
                  </div>
                </div>
              </AlertDescription>
            </Alert>
          )}

          {/* 录制控制 */}
          <Card className={CARD_CLS}>
            <CardContent className="p-4">
              <div className="row" style={{ gap: 16 }}>
                {live.running ? (
                  <Button
                    variant="outline"
                    className="group h-[46px] gap-[10px] rounded-full border-[var(--danger)]/40 bg-[var(--danger-soft)] px-[22px] text-[14px] font-semibold text-[var(--danger)] hover:-translate-y-px hover:border-[var(--danger)]/50 hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                    disabled={busy}
                    onClick={() => stop(false)}
                  >
                    <span className="rec-dot" />
                    {t("停止录制")}
                  </Button>
                ) : (
                  <Button
                    variant="outline"
                    className="group h-[46px] gap-[10px] rounded-full px-[22px] text-[14px] font-semibold hover:-translate-y-px hover:border-[var(--danger)]/50 hover:bg-background hover:text-[var(--danger)]"
                    disabled={busy || !canRecord}
                    onClick={start}
                  >
                    <span className="rec-dot rec-dot-idle group-hover:bg-[var(--danger)]" />
                    {pending ? t("重新录制") : t("开始录制")}
                  </Button>
                )}

                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ fontWeight: 600 }}>
                    {live.running
                      ? t("正在录制你的操作")
                      : pending
                      ? t("录完了，改完再生成")
                      : t("把重复操作录一遍，改完再变成流程")}
                  </div>
                  <div className="muted small" style={{ marginTop: 4, lineHeight: 1.7 }}>
                    {live.running
                      ? t("切到目标应用正常操作即可。点击、输入、滚动都会被记录，停止后先给你一份草稿，确认才落成流程。")
                      : pending
                      ? t("下面每一行都是一步：改文案、删掉点错的那一下、调顺序，满意了再点生成。")
                      : t("录制期间 MacRPA 只旁听事件，不会拦截你的键盘鼠标。")}
                  </div>
                </div>

                {live.running && (
                  <div style={{ textAlign: "right", flex: "0 0 auto" }}>
                    <div
                      className="mono"
                      style={{
                        fontSize: 22,
                        fontWeight: 700,
                        letterSpacing: -0.5,
                        fontVariantNumeric: "tabular-nums",
                        color: "var(--danger)",
                      }}
                    >
                      {mmss(live.elapsed_ms)}
                    </div>
                    <div className="faint tiny">
                      {t("{e} 个事件 · {n} 步", { e: live.events, n: live.steps.length })}
                    </div>
                  </div>
                )}
              </div>

              {live.running && (
                <div className="row" style={{ marginTop: 14, gap: 8 }}>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => stop(true)}
                  >
                    {t("放弃这次录制")}
                  </Button>
                  <span className="faint tiny" style={{ lineHeight: 1.6 }}>
                    {t("输入法输入的中文会通过回读元素值还原，不依赖键码")}
                  </span>
                </div>
              )}
            </CardContent>
          </Card>

          {/* 录完但没内容 */}
          {draft !== null && draft.length === 0 && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>
                  {t("这次没有录到内容")}
                </CardTitle>
                <div className="spacer" />
                <Button size="sm" variant="ghost" onClick={() => setDraft(null)}>
                  {t("知道了")}
                </Button>
              </CardHeader>
              <CardContent className="p-4">
                <div className="muted small" style={{ lineHeight: 1.75 }}>
                  {t("没有捕捉到可记录的操作。常见原因：点在空白处、只用了快捷键、")}
                  {" "}
                  {t("或者录制期间切到了密码框（macOS 的安全输入会阻断全局键盘监听）。")}
                </div>
              </CardContent>
            </Card>
          )}

          {/* 草稿编辑：停止后的主界面 */}
          {pending && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>
                  {t("录制结果")}
                </CardTitle>
                <div className="spacer" />
                <span className="faint tiny">{t("改完再生成，中间不落盘")}</span>
              </CardHeader>

              <CardContent className="p-4">
                <div className="field" style={{ marginBottom: 0 }}>
                  <Label className="field-label text-[11.5px]" htmlFor="rec-flow-name">
                    {t("流程名称")}
                  </Label>
                  <Input
                    id="rec-flow-name"
                    value={name}
                    placeholder={defaultName()}
                    onChange={(e) => setName(e.target.value)}
                  />
                </div>
              </CardContent>

              <Table className="text-[12px] [&_td]:py-1.5">
                <TableHeader>
                  <TableRow>
                    <TableHead className={TH_CLS} style={{ width: 44 }}>#</TableHead>
                    <TableHead className={TH_CLS}>{t("动作")}</TableHead>
                    <TableHead className={TH_CLS} style={{ width: 232 }}>{t("参数")}</TableHead>
                    <TableHead className={TH_CLS} style={{ width: 62 }}>{t("时刻")}</TableHead>
                    <TableHead style={{ width: 86 }} />
                  </TableRow>
                </TableHeader>
                <TableBody>
                  <AnimatePresence initial={false}>
                    {draft.map((s, i) => (
                      <motion.tr
                        key={s.key}
                        layout
                        initial={{ opacity: 0, y: -6 }}
                        animate={{ opacity: 1, y: 0 }}
                        exit={{ opacity: 0, height: 0 }}
                        transition={{ duration: 0.18, ease: [0.32, 0.72, 0, 1] }}
                        className="border-b transition-colors hover:bg-muted/50"
                      >
                        <TableCell className="mono faint">{i + 1}</TableCell>
                        <TableCell>
                          <Input
                            className="h-[26px] rounded-[7px] border-transparent bg-transparent px-[7px] hover:bg-[var(--panel-3)]"
                            value={s.label}
                            placeholder={t("这一步做什么")}
                            onChange={(e) => patchLabel(i, e.target.value)}
                          />
                        </TableCell>
                        <TableCell>
                          <StepFields
                            node={s.node}
                            onChange={(fields) => patchNode(i, fields)}
                          />
                        </TableCell>
                        <TableCell className="mono faint">
                          {(s.at_ms / 1000).toFixed(1)}s
                        </TableCell>
                        <TableCell>
                          <div className="rec-ops">
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              className="text-[var(--ink-3)] hover:bg-[var(--panel-3)] hover:text-[var(--ink)]"
                              title={t("上移")}
                              disabled={i === 0}
                              onClick={() => move(i, -1)}
                            >
                              <Icon
                                name="chevron"
                                size={14}
                                style={{ transform: "rotate(180deg)" }}
                              />
                            </Button>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              className="text-[var(--ink-3)] hover:bg-[var(--panel-3)] hover:text-[var(--ink)]"
                              title={t("下移")}
                              disabled={i === draft.length - 1}
                              onClick={() => move(i, 1)}
                            >
                              <Icon name="chevron" size={14} />
                            </Button>
                            <Button
                              size="icon-sm"
                              variant="ghost"
                              className="text-[var(--ink-3)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                              title={t("删掉这一步")}
                              onClick={() => remove(i)}
                            >
                              <Icon name="trash" size={14} />
                            </Button>
                          </div>
                        </TableCell>
                      </motion.tr>
                    ))}
                  </AnimatePresence>
                </TableBody>
              </Table>

              <div className="rec-foot">
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => {
                    setDraft(null);
                    setDraftNotes([]);
                  }}
                >
                  {t("丢弃")}
                </Button>
                <div className="spacer" />
                <Button
                  size="sm"
                  disabled={busy || draft.length === 0}
                  onClick={commit}
                >
                  {t("生成流程（{n} 步）", { n: draft.length })}
                </Button>
              </div>
            </Card>
          )}

          {/* 实时步骤：只在还没有草稿时占位，避免和上面的表格重复 */}
          {draft === null && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>
                  {t("已录步骤")}
                </CardTitle>
                <div className="spacer" />
                <span className="faint tiny">
                  {live.steps.length ? t("共 {n} 步", { n: live.steps.length }) : ""}
                </span>
              </CardHeader>
              {live.steps.length === 0 ? (
                /* 空状态不只是"没东西"，它还得回答"我现在该干什么"。
                   原来这里只有一行居中的灰字，下面空 100px，看起来像加载失败。 */
                <CardContent className="p-0">
                  <div className="empty">
                    <span className="empty-icon">
                      <Icon name="record" size={15} />
                    </span>
                    <div className="empty-title">
                      {live.running ? t("正在监听，等你的第一个操作…") : t("还没有录制内容")}
                    </div>
                    <div className="empty-hint">
                      {live.running
                        ? t("切到目标应用正常点几下，操作会实时出现在这里。")
                        : t("点上面的「开始录制」，然后正常操作目标应用。")}
                    </div>
                  </div>
                </CardContent>
              ) : (
                <Table className="text-[12px]">
                  <TableHeader>
                    <TableRow>
                      <TableHead className={TH_CLS} style={{ width: 52 }}>#</TableHead>
                      <TableHead className={TH_CLS}>{t("动作")}</TableHead>
                      <TableHead className={TH_CLS} style={{ width: 90 }}>{t("类型")}</TableHead>
                      <TableHead className={TH_CLS} style={{ width: 78 }}>{t("时刻")}</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    <AnimatePresence initial={false}>
                      {live.steps.map((s) => (
                        <motion.tr
                          key={s.index}
                          layout
                          initial={{ opacity: 0, y: -8 }}
                          animate={{ opacity: 1, y: 0 }}
                          transition={{ duration: 0.22, ease: [0.32, 0.72, 0, 1] }}
                          className="border-b transition-colors hover:bg-muted/50"
                        >
                          <TableCell className="mono faint">{s.index}</TableCell>
                          <TableCell className="whitespace-normal">{s.label}</TableCell>
                          <TableCell>
                            <Badge variant="secondary">{kindLabel(s.kind)}</Badge>
                          </TableCell>
                          <TableCell className="mono faint">{(s.at_ms / 1000).toFixed(1)}s</TableCell>
                        </motion.tr>
                      ))}
                    </AnimatePresence>
                  </TableBody>
                </Table>
              )}
            </Card>
          )}

          {/* 提示 */}
          {notes.length > 0 && (
            <Card className={CARD_CLS}>
              <CardHeader className={HEAD_CLS}>
                <CardTitle className={TITLE_CLS}>
                  {t("录制提示")}
                </CardTitle>
              </CardHeader>
              <CardContent className="p-4">
                <div className="col" style={{ gap: 8 }}>
                  {notes.map((n, i) => (
                    <div key={i} className="small" style={{ lineHeight: 1.7 }}>
                      <span style={{ color: "var(--warn)" }}>•</span>{" "}
                      <span className="muted">{n}</span>
                    </div>
                  ))}
                </div>
              </CardContent>
            </Card>
          )}

          {/* 能力边界。
              四条并列的说明原来是一条接一条的粗体 + 正文，四条连在一起看
              分不出各在哪结束。改成左边一列标签、右边一列正文，
              眼睛沿左列往下扫就能读完全部四条。 */}
          <Card className={CARD_CLS}>
            <CardHeader className={HEAD_CLS}>
              <CardTitle className={TITLE_CLS}>
                {t("录制能力边界")}
              </CardTitle>
            </CardHeader>
            <CardContent className="p-4">
              <dl className="deflist">
                <dt>{t("能录")}</dt>
                <dd>
                  {t("左/右键点击、双击、文本输入（含中文输入法）、回车/制表/Esc、⌘ / ⌃ 快捷键、方向键与翻页键、滚动。连续按同一个键会合并成一个节点。")}
                </dd>
                <dt>{t("能改")}</dt>
                <dd>
                  {t("步骤文案、点击键与次数、输入文本、按键组合与次数、滚动行数、步骤顺序、删掉多余的一步。目标元素（点的是哪个按钮）留给画布上的属性面板改。")}
                </dd>
                <dt>{t("录不了")}</dt>
                <dd>
                  {t("密码框内的输入（macOS 的安全输入会阻断所有全局键盘监听，这是系统行为，不可绕过）、F13 以上的功能键（没有约定俗成的名字）。")}
                </dd>
                <dt>{t("pid 绑定")}</dt>
                <dd>
                  {t("录到的节点记录的是当前进程 id。目标应用重启后 pid 会变，需要在画布上重新拾取一次目标 —— 这是 v0 的已知限制。")}
                </dd>
              </dl>
            </CardContent>
          </Card>
        </div>
      </div>
    </Sheet>
  );
}

/**
 * 一步的参数编辑器。
 *
 * 只暴露「改了就真有用」的字段：按钮/次数、文本、按键组合、滚动行数。
 * 目标元素（`target`）不在这里改——它是一坨 AX 定位数据，
 * 手改等于手写选择器，交给画布上的拾取器更靠谱。
 */
function StepFields({
  node,
  onChange,
}: {
  node: Record<string, unknown> & { type: string };
  onChange: (fields: Record<string, unknown>) => void;
}) {
  switch (node.type) {
    case "click":
      return (
        <div className="rec-params">
          <Select
            value={String(node.button ?? "left")}
            onValueChange={(v) => onChange({ button: v })}
          >
            <SelectTrigger
              size="sm"
              className="w-full border-transparent bg-transparent hover:bg-[var(--panel-3)]"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="left">{t("左键")}</SelectItem>
              <SelectItem value="right">{t("右键")}</SelectItem>
            </SelectContent>
          </Select>
          <Select
            value={String(num(node.count, 1))}
            onValueChange={(v) => onChange({ count: Number(v) })}
          >
            <SelectTrigger
              size="sm"
              className="w-full border-transparent bg-transparent hover:bg-[var(--panel-3)]"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="1">{t("单击")}</SelectItem>
              <SelectItem value="2">{t("双击")}</SelectItem>
              <SelectItem value="3">{t("三击")}</SelectItem>
            </SelectContent>
          </Select>
        </div>
      );

    case "type_text":
      return (
        <div className="rec-params">
          <Input
            className="h-[26px] rounded-[7px] border-transparent bg-transparent px-[7px] hover:bg-[var(--panel-3)]"
            value={String(node.text ?? "")}
            placeholder={t("要输入的文本")}
            onChange={(e) => onChange({ text: e.target.value })}
          />
          <label className="rec-check" title={t("输入前先清空框里原有内容")}>
            <Checkbox
              checked={node.clear_first === true}
              onCheckedChange={(v) => onChange({ clear_first: v === true })}
            />
            {t("先清空")}
          </label>
        </div>
      );

    case "key":
      return (
        <div className="rec-params">
          <Input
            className="h-[26px] rounded-[7px] border-transparent bg-transparent px-[7px] hover:bg-[var(--panel-3)]"
            value={String(node.combo ?? "")}
            placeholder={t("如 cmd+s")}
            onChange={(e) => onChange({ combo: e.target.value })}
          />
          <Input
            className="h-[26px] w-[54px] flex-none rounded-[7px] border-transparent bg-transparent px-[7px] hover:bg-[var(--panel-3)]"
            type="number"
            min={1}
            max={99}
            value={num(node.count, 1)}
            onChange={(e) => onChange({ count: clampInt(e.target.value, 1, 99) })}
          />
          <span className="faint tiny">{t("次")}</span>
        </div>
      );

    case "scroll":
      return (
        <div className="rec-params">
          <Input
            className="h-[26px] w-[68px] flex-none rounded-[7px] border-transparent bg-transparent px-[7px] hover:bg-[var(--panel-3)]"
            type="number"
            step={1}
            value={num(node.delta, 0)}
            onChange={(e) => onChange({ delta: Number(e.target.value) || 0 })}
          />
          <span className="faint tiny">{t("行（负 = 向下）")}</span>
        </div>
      );

    default:
      return <span className="faint tiny">{node.type} · {t("到画布上调参数")}</span>;
  }
}

function num(v: unknown, fallback: number): number {
  return typeof v === "number" && Number.isFinite(v) ? v : fallback;
}

function clampInt(raw: string, min: number, max: number): number {
  const n = Math.round(Number(raw));
  if (!Number.isFinite(n)) return min;
  return Math.min(max, Math.max(min, n));
}

function mmss(ms: number): string {
  const total = Math.floor(ms / 1000);
  const m = String(Math.floor(total / 60)).padStart(2, "0");
  const s = String(total % 60).padStart(2, "0");
  return `${m}:${s}`;
}

/** 与后端 `default_name()` 同格式：录制 10-23 15:04 */
function defaultName(): string {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${t("录制")} ${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function kindLabel(kind: string): string {
  return kind === "click"
    ? t("点击")
    : kind === "type_text"
    ? t("输入")
    : kind === "key"
    ? t("按键")
    : kind === "scroll"
    ? t("滚动")
    : kind;
}
