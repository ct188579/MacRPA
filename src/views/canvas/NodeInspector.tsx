import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { api, errText } from "../../lib/api";
import {
  CATEGORIES,
  categoryColor,
  isDestructive,
  specOfFlowNode,
  type FieldSpec,
} from "../../lib/nodeCatalog";
import type {
  BreakpointSpec,
  AppInfo,
  AndroidDevice,
  EmailAccountView,
  FlowNode,
  FlowSummary,
  InstalledApp,
  McpOption,
  SelectorCandidate,
  WebhookView,
} from "../../lib/types";
import Icon from "../../components/Icon";
import AndroidMirror from "../../components/AndroidMirror";
import { MCP_PRESETS } from "../../lib/mcpPresets";
import VarInput from "../../components/VarComplete";
import { getLang, t } from "../../lib/i18n";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import {
  Command,
  CommandGroup,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";

/**
 * Radix 的 Select 不接受空字符串当选项值（它拿空串表示"没选中"），
 * 所以"空位"一律用这个哨兵值顶上，回写时再翻译回空串 / null。
 */
const NONE = "__none__";

/**
 * 把选项表翻译成 Radix 能吃的形状：
 * 空值换成哨兵、重复值只留一个（Radix 遇到重复值会直接抛错）。
 */
function toSelectItems(options: { value: string; label: string }[]) {
  const seen = new Set<string>();
  const out: { value: string; label: string }[] = [];
  for (const o of options) {
    const value = o.value === "" ? NONE : o.value;
    if (seen.has(value)) continue;
    seen.add(value);
    out.push({ value, label: o.label });
  }
  return out;
}

interface Props {
  node: FlowNode | null;
  apps: AppInfo[];
  /** 流程库：子流程节点要从中选一条 */
  flows: FlowSummary[];
  /** 当前流程会产出的变量名：文本字段输 $ 时弹出补全 */
  varNames: string[];
  isEntry: boolean;
  onChange: (patch: Record<string, unknown>) => void;
  onDelete: () => void;
  onSetEntry: () => void;
  /** 只跑这一个节点（不继续往下走） */
  onRunNode: () => void;
  onClose: () => void;
  /** 这个节点上的断点（null = 没打）。编辑走 onBpSet，整份替换 */
  bp: BreakpointSpec | null;
  onBpSet: (spec: BreakpointSpec | null) => void;
}

/**
 * 通知节点的权限区。旧实现走 osascript，通知归属「脚本编辑器」，那边权限
 * 默认是关的，通知就静默消失；现在引擎走应用自己的 UNUserNotificationCenter，
 * 这里负责把授权状态摆出来：能申请就申请，被拒过就引导去系统设置。
 */
function NotifyPermissionCard() {
  const [state, setState] = useState<
    "loading" | "granted" | "undetermined" | "denied" | "unsupported"
  >("loading");

  useEffect(() => {
    let alive = true;
    api.notifyPermissionGranted().then((granted) => {
      if (alive)
        setState(
          granted === null ? "unsupported" : granted ? "granted" : "undetermined",
        );
    });
    return () => {
      alive = false;
    };
  }, []);

  const request = async () => {
    const next = await api.requestNotifyPermission();
    if (next === null) setState("unsupported");
    else setState(next ? "granted" : "denied");
  };

  if (state === "loading") return null;

  if (state === "granted") {
    return (
      <Alert className="grid-cols-[auto_1fr] gap-x-2">
        <span>◈</span>
        <div className="small">
          {t("系统通知权限已授予，通知会以 MacRPA 的名义弹出。")}
        </div>
      </Alert>
    );
  }

  if (state === "unsupported") {
    return (
      <Alert variant="warning" className="grid-cols-[auto_1fr] gap-x-2">
        <span>◈</span>
        <div className="small">
          {t(
            "开发环境（未打包）走 osascript 兜底，通知归属「脚本编辑器」。打包成 .app 后，这里可以查看并申请通知权限。",
          )}
        </div>
      </Alert>
    );
  }

  return (
    <Alert variant="warning" className="grid-cols-[auto_1fr] gap-x-2">
      <span>◈</span>
      <div className="col" style={{ gap: 8 }}>
        <span className="small">
          {state === "denied"
            ? t("通知权限被拒绝，系统不会显示任何通知。到「系统设置 → 通知」把 MacRPA 重新打开。")
            : t("还没申请过系统通知权限。点下面的按钮，在系统对话框里点「允许」。")}
        </span>
        <div className="row" style={{ gap: 8 }}>
          {state !== "denied" && (
            <Button size="sm" variant="outline" onClick={request}>
              {t("申请通知权限")}
            </Button>
          )}
          <Button
            size="sm"
            variant="outline"
            onClick={() => api.openNotificationSettings().catch(() => {})}
          >
            {t("打开系统设置")}
          </Button>
        </div>
      </div>
    </Alert>
  );
}

export default function NodeInspector({
  node,
  apps,
  flows,
  varNames,
  isEntry,
  onChange,
  onDelete,
  onSetEntry,
  onRunNode,
  onClose,
  bp,
  onBpSet,
}: Props) {
  if (!node) {
    return (
      <div className="inspector">
        <div className="inspector-head">
          <span className="card-title">{t("属性")}</span>
        </div>
        <div className="empty" style={{ padding: "30px 18px" }}>
          {t("选中画布上的节点")}
          <br />
          {t("查看并编辑属性")}
        </div>
      </div>
    );
  }

  const spec = specOfFlowNode(node);
  const color = categoryColor(spec.category);
  const catLabel = t(CATEGORIES.find((c) => c.key === spec.category)?.label ?? "");

  const destructive = isDestructive(spec, node as Record<string, unknown>);
  const retry = node.retry ?? { max_attempts: 1, delay_ms: 500, backoff: "linear" };
  const onErrorKind = typeof node.on_error === "string" ? node.on_error : "goto";
  const policySummary = `${t("重试 {n} 次", { n: retry.max_attempts ?? 1 })} · ${
    onErrorKind === "continue"
      ? t("失败继续")
      : onErrorKind === "goto"
        ? t("失败跳转")
        : t("失败中止")
  }`;
  const debugSummary = (() => {
    if (!bp) return t("未设断点");
    const parts: string[] = [];
    if (bp.condition) parts.push(t("条件断点"));
    if (bp.hit_target) parts.push(t("第 {n} 次停", { n: bp.hit_target }));
    if (bp.log) parts.push(t("日志断点"));
    if (parts.length === 0) parts.push(t("无条件停"));
    return parts.join(" · ");
  })();

  /** 界面类节点没配选择器，运行必然失败——顶部提示可点击，滚到目标字段 */
  const targetField = spec.fields.find((f) => f.kind === "target");
  const targetMissing = (() => {
    if (!targetField) return false;
    const tgt = node[targetField.key] as { selector?: { candidates?: unknown[] } } | undefined;
    return !tgt?.selector?.candidates?.length;
  })();
  const [copiedId, setCopiedId] = useState(false);
  const [mirrorOpen, setMirrorOpen] = useState(false);
  const copyId = () => {
    navigator.clipboard
      ?.writeText(node.id)
      .then(() => {
        setCopiedId(true);
        window.setTimeout(() => setCopiedId(false), 1200);
      }, () => {
        // 剪贴板不可用时静默——id 本来就在 tooltip 里展示
      });
  };
  const scrollToTarget = () => {
    const el = document.querySelector('[data-field-anchor="target"]');
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    el?.scrollIntoView({ behavior: reduce ? "auto" : "smooth", block: "center" });
  };

  return (
    <div className="inspector">
      {/* 头部 = 当前节点：可编辑名称 + 分类 + id（点击复制）。
          之前头部是固定的「属性」二字，节点名在第二屏的输入框里——
          用户永远得先确认"我在改谁"。 */}
      <div className="inspector-head inspector-head-v2">
        <span className="inspector-cat-dot" style={{ background: color }} aria-hidden />
        <Input
          value={node.label}
          onChange={(e) => onChange({ label: e.target.value })}
          className="inspector-name"
          aria-label={t("节点名称")}
          placeholder={t("节点名称")}
        />
        <div className="spacer" />
        <Button
          size="icon-sm"
          variant="ghost"
          onClick={onClose}
          title={t("收起")}
          aria-label={t("收起")}
        >
          <Icon name="x" size={13} strokeWidth={2.2} />
        </Button>
      </div>
      <div className="inspector-meta">
        <span>{catLabel}</span>
        <span className="inspector-meta-sep" aria-hidden>
          ·
        </span>
        <button
          type="button"
          className="inspector-id"
          onClick={copyId}
          title={copiedId ? t("已复制") : t("点击复制节点 id")}
        >
          {copiedId ? t("已复制") : node.id}
        </button>
        {destructive && (
          <Badge className="rounded-full bg-[var(--warn-soft)] px-2 text-[11px] text-[var(--warn)]">
            {t("写操作")}
          </Badge>
        )}
      </div>

      <div className="inspector-scroll">
        {/* 节点级限制（如 macOS 26 截图只截到壁纸）：挂在最上面，
            拖进画布就能看见，不用等跑到一半才发现 */}
        {spec.note && (
          <div className="inspector-note">
            <Alert variant="warning" className="grid-cols-[auto_1fr] gap-x-2">
              <span>⚠</span>
              <div>{tNote(spec.note)}</div>
            </Alert>
          </div>
        )}

        {targetMissing && targetField && (
          <button
            type="button"
            className="inspector-target-alert"
            onClick={scrollToTarget}
            title={t("点击定位到目标字段")}
          >
            <span className="inspector-target-alert-mark" aria-hidden>
              !
            </span>
            <span>
              {t("未配置目标：先填写描述或点「拾取光标位置」定位元素")}
            </span>
          </button>
        )}

        {/* 类型字段：第一屏主体（spec 驱动的分派不动） */}
        <div className="inspector-section">
          {spec.fields
            // 插件调用的参数不按"一个大 JSON 框"渲染：下面有按工具 Schema 生成的表单，
            // 原始 JSON 收在表单里的「高级」开关后面，避免同一份数据出现两个编辑入口
            .filter((f) => !(node.type === "mcp_call" && f.key === "args"))
            // 字段只在相关时才出现：截图选「复制到剪贴板」时，保存路径那行留着
            // 只会让人以为填了会生效
            .filter((f) => {
              const w = f.visibleWhen;
              if (!w) return true;
              const raw = (node as unknown as Record<string, unknown>)[w.key];
              return String(raw ?? "") === w.equals;
            })
            .map((f) => (
              <div key={f.key} data-field-anchor={f.kind === "target" ? "target" : undefined}>
                <Field
                  spec={f}
                  node={node}
                  apps={apps}
                  flows={flows}
                  flowVars={varNames}
                  onChange={onChange}
                />
              </div>
            ))}
          {node.type === "mcp_call" && (
            <McpArgsField node={node} flowVars={varNames} onChange={onChange} />
          )}
          {node.type === "notify" && <NotifyPermissionCard />}
          {node.type === "android_device" && (
            <div className="field">
              <span className="field-label">{t("屏幕镜像")}</span>
              <Button
                size="sm"
                variant="secondary"
                className="w-fit"
                disabled={!String(node.device ?? "").trim()}
                title={
                  String(node.device ?? "").trim()
                    ? undefined
                    : t("先在上面选择要镜像的设备序列号")
                }
                onClick={() => setMirrorOpen(true)}
              >
                <Icon name="smartphone" size={12} />
                {t("打开屏幕镜像")}
              </Button>
              <span className="field-hint">
                {t("实时查看手机画面，可直接点按 / 滑动；需在 App 内使用。")}
              </span>
              <AndroidMirror
                open={mirrorOpen}
                serial={String(node.device ?? "")}
                onOpenChange={setMirrorOpen}
              />
            </div>
          )}
        </div>

        {/* 执行策略 / 调试 / 高级：收进折叠区，标题右侧一行摘要说清当前值。
            绝大多数节点这三块保持默认，不该和真正的参数平起平坐。 */}
        <InspectorDisclosure
          key={`policy:${node.id}`}
          title={t("执行策略")}
          summary={policySummary}
        >
          <label className="field">
            <span className="field-label">{t("失败重试次数")}</span>
            <Input
              type="number"
              min={1}
              max={10}
              value={node.retry?.max_attempts ?? 1}
              onChange={(e) =>
                onChange({
                  retry: {
                    ...(node.retry ?? { delay_ms: 500, backoff: "linear" }),
                    max_attempts: Number(e.target.value) || 1,
                  },
                })
              }
            />
          </label>
          <label className="field">
            <span className="field-label">{t("重试间隔（毫秒）")}</span>
            <Input
              type="number"
              min={0}
              value={node.retry?.delay_ms ?? 500}
              onChange={(e) =>
                onChange({
                  retry: {
                    ...(node.retry ?? { max_attempts: 1, backoff: "linear" }),
                    delay_ms: Number(e.target.value) || 0,
                  },
                })
              }
            />
          </label>
          <label className="field">
            <span className="field-label">{t("失败时")}</span>
            <Select
              value={typeof node.on_error === "string" ? node.on_error : "goto"}
              onValueChange={(v) => onChange({ on_error: v })}
            >
              <SelectTrigger className="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="abort">{t("中止整个流程")}</SelectItem>
                <SelectItem value="continue">{t("继续（走 error 边）")}</SelectItem>
                {typeof node.on_error === "object" && (
                  <SelectItem value="goto">{t("跳转到指定节点")}</SelectItem>
                )}
              </SelectContent>
            </Select>
          </label>
        </InspectorDisclosure>

        <InspectorDisclosure
          key={`debug:${node.id}`}
          title={t("调试")}
          summary={debugSummary}
          defaultOpen={bp !== null}
        >
          {/* 断点存 localStorage、不进流程 JSON——分享出去的流程
              不该带着别人的调试器状态 */}
          <label className="field field-inline">
            <Checkbox
              checked={bp !== null}
              onCheckedChange={(v) => onBpSet(v === true ? { node_id: node.id } : null)}
            />
            <span className="field-label" style={{ margin: 0 }}>
              {t("在此节点打断点")}
            </span>
          </label>
          {bp !== null && (
            <div className="col" style={{ gap: 6 }}>
              <label className="field">
                <span className="field-label">{t("条件（可选）")}</span>
                <VarInput
                  value={bp.condition ?? ""}
                  placeholder={t("$i >= 50 为真才停；写错按命中处理")}
                  flowVars={varNames}
                  onChange={(v) => onBpSet({ ...bp, condition: v.trim() || null })}
                />
              </label>
              <label className="field">
                <span className="field-label">{t("第 N 次才停")}</span>
                <Input
                  type="number"
                  min={1}
                  value={bp.hit_target ?? ""}
                  placeholder={t("每次都停")}
                  onChange={(e) =>
                    onBpSet({
                      ...bp,
                      hit_target: e.target.value ? Number(e.target.value) : null,
                    })
                  }
                />
              </label>
              <label className="field">
                <span className="field-label">{t("日志（可选，不暂停）")}</span>
                <VarInput
                  value={bp.log ?? ""}
                  placeholder={t("到达时写进运行日志，比如 第 {$i} 轮")}
                  flowVars={varNames}
                  onChange={(v) => onBpSet({ ...bp, log: v.trim() || null })}
                />
              </label>
            </div>
          )}
        </InspectorDisclosure>

        <InspectorDisclosure
          key={`advanced:${node.id}`}
          title={t("高级")}
          summary={isEntry ? t("入口节点") : t("非入口")}
        >
          {isEntry ? (
            <p className="inspector-hint">
              {t("这是流程的入口节点。入口决定了「运行」从哪里开始。")}
            </p>
          ) : (
            <>
              <p className="inspector-hint">
                {t("把它设为入口后，「运行」将从这里开始，上游节点不再执行。")}
              </p>
              <Button size="sm" variant="secondary" className="w-full" onClick={onSetEntry}>
                <Icon name="arrow-right" size={12} />
                {t("设为入口节点")}
              </Button>
            </>
          )}
          <p className="inspector-id-row">
            {t("id：{id}", { id: node.id })}
          </p>
        </InspectorDisclosure>
      </div>

      {/* 底部动作条：试跑 = 调试动作（中性描边）；删除 = 破坏性（红）。
          顺序按"越危险越靠右"，固定沉底——面板内容再长也遮挡不了它们。 */}
      <div className="inspector-foot">
        <Button
          size="sm"
          variant="outline"
          className="flex-1"
          onClick={onRunNode}
          title={t("只执行这一个节点，不继续往下走")}
        >
          <Icon name="play" size={12} />
          {t("试跑此节点")}
        </Button>
        <Button size="sm" variant="destructive" onClick={onDelete} title={t("删除节点")}>
          <Icon name="trash" size={12} />
          {t("删除")}
        </Button>
      </div>
    </div>
  );
}

/**
 * 折叠区：标题 + 当前值摘要 + 可展开内容。
 *
 * summary 让用户收起状态也能一眼看到"配成什么样了"；
 * 高度动画走 motion（与节点面板的折叠同一套 200ms 语言）。
 */
function InspectorDisclosure({
  title,
  summary,
  defaultOpen = false,
  children,
}: {
  title: string;
  summary: string;
  defaultOpen?: boolean;
  children: React.ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <div className="inspector-disclosure">
      <button
        type="button"
        className="inspector-disclosure-head"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
      >
        <span className="inspector-disclosure-title">{title}</span>
        <span className="inspector-disclosure-summary">{summary}</span>
        <span
          className="inspector-disclosure-caret"
          style={{
            transform: open ? "none" : "rotate(-90deg)",
            transition: "transform .2s cubic-bezier(.32,.72,0,1)",
          }}
          aria-hidden
        >
          <Icon name="chevron" size={11} strokeWidth={2.2} />
        </span>
      </button>
      <AnimatePresence initial={false}>
        {open && (
          <motion.div
            key="body"
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: "auto", opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.2, ease: [0.32, 0.72, 0, 1] }}
            style={{ overflow: "hidden" }}
          >
            <div className="inspector-disclosure-body">{children}</div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  )
}

// ---------------------------------------------------------------- 字段渲染

/**
 * 字段的 label / hint / placeholder / 下拉项都是目录里的中文原文，
 * 渲染前统一过一遍 `t()`——这样下面几十处 `spec.xxx` 不用逐个改。
 */
function localizeField(f: FieldSpec): FieldSpec {
  return {
    ...f,
    label: t(f.label),
    hint: f.hint ? t(f.hint) : undefined,
    placeholder: f.placeholder ? t(f.placeholder) : undefined,
    options: f.options?.map((o) => ({ ...o, label: t(o.label) })),
  };
}

/**
 * 这个字段填的是「变量名」本身，还是含变量的文本模板？
 *
 * 变量名字段（`source` / `into` / `name`）在引擎侧是 `vars.get(source)`、
 * `vars.insert(into, …)` 直接查表，表里的 key 从不带 `$`。补全时如果照常
 * 插入 `$ai_result`，运行时就会报「变量 $ai_result 不存在」——用户点一下
 * 候选就踩雷，还看不出为什么。
 *
 * 不能只看 key：`into` 在 AI 生图节点里是「保存路径」，`name` 在快捷指令
 * 节点里是「快捷指令名称」，`source` 在图片节点里是「图片来源」，都跟变量无关。
 * 这几类字段统一带「变量」二字，用它区分最稳。
 *
 * 注意要用**未翻译**的 spec：英文界面下 label 是 "Store result in variable"，
 * 匹配不上中文。
 */
function isVarNameField(spec: FieldSpec): boolean {
  if (spec.key !== "source" && spec.key !== "into" && spec.key !== "name") {
    return false;
  }
  return spec.label.includes("变量");
}

function Field({
  spec: rawSpec,
  node,
  apps,
  flows,
  flowVars,
  onChange,
}: {
  spec: FieldSpec;
  node: FlowNode;
  apps: AppInfo[];
  flows: FlowSummary[];
  /** 当前流程产出的变量名（$ 补全候选） */
  flowVars: string[];
  onChange: (patch: Record<string, unknown>) => void;
}) {
  const spec = localizeField(rawSpec);
  const raw = node[spec.key];
  /** 变量名字段：补全时只插名字，不加 `$` */
  const bareVar = isVarNameField(rawSpec);

  switch (spec.kind) {
    case "target":
      return (
        <TargetEditor
          label={spec.label}
          value={raw as TargetValue}
          apps={apps}
          onChange={(tv) => onChange({ [spec.key]: tv })}
        />
      );

    case "app":
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <AppPicker
            value={String(raw ?? "")}
            onChange={(v) => onChange({ [spec.key]: v })}
          />
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );

    case "android_device":
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <AndroidDevicePicker
            value={String(raw ?? "")}
            onChange={(v) => onChange({ [spec.key]: v })}
          />
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );

    case "flow": {
      const current = String(raw ?? "");
      // 调用方已经把"当前流程自己"过滤掉了：调自己一定无限递归，
      // 引擎虽然有深度上限兜底，但那属于"运行才报错"，下拉里不该出现这个选项。
      const options = flows;
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <Select
            value={current === "" ? NONE : current}
            onValueChange={(v) => onChange({ [spec.key]: v === NONE ? "" : v })}
          >
            <SelectTrigger className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={NONE}>{t("— 选择流程 —")}</SelectItem>
              {options.map((f) => (
                <SelectItem key={f.id} value={f.id}>
                  {f.name}{t("（{n} 节点）", { n: f.node_count })}
                </SelectItem>
              ))}
              {current && !options.some((f) => f.id === current) && (
                <SelectItem value={current}>
                  {current}{t("（不存在）")}
                </SelectItem>
              )}
            </SelectContent>
          </Select>
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );
    }

    case "email_account":
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <EmailAccountPicker
            value={String(raw ?? "")}
            onChange={(v) => onChange({ [spec.key]: v })}
            needsImap={node.type === "email_read"}
          />
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );

    case "mcp_tool": {
      const server = String(node.server ?? "").trim();
      const tool = String(raw ?? "").trim();
      // 从左侧「已安装插件」拖出来的节点已经确定了服务和工具，
      // 再摆一个下拉让用户重选就是重复劳动 —— 直接显示成一行只读文字。
      // 只有手动添加的空「插件调用」节点才需要在这里挑一个工具。
      if (server && tool) {
        return (
          <label className="field">
            <span className="field-label">{spec.label}</span>
            <div className="mono small" style={{ wordBreak: "break-all" }}>
              {server} · {tool}
            </div>
            {spec.hint && <span className="field-hint">{spec.hint}</span>}
          </label>
        );
      }
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <McpToolPicker
            server={server}
            value={tool}
            onChange={(s, tl) => {
              // 换工具时参数归零：旧参数属于旧工具，留着只会报校验错。
              // 名字是自动生成的（"服务 · 工具"）就跟着改，用户自己改过则不动。
              const auto = `${server} · ${tool}`;
              onChange({
                server: s,
                tool: tl,
                args: "{}",
                ...(String(node.label ?? "") === auto ? { label: `${s} · ${tl}` } : {}),
              });
            }}
          />
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );
    }

    case "value":
      return (
        <ValueEditor
          label={spec.label}
          value={raw as ValueBox}
          flowVars={flowVars}
          onChange={(v) => onChange({ [spec.key]: v })}
        />
      );

    case "bool":
      return (
        <label className="field field-inline">
          <Checkbox
            checked={Boolean(raw)}
            onCheckedChange={(v) => onChange({ [spec.key]: v === true })}
          />
          <span className="field-label" style={{ margin: 0 }}>
            {spec.label}
          </span>
        </label>
      );

    case "select": {
      // 选项来自设置页的通道表，不是静态的
      if (spec.source === "webhook_channels") {
        return (
          <label className="field">
            <span className="field-label">{spec.label}</span>
            <ChannelSelect
              value={String(raw ?? "")}
              onChange={(v) => onChange({ [spec.key]: v })}
            />
            {spec.hint && <span className="field-hint">{spec.hint}</span>}
          </label>
        );
      }
      // 选项里可能带一个空值（"默认"）：空值在 Radix 里用哨兵顶着，
      // 选中它仍然写回 null——和原来"空选项 = 不设置"是一个意思
      const options = spec.options ?? [];
      const hasEmpty = options.some((o) => o.value === "");
      const current = String(raw ?? "");
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <Select
            value={current === "" ? (hasEmpty ? NONE : "") : current}
            onValueChange={(v) => onChange({ [spec.key]: v === NONE ? null : v })}
          >
            <SelectTrigger className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {toSelectItems(options).map((o) => (
                <SelectItem key={o.value} value={o.value}>
                  {o.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );
    }

    case "number":
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <Input
            type="number"
            min={spec.min}
            max={spec.max}
            value={raw === null || raw === undefined ? "" : Number(raw)}
            placeholder={spec.placeholder}
            onChange={(e) => {
              const v = e.target.value;
              onChange({ [spec.key]: v === "" ? null : Number(v) });
            }}
          />
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );

    case "textarea":
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <VarInput
            value={String(raw ?? "")}
            placeholder={spec.placeholder}
            flowVars={flowVars}
            multiline
            bare={bareVar}
            onChange={(v) => onChange({ [spec.key]: v })}
          />
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );

    case "lines": {
      const arr = Array.isArray(raw) ? (raw as string[]) : [];
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <Textarea
            rows={3}
            value={arr.join("\n")}
            placeholder={spec.placeholder}
            onChange={(e) =>
              onChange({
                [spec.key]: e.target.value.split("\n").filter((s) => s.length > 0),
              })
            }
          />
          {/* 多行字段的说明只能放下面：textarea 里的 placeholder 一旦写长，
              第一行之后的示例根本看不到，用户就不知道该照着填什么 */}
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );
    }

    case "paths":
      return (
        <PathsField
          label={spec.label}
          hint={spec.hint}
          placeholder={spec.placeholder}
          value={Array.isArray(raw) ? (raw as string[]) : []}
          onChange={(v) => onChange({ [spec.key]: v })}
        />
      );

    case "point":
      return (
        <PointField
          label={spec.label}
          hint={spec.hint}
          value={raw as { x?: number; y?: number } | null}
          onChange={(v) => onChange({ [spec.key]: v })}
        />
      );

    case "rect":
      return (
        <RectField
          label={spec.label}
          hint={spec.hint}
          value={raw as RectValue | null}
          onChange={(v) => onChange({ [spec.key]: v })}
        />
      );

    case "json_object":
      return (
        <KeyValueField
          label={spec.label}
          hint={spec.hint}
          placeholder={spec.placeholder}
          value={raw}
          flowVars={flowVars}
          onChange={(v) => onChange({ [spec.key]: v })}
        />
      );

    default:
      // 带路径选择器的 text 字段：输入框 + 「浏览…」调系统对话框
      if (spec.picker) {
        return (
          <PathField
            spec={spec}
            raw={raw}
            flowVars={flowVars}
            onChange={onChange}
          />
        );
      }
      return (
        <label className="field">
          <span className="field-label">{spec.label}</span>
          <VarInput
            value={String(raw ?? "")}
            placeholder={spec.placeholder}
            flowVars={flowVars}
            bare={bareVar}
            onChange={(v) => onChange({ [spec.key]: v })}
          />
          {spec.hint && <span className="field-hint">{spec.hint}</span>}
        </label>
      );
  }
}

/**
 * 存储对话框的默认文件名。
 *
 * 依次尝试：当前值末段 → 节点声明的 pickerName → 占位符里的示例文件名。
 * 最后一步很重要：不再回落到空串。空串会让 macOS 的「存储」面板预填
 * `untitled`，存出来的文件没有后缀，图片在访达里就打不开了。
 * 占位符里的示例（`~/Downloads/报告.pdf`）只取带扩展名的末段，
 * 像「留空 = 临时文件」这种说明文字不会被误当成文件名。
 */
function saveDefaultName(value: string, pickerName?: string, placeholder?: string): string {
  const base = value.split("/").pop() ?? "";
  if (base && !base.includes("$")) return base;
  if (pickerName) return pickerName;
  const hint = (placeholder ?? "").split("/").pop() ?? "";
  return /\.[a-z0-9]{1,8}$/i.test(hint) ? hint : "";
}

/**
 * 单个路径字段：$ 变量输入框 + 「浏览…」按钮。
 *
 * 三种模式共用一套外观，只有对话框和按钮文案不同：
 * - `save` 存储对话框（给还不存在的文件起名）
 * - `open` 打开对话框（挑一个已有的文件）
 * - `dir`  选目录
 *
 * 对话框的默认文件名见 [`saveDefaultName`]。
 */
function PathField({
  spec,
  raw,
  flowVars,
  onChange,
}: {
  spec: FieldSpec;
  raw: unknown;
  flowVars: string[];
  onChange: (patch: Record<string, unknown>) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const value = String(raw ?? "");
  const mode = spec.picker ?? "save";

  const pick = async () => {
    setBusy(true);
    setErr(null);
    try {
      if (mode === "save") {
        const got = await api.pickSavePath(
          t("选择保存位置"),
          saveDefaultName(value, spec.pickerName, spec.placeholder),
        );
        if (got) onChange({ [spec.key]: got });
      } else {
        const got = await api.pickSharePaths(mode === "dir" ? "folder" : "files");
        if (got.length) onChange({ [spec.key]: got[0] });
      }
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const btnLabel = busy
    ? t("选择中…")
    : mode === "dir"
      ? t("选择目录…")
      : mode === "open"
        ? t("选择文件…")
        : t("浏览…");

  return (
    <label className="field">
      <span className="field-label">{spec.label}</span>
      <div className="path-save-row">
        <VarInput
          value={value}
          placeholder={spec.placeholder}
          flowVars={flowVars}
          onChange={(v) => onChange({ [spec.key]: v })}
        />
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="shrink-0"
          onClick={pick}
          disabled={busy}
        >
          <Icon name={mode === "dir" ? "folder" : mode === "open" ? "file" : "save"} size={11} />
          {btnLabel}
        </Button>
      </div>
      {spec.hint && <span className="field-hint">{spec.hint}</span>}
      {err && <span className="field-hint text-destructive">{err}</span>}
    </label>
  );
}

// ---------------------------------------------------------------- 键值对参数
//
// AI 节点的「自定义参数」本质上是一个 JSON 对象字符串，但让用户手写 JSON
// 门槛太高（漏逗号、引号中英文混用都是高频错误）。这里默认给一行一个
// key / value 的编辑器，整个对象由组件序列化，用户只需要填参数名和值。
// 需要嵌套结构（如百炼的 parameters）时，可以切到「原始 JSON」。

type KvRow = { key: string; value: string };

/** 字段值（JSON 对象字符串）→ 对象；空值 = 空对象，格式不对返回 null */
function decodeJsonObject(raw: unknown): Record<string, unknown> | null {
  if (raw === null || raw === undefined || raw === "") return {};
  if (typeof raw === "object" && !Array.isArray(raw)) return raw as Record<string, unknown>;
  if (typeof raw !== "string") return null;
  try {
    const v = JSON.parse(raw);
    return v !== null && typeof v === "object" && !Array.isArray(v)
      ? (v as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

function jsonObjectRows(obj: Record<string, unknown>): KvRow[] {
  return Object.entries(obj).map(([key, value]) => ({ key, value: valueToText(value) }));
}

/**
 * value 输入框的一行文本 → JSON 值。
 *
 * 数字 / true / false / null / 对象 / 数组按字面量写入，其余一律当字符串。
 * 这样用户填 0.9 得到数字、填 true 得到布尔，不用额外选类型；想强制成
 * 字符串就加引号（`"42"`）。`$变量` 不在字面量范围内，仍然按字符串透传。
 */
function valueFromText(text: string): unknown {
  const s = text.trim();
  if (s === "") return "";
  if (/^(-?\d+(\.\d+)?([eE][+-]?\d+)?|true|false|null|\{|\[)/.test(s)) {
    try {
      return JSON.parse(s);
    } catch {
      // 没写完的 JSON（比如刚敲了半个对象）先当字符串存着，等用户补全
    }
  }
  return text;
}

function valueToText(v: unknown): string {
  return typeof v === "string" ? v : JSON.stringify(v) ?? "";
}

function rowsToObject(rows: KvRow[]): Record<string, unknown> {
  const obj: Record<string, unknown> = {};
  for (const r of rows) {
    const k = r.key.trim();
    if (k) obj[k] = valueFromText(r.value);
  }
  return obj;
}

function rowsToText(rows: KvRow[]): string {
  const obj = rowsToObject(rows);
  return Object.keys(obj).length ? JSON.stringify(obj) : "";
}

function KeyValueField({
  label,
  hint,
  placeholder,
  value,
  flowVars,
  onChange,
}: {
  label: string;
  hint?: string;
  placeholder?: string;
  value: unknown;
  flowVars: string[];
  onChange: (v: string | null) => void;
}) {
  const decoded = decodeJsonObject(value);
  const [rows, setRows] = useState<KvRow[]>(() => (decoded ? jsonObjectRows(decoded) : []));
  /** 原始 JSON 模式：解析失败的旧值、或用户主动切换时进入 */
  const [rawMode, setRawMode] = useState(decoded === null);
  const [text, setText] = useState(typeof value === "string" ? value : "");
  const [err, setErr] = useState<string | null>(null);

  // 外部值变化（切节点 / 撤销 / 回滚）时重建本地行。
  // 用 ref 读当前状态并先比较：本地编辑产生的回写值与 incoming 相同，
  // 此时若盲目重建，「添加参数」后还没填名字的空行会立刻消失。
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const textRef = useRef(text);
  textRef.current = text;
  const rawModeRef = useRef(rawMode);
  rawModeRef.current = rawMode;

  useEffect(() => {
    const incoming = String(value ?? "");
    const mine = rawModeRef.current ? textRef.current : rowsToText(rowsRef.current);
    if (incoming === mine) return;
    const next = decodeJsonObject(value);
    setRows(next ? jsonObjectRows(next) : []);
    setRawMode(next === null);
    setText(typeof value === "string" ? value : "");
    setErr(null);
  }, [value]);

  const commitRows = (next: KvRow[]) => {
    setRows(next);
    onChange(rowsToText(next) || null);
  };

  const toRaw = () => {
    const obj = rowsToObject(rows);
    setText(Object.keys(obj).length ? JSON.stringify(obj, null, 2) : "");
    setRawMode(true);
    setErr(null);
  };

  const toKv = () => {
    const obj = decodeJsonObject(text);
    if (obj === null) {
      setErr(t("JSON 格式有误，修好后再切回键值对"));
      return;
    }
    const next = jsonObjectRows(obj);
    setRows(next);
    setRawMode(false);
    setErr(null);
    onChange(rowsToText(next) || null);
  };

  const rawInvalid = rawMode && text.trim() !== "" && decodeJsonObject(text) === null;

  return (
    <div className="field">
      <div className="row" style={{ justifyContent: "space-between" }}>
        <span className="field-label" style={{ margin: 0 }}>
          {label}
        </span>
        <button
          type="button"
          className="faint tiny"
          style={{ background: "none", border: 0, padding: 0, cursor: "pointer" }}
          onClick={rawMode ? toKv : toRaw}
        >
          {rawMode ? t("键值对方式") : t("原始 JSON")}
        </button>
      </div>

      {rawMode ? (
        <Textarea
          rows={3}
          className="font-mono text-[12px]"
          value={text}
          placeholder='{"seed": 42}'
          onChange={(e) => {
            const v = e.target.value;
            setText(v);
            onChange(v.trim() === "" ? null : v);
          }}
        />
      ) : (
        <div className="stack" style={{ gap: 4 }}>
          {rows.map((r, i) => (
            <div className="row" style={{ gap: 6 }} key={i}>
              <Input
                className="min-w-0 flex-1 font-mono text-[12px]"
                value={r.key}
                placeholder={placeholder ?? t("参数名")}
                onChange={(e) => {
                  const next = [...rows];
                  next[i] = { ...next[i], key: e.target.value };
                  commitRows(next);
                }}
              />
              <div className="min-w-0 flex-1">
                <VarInput
                  value={r.value}
                  placeholder={t("值")}
                  flowVars={flowVars}
                  onChange={(v) => {
                    const next = [...rows];
                    next[i] = { ...next[i], value: v };
                    commitRows(next);
                  }}
                />
              </div>
              <Button
                size="icon-sm"
                variant="ghost"
                title={t("删掉这一行")}
                onClick={() => commitRows(rows.filter((_, n) => n !== i))}
              >
                <Icon name="x" size={12} />
              </Button>
            </div>
          ))}
          <div className="row" style={{ gap: 6 }}>
            <Button
              size="sm"
              variant="outline"
              onClick={() => setRows([...rows, { key: "", value: "" }])}
            >
              <Icon name="plus" size={12} />
              {t("添加参数")}
            </Button>
            {rows.length === 0 && (
              <span className="faint tiny">{t("例如 top_p = 0.9、seed = 42")}</span>
            )}
          </div>
        </div>
      )}

      {hint && <span className="field-hint">{hint}</span>}
      {(err || rawInvalid) && (
        <span className="field-hint text-destructive">
          {err ?? t("JSON 格式有误，运行时会报错")}
        </span>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- 坐标
//
// 坐标是 RPA 里最容易填错的东西（屏幕点 vs 像素），所以这里只收整数、
// 并且把 x / y 拆成两个框 —— 一个输入框里写 "100,200" 迟早有人写成 "100 200"。

type PointValue = { x: number; y: number };
type RectValue = {
  origin: PointValue;
  size: { width: number; height: number };
};

/** 两个数字输入：x / y。清空 = null（"没指定"比 (0,0) 安全）。 */
function PointField({
  label,
  hint,
  value,
  onChange,
}: {
  label: string;
  hint?: string;
  value: { x?: number; y?: number } | null;
  onChange: (v: PointValue | null) => void;
}) {
  const x = value?.x;
  const y = value?.y;
  /** 倒计时秒数：null = 没在拾取。留 3 秒是把光标挪到目标上的时间 */
  const [count, setCount] = useState<number | null>(null);
  const [pickErr, setPickErr] = useState<string | null>(null);
  const set = (nx: number | null, ny: number | null) => {
    if (nx === null && ny === null) {
      onChange(null);
      return;
    }
    onChange({ x: nx ?? 0, y: ny ?? 0 });
  };

  useEffect(() => {
    if (count === null) return;
    if (count > 0) {
      const id = window.setTimeout(() => setCount(count - 1), 1000);
      return () => window.clearTimeout(id);
    }
    let alive = true;
    api
      .cursorPosition()
      .then((p) => {
        if (alive) set(Math.round(p.x), Math.round(p.y));
      })
      .catch((e) => {
        if (alive) setPickErr(errText(e));
      })
      .finally(() => {
        if (alive) setCount(null);
      });
    return () => {
      alive = false;
    };
  }, [count]);

  return (
    <div className="field">
      <span className="field-label">{label}</span>
      <div className="field-row">
        <Input
          type="number"
          value={x ?? ""}
          placeholder="x"
          onChange={(e) => set(e.target.value === "" ? null : Number(e.target.value), y ?? null)}
        />
        <Input
          type="number"
          value={y ?? ""}
          placeholder="y"
          onChange={(e) => set(x ?? null, e.target.value === "" ? null : Number(e.target.value))}
        />
        <Button
          size="xs"
          variant="outline"
          className="flex-none"
          disabled={count !== null}
          title={t("拾取光标位置：点一下，3 秒内把光标移到目标位置")}
          onClick={() => {
            setPickErr(null);
            setCount(3);
          }}
        >
          <Icon name="crosshair" size={12} />
          {count !== null ? t("{n} 秒", { n: count }) : t("拾取")}
        </Button>
      </div>
      {count !== null && (
        <span className="field-hint">
          {t("把光标移到目标位置，{n} 秒后自动填入…", { n: count })}
        </span>
      )}
      {pickErr && (
        <span className="field-hint" style={{ color: "var(--danger)" }}>
          {pickErr}
        </span>
      )}
      {hint && <span className="field-hint">{hint}</span>}
    </div>
  );
}

/** 四个数字输入：x / y / 宽 / 高。四个都空 = null（= 全屏）。 */
function RectField({
  label,
  hint,
  value,
  onChange,
}: {
  label: string;
  hint?: string;
  value: RectValue | null;
  onChange: (v: RectValue | null) => void;
}) {
  const o = value?.origin;
  const s = value?.size;
  const num = (v: unknown) => (typeof v === "number" ? v : "");

  const set = (patch: {
    x?: number | "";
    y?: number | "";
    w?: number | "";
    h?: number | "";
  }) => {
    const nx = patch.x ?? (typeof o?.x === "number" ? o.x : "");
    const ny = patch.y ?? (typeof o?.y === "number" ? o.y : "");
    const nw = patch.w ?? (typeof s?.width === "number" ? s.width : "");
    const nh = patch.h ?? (typeof s?.height === "number" ? s.height : "");
    if (nx === "" && ny === "" && nw === "" && nh === "") {
      onChange(null);
      return;
    }
    onChange({
      origin: { x: nx === "" ? 0 : nx, y: ny === "" ? 0 : ny },
      size: { width: nw === "" ? 0 : nw, height: nh === "" ? 0 : nh },
    });
  };

  return (
    <div className="field">
      <span className="field-label">{label}</span>
      <div className="field-row">
        <Input
          type="number"
          value={num(o?.x)}
          placeholder="x"
          onChange={(e) => set({ x: e.target.value === "" ? "" : Number(e.target.value) })}
        />
        <Input
          type="number"
          value={num(o?.y)}
          placeholder="y"
          onChange={(e) => set({ y: e.target.value === "" ? "" : Number(e.target.value) })}
        />
      </div>
      <div className="field-row">
        <Input
          type="number"
          value={num(s?.width)}
          placeholder={t("宽")}
          onChange={(e) => set({ w: e.target.value === "" ? "" : Number(e.target.value) })}
        />
        <Input
          type="number"
          value={num(s?.height)}
          placeholder={t("高")}
          onChange={(e) => set({ h: e.target.value === "" ? "" : Number(e.target.value) })}
        />
      </div>
      {hint && <span className="field-hint">{hint}</span>}
    </div>
  );
}

// ---------------------------------------------------------------- 路径列表

/**
 * 一组文件 / 文件夹路径：多行输入 + 原生选择按钮。
 *
 * 单独一个组件是因为它要用 state 记「正在选」和错误——塞进 `Field` 的
 * switch 分支里会变成条件调用 hook。
 */
function PathsField({
  label,
  hint,
  placeholder,
  value,
  onChange,
}: {
  label: string;
  hint?: string;
  placeholder?: string;
  value: string[];
  onChange: (v: string[]) => void;
}) {
  const [busy, setBusy] = useState<"files" | "folder" | null>(null);
  const [err, setErr] = useState<string | null>(null);

  const pick = async (kind: "files" | "folder") => {
    setBusy(kind);
    setErr(null);
    try {
      const got = await api.pickSharePaths(kind);
      if (got.length) {
        // 去重：同一个文件选两次不该出现两行
        onChange(Array.from(new Set([...value, ...got])));
      }
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="field">
      <span className="field-label">{label}</span>
      <Textarea
        rows={3}
        value={value.join("\n")}
        placeholder={placeholder}
        onChange={(e) =>
          onChange(e.target.value.split("\n").filter((s) => s.trim().length > 0))
        }
      />
      <div className="field-row">
        <Button size="sm" variant="outline" onClick={() => pick("files")} disabled={busy !== null}>
          <Icon name="file" size={11} />
          {busy === "files" ? t("选择中…") : t("选择文件")}
        </Button>
        <Button size="sm" variant="outline" onClick={() => pick("folder")} disabled={busy !== null}>
          <Icon name="folder" size={11} />
          {busy === "folder" ? t("选择中…") : t("选择文件夹")}
        </Button>
      </div>
      {hint && <span className="field-hint">{hint}</span>}
      {err && <span className="field-hint text-destructive">{err}</span>}
    </div>
  );
}

// ---------------------------------------------------------------- 目标元素

interface TargetValue {
  description?: string;
  app?: { pid?: number; name?: string; bundle_id?: string } | null;
  selector?: { candidates?: SelectorCandidate[]; min_score?: number; min_margin?: number };
}

function TargetEditor({
  label,
  value,
  apps,
  onChange,
}: {
  label: string;
  value: TargetValue | undefined;
  apps: AppInfo[];
  onChange: (t: TargetValue) => void;
}) {
  const tgt: TargetValue = value ?? {};
  const [countdown, setCountdown] = useState<number | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const timer = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timer.current) window.clearTimeout(timer.current);
    };
  }, []);

  const candCount = tgt.selector?.candidates?.length ?? 0;
  const best = tgt.selector?.candidates?.[0];

  const startPick = () => {
    if (timer.current) window.clearTimeout(timer.current);
    const tick = (n: number) => {
      if (n <= 0) {
        setCountdown(null);
        doPick();
        return;
      }
      setCountdown(n);
      timer.current = window.setTimeout(() => tick(n - 1), 1000);
    };
    tick(3);
  };

  const doPick = async () => {
    try {
      const p = await api.cursorPosition();
      const r = await api.pick(p.x, p.y);
      const app = r.pid
        ? apps.find((a) => a.pid === r.pid) ?? { pid: r.pid, name: String(r.pid) }
        : null;
      const desc =
        [r.element.role.replace(/^AX/, ""), r.element.title ?? r.element.description ?? ""]
          .filter(Boolean)
          .join(" · ") || t("未命名元素");

      onChange({
        description: desc,
        app: app ? { pid: app.pid, name: app.name } : null,
        selector: {
          candidates: r.candidates,
          min_score: 0.75,
          min_margin: 0.15,
        },
      });
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  };

  return (
    <div className="field">
      <span className="field-label">{label}</span>

      <Input
        placeholder={t("描述（用于日志）")}
        value={tgt.description ?? ""}
        onChange={(e) => onChange({ ...tgt, description: e.target.value })}
      />

      <Select
        value={tgt.app?.pid == null ? NONE : String(tgt.app.pid)}
        onValueChange={(v) => {
          const pid = v === NONE ? undefined : Number(v);
          const app = apps.find((a) => a.pid === pid);
          onChange({
            ...tgt,
            app: pid ? { pid, name: app?.name ?? String(pid) } : null,
          });
        }}
      >
        <SelectTrigger className="mt-1.5 w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={NONE}>{t("选择目标应用…")}</SelectItem>
          {apps.map((a) => (
            <SelectItem key={a.pid} value={String(a.pid)}>
              {a.name} ({a.pid})
            </SelectItem>
          ))}
        </SelectContent>
      </Select>

      <div className="selector-box">
        {candCount === 0 ? (
          <div className="faint small">{t("还没有选择器，点下方按钮拾取")}</div>
        ) : (
          <>
            <div className="row" style={{ gap: 6 }}>
              <Badge className="bg-[var(--ok-soft)] text-[var(--ok)]">
                {t("{n} 个候选", { n: candCount })}
              </Badge>
              <span className="mono tiny faint">
                {t("最高稳定性")} {(best?.kind ? stabilityOf(best.kind) : 0).toFixed(2)}
              </span>
            </div>
            <div className="mono tiny faint" style={{ marginTop: 5 }}>
              {describeCandidate(best)}
            </div>
          </>
        )}
      </div>

      <Button
        size="sm"
        variant="outline"
        className="mt-1.5 w-full"
        onClick={startPick}
        disabled={countdown !== null}
      >
        {countdown !== null ? t("{n} 秒后拾取…", { n: countdown }) : t("拾取光标位置")}
      </Button>

      {err && (
        <Alert variant="destructive" className="mt-1.5">
          <Icon name="alert" size={14} />
          <div className="small">{err}</div>
        </Alert>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- 值

interface ValueBox {
  type?: string;
  value?: unknown;
}

// 同样是存中文、渲染时翻：模块顶层 t() 只会在加载时算一次
const VALUE_TYPES = [
  { value: "str", label: "文本" },
  { value: "int", label: "整数" },
  { value: "float", label: "小数" },
  { value: "bool", label: "布尔" },
  { value: "null", label: "空" },
];

function ValueEditor({
  label,
  value,
  flowVars,
  onChange,
}: {
  label: string;
  value: ValueBox | undefined;
  /** $ 变量补全候选（字符串值时用） */
  flowVars: string[];
  onChange: (v: ValueBox) => void;
}) {
  const v: ValueBox = value ?? { type: "str", value: "" };
  const type = v.type ?? "str";

  const setType = (nt: string) => {
    if (nt === "null") return onChange({ type: "null", value: null });
    if (nt === "int" || nt === "float")
      return onChange({ type: nt, value: Number(v.value) || 0 });
    if (nt === "bool") return onChange({ type: "bool", value: Boolean(v.value) });
    onChange({ type: "str", value: String(v.value ?? "") });
  };

  return (
    <div className="field">
      <span className="field-label">{label}</span>
      <div className="row" style={{ gap: 6 }}>
        <Select value={type} onValueChange={(v) => setType(v)}>
          <SelectTrigger className="w-[78px] shrink-0">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {VALUE_TYPES.map((o) => (
              <SelectItem key={o.value} value={o.value}>
                {t(o.label)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {type === "null" ? (
          <span className="faint small">{t("空值")}</span>
        ) : type === "bool" ? (
          <Select
            value={String(Boolean(v.value))}
            onValueChange={(v) => onChange({ type: "bool", value: v === "true" })}
          >
            <SelectTrigger className="min-w-0 flex-1">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="true">true</SelectItem>
              <SelectItem value="false">false</SelectItem>
            </SelectContent>
          </Select>
        ) : type === "str" ? (
          // 字符串值是 $变量 引用的主战场，接上补全；数字输入用原生 type=number
          <VarInput
            value={String(v.value ?? "")}
            flowVars={flowVars}
            onChange={(s) => onChange({ type, value: s })}
          />
        ) : (
          <Input
            className="flex-1"
            type="number"
            value={String(v.value ?? "")}
            onChange={(e) =>
              onChange({
                type,
                value: type === "int" ? parseInt(e.target.value || "0", 10) : parseFloat(e.target.value || "0"),
              })
            }
          />
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- 工具

function stabilityOf(kind: string): number {
  switch (kind) {
    case "identifier":
      return 0.95;
    case "role_and_title":
      return 0.8;
    case "structural_path":
      return 0.45;
    case "geometry":
      return 0.4;
    default:
      return 0.5;
  }
}

function describeCandidate(c: SelectorCandidate | undefined): string {
  if (!c) return "—";
  const parts: string[] = [];
  if (c.identifier) parts.push(`#${c.identifier}`);
  if (c.role) parts.push(c.role);
  if (c.title) parts.push(`"${c.title}"`);
  if (c.path?.length) parts.push(`path(${c.path.length})`);
  return parts.join("  ") || "—";
}


// ---------------------------------------------------------------- 应用选择器

/**
 * 从「已安装的 App」里搜一个。
 *
 * 只存 bundle id —— 它是唯一且稳定的；应用名会被系统语言影响，路径会被用户搬走。
 * 列表来自后端扫描（进程内缓存），点「重新扫描」才会重读磁盘。
 */
function AppPicker({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [apps, setApps] = useState<InstalledApp[]>([]);
  const [q, setQ] = useState("");
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);

  const load = (refresh: boolean) => {
    setLoading(true);
    api
      .listInstalledApps(refresh)
      .then(setApps)
      .catch(() => setApps([]))
      .finally(() => setLoading(false));
  };

  useEffect(() => {
    load(false);
  }, []);

  const current = apps.find((a) => a.bundle_id === value);
  const keyword = q.trim().toLowerCase();
  const hits = apps
    .filter(
      (a) =>
        !keyword ||
        a.name.toLowerCase().includes(keyword) ||
        a.bundle_id.toLowerCase().includes(keyword)
    )
    .slice(0, 60);

  return (
    /* 这一层用 shadcn Popover + Command：
       以前是把列表直接插在输入框下面（.app-picker-pop），面板里会突然多出一坨内容，
       往回看也得靠点别处把它收掉。换成浮层后，选完就消失，
       列表还能吃键盘上下键——几十个应用靠鼠标点太慢了。 */
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="outline"
          className="h-[30px] w-full justify-start gap-1.5 rounded-[10px] border-transparent bg-[var(--panel-3)] px-[9px] font-normal hover:bg-[var(--panel-2)]"
        >
          <span className="app-picker-name">
            {value ? current?.name ?? value : t("选择应用…")}
          </span>
          {value && <span className="app-picker-bid mono">{value}</span>}
          <span className="app-picker-caret">{open ? "▴" : "▾"}</span>
        </Button>
      </PopoverTrigger>

      <PopoverContent align="start" className="w-[360px] p-2">
        <div className="flex items-center gap-1.5">
          <Input
            autoFocus
            placeholder={t("搜索 {n} 个应用…", { n: apps.length })}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            className="flex-1"
          />
          <Button
            size="sm"
            variant="outline"
            disabled={loading}
            onClick={() => load(true)}
            title={t("重新扫描本机已安装的 App")}
          >
            {loading ? t("扫描中") : t("重扫")}
          </Button>
        </div>

        {/* 过滤逻辑仍在组件里（关键词 → hits → 最多 60 条），
            所以 cmdk 自己的筛选要关掉，否则会被过滤两遍。 */}
        <Command shouldFilter={false} className="mt-1.5">
          <CommandList className="max-h-[190px]">
            {hits.length === 0 ? (
              <div className="empty" style={{ padding: "14px 8px" }}>
                {apps.length === 0 ? t("没有扫到应用") : t("没有匹配项")}
              </div>
            ) : (
              <CommandGroup>
                {hits.map((a) => (
                  <CommandItem
                    key={a.bundle_id}
                    value={a.bundle_id}
                    onSelect={() => {
                      onChange(a.bundle_id);
                      setOpen(false);
                      setQ("");
                    }}
                    title={a.path}
                    className="flex items-baseline gap-2 rounded-[8px] px-2 py-1.5"
                  >
                    <span className="app-picker-item-name">{a.name}</span>
                    <span className="app-picker-item-bid mono ml-auto">
                      {a.bundle_id}
                    </span>
                  </CommandItem>
                ))}
              </CommandGroup>
            )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

// ---------------------------------------------------------------- Android 设备

/**
 * Android 设备选择：输入框保留手填（序列号可以用 $变量），旁边的浮层列出
 * `adb devices` 当前连着的机器，省得为了抄序列号去开终端。
 */
function AndroidDevicePicker({
  value,
  onChange,
}: {
  value: string;
  onChange: (v: string) => void;
}) {
  const [devices, setDevices] = useState<AndroidDevice[]>([]);
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");

  const load = () => {
    setLoading(true);
    setError("");
    api
      .androidDevices()
      .then(setDevices)
      .catch((e) => {
        setDevices([]);
        setError(errText(e));
      })
      .finally(() => setLoading(false));
  };

  return (
    <div className="flex items-center gap-1.5">
      <Input
        value={value}
        onChange={(e) => onChange(e.target.value)}
        placeholder={t("例如 R58M123456A，支持 $变量")}
        className="flex-1"
      />
      <Popover
        open={open}
        onOpenChange={(v) => {
          setOpen(v);
          if (v) load();
        }}
      >
        <PopoverTrigger asChild>
          <Button size="sm" variant="outline" className="shrink-0">
            {t("选择设备")}
          </Button>
        </PopoverTrigger>
        <PopoverContent align="end" className="w-[320px] p-2">
          <div className="flex items-center justify-between gap-2">
            <span className="small">{t("adb devices 检测到的设备")}</span>
            <Button size="sm" variant="outline" disabled={loading} onClick={load}>
              {loading ? t("扫描中") : t("刷新")}
            </Button>
          </div>
          {error && (
            <div className="field-hint" style={{ padding: "6px 4px" }}>
              {error}
            </div>
          )}
          <Command shouldFilter={false} className="mt-1.5">
            <CommandList className="max-h-[190px]">
              {devices.length === 0 ? (
                <div className="empty" style={{ padding: "14px 8px" }}>
                  {loading ? t("正在检测…") : t("没有检测到设备")}
                </div>
              ) : (
                <CommandGroup>
                  {devices.map((d) => (
                    <CommandItem
                      key={d.serial}
                      value={d.serial}
                      onSelect={() => {
                        onChange(d.serial);
                        setOpen(false);
                      }}
                      className="flex items-baseline gap-2 rounded-[8px] px-2 py-1.5"
                    >
                      <span>{d.model ?? d.serial}</span>
                      <span className="mono small ml-auto">{d.serial}</span>
                      {d.state !== "device" && (
                        <Badge variant="outline">{d.state}</Badge>
                      )}
                    </CommandItem>
                  ))}
                </CommandGroup>
              )}
            </CommandList>
          </Command>
        </PopoverContent>
      </Popover>
    </div>
  );
}

// ---------------------------------------------------------------- 插件选择

/**
 * 已安装插件列表。缓存到模块作用域：
 * 同一个面板里「插件」「工具」两个字段都要用同一份数据，
 * 每次切节点重新问一遍后端纯属浪费（后端要读文件 + 遍历探测缓存）。
 */
let mcpCache: McpOption[] | null = null;

function useMcpOptions() {
  const [opts, setOpts] = useState<McpOption[]>(mcpCache ?? []);
  const [tick, setTick] = useState(0);

  useEffect(() => {
    let alive = true;
    const pull = () => {
      api
        .mcpOptions()
        .then((o) => {
          mcpCache = o;
          if (alive) setOpts(o);
        })
        .catch(() => {
          if (alive) setOpts([]);
        });
    };
    // 插件市场装/删/探测后广播：缓存必须失效，
    // 否则属性面板还把刚装的插件当成"不存在"。
    const invalidate = () => {
      mcpCache = null;
      pull();
    };
    window.addEventListener("macrpa:mcp-changed", invalidate);
    if (!mcpCache) pull();
    return () => {
      alive = false;
      window.removeEventListener("macrpa:mcp-changed", invalidate);
    };
  }, [tick]);

  const refresh = () => {
    mcpCache = null;
    setTick((t) => t + 1);
  };
  return { opts, refresh };
}

function McpToolPicker({
  server,
  value,
  onChange,
}: {
  server: string;
  value: string;
  onChange: (server: string, tool: string) => void;
}) {
  const { opts, refresh } = useMcpOptions();

  // 工具 = 「服务 · 工具」，一个下拉列出所有已安装插件的工具。
  // 不再单独选插件：左侧面板本来就是按工具列出来的，
  // 节点上再让用户选一次"这是哪个插件"，等于把同一件事问两遍。
  const items = opts.flatMap((o) => {
    const probed = o.tools;
    if (probed.length > 0) {
      return probed.map((x) => ({ server: o.id, name: x.name, readOnly: x.read_only }));
    }
    // 没探测过：用文档示例列出工具名，至少能选对
    return (MCP_PRESETS[o.id] ?? []).map((p) => ({
      server: o.id,
      name: p.name,
      readOnly: false,
    }));
  });

  if (opts.length === 0) {
    return (
      <Alert className="grid-cols-[auto_1fr] gap-x-2 border-brand-line bg-brand-soft text-brand-ink">
        <span>◈</span>
        <div className="small">{t("还没有启用中的插件。先到「插件市场」装一个。")}</div>
      </Alert>
    );
  }

  const current = server && value ? `${server}::${value}` : "";
  const known = items.some((x) => x.server === server && x.name === value);

  return (
    <div className="row" style={{ gap: 6 }}>
      <Select
        value={current === "" ? NONE : current}
        onValueChange={(v) => {
          if (v === NONE) {
            onChange("", "");
            return;
          }
          const [s, ...rest] = v.split("::");
          onChange(s, rest.join("::"));
        }}
      >
        <SelectTrigger className="min-w-0 flex-1">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={NONE}>{t("选择工具…")}</SelectItem>
          {current && !known && (
            <SelectItem value={current}>
              {server} · {value}
              {t("（已不存在）")}
            </SelectItem>
          )}
          {items.map((x) => (
            <SelectItem key={`${x.server}::${x.name}`} value={`${x.server}::${x.name}`}>
              {x.server} · {x.name}
              {x.readOnly ? t("（只读）") : ""}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <Button size="icon-sm" variant="ghost" onClick={refresh} title={t("重新读取")}>
        <Icon name="refresh" size={12} />
      </Button>
    </div>
  );
}

// ---------------------------------------------------------------- 插件参数表单

/** JSON Schema 里我们认识的字段。认不出的（union / $ref / oneOf）落到原始 JSON。 */
interface SchemaProp {
  type?: string | string[];
  title?: string;
  description?: string;
  enum?: Array<string | number>;
  default?: unknown;
  /** 数组元素的类型：字符串数组给可编辑列表，其它类型回落到原始 JSON */
  items?: { type?: string | string[] };
  /**
   * 文档示例值。只在「没探测到工具、靠 MCP_PRESETS 反推表单」时用得上：
   * 当占位提示，不写进 args —— 示例值是给人看的，直接当参数值会让
   * 用户以为已经填好了。
   */
  example?: unknown;
}

function schemaProps(schema: unknown): Record<string, SchemaProp> {
  const s = schema as { properties?: Record<string, SchemaProp> } | null;
  return s && typeof s === "object" && s.properties ? s.properties : {};
}

function schemaRequired(schema: unknown): string[] {
  const s = schema as { required?: unknown } | null;
  return Array.isArray(s?.required) ? s.required.filter((x): x is string => typeof x === "string") : [];
}

/**
 * 服务端没写 inputSchema 时（探测回来是 `{}`），用文档示例反推一份"够用的 Schema"。
 *
 * 这是用户看到「参数只有一个 {}」的直接原因：没有 properties 就渲染不出表单，
 * 于是只剩一个空 JSON 框。示例值的类型是已知的，反推出来的表单一模一样能用。
 */
function schemaFromExample(args: Record<string, unknown> | undefined): Record<string, SchemaProp> {
  if (!args) return {};
  const out: Record<string, SchemaProp> = {};
  for (const [k, v] of Object.entries(args)) {
    if (Array.isArray(v)) {
      const first = v[0];
      out[k] = {
        type: "array",
        items: { type: typeof first === "number" ? "number" : typeof first === "boolean" ? "boolean" : "string" },
      };
    } else if (typeof v === "number") out[k] = { type: "number", example: v };
    else if (typeof v === "boolean") out[k] = { type: "boolean", example: v };
    else if (v && typeof v === "object") out[k] = { type: "object" };
    else out[k] = { type: "string", example: v };
  }
  return out;
}

/**
 * 节点级提示按「。」切句翻译。
 *
 * 和官网节点总表的切句规则**必须一致**——
 * 逐句查 `EN_NODES`。整段存成一条键的话，两边都会退化成显示中文原文。
 */
function tNote(note: string): string {
  const parts = note
    .split("。")
    .map((x) => x.trim())
    .filter(Boolean)
    .map((x) => t(`${x}。`));
  // 中文句号自带间隔，英文 `bot.The URL` 会糊在一起
  return parts.join(getLang() === "en" ? " " : "");
}

/**
 * 输入框占位提示：优先 Schema 默认值，其次文档示例。
 *
 * 只做提示、不写进 args —— 否则用户以为参数已经填好了。
 */
function placeholderOf(p: SchemaProp): string {
  const v = p.default !== undefined ? p.default : p.example;
  return v === undefined || v === null ? "" : String(v);
}

/**
 * 群机器人通道下拉。
 *
 * 选项是用户自己配的，所以每次挂载都问一次后端——不做缓存：设置页刚加的
 * 通道，切回画布就该能选到。本地读一个 JSON，开销可以忽略。
 */
function ChannelSelect({
  value,
  onChange,
}: {
  value: string;
  onChange: (v: string | null) => void;
}) {
  const [list, setList] = useState<WebhookView[] | null>(null);

  useEffect(() => {
    let alive = true;
    api
      .webhooksView()
      .then((v) => alive && setList(v))
      .catch(() => alive && setList([]));
    return () => {
      alive = false;
    };
  }, []);

  if (list === null) {
    return (
      <Select value={NONE} disabled>
        <SelectTrigger className="w-full" disabled>
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value={NONE}>{t("读取中…")}</SelectItem>
        </SelectContent>
      </Select>
    );
  }

  if (list.length === 0) {
    return (
      <Alert variant="warning" className="grid-cols-[auto_1fr] gap-x-2">
        <span>◈</span>
        <div className="small">
          {t("还没配 Webhook 通道。到「设置 → 通知」加一个，这里才有可选项。")}
        </div>
      </Alert>
    );
  }

  // 只有一个通道时留空就是它——让用户少点一次
  const blankLabel =
    list.length === 1
      ? t("默认：{name}", { name: list[0].name })
      : t("未指定（请选一个）");

  return (
    <Select
      value={value === "" ? NONE : value}
      onValueChange={(v) => onChange(v === NONE ? null : v)}
    >
      <SelectTrigger className="w-full">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value={NONE}>{blankLabel}</SelectItem>
        {list.map((c) => (
          <SelectItem key={c.id} value={c.id}>
            {c.name} · {c.kind_label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

/** 空串 = 不传这个参数（可选参数传空串经常会让服务端校验失败） */
function withArg(obj: Record<string, unknown>, key: string, value: unknown): Record<string, unknown> {
  const next = { ...obj };
  if (value === "" || value === undefined) delete next[key];
  else next[key] = value;
  return next;
}

/**
 * 常见参数的中文提示。
 *
 * Schema 里的 description 是服务端写的英文，直接摊给用户等于没解释；
 * 这几个参数几乎每个搜索类插件都有，值得单独说清楚"留空是什么意思"。
 */
const PARAM_TIP: Record<string, string> = {
  include_domains: "只在这些站点里搜（可填多个域名）；留空 = 全网搜索",
  exclude_domains: "排除这些站点；留空 = 不排除",
  query: "要搜/要问的内容，支持 $变量",
  urls: "要处理的网址，一行一个",
  search_depth: "搜索深度：basic 更快，advanced 更全",
  max_results: "返回条数",
  topic: "搜索类别，一般用 general",
};

/** 字符串数组编辑器：加/删一行，避免用户手写 JSON 时多一个逗号就报错 */
function StringListField({
  value,
  placeholder,
  pick,
  onChange,
}: {
  value: unknown;
  placeholder: string;
  /** 这是一串文件路径：多给一个「添加文件…」，一次选多个 */
  pick?: boolean;
  onChange: (v: string[] | "") => void;
}) {
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const list = Array.isArray(value) ? value.map((x) => String(x)) : [];
  const commit = (next: string[]) => {
    const cleaned = next.map((x) => x.trim()).filter(Boolean);
    onChange(cleaned.length ? cleaned : "");
  };

  const addFiles = async () => {
    setBusy(true);
    setErr(null);
    try {
      const got = await api.pickSharePaths("files");
      if (got.length) commit([...list, ...got]);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="stack" style={{ gap: 4 }}>
      {list.map((item, i) => (
        <div className="row" style={{ gap: 6 }} key={i}>
          <Input
            className="min-w-0 flex-1 font-mono text-[12px]"
            value={item}
            placeholder={placeholder}
            onChange={(e) => {
              const next = [...list];
              next[i] = e.target.value;
              onChange(next);
            }}
          />
          <Button
            size="icon-sm"
            variant="ghost"
            title={t("删掉这一项")}
            onClick={() => commit(list.filter((_, n) => n !== i))}
          >
            <Icon name="x" size={12} />
          </Button>
        </div>
      ))}
      <div className="row" style={{ gap: 6 }}>
        <Button size="sm" variant="outline" onClick={() => onChange([...list, ""])}>
          <Icon name="plus" size={12} />
          {t("添加一项")}
        </Button>
        {pick && (
          <Button size="sm" variant="outline" onClick={addFiles} disabled={busy}>
            <Icon name="file" size={11} />
            {busy ? t("选择中…") : t("添加文件…")}
          </Button>
        )}
        {list.length === 0 && <span className="faint tiny">{placeholder}</span>}
      </div>
      {err && <span className="field-hint text-destructive">{err}</span>}
    </div>
  );
}

// ---------------------------------------------------------------- 路径参数选择

/**
 * 插件参数里的「本地路径」判断。
 *
 * 工具的 `inputSchema` 只会说 `type: "string"`，看不出这个字段要的是路径还是
 * 一句普通文本。所以按参数名认——认错最坏结果只是多一个按钮，用户不点就行；
 * 认不出来代价更大：用户得手敲绝对路径，还得自己记住 `~` 能不能用。
 */
const PATH_NAMES = new Set([
  "path",
  "paths",
  "file",
  "files",
  "filename",
  "dir",
  "dirs",
  "directory",
  "folder",
  "input",
  "inputs",
  "output",
  "src",
  "dst",
  "dest",
  "destination",
  "save_to",
  // `source` 是文件移动/转换类工具的来源路径。
  "source",
]);

/** 描述里明确提到本地文件/路径：参数名认不出来时靠它补上选择按钮。 */
const PATH_DESC_HINT =
  /(本地(文件|路径)|文件路径|文件地址|local (file|path)|file path|path to (the )?(file|pdf|document))/i;

/** 同时接受网址的参数（如 markitdown 的 `uri`）不显示文件选择按钮。 */
const URL_HINT = /(url|http|网址|uri)/i;

function isPathParam(name: string, description?: string): boolean {
  const n = name.toLowerCase();
  if (PATH_NAMES.has(n)) return true;
  if (/(^|_)(path|paths|file|files|dir|folder|filename)$/.test(n)) return true;
  if (!description || URL_HINT.test(description)) return false;
  // 认错最坏只是多一个按钮；漏掉的代价是用户得手敲绝对路径。
  return PATH_DESC_HINT.test(description);
}

/** 明确是「要写出的文件」的参数：给「另存为…」就够，不用再给「选择文件」 */
function isOutputParam(name: string): boolean {
  const n = name.toLowerCase();
  if (n === "output" || n === "out" || n === "dst" || n === "dest") return true;
  if (n === "destination" || n === "save_to" || n === "target") return true;
  return /(^|_)(out|output|dest|destination|save_to|target)$/.test(n);
}

/** 要的是目录而不是文件（output_dir / folder / directory …） */
function isDirParam(name: string): boolean {
  const n = name.toLowerCase();
  if (n === "dir" || n === "dirs" || n === "directory" || n === "folder") return true;
  return /(^|_)(dir|dirs|directory|folder)$/.test(n);
}

/**
 * 路径输入：文本框 + 一个或两个对话框按钮。
 *
 * 为什么不按参数名猜"读"还是"写"：`path` 在 `excel_read` 里是读、在
 * `excel_write` 里是写，同一个名字两种含义。与其猜错，不如给写操作类工具
 * 两个按钮（选已有文件 / 另存为新文件），用户点哪个都不会错。
 */
function PathVarInput({
  value,
  placeholder,
  flowVars,
  output,
  dir,
  readOnly,
  onChange,
}: {
  value: string;
  placeholder?: string;
  flowVars: string[];
  /** 参数名明确是输出（output / save_to …） */
  output: boolean;
  /** 参数名明确是目录（output_dir / folder …）：只给「选择目录」 */
  dir: boolean;
  /** 工具声明为只读：只给「选择文件」 */
  readOnly: boolean;
  onChange: (v: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const pickFolder = async () => {
    setBusy(true);
    setErr(null);
    try {
      const got = await api.pickSharePaths("folder");
      if (got.length) onChange(got[0]);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const pickOpen = async () => {
    setBusy(true);
    setErr(null);
    try {
      const got = await api.pickSharePaths("files");
      if (got.length) onChange(got[0]);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const pickSave = async () => {
    setBusy(true);
    setErr(null);
    try {
      const got = await api.pickSavePath(
        t("选择保存位置"),
        saveDefaultName(value, undefined, placeholder),
      );
      if (got) onChange(got);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <div className="path-save-row">
        <VarInput
          value={value}
          placeholder={placeholder}
          flowVars={flowVars}
          onChange={onChange}
        />
        {dir ? (
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="shrink-0"
            onClick={pickFolder}
            disabled={busy}
            title={t("选一个文件夹")}
          >
            <Icon name="folder" size={11} />
            {busy ? t("选择中…") : t("选择目录…")}
          </Button>
        ) : output ? (
          <Button
            type="button"
            size="sm"
            variant="outline"
            className="shrink-0"
            onClick={pickSave}
            disabled={busy}
            title={t("选一个还不存在的文件名（会新建）")}
          >
            <Icon name="save" size={11} />
            {busy ? t("选择中…") : t("另存为…")}
          </Button>
        ) : (
          <>
            <Button
              type="button"
              size="sm"
              variant="outline"
              className="shrink-0"
              onClick={pickOpen}
              disabled={busy}
              title={t("选一个已有的文件")}
            >
              <Icon name="file" size={11} />
              {busy ? t("选择中…") : t("选择文件…")}
            </Button>
            {/* 属性面板只有 300 出头，两个带文字的按钮会把输入框挤成一条缝。
                「另存为」用图标 + 悬浮提示，认不出来还有 tooltip 兜着。 */}
            {!readOnly && (
              <Button
                type="button"
                size="icon-sm"
                variant="outline"
                className="shrink-0"
                onClick={pickSave}
                disabled={busy}
                title={t("另存为新文件（会新建）")}
              >
                <Icon name="save" size={11} />
              </Button>
            )}
          </>
        )}
      </div>
      {err && <span className="field-hint text-destructive">{err}</span>}
    </>
  );
}

/**
 * 插件调用的参数表单：按工具声明的 `inputSchema.properties` 逐项生成。
 *
 * 数据仍存在节点的 `args` 字符串里——引擎与流程格式都没变，只是界面从
 * "自己敲 JSON" 变成 "填表"。表单认不出的类型（数组 / 嵌套对象 / union）
 * 不硬塞一个半吊子输入框，直接提示去「原始 JSON」里填。
 */
function McpArgsField({
  node,
  flowVars,
  onChange,
}: {
  node: FlowNode;
  flowVars: string[];
  onChange: (patch: Record<string, unknown>) => void;
}) {
  const { opts } = useMcpOptions();
  const [showRaw, setShowRaw] = useState(false);

  const server = String(node.server ?? "").trim();
  const toolName = String(node.tool ?? "").trim();
  const raw = typeof node.args === "string" ? node.args : "";

  const parsed = useMemo(() => {
    const s = raw.trim();
    if (!s) return { obj: {} as Record<string, unknown>, error: null as string | null };
    try {
      const v = JSON.parse(s);
      if (!v || typeof v !== "object" || Array.isArray(v)) {
        return { obj: {}, error: t("参数必须是 JSON 对象，例如 {\"path\": \"$dir/a.txt\"}") };
      }
      return { obj: v as Record<string, unknown>, error: null };
    } catch (e) {
      return { obj: {}, error: t("参数不是合法 JSON：{msg}", { msg: String(e).replace(/^.*?:\s*/, "") }) };
    }
  }, [raw]);

  const tool = opts.find((o) => o.id === server)?.tools.find((x) => x.name === toolName);
  // 没探测到的工具：文档里给过参数名的，至少能把"该填哪些字段"告诉用户
  const preset = MCP_PRESETS[server]?.find((p) => p.name === toolName);
  // 探测到工具但 Schema 是空对象时，用文档示例反推表单；否则用户只剩一个 `{}`
  const probed = schemaProps(tool?.schema);
  const props = Object.keys(probed).length ? probed : schemaFromExample(preset?.args);
  const required = Object.keys(probed).length ? schemaRequired(tool?.schema) : [];
  const names = Object.keys(props);

  const write = (obj: Record<string, unknown>) => {
    onChange({ args: Object.keys(obj).length ? JSON.stringify(obj, null, 2) : "{}" });
  };

  /**
   * 选好工具后把「必填 + 服务端给了默认值」的参数铺进 args。
   *
   * 之前换工具只会留下一个 `{}`，用户不知道能填什么；现在打开就是一份
   * 能跑的 JSON，改值即可。只在 args 为空时填一次，用户清空后不再覆盖。
   */
  const seededFor = useRef("");
  useEffect(() => {
    if (!server || !toolName) return;
    const key = `${server}::${toolName}`;
    if (seededFor.current === key) return;
    if (names.length === 0) return;
    const s = raw.trim();
    const isEmpty = !s || s === "{}";
    seededFor.current = key;
    if (!isEmpty) return;
    const seed: Record<string, unknown> = {};
    for (const n of names) {
      const p = props[n];
      const type = Array.isArray(p.type) ? p.type[0] : p.type;
      const hasDefault = p.default !== undefined && p.default !== "";
      if (!required.includes(n) && !hasDefault) continue;
      if (hasDefault) seed[n] = p.default;
      else if (Array.isArray(p.enum) && p.enum.length) seed[n] = p.enum[0];
      else if (type === "array") seed[n] = [];
      else if (type === "number" || type === "integer") seed[n] = 0;
      else if (type === "boolean") seed[n] = false;
      else seed[n] = "";
    }
    // 服务端 Schema 只说"这是字符串/数组"，给不出像样的值；
    // 文档示例能补的空位就补上（例如 include_domains 给个常见站点），
    // 否则用户看到一个空数组还是不知道要不要填。
    const presetArgs = MCP_PRESETS[server]?.find((p) => p.name === toolName)?.args;
    if (presetArgs) {
      for (const [k, v] of Object.entries(presetArgs)) {
        if (!(k in props)) continue;
        const cur = seed[k];
        const blank = cur === undefined || cur === "" || (Array.isArray(cur) && cur.length === 0);
        if (blank) seed[k] = v;
      }
    }
    if (Object.keys(seed).length) write(seed);
  }, [server, toolName, tool, raw, names, props, required]);
  const rawBox = (
    <label className="field">
      <span className="field-label">{t("参数（JSON 对象）")}</span>
      <Textarea
        className="font-mono text-[12px]"
        rows={4}
        placeholder={
          preset ? JSON.stringify(preset.args, null, 2) : '{"path": "$dir/报告.txt"}'
        }
        value={raw}
        onChange={(e) => onChange({ args: e.target.value })}
      />
      {parsed.error ? (
        <span className="field-hint text-destructive">
          {parsed.error}
        </span>
      ) : (
        <span className="field-hint">{t("支持 $变量；留空等于 {}")}</span>
      )}
    </label>
  );

  // 还没选插件 / 工具：连参数名都不知道，只能手填 JSON
  if (!server || !toolName) {
    return (
      <>
        <div className="small faint">
          {t("选好插件和工具后，这里会按工具的输入 Schema 生成参数表单。")}
        </div>
        {rawBox}
      </>
    );
  }

  if (parsed.error) return rawBox;

  // 没探测过（没点过「测试连接」）但文档里有示例参数：照样给表单，
  // 参数名和示例值都来自文档。手写 JSON 是最后手段，不该是默认路径。
  const unprobed = !tool;
  if (names.length === 0) {
    return (
      <>
        <div className="small faint">
          {t("这个工具还没有参数信息。到「插件市场」点一次「测试连接」，这里会按它的输入 Schema 生成表单。")}
        </div>
        {rawBox}
      </>
    );
  }

  return (
    <>
      {tool?.description && <div className="small faint">{tool.description}</div>}
      {unprobed && (
        <Alert className="grid-cols-[auto_1fr] gap-x-2 border-brand-line bg-brand-soft text-brand-ink">
          <span>◈</span>
          <div className="small">
            {t("参数名来自内置文档。点一次「测试连接」可以拿到插件自己声明的完整 Schema（含必填标记与默认值）。")}
          </div>
        </Alert>
      )}
      {tool?.read_only && (
        <Alert className="grid-cols-[auto_1fr] gap-x-2 border-brand-line bg-brand-soft text-brand-ink">
          <span>◈</span>
          <div className="small">{t("服务端声明这个工具只读；写操作审批仍按节点类型判断。")}</div>
        </Alert>
      )}

      {names.map((name) => {
        const p = props[name];
        const type = Array.isArray(p.type) ? p.type[0] : p.type;
        const label = p.title || name;
        const isRequired = required.includes(name);
        const value = parsed.obj[name];
        const labelNode = (
          <span className="field-label">
            {label}
            {isRequired ? " *" : ""}
            {/* 没有 title 时 label 就是参数名，再挂一个小字只会显示成「path * path」 */}
            {label !== name && (
              <span className="faint tiny" style={{ marginLeft: 4 }}>
                {name}
              </span>
            )}
          </span>
        );

        // 枚举：下拉（空选项 = 不传）
        if (Array.isArray(p.enum)) {
          const enumItems = toSelectItems([
            { value: "", label: isRequired ? t("— 必填 —") : t("— 不传 —") },
            ...p.enum.map((v) => ({ value: String(v), label: String(v) })),
          ]);
          const cur = value === undefined || value === null ? NONE : String(value);
          return (
            <label className="field" key={name}>
              {labelNode}
              <Select
                value={cur === "" ? NONE : cur}
                onValueChange={(v) => write(withArg(parsed.obj, name, v === NONE ? "" : v))}
              >
                <SelectTrigger className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {enumItems.map((o) => (
                    <SelectItem key={o.value} value={o.value}>
                      {o.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              {(PARAM_TIP[name] ?? p.description) && (
                <span className="field-hint">{PARAM_TIP[name] ?? p.description}</span>
              )}
            </label>
          );
        }

        if (type === "boolean") {
          return (
            <label className="field field-inline" key={name}>
              <Checkbox
                checked={value === true}
                onCheckedChange={(v) => write(withArg(parsed.obj, name, v === true))}
              />
              <span className="field-label" style={{ margin: 0 }}>
                {label}
                {isRequired ? " *" : ""}
              </span>
              {(PARAM_TIP[name] ?? p.description) && (
                <span className="field-hint">{PARAM_TIP[name] ?? p.description}</span>
              )}
            </label>
          );
        }

        if (type === "number" || type === "integer") {
          return (
            <label className="field" key={name}>
              {labelNode}
              <Input
                type="number"
                value={typeof value === "number" ? value : value === undefined ? "" : String(value)}
                onChange={(e) => {
                  const v = e.target.value;
                  write(withArg(parsed.obj, name, v === "" ? "" : Number(v)));
                }}
              />
              {(PARAM_TIP[name] ?? p.description) && (
                <span className="field-hint">{PARAM_TIP[name] ?? p.description}</span>
              )}
            </label>
          );
        }

        // 字符串数组：给可编辑列表（include_domains / urls / paths 都是这种），
        // 手写 JSON 时多一个逗号就整条流程报错，列表不会。
        if (type === "array") {
          const itemType = Array.isArray(p.items?.type) ? p.items?.type[0] : p.items?.type;
          if (itemType === undefined || itemType === "string") {
            return (
              <label className="field" key={name}>
                {labelNode}
                <StringListField
                  value={value}
                  // 有 Schema 示例就用它，别拿「例如 www.bing.com」糊弄 rows 这种参数
                  placeholder={placeholderOf(p) || t("例如 www.bing.com")}
                  pick={isPathParam(name, p.description)}
                  onChange={(v) => write(withArg(parsed.obj, name, v))}
                />
                {(PARAM_TIP[name] ?? p.description) && (
                  <span className="field-hint">{PARAM_TIP[name] ?? p.description}</span>
                )}
              </label>
            );
          }
        }

        // 其它数组 / 嵌套对象：不给半吊子输入框，让用户去原始 JSON 里写
        if (type === "array" || type === "object") {
          return (
            <div className="small faint" key={name}>
              {t("「{name}」是{type}，请在「原始 JSON」里填。", {
                name: label,
                type: type === "array" ? t("数组") : t("对象"),
              })}
            </div>
          );
        }

        // 路径类参数：给「选择文件…」，写操作再给一个「另存为…」
        if (isPathParam(name, p.description)) {
          return (
            <label className="field" key={name}>
              {labelNode}
              <PathVarInput
                value={value === undefined ? "" : String(value)}
                placeholder={placeholderOf(p)}
                flowVars={flowVars}
                output={isOutputParam(name)}
                dir={isDirParam(name)}
                readOnly={Boolean(tool?.read_only)}
                onChange={(v) => write(withArg(parsed.obj, name, v))}
              />
              {(PARAM_TIP[name] ?? p.description) && (
                <span className="field-hint">{PARAM_TIP[name] ?? p.description}</span>
              )}
            </label>
          );
        }

        return (
          <label className="field" key={name}>
            {labelNode}
            <VarInput
              value={value === undefined ? "" : String(value)}
              placeholder={placeholderOf(p)}
              flowVars={flowVars}
              onChange={(v) => write(withArg(parsed.obj, name, v))}
            />
            {(PARAM_TIP[name] ?? p.description) && (
              <span className="field-hint">{PARAM_TIP[name] ?? p.description}</span>
            )}
          </label>
        );
      })}

      <Button size="sm" variant="outline" onClick={() => setShowRaw((v) => !v)}>
        {showRaw ? t("收起原始 JSON") : t("高级：原始 JSON")}
      </Button>
      {showRaw && rawBox}
    </>
  );
}

// ---------------------------------------------------------------- 邮件账号选择

/**
 * 账号列表缓存到模块作用域：一个节点里只有「账号」一个字段用它，
 * 但切换节点、开关面板都会重新挂载组件，每次都问后端（要读文件）没必要。
 * 「刷新」按钮负责丢弃缓存。
 */
let mailCache: EmailAccountView[] | null = null;

function useEmailAccounts() {
  const [accounts, setAccounts] = useState<EmailAccountView[]>(mailCache ?? []);
  const [tick, setTick] = useState(0);

  useEffect(() => {
    if (mailCache) return;
    let alive = true;
    api
      .emailAccounts()
      .then((v) => {
        mailCache = v.accounts;
        if (alive) setAccounts(v.accounts);
      })
      .catch(() => {
        if (alive) setAccounts([]);
      });
    return () => {
      alive = false;
    };
  }, [tick]);

  const refresh = () => {
    mailCache = null;
    setTick((t) => t + 1);
  };
  return { accounts, refresh };
}

function EmailAccountPicker({
  value,
  onChange,
  needsImap,
}: {
  value: string;
  onChange: (v: string) => void;
  needsImap: boolean;
}) {
  const { accounts, refresh } = useEmailAccounts();

  if (accounts.length === 0) {
    return (
      <Alert className="grid-cols-[auto_1fr] gap-x-2 border-brand-line bg-brand-soft text-brand-ink">
        <span>✉</span>
        <div className="small">
          {t("还没有邮箱账号。到「设置 → 邮件账号」加一个（QQ / 163 要填授权码，不是登录密码）。")}
        </div>
      </Alert>
    );
  }

  // 选中的账号被删掉后补一个占位项，否则下拉会显示空白、看起来像没保存
  const missing = value && !accounts.some((a) => a.id === value);
  const current = accounts.find((a) => a.id === value);

  return (
    <>
      <div className="row" style={{ gap: 6 }}>
        <Select
          value={value === "" ? NONE : value}
          onValueChange={(v) => onChange(v === NONE ? "" : v)}
        >
          <SelectTrigger className="min-w-0 flex-1">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={NONE}>{t("默认账号（第一个）")}</SelectItem>
            {missing && (
              <SelectItem value={value}>
                {value}{t("（已删除）")}
              </SelectItem>
            )}
            {accounts.map((a) => (
              <SelectItem key={a.id} value={a.id}>
                {(a.name || a.email) + " · " + a.email}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Button size="icon-sm" variant="ghost" onClick={refresh} title={t("重新读取账号列表")}>
          <Icon name="refresh" size={12} />
        </Button>
      </div>
      {needsImap && current && !current.imap && (
        <span className="field-hint text-destructive">
          {t("这个账号只配了发信（SMTP），收信需要补 IMAP")}
        </span>
      )}
    </>
  );
}
