import { useCallback, useEffect, useRef, useState } from "react";
import { api, errText } from "../lib/api";
import { t, useI18n } from "../lib/i18n";
import { LINKS, hasLink } from "../lib/links";
import { NODE_LABELS } from "../lib/types";
import { riskSummary, scanImportJson } from "../lib/flowSafety";
import { askConfirm } from "../components/Confirm";
import type {
  AppInfo,
  DebugPaused,
  Flow,
  FlowSummary,
  PermissionStatus,
  RunOptions,
  RunProgress,
  RunReport,
  TemplateMeta,
  UrlAction,
  UrlParam,
} from "../lib/types";
import Icon from "../components/Icon";
import brandIcon from "../assets/brand-icon.png";
import Sheet from "../components/Sheet";
import { VarTable } from "../components/Vars";
import GlobalVarsDialog from "../components/GlobalVars";
import FlowCanvas from "./canvas/FlowCanvas";
import FlowHistory from "./FlowHistory";
import TemplateLibrary from "./TemplateLibrary";
import Dashboard from "./Dashboard";
import Recorder from "./Recorder";
import Schedules from "./Schedules";
import Marketplace from "./Marketplace";
import Inspector from "./Inspector";
import Settings from "./Settings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Card } from "@/components/ui/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

/**
 * 顶栏按钮的"已打开"态：品牌靛蓝浅底 + 靛蓝描边。
 *
 * 不做成实心主按钮——一屏里实心按钮只该有一个（真正要用户执行的那个动作），
 * 这里只是"这层现在是开着的"的状态提示，用浅底就够。
 */
const ACTIVE = "bg-brand-soft text-brand-ink border-brand-line hover:bg-brand-soft-2";

/** 顶栏按钮打开的那几层面板（App 也用它来驱动命令面板） */
export type PanelKey =
  | "dashboard"
  | "recorder"
  | "schedules"
  | "market"
  | "inspector"
  | "settings";

interface Props {
  perm: PermissionStatus | null;
  /** 深链指定的流程 id（来自 URL hash） */
  initialFlowId?: string | null;
  onOpened?: () => void;
  /** 当前打开的面板；null = 只看画布 */
  panel: PanelKey | null;
  onPanel: (p: PanelKey | null) => void;
  onRefreshPerm: () => void;
}

export default function Flows({
  perm,
  initialFlowId,
  onOpened,
  panel,
  onPanel,
  onRefreshPerm,
}: Props) {
  const { t } = useI18n();
  const [list, setList] = useState<FlowSummary[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [flow, setFlow] = useState<Flow | null>(null);
  const [apps, setApps] = useState<AppInfo[]>([]);
  const [report, setReport] = useState<RunReport | null>(null);
  const [running, setRunning] = useState(false);
  /** 断点暂停中的状态。运行期间轮询后端，非调试时为 null。 */
  const [paused, setPaused] = useState<DebugPaused | null>(null);
  /** 当前跑到哪个节点。运行期间轮询后端，画布据此高亮。 */
  const [progress, setProgress] = useState<RunProgress | null>(null);
  // 已发出中止请求：按钮变成"中止中…"，直到引擎在节点边界退出、run_flow 返回。
  // 单独一个状态而不是复用 running：用户点了停止却看不到反馈，会连点好几次。
  const [stopping, setStopping] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  // 正向反馈（导出到哪、导入了哪条）：和 err 分开，避免绿色提示被红色样式渲染
  const [notice, setNotice] = useState<string | null>(null);
  const [histOpen, setHistOpen] = useState(false);
  // 模板库改为弹窗：列表不再常驻占一列，画布永远满宽
  const [libOpen, setLibOpen] = useState(false);
  // 官方模板（后端内置，进程内不变，打开弹窗前拉一次）
  const [templates, setTemplates] = useState<TemplateMeta[]>([]);
  // 全局环境变量：跨流程共享的初始 $变量，值存本机、不进流程文件
  const [gvOpen, setGvOpen] = useState(false);
  // 恢复快照后要让画布整个重建（内部 state 里还留着旧节点），
  // 而 flow.id 没变，所以用计数器当 key 的一部分。
  const [rev, setRev] = useState(0);
  /**
   * 当前"应该显示"的流程 id 的**最新值**。
   *
   * 异步回调里不能读闭包捕获的 `selected`：它可能是几帧之前的，
   * 而新建流程恰好会让两个异步回调交叉（见下面的 `openFlow`）。
   */
  const selectedRef = useRef<string | null>(null);
  /**
   * 读流程内容的请求序号：只有最新一次的结果能写进 `flow`。
   *
   * 触发"读某条流程"的地方不止一处（选中变化、刷新列表后重读当前、
   * 新建后打开新流程），它们的返回顺序不保证与发出顺序一致。
   * 没有这个序号时，早发出、晚返回的那次会把后发出的结果覆盖掉——
   * 表现就是"新建了流程，画布还停在上一条"。
   */
  const openSeq = useRef(0);
  /** 显式打开的计数器：让"再点一次当前这条"也能重新读一遍内容 */
  const [openTick, setOpenTick] = useState(0);

  const loadList = useCallback(async () => {
    try {
      const l = await api.listFlows();
      setList(l);
      setErr(null);
      return l;
    } catch (e) {
      setErr(errText(e));
      return [];
    }
  }, []);

  /**
   * 读某条流程的内容并挂到画布上。**只有最新一次调用的结果算数**。
   *
   * 包一层序号而不是直接 `api.getFlow(...).then(setFlow)`：见 `openSeq` 的注释。
   */
  const loadFlowContent = useCallback(async (id: string | null) => {
    const seq = ++openSeq.current;
    if (!id) {
      setFlow(null);
      return;
    }
    try {
      const f = await api.getFlow(id);
      if (seq !== openSeq.current) return; // 已经有更新的请求在路上
      setFlow(f);
      setReport(null);
      setHistOpen(false);
    } catch (e) {
      if (seq === openSeq.current) setErr(errText(e));
    }
  }, []);

  /**
   * 打开某条流程（树里点、菜单里「打开」、新建后自动跳、AI 建完跳过来都走这里）。
   *
   * 除了改 `selected`，还要 `openTick + 1` 强制重读内容：点的如果就是
   * **当前这条**，`setSelected` 传同一个值不会触发任何 effect，
   * 于是"点了没反应"会变成永久状态（新建流程后正是这种局面——
   * 新流程其实已被选中，但画布因为上面的竞态还挂着上一条）。
   */
  const openFlow = useCallback((id: string) => {
    selectedRef.current = id;
    setSelected(id);
    setOpenTick((n) => n + 1);
  }, []);

  // 首次加载：没有指定流程就选第一条
  useEffect(() => {
    loadList().then((l) => {
      if (!l.length) return;
      if (!selected) openFlow(l[0].id);
    });
    // 顶栏「模板库」后面的数字是官方模板数，不是流程数：
    // 等点开弹窗才拉，用户会先看到 0 或者别的数，干脆挂载时拉一次（9 条，代价可忽略）
    api.listTemplates().then(setTemplates).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /**
   * 深链 / 外部要求打开某条流程。
   *
   * 依赖数组必须盯着 `initialFlowId`：画布不再随页签卸载重建，
   * 「AI 小助手让我打开它刚建的那条」只能靠这个 effect 生效。
   */
  useEffect(() => {
    if (!initialFlowId) return;
    loadList().then((l) => {
      if (!l.some((x) => x.id === initialFlowId)) return;
      openFlow(initialFlowId);
      onOpened?.();
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [initialFlowId]);

  useEffect(() => {
    api.listApps().then(setApps).catch(() => setApps([]));
  }, []);

  // 正向提示自动消失（8 秒够读完一条路径）；错误提示保留到用户处理
  useEffect(() => {
    if (!notice) return;
    const t = window.setTimeout(() => setNotice(null), 8000);
    return () => window.clearTimeout(t);
  }, [notice]);

  // 选中变了、或有人显式"打开"（含重复打开同一条）就重读内容
  useEffect(() => {
    selectedRef.current = selected;
    void loadFlowContent(selected);
  }, [selected, openTick, loadFlowContent]);

  const saveFlow = async (f: Flow) => {
    await api.saveFlow(f);
    setFlow(f);
    await loadList();
  };

  // startFrom / dryRun / 断点 / 单步都在 opts 里：位置参数已经太多，
  // 调用点出现 `undefined, undefined, true` 时没人看得懂
  const runFlow = async (f: Flow, opts?: RunOptions) => {
    // 声明了入参且调用方没显式给值（URL / webhook 路径会给）：
    // 先弹窗收一遍——required 的留空就在这里拦下，不浪费一次注定失败的运行。
    const declared = f.variables ?? [];
    if (declared.length > 0 && opts?.params === undefined) {
      setParamValues(
        Object.fromEntries(
          declared.map((v) => [
            v.name,
            typeof v.value === "string" ? v.value : v.value == null ? "" : JSON.stringify(v.value),
          ])
        )
      );
      setParamRun({ f, opts });
      return;
    }
    await doRunFlow(f, opts);
  };

  /** 真正发起运行（入参弹窗确认后 / 无入参时的直达路径） */
  const doRunFlow = async (f: Flow, opts?: RunOptions) => {
    setRunning(true);
    setStopping(false);
    setPaused(null);
    setProgress(null);
    setErr(null);
    try {
      await api.saveFlow(f);
      setFlow(f);
      const r = await api.runFlow(f.id, opts);
      setReport(r);
      await loadList();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setRunning(false);
      setStopping(false);
      setPaused(null);
      setProgress(null);
    }
  };

  /** 待填入参的运行请求。null = 弹窗关着 */
  const [paramRun, setParamRun] = useState<{ f: Flow; opts?: RunOptions } | null>(null);
  const [paramValues, setParamValues] = useState<Record<string, string>>({});

  const confirmParams = async () => {
    if (!paramRun) return;
    const missing = (paramRun.f.variables ?? []).filter(
      (v) => v.required && !(paramValues[v.name] ?? "").trim()
    );
    if (missing.length > 0) {
      setErr(
        t("必填的入参没填：{names}", {
          names: missing.map((v) => v.description?.trim() || v.name).join("、"),
        })
      );
      return;
    }
    const opts = { ...paramRun.opts, params: { ...paramValues } };
    setParamRun(null);
    await doRunFlow(paramRun.f, opts);
  };

  /**
   * macrpa:// 深链动作（App 层从后端取走后用 DOM 事件转发过来）。
   *
   * - `open`：选中即打开画布；顺手收起挡在画布前面的面板。
   * - `run`：拉一份完整流程再走 `runFlow`——复用现成的保存/进度/历史链路，
   *   和手动点「运行」完全同一条路。流程列表可能还没拉到，先补一次再找。
   *
   * `runFlow` 每次渲染都是新函数，监听器只注册一次，所以经 ref 转发。
   */
  const runFlowRef = useRef(runFlow);
  runFlowRef.current = runFlow;
  const runFlowById = useCallback(async (id: string, params?: UrlParam[]) => {
    try {
      const f = await api.getFlow(id);
      setSelected(id);
      onPanel(null);
      // 链接带来的参数是"显式给值"：直接跑；必填还缺的会弹窗补
      const opts: RunOptions | undefined = params
        ? { params: Object.fromEntries(params.map((p) => [p.name, p.value])) }
        : undefined;
      await runFlowRef.current(f, opts);
    } catch (e) {
      setErr(errText(e));
    }
  }, [onPanel]);
  useEffect(() => {
    const onUrl = (e: Event) => {
      const detail = (e as CustomEvent<UrlAction>).detail;
      if (!detail?.flow_id) return;
      if (detail.action === "open") {
        setSelected(detail.flow_id);
        onPanel(null);
        return;
      }
      void runFlowById(detail.flow_id, detail.params);
    };
    window.addEventListener("macrpa:url-action", onUrl);
    return () => window.removeEventListener("macrpa:url-action", onUrl);
  }, [onPanel, runFlowById]);

  /**
   * 别处新写了流程文件（AI 小助手生成后直接落进工作目录）时重拉列表。
   *
   * 列表决定左侧目录树的 `version`，不重拉的话树上不会出现新文件——
   * 用户刚被 AI 告知「已存进工作目录」，转头却在树里找不到。
   */
  useEffect(() => {
    const onChanged = () => {
      void loadList();
    };
    window.addEventListener("macrpa:flows-changed", onChanged);
    return () => window.removeEventListener("macrpa:flows-changed", onChanged);
  }, [loadList]);

  /**
   * 运行期间轮询两件事：停在哪了、现在跑到哪了。
   *
   * 用轮询而不是事件通道：不用管监听器注册/清理，也不会漏掉"刚跑完"这种情况
   * （后端在没登记时会如实返回空状态）。150ms 一次，肉眼就是实时的。
   *
   * 两个请求并成一轮：拆成两个 interval 会出现"暂停位置到了、高亮还停在上一个
   * 节点"的错位，而且轮询次数翻倍。
   */
  const flowId = flow?.id ?? null;
  useEffect(() => {
    if (!running || !flowId) return;
    let alive = true;
    const tick = () => {
      api
        .debugState(flowId)
        .then((st) => {
          if (alive) setPaused(st.paused ? st : null);
        })
        .catch(() => {
          // 轮询失败不打扰用户：真正的错误会通过 runFlow 的 catch 报到
        });
      api
        .runProgress(flowId)
        .then((p) => {
          if (alive) setProgress(p);
        })
        .catch(() => {
          // 同上：进度只是"好看"，拿不到不影响流程本身
        });
    };
    tick();
    const timer = window.setInterval(tick, 150);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [running, flowId]);

  /**
   * 放行暂停中的流程。
   *
   * 立刻把暂停条收起来：引擎在下一个节点边界才动，如果等轮询刷新，
   * 用户会看到"点了继续，它还停在那"的 100~200ms 空窗。
   */
  const resumeRun = async (step: boolean) => {
    if (!flow) return;
    try {
      const ok = await api.debugResume(flow.id, step);
      setPaused(null);
      if (!ok) setErr("这次运行已经结束了");
    } catch (e) {
      setErr(errText(e));
    }
  };

  /**
   * 请求中止。
   *
   * 只置后端的中止标志，不等线程结束：引擎在当前节点跑完就停，
   * 随后 runFlow 的 await 返回，界面自然从"中止中"回到"运行"。
   */
  const stopFlow = async () => {
    if (!flow) return;
    setStopping(true);
    try {
      const hit = await api.cancelFlow(flow.id);
      // false = 这条流程已经不在跑（多半刚跑完），比静默无反应更该说一声
      if (!hit) {
        setStopping(false);
        setErr("这条流程已经结束了");
      }
    } catch (e) {
      setStopping(false);
      setErr(errText(e));
    }
  };

  const validateFlow = async (f: Flow) => {
    try {
      return await api.validateFlow(f);
    } catch (e) {
      return [errText(e)];
    }
  };

  /**
   * 导入一条流程。
   *
   * 后端负责"不覆盖已有流程"：id 撞了就换 id + 名字加「（导入）」。
   * 这里只做界面收尾——刷新列表、直接打开导入进来的那条。
   *
   * **导入前先过安全清单**：流程 JSON 能携带任意 shell / AppleScript 命令，
   * 别人分享的流程可能藏着破坏性操作。有风险节点就先列出来，确认了才落盘。
   */
  const importFlow = async (json: string) => {
    try {
      const risks = scanImportJson(json);
      if (risks.length > 0) {
        const ok = await askConfirm(riskSummary(risks), { ok: "确认导入", danger: true });
        if (!ok) return;
      }
      const f = await api.importFlow(json);
      await loadList();
      openFlow(f.id);
      setLibOpen(false);
      setErr(null);
      setNotice(`已导入「${f.name}」`);
    } catch (e) {
      setErr(errText(e));
    }
  };

  /** 用官方模板新建一条流程：建完直接选中并关掉弹窗 */
  const useTemplate = async (id: string) => {
    try {
      const f = await api.createFromTemplate(id);
      await loadList();
      openFlow(f.id);
      setLibOpen(false);
      setErr(null);
      setNotice(`已用模板新建「${f.name}」`);
    } catch (e) {
      setErr(errText(e));
    }
  };

  /**
   * 顶栏的外链按钮（使用文档 / GitHub）。
   *
   * 地址还没定，所以 `LINKS` 里是空串。这时候必须给一句反馈——
   * 点了没任何反应，用户只会以为按钮坏了。
   */
  const openLink = async (url: string, label: string) => {
    if (!hasLink(url)) {
      setNotice(`${label}地址还没定，填在 src/lib/links.ts 里就能用`);
      return;
    }
    try {
      await api.openExternal(url);
    } catch (e) {
      setErr(errText(e));
    }
  };

  const needsAx = flow?.nodes.some((n) =>
    ["click", "type_text", "read_text", "press", "scroll", "wait_for", "assert"].includes(n.type)
  );

  return (
    <>
      <div className="topbar">
        {/* 品牌图标：直接用 App 图标的 256px 版本，四角已带透明圆角，
            外面不要再叠一层品牌底色，否则白底会被盖掉 */}
        <img className="brand-mark" src={brandIcon} alt="" aria-hidden="true" />
        <h1>MacRPA</h1>
        <span className="topbar-sub">{t("{n} 条", { n: list.length })}</span>
        <div className="spacer" />
        {/* 顶栏分两段，靠"有没有边框"区分：
            左边这组是流程级的工具（全局变量 / 模板库 / 历史），静默档；
            右边那组是"别处的功能"，点击会盖上一层新界面，描边档。
            以前九个按钮全是同一种描边胶囊，扫一眼分不出哪三个是常用动作。

            开着的面板，按钮转成品牌靛蓝浅底——一眼能看出"现在这层是开着的"，
            不用切回面板里找关闭按钮。 */}
        <Button
          size="sm"
          variant="ghost"
          className="btn-util"
          onClick={() => setGvOpen(true)}
          title={t("全局环境变量：所有流程启动时都会带上的初始 $变量（值存本机，不进流程文件）")}
        >
          <Icon name="variable" size={12} />
          <span className="btn-label">{t("全局变量")}</span>
        </Button>
        <Button
          size="sm"
          variant="ghost"
          className="btn-util"
          onClick={() => {
            setLibOpen(true);
            api
              .listTemplates()
              .then(setTemplates)
              .catch((e) => setErr(errText(e)));
          }}
          title={t("模板库：官方模板 + 我保存过的流程")}
        >
          <Icon name="layers" size={12} />
          <span className="btn-label">{t("模板库")}</span>
          <span className="faint" style={{ marginLeft: 2 }}>{templates.length}</span>
        </Button>
        {/* 删除 / 新建都移到左侧「文件」的右键菜单了：顶栏的删除按钮
            永远说不清"删哪一条"，新建也得先选好落在哪个文件夹 */}
        <Button
          size="sm"
          variant={histOpen ? "outline" : "ghost"}
          className={`btn-util ${histOpen ? ACTIVE : ""}`}
          onClick={() => setHistOpen((v) => !v)}
          disabled={!flow}
          title={t("版本历史：每次保存自动存一份，可随时回退")}
        >
          <Icon name="history" size={12} />
          <span className="btn-label">{t("历史")}</span>
        </Button>

        {/* 下面这组是"别处的功能"：点开盖在画布上，不离开当前流程 */}
        <span className="topbar-div" />
        <Button
          size="sm"
          variant="outline"
          className={panel === "recorder" ? ACTIVE : undefined}
          onClick={() => onPanel(panel === "recorder" ? null : "recorder")}
          title={t("录制器：录一遍操作，直接变成可编辑的流程")}
        >
          <Icon name="record" size={12} />
          <span className="btn-label">{t("录制器")}</span>
        </Button>
        <Button
          size="sm"
          variant="outline"
          className={panel === "schedules" ? ACTIVE : undefined}
          onClick={() => onPanel(panel === "schedules" ? null : "schedules")}
          title={t("定时任务：launchd 定时触发 / 全局热键")}
        >
          <Icon name="clock" size={12} />
          <span className="btn-label">{t("定时任务")}</span>
        </Button>
        <Button
          size="sm"
          variant="outline"
          className={panel === "market" ? ACTIVE : undefined}
          onClick={() => onPanel(panel === "market" ? null : "market")}
          title={t("插件市场：装 MCP 服务给流程接上外部能力")}
        >
          <Icon name="plug" size={12} />
          <span className="btn-label">{t("插件市场")}</span>
        </Button>
        <span className="topbar-div" />
        <Button
          size="icon-sm"
          variant="ghost"
          onClick={() => onPanel("dashboard")}
          title={t("概览：权限、最近运行、环境")}
          aria-label={t("概览")}
        >
          <Icon name="grid" size={13} />
        </Button>
        <Button
          size="icon-sm"
          variant="ghost"
          onClick={() => onPanel("inspector")}
          title={t("拾取器：检查元素与选择器")}
          aria-label={t("拾取器")}
        >
          <Icon name="crosshair" size={13} />
        </Button>
        {/* 外链：点了会离开应用（走系统默认浏览器），所以和上面的面板按钮
            分开一组——上面那些都是"在应用内换一层界面" */}
        <span className="topbar-div" />
        <Button
          size="icon-sm"
          variant="ghost"
          onClick={() => openLink(LINKS.docs, t("使用文档"))}
          title={t("使用文档")}
          aria-label={t("使用文档")}
        >
          <Icon name="book" size={13} />
        </Button>
        <Button
          size="icon-sm"
          variant="ghost"
          onClick={() => openLink(LINKS.repo, t("GitHub 仓库"))}
          title={t("GitHub 仓库")}
          aria-label={t("GitHub 仓库")}
        >
          <Icon name="github" size={13} />
        </Button>
        <Button
          size="icon-sm"
          variant="ghost"
          className="relative"
          onClick={() => onPanel("settings")}
          title={perm?.accessibility ? t("设置（AX 已授权）") : t("设置（辅助功能未授权）")}
          aria-label={t("设置")}
        >
          <Icon name="settings" size={13} />
          {!perm?.accessibility && <span className="dot-bad" />}
        </Button>
      </div>

      <div className="flows-layout">
        {/* 流程库收进弹窗后，这一列只剩画布 + 结果面板 */}

        {/* 右侧画布 */}
        <div className="flows-main">
          {err && (
            <Alert variant="destructive" className="mx-3 mb-2 ml-1">
              <Icon name="alert" size={14} />
              <div className="mono text-[12px]">{err}</div>
            </Alert>
          )}

          {notice && (
            <Alert variant="success" className="mx-3 mb-2 ml-1 items-center">
              <Icon name="check" size={14} strokeWidth={2.2} />
              <div className="mono flex-1 text-[12px]">{notice}</div>
              <Button size="xs" variant="ghost" onClick={() => setNotice(null)}>
                {t("知道了")}
              </Button>
            </Alert>
          )}

          {needsAx && !perm?.accessibility && (
            <Alert variant="warning" className="mx-3 mb-2 ml-1">
              <Icon name="alert" size={14} />
              <div className="text-[12px]">
                {t("该流程包含界面操作节点，但辅助功能权限未授予，运行会在目标解析阶段失败。")}
              </div>
            </Alert>
          )}

          {!flow ? (
            <div className="empty" style={{ flex: 1 }}>
              {t("选择或新建一个流程")}
            </div>
          ) : (
            <FlowCanvas
              key={`${flow.id}:${rev}`}
              flow={flow}
              apps={apps}
              flows={list}
              running={running}
              stopping={stopping}
              paused={paused}
              progress={progress}
              onResume={() => resumeRun(false)}
              onSetVar={(name, value) => {
                void api
                  .debugSetVar(flow?.id ?? "", name, value)
                  .catch((e) => setErr(errText(e)));
              }}
              onStep={() => resumeRun(true)}
              onSave={saveFlow}
              // 坐标自动落盘：拖完节点就写文件，切流程 / 退 App 不再打回原样
              onSaveLayout={(id, layout) => api.saveFlowLayout(id, layout)}
              onRun={runFlow}
              onStop={stopFlow}
              onValidate={validateFlow}
              onOpenFlow={openFlow}
              onFlowsChanged={() => {
                // 右键删掉 / 改名 / 粘贴 / 新建之后要同时对齐两件事：
                // 1) 当前打开的那条被删了 → 换到列表第一条，别停在幽灵流程上
                // 2) 当前这条被改名了 → 重新读一遍，否则画布还显示旧名字，
                //    一保存就把文件改回去
                void (async () => {
                  const l = await loadList();
                  // 读 selectedRef 而不是闭包里的 selected：这个回调常常和
                  // "打开刚新建的那条"同时在飞，闭包里的值可能是旧的，
                  // 用它去重读会把刚打开的新流程顶掉。
                  const cur = selectedRef.current;
                  if (!cur) return;
                  if (!l.length) {
                    // 走 loadFlowContent(null) 而不是直接 setFlow(null)：
                    // 它会领一个新序号，把还在路上的那次读流程作废
                    setSelected(null);
                    void loadFlowContent(null);
                    return;
                  }
                  if (!l.some((x) => x.id === cur)) {
                    openFlow(l[0].id);
                    return;
                  }
                  void loadFlowContent(cur);
                })();
              }}
            />
          )}

          {histOpen && flow && (
            <FlowHistory
              flow={flow}
              onClose={() => setHistOpen(false)}
              onRestored={(f) => {
                // 后端已经把恢复后的内容落盘，这里只同步界面
                setFlow(f);
                setReport(null);
                setRev((v) => v + 1);
                loadList();
              }}
            />
          )}

          {report && (
            <RunPanel
              report={report}
              flow={flow}
              onApplyFix={saveFlow}
              onClose={() => setReport(null)}
            />
          )}
        </div>
      </div>

      {libOpen && (
        <TemplateLibrary
          templates={templates}
          onUseTemplate={useTemplate}
          onImport={importFlow}
          onClose={() => setLibOpen(false)}
        />
      )}

      {gvOpen && <GlobalVarsDialog onClose={() => setGvOpen(false)} />}

      {/* 运行前填入参：声明了入参的流程每次点「运行」都过一遍（值有默认，回车即过） */}
      {paramRun && (
        <Sheet label={t("填写流程入参")} width={560} onClose={() => setParamRun(null)}>
          <div className="topbar">
            <h1>{t("运行「{name}」", { name: paramRun.f.name })}</h1>
            <span className="topbar-sub">{t("这条流程声明了入参，值会作为 $变量 注入")}</span>
          </div>
          <div className="content">
            <div className="col" style={{ gap: 10 }}>
              {(paramRun.f.variables ?? []).map((v) => (
                <label key={v.name} className="field">
                  <span className="field-label">
                    {v.description?.trim() || v.name}
                    {v.required && <span style={{ color: "var(--danger)" }}> *</span>}
                    <span className="faint tiny mono" style={{ marginLeft: 6 }}>
                      ${v.name}
                    </span>
                  </span>
                  <Input
                    autoFocus={(paramRun.f.variables ?? [])[0]?.name === v.name}
                    value={paramValues[v.name] ?? ""}
                    onChange={(e) =>
                      setParamValues((s) => ({ ...s, [v.name]: e.target.value }))
                    }
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void confirmParams();
                    }}
                  />
                </label>
              ))}
              {err && (
                <div className="small" style={{ color: "var(--danger)" }}>
                  {err}
                </div>
              )}
              <div className="row" style={{ justifyContent: "flex-end", gap: 8 }}>
                <Button variant="outline" onClick={() => setParamRun(null)}>
                  {t("取消")}
                </Button>
                <Button onClick={() => void confirmParams()}>
                  <Icon name="play" size={12} />
                  {t("运行")}
                </Button>
              </div>
            </div>
          </div>
        </Sheet>
      )}

      {/* 面板：概览 / 录制器 / 定时任务 / 插件市场 / 拾取器 / 设置。
          它们盖在画布上而不是替换画布——切去设置再回来，运行结果还在。 */}
      {panel === "dashboard" && (
        <Dashboard
          perm={perm}
          onRefreshPerm={onRefreshPerm}
          onNavigate={(t) => onPanel(t === "flows" ? null : t)}
          onClose={() => onPanel(null)}
        />
      )}
      {panel === "recorder" && (
        <Recorder
          perm={perm}
          onRefreshPerm={onRefreshPerm}
          onOpenFlow={(id) => {
            onPanel(null);
            openFlow(id);
          }}
          onCreated={() => {
            loadList();
          }}
          onClose={() => onPanel(null)}
        />
      )}
      {panel === "schedules" && (
        <Schedules
          onOpenFlow={(id) => {
            onPanel(null);
            openFlow(id);
          }}
          onClose={() => onPanel(null)}
        />
      )}
      {panel === "market" && <Marketplace onClose={() => onPanel(null)} />}
      {panel === "inspector" && (
        <Inspector
          perm={perm}
          onRefreshPerm={onRefreshPerm}
          onClose={() => onPanel(null)}
        />
      )}
      {panel === "settings" && (
        <Settings perm={perm} onRefreshPerm={onRefreshPerm} onClose={() => onPanel(null)} />
      )}
    </>
  );
}

// ---------------------------------------------------------------- 运行结果

/**
 * 状态药丸的配色：把旧的 .pill-ok / .pill-warn / .pill-danger / .pill-muted
 * 翻译成 shadcn Badge 的类名。状态判断本身在 runPill / stepPill 里，没动。
 */
function pillTone(v: string): string {
  switch (v) {
    case "pill-ok":
      return "border-[var(--ok)]/30 bg-[var(--ok-soft)] text-[var(--ok)]";
    case "pill-warn":
      return "border-[var(--warn)]/30 bg-[var(--warn-soft)] text-[var(--warn)]";
    case "pill-danger":
      return "border-[var(--danger)]/30 bg-[var(--danger-soft)] text-[var(--danger)]";
    case "pill-accent":
      return "border-brand-line bg-brand-soft text-brand-ink";
    default:
      return "border-[var(--line-2)] bg-[var(--panel-3)] text-[var(--ink-2)]";
  }
}

function RunPanel({
  report,
  flow,
  onApplyFix,
  onClose,
}: {
  report: RunReport;
  flow: Flow | null;
  onApplyFix: (f: Flow) => Promise<void>;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(true);

  return (
    <div className={`run-panel ${open ? "open" : ""}`}>
      <div className="run-panel-head">
        <Badge variant="outline" className={pillTone(runPill(report.status))}>
          <span className="dot" />
          {runText(report.status)}
        </Badge>
        <span className="card-title" style={{ marginLeft: 4 }}>
          {report.flow_name}
        </span>
        <span className="muted small">{report.duration_ms} ms</span>
        <div className="spacer" />
        <Button size="sm" variant="ghost" onClick={() => setOpen((v) => !v)}>
          {open ? t("收起") : t("展开")}
        </Button>
        <Button size="sm" variant="outline" onClick={onClose}>
          {t("关闭")}
        </Button>
      </div>

      {open && (
        <div className="run-panel-body">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead style={{ width: 88 }}>{t("时间")}</TableHead>
                <TableHead style={{ width: 140 }}>{t("节点")}</TableHead>
                <TableHead style={{ width: 68 }}>{t("结果")}</TableHead>
                <TableHead>{t("消息")}</TableHead>
                <TableHead style={{ width: 58 }}>{t("降级")}</TableHead>
                <TableHead style={{ width: 54 }}>{t("耗时")}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {report.steps.map((s, i) => (
                <TableRow key={i}>
                  <TableCell className="mono faint">{clockOf(s.at)}</TableCell>
                  <TableCell>
                    {s.label}
                    <span className="faint tiny">
                      {" "}
                      · {NODE_LABELS[s.node_type] ?? s.node_type}
                    </span>
                  </TableCell>
                  <TableCell>
                    <Badge variant="outline" className={pillTone(stepPill(s.status))}>
                      {stepText(s.status)}
                    </Badge>
                  </TableCell>
                  <TableCell className="muted">{s.message}</TableCell>
                  <TableCell className="mono faint">{s.tier ?? "—"}</TableCell>
                  <TableCell className="mono faint">{s.duration_ms}ms</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
          {report.error && (
            <Alert variant="destructive" className="m-2.5">
              <Icon name="alert" size={14} />
              <div className="mono text-[12px]">{report.error}</div>
            </Alert>
          )}

          {report.status === "failed" && flow && (
            <AiFixBox flow={flow} report={report} onApplyFix={onApplyFix} />
          )}

          {/* 变量：调试时最想知道"跑完这一步留下了什么"。
              引擎一直在维护它，界面却从来没显示过。 */}
          <details
            className="run-vars"
            open={Object.keys(report.variables).length > 0}
          >
            <summary>
              {t("变量（{n}）", { n: Object.keys(report.variables).length })}
              <span className="faint tiny"> {t("运行结束时上下文里的值")}</span>
            </summary>
            <VarTable vars={report.variables} />
          </details>
        </div>
      )}
    </div>
  );
}

/**
 * 状态文案堆叠器，用于「AI 诊断 → 诊断中…」这类会换字的按钮。
 *
 * 不能直接替换按钮里的文本：WKWebView 在按钮宽度变化的那一帧，会把上一帧
 * 的绘制结果（按钮边框 + 旧文案）残留在同一层，视觉上就是「诊断诊断」两个
 * 词叠在一起。这里所有状态的文案共享同一个网格格、只切 visibility，按钮
 * 宽高从头到尾不变，也就不存在那次会残留的重排重绘。
 */
function SteadyLabel({ labels, active }: { labels: string[]; active: number }) {
  return (
    <span style={{ display: "grid", placeItems: "center" }}>
      {labels.map((label, i) => (
        <span
          key={i}
          style={{ gridArea: "1 / 1", visibility: i === active ? "visible" : "hidden" }}
        >
          {label}
        </span>
      ))}
    </span>
  );
}

/**
 * 一键 AI 诊断 / 自愈修复。
 *
 * 诊断只读：把报错与失败步骤交给模型解释。修复是写操作：
 * 模型返回修好的流程 → 校验通过才允许「应用修复」（走 onApplyFix 落盘），
 * 有问题就只展示问题清单，绝不把坏流程写回流程库。
 */
function AiFixBox({
  flow,
  report,
  onApplyFix,
}: {
  flow: Flow;
  report: RunReport;
  onApplyFix: (f: Flow) => Promise<void>;
}) {
  const [diagnosis, setDiagnosis] = useState<string | null>(null);
  const [proposal, setProposal] = useState<{
    explanation: string;
    issues: string[];
    nodes: number;
  } | null>(null);
  const [fixedFlow, setFixedFlow] = useState<Flow | null>(null);
  const [busy, setBusy] = useState<"" | "diagnose" | "fix" | "apply">("");
  const [err, setErr] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const { t } = useI18n();

  const failureSummary = [
    report.error ?? "",
    ...report.steps
      .filter((s) => s.status === "failed")
      .map((s) => `节点「${s.label}」（${s.node_type}）失败：${s.message}`),
  ]
    .filter(Boolean)
    .join("\n");

  const diagnose = async () => {
    setBusy("diagnose");
    setErr(null);
    try {
      const r = await api.assistantDiagnose(flow, failureSummary);
      setDiagnosis(r.diagnosis);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy("");
    }
  };

  const fix = async () => {
    setBusy("fix");
    setErr(null);
    try {
      const p = await api.assistantFixFlow(flow, failureSummary);
      setProposal({ explanation: p.explanation, issues: p.issues, nodes: p.flow.nodes.length });
      setFixedFlow(p.issues.length === 0 ? p.flow : null);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy("");
    }
  };

  const apply = async () => {
    if (!fixedFlow) return;
    setBusy("apply");
    setErr(null);
    try {
      await onApplyFix(fixedFlow);
      setDone(true);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy("");
    }
  };

  return (
    <Card className="m-2.5 gap-0 bg-[var(--panel-2)] py-2.5">
      <div className="row" style={{ gap: 8, alignItems: "center" }}>
        <Icon name="sparkle" size={13} />
        <strong style={{ fontSize: 12.5 }}>{t("AI 自愈")}</strong>
        <span className="faint tiny">{t("运行失败自动诊断 → 修复 → 应用重跑")}</span>
        <div className="spacer" />
        <Button size="sm" variant="outline" onClick={diagnose} disabled={busy !== ""}>
          <SteadyLabel
            labels={[
              t("AI 诊断"),
              t("重新诊断"),
              t("诊断中…"),
            ]}
            active={busy === "diagnose" ? 2 : diagnosis ? 1 : 0}
          />
        </Button>
        <Button size="sm" onClick={fix} disabled={busy !== ""}>
          <SteadyLabel
            labels={[
              t("AI 修复"),
              t("重新修复"),
              t("修复中…"),
            ]}
            active={busy === "fix" ? 2 : proposal ? 1 : 0}
          />
        </Button>
      </div>

      {diagnosis && (
        <div className="tiny" style={{ marginTop: 8, lineHeight: 1.7, whiteSpace: "pre-wrap" }}>
          <strong>{t("诊断：")}</strong>
          {diagnosis}
        </div>
      )}

      {proposal && (
        <div className="tiny" style={{ marginTop: 8, lineHeight: 1.7 }}>
          <strong>{t("修复方案：")}</strong>
          {proposal.explanation || t("（无说明）")} · {t("{n} 节点", { n: proposal.nodes })}
          {proposal.issues.length > 0 ? (
            <div style={{ color: "var(--warn)", marginTop: 4 }}>
              {proposal.issues.map((x, i) => (
                <div key={i}>{x}</div>
              ))}
            </div>
          ) : done ? (
            <div style={{ color: "var(--ok)", marginTop: 4 }}>
              ✓ {t("已应用修复。点「运行」验证效果。")}
            </div>
          ) : (
            <Button size="sm" style={{ marginTop: 6 }} onClick={apply} disabled={busy !== ""}>
              <SteadyLabel
                labels={[t("应用修复（覆盖当前流程）"), t("应用中…")]}
                active={busy === "apply" ? 1 : 0}
              />
            </Button>
          )}
        </div>
      )}

      {err && (
        <div className="tiny mono" style={{ marginTop: 8, color: "var(--danger)" }}>
          {err}
        </div>
      )}
    </Card>
  );
}

/** ISO 时间戳 → 14:27:16.458，表格里更省地方 */
function clockOf(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const p = (n: number, w = 2) => String(n).padStart(w, "0");
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}.${p(
    d.getMilliseconds(),
    3
  )}`;
}

function runText(s: string) {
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

function runPill(s: string) {
  // 中止用 warn 而不是 danger：流程没坏，是被人按停的
  return s === "completed"
    ? "pill-ok"
    : s === "paused" || s === "cancelled"
      ? "pill-warn"
      : "pill-danger";
}

function stepPill(s: string) {
  // skipped 是中性的（被跳过 / 被中止），不该和 failed 同一个红色
  return s === "ok"
    ? "pill-ok"
    : s === "paused"
      ? "pill-warn"
      : s === "skipped"
        ? "pill-muted"
        : "pill-danger";
}
