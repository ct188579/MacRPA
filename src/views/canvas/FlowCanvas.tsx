import {
  forwardRef,
  useImperativeHandle,
  type Ref,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  Background,
  BackgroundVariant,
  Controls,
  ReactFlow,
  ReactFlowProvider,
  SelectionMode,
  useEdgesState,
  useNodesState,
  useReactFlow,
  type Connection,
  type Edge as RFEdge,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";

import { useI18n } from "../../lib/i18n";
import type {
  AppInfo,
  BreakpointSpec,
  DebugPaused,
  Flow,
  FlowEdge,
  FlowParam,
  FlowSummary,
  NodeLayout,
  RunOptions,
  RunProgress,
} from "../../lib/types";
import {
  fromCanvas,
  nextPosition,
  toCanvasEdges,
  toCanvasNodes,
  uniqueNodeId,
  NODE_WIDTH,
  type CanvasNode,
} from "../../lib/flowAdapter";
import { makeNode, specOf } from "../../lib/nodeCatalog";
import { api } from "../../lib/api";
import { LINKS, hasLink } from "../../lib/links";
import Icon from "../../components/Icon";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import type { PanelKey } from "../Flows";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Badge } from "@/components/ui/badge";
import { Alert } from "@/components/ui/alert";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";

/** 演练模式用琥珀色（语义色：这一轮不产生真实副作用），
    真跑用品牌靛蓝实心（Button 的 default 变体）。 */
const WARN = "bg-[var(--warn-fill)] text-white border-transparent hover:bg-[var(--warn-fill)]/90";
/* 「运行 / 运行中 / 继续」用 Button 的 default 变体（品牌靛蓝实心），
   不再单独定义绿色：绿色是"成功"的语义色，而这里的按钮是"执行动作"。 */
import { VarChips } from "../../components/Vars";
import MacRpaNode from "./MacRpaNode";
import { flowVarNames } from "../../components/VarComplete";
import NodeInspector from "./NodeInspector";
import ParamsDialog from "./ParamsDialog";
import { BreakpointContext, RunFromContext, RunCursorContext, type BreakpointApi, type RunCursor } from "./runFrom";
import ErrorBoundary from "../../components/ErrorBoundary";
import { CanvasFallback, withNodeBoundary } from "../../components/Boundaries";

// 节点级兜底必须包在 MacRpaNode 外层：边界捕不到自己那一层的渲染异常
const SafeNode = withNodeBoundary(MacRpaNode);
const nodeTypes = { macrpa: SafeNode };

/** 撤销栈里的一帧：整份画布状态（节点位置 + 连线 + 入口） */
interface Snap {
  nodes: CanvasNode[];
  edges: RFEdge[];
  entryId: string;
}

interface Props {
  flow: Flow;
  /** 外壳命令句柄（见 FlowCanvasApi）；由 forwardRef 注入 */
  innerRef?: Ref<FlowCanvasApi>;
  /** 版本历史抽屉开合（按钮在工具栏，抽屉由外壳渲染） */
  histOpen?: boolean;
  onOpenHistory?: () => void;
  /** 画布模式下侧边栏被节点库占用，导航入口由 ☰ 菜单承担 */
  onNav?: (view: PanelKey) => void;
  apps: AppInfo[];
  /** 流程库：子流程节点从这里选目标 */
  /** 流程库：子流程选择器用 */
  flows: FlowSummary[];
  onSave: (flow: Flow) => Promise<void>;
  /**
   * 只保存节点坐标（不传 = 关闭坐标自动保存，浏览器预览版早期数据也能跑）。
   *
   * 画布是唯一知道"节点被拖到哪"的地方，所以自动保存由画布发起；
   * 后端只把坐标并回磁盘上那份流程，不碰节点配置。
   */
  onSaveLayout?: (id: string, layout: NodeLayout[]) => Promise<number>;
  onRun: (flow: Flow, opts?: RunOptions) => Promise<void>;
  onValidate: (flow: Flow) => Promise<string[]>;
  running: boolean;
  /** 已经发出中止请求，等引擎退出 */
  stopping?: boolean;
  onStop?: () => void;
  /** 暂停时改一个变量（不传 = 后端不支持） */
  onSetVar?: (name: string, value: string) => void;
  /** 断点暂停中的位置。null = 没暂停（或没开调试） */
  paused?: DebugPaused | null;
  /** 运行进度：当前节点 / 已跑完 / 失败节点。null = 没在跑 */
  progress?: RunProgress | null;
  onResume?: () => void;
  onStep?: () => void;

}

/**
 * 命令句柄：侧边栏（在画布外）需要触发「添加节点 / 拖放到坐标」，
 * 而这两件事的实现在画布内部（依赖 nodes/entryId 状态）。
 * 通过 ref 暴露，避免把节点状态提升到外壳。
 */
export interface FlowCanvasApi {
  /** 点击节点面板项：在自动排位处添加 */
  addNode: (type: string, prefill?: Record<string, unknown>) => void;
  /** 节点面板拖拽松手：在屏幕坐标处添加 */
  dropNodeAt: (
    type: string,
    clientX: number,
    clientY: number,
    prefill?: Record<string, unknown>
  ) => void;
}

const FlowCanvasWithApi = forwardRef<FlowCanvasApi, Props>(function FlowCanvas(
  props,
  ref
) {
  return (
    <ReactFlowProvider>
      <CanvasInner {...props} innerRef={ref} />
    </ReactFlowProvider>
  );
});
export default FlowCanvasWithApi;

function CanvasInner({
  flow,
  apps,
  flows,
  onSave,
  onSaveLayout,
  onRun,
  onValidate,
  running,
  stopping,
  onStop,
  onSetVar,
  paused,
  progress,
  onResume,
  onStep,
  innerRef,
  histOpen,
  onOpenHistory,
  onNav,
}: Props) {
  const { t } = useI18n();
  const [nodes, setNodes, onNodesChange] = useNodesState<CanvasNode>(
    toCanvasNodes(flow)
  );
  const [edges, setEdges, onEdgesChange] = useEdgesState(toCanvasEdges(flow));
  const [entryId, setEntryId] = useState(flow.entry);
  /**
   * 单选的那个节点（属性面板用）。
   *
   * 多选时故意置 `null`：属性面板是"一个节点的一张表单"，
   * 同时选中 5 个节点却显示其中一个的表单，用户改一下会以为改了 5 个。
   * 多选走下面的 `selectedIds` + 批量操作条。
   */
  const [selectedId, setSelectedId] = useState<string | null>(null);
  /** 当前选中的所有节点 id（框选 / ⌘点击 / ⇧点击 都会走到这里） */
  const [selectedIds, setSelectedIds] = useState<string[]>([]);

  /** 属性面板 $ 补全的「流程变量」候选：随节点增删/改名实时更新 */
  const flowVars = useMemo(
    () => flowVarNames(nodes.map((n) => n.data.node as unknown as Record<string, unknown>)),
    [nodes],
  );
  /**
   * 流程入参：像函数签名一样声明"运行要什么"。
   * 存在流程 JSON 的 variables 里，随 build() 一起写出；编辑入口在工具栏。
   */
  const [params, setParams] = useState<FlowParam[]>(flow.variables ?? []);
  const [paramsOpen, setParamsOpen] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [saving, setSaving] = useState(false);
  /**
   * 自动保存失败的那份内容指纹。
   *
   * 同一份内容失败后不再自动重试，否则磁盘满 / 内容不合法时会每秒撞一次墙。
   * 用户再改动内容、指纹变了，自动保存就重新开始。
   */
  const failedSave = useRef<string | null>(null);
  const [errors, setErrors] = useState<string[]>([]);
  const [toast, setToast] = useState<string | null>(null);
  /**
   * 待确认的删除。
   *
   * 删除是破坏性操作，画布上误点一下就会少一个节点；确认框是第一道防线，
   * ⌘Z 只是兜底——用户不一定知道刚才删了什么。
   */
  const [pendingDelete, setPendingDelete] = useState<{
    nodes: { id: string; label: string }[];
    edges: string[];
  } | null>(null);
  /**
   * 演练模式：只解析目标、不真的点/输入/写文件。
   *
   * 这个开关必须显眼——"我以为在演练，结果真的点了一堆按钮"是最伤信任的失败。
   * 所以打开时运行按钮会换文案、换颜色，而不是只亮一个小灯。
   */
  const [dryRun, setDryRun] = useState(false);
  /**
   * 断点：只属于"我怎么调这条流程"，不进流程 JSON（分享出去不该带着别人的断点）。
   * 按 flow id 存 localStorage，切流程时各看各的。
   */
  const [breakpoints, setBreakpoints] = useState<BreakpointSpec[]>(() =>
    loadBreakpoints(flow.id)
  );
  useEffect(() => {
    saveBreakpoints(flow.id, breakpoints);
  }, [flow.id, breakpoints]);
  const rf = useReactFlow();
  const inspectorWasOpen = useRef(false);
  const pannedBy = useRef(0);

  // 属性面板是浮层，会盖住画布右侧。只有当选中节点真的被挡住时才平移视口，
  // 关闭面板时再平移回来——避免无谓地把左边的节点推出视野。
  useEffect(() => {
    const isOpen = selectedId !== null;
    if (isOpen === inspectorWasOpen.current) return;
    inspectorWasOpen.current = isOpen;
    const vp = rf.getViewport();

    if (isOpen) {
      const n = rf.getNode(selectedId);
      const w = document.querySelector<HTMLElement>(".canvas-flow")?.clientWidth ?? 0;
      if (!n || !w) return;
      const rightEdge = n.position.x * vp.zoom + vp.x + NODE_WIDTH * vp.zoom;
      const overlap = rightEdge - (w - 300);
      if (overlap > 0) {
        const dx = overlap + 24;
        rf.setViewport({ ...vp, x: vp.x - dx });
        pannedBy.current = dx;
      }
    } else if (pannedBy.current > 0) {
      rf.setViewport({ ...vp, x: vp.x + pannedBy.current });
      pannedBy.current = 0;
    }
  }, [selectedId, rf]);

  // 入口标记同步
  useEffect(() => {
    setNodes((nds) =>
      nds.map((n) =>
        n.data.isEntry === (n.id === entryId)
          ? n
          : { ...n, data: { ...n.data, isEntry: n.id === entryId } }
      )
    );
  }, [entryId, setNodes]);

  const selected = useMemo(
    () => nodes.find((n) => n.id === selectedId) ?? null,
    [nodes, selectedId]
  );

  /**
   * 运行光标：画布上"现在跑到哪"。
   *
   * 没在跑时给 null 而不是"最后一次的进度"——上一次的绿勾留着，
   * 用户会以为这次也已经跑过那几个节点了。
   * `done` 用 Set：循环里同一节点会执行多次，界面只关心"跑过没有"。
   */
  const cursor = useMemo<RunCursor | null>(() => {
    if (!running) return null;
    return {
      current: progress?.current ?? null,
      done: new Set(progress?.done ?? []),
      failed: progress?.failed ?? null,
    };
  }, [running, progress]);

  // ---------------------------------------------------------------- 撤销 / 重做
  //
  // 快照式：每次结构性编辑前把整份 {节点, 连线, 入口} 压栈。
  // 不做「逆操作」的原因是改动经常是**连带**的：删一个节点要删它的连线、
  // 改入口会影响两个节点的标记。逆操作的组合爆炸
  // 比整份快照贵得多，而一条流程几十个节点，快照的内存代价可以忽略。
  //
  // 上限 50 步：够覆盖一次手滑，也不至于把内存当缓存用。

  const [canUndo, setCanUndo] = useState(false);
  const [canRedo, setCanRedo] = useState(false);
  const past = useRef<Snap[]>([]);
  const future = useRef<Snap[]>([]);
  /**
   * 打字合并标记。
   *
   * 属性面板里改一个字段会连续触发十几次 `patchNode`，逐次压栈的话
   * 用户按一次 ⌘Z 只退一个字符。所以同一个节点的连续编辑在 800ms 内只留一条。
   */
  const typing = useRef<{ key: string; at: number } | null>(null);

  // 事件回调里读到的 state 可能过期（尤其是拖拽期间的连续变更），用 ref 镜像一份
  const nodesRef = useRef(nodes);
  const edgesRef = useRef(edges);
  const entryRef = useRef(entryId);
  useEffect(() => {
    nodesRef.current = nodes;
    edgesRef.current = edges;
    entryRef.current = entryId;
  }, [nodes, edges, entryId]);

  /**
   * 画布坐标自动保存。
   *
   * 坐标以前只在 ⌘S / 「保存」时写盘，于是"拖完节点 → 切到别的流程 → 再回来"
   * 就变回上一次保存的样子，用户看到的是"节点又被重新排列了"。坐标是纯视觉
   * 信息，写错了也不影响流程逻辑，让用户专门为它按一次保存没有道理。
   *
   * 三条触发路径：
   * - 拖拽松手：立刻写（最常见，也顺带覆盖"拖完直接退 App"）
   * - 撤销 / 重做 / 批量移动 / 新节点：由 nodes 变化触发 600ms 防抖
   * - 画布卸载前补一次：切换流程时别把最后 600ms 的动作丢掉
   */
  const savedLayout = useRef<string | null>(null);
  const layoutSig = useMemo(() => layoutSignature(nodes), [nodes]);

  const persistLayout = useCallback(
    (nds: CanvasNode[]) => {
      if (!onSaveLayout) return;
      const sig = layoutSignature(nds);
      // 和磁盘上已一致就别写：拖拽中间态、纯选中变化都会走到这里
      if (sig === savedLayout.current) return;
      savedLayout.current = sig;
      void onSaveLayout(
        flow.id,
        nds.map((n) => ({
          id: n.id,
          x: Math.round(n.position.x),
          y: Math.round(n.position.y),
        }))
      ).catch(() => {
        // 坐标没存上不该弹错打断编辑。这里置成空串而不是 null：
        // null 是"还没记过基线"的意思，会被首帧逻辑吞掉，反而永远不再重试；
        // 空串和任何真实指纹都不相等，下一次动作会照常重存。
        savedLayout.current = "";
        // 同时点亮「未保存」：万一后续重试也失败，至少 ⌘S 能把坐标一起带下去
        setDirty(true);
      });
    },
    [flow.id, onSaveLayout]
  );

  useEffect(() => {
    if (savedLayout.current === null) {
      // 首帧只是"记下磁盘上的样子"，不能反手再写一遍
      savedLayout.current = layoutSig;
      return;
    }
    if (layoutSig === savedLayout.current) return;
    const timer = window.setTimeout(() => persistLayout(nodesRef.current), 600);
    return () => window.clearTimeout(timer);
  }, [layoutSig, persistLayout]);

  // 切流程 / 关画布：把还没落盘的那次补上（fire-and-forget，不阻塞卸载）
  useEffect(() => () => persistLayout(nodesRef.current), [persistLayout]);

  const syncUndo = useCallback(() => {
    setCanUndo(past.current.length > 0);
    setCanRedo(future.current.length > 0);
  }, []);

  const snapshot = useCallback(
    (key?: string) => {
      const now = Date.now();
      if (key && typing.current?.key === key && now - typing.current.at < 800) {
        typing.current = { key, at: now };
        return;
      }
      typing.current = key ? { key, at: now } : null;
      past.current.push({
        nodes: nodesRef.current,
        edges: edgesRef.current,
        entryId: entryRef.current,
      });
      if (past.current.length > 50) past.current.shift();
      // 新编辑作废"重做"分支：否则会重做出一条已不存在的支线
      future.current = [];
      syncUndo();
    },
    [syncUndo]
  );

  const restore = useCallback(
    (s: Snap) => {
      setNodes(s.nodes);
      setEdges(s.edges);
      setEntryId(s.entryId);
      // 选中态一并还原会指向"已经不存在的节点"，直接清掉最安全
      setSelectedId(null);
      setSelectedIds([]);
      setDirty(true);
    },
    [setNodes, setEdges]
  );

  const undo = useCallback(() => {
    const prev = past.current.pop();
    if (!prev) return;
    future.current.push({
      nodes: nodesRef.current,
      edges: edgesRef.current,
      entryId: entryRef.current,
    });
    typing.current = null;
    restore(prev);
    syncUndo();
  }, [restore, syncUndo]);

  const redo = useCallback(() => {
    const next = future.current.pop();
    if (!next) return;
    past.current.push({
      nodes: nodesRef.current,
      edges: edgesRef.current,
      entryId: entryRef.current,
    });
    typing.current = null;
    restore(next);
    syncUndo();
  }, [restore, syncUndo]);

  // ⌘Z / ⇧⌘Z。焦点在输入框里时不接管：那里应该撤销的是打字，
  // 系统原生行为比我们猜得准。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== "z") return;
      const t = e.target as HTMLElement | null;
      const tag = t?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || t?.isContentEditable) return;
      e.preventDefault();
      if (e.shiftKey) redo();
      else undo();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [undo, redo]);

  // 空格是「框选修饰键」。React Flow 自己在内部记这个状态，但不外露，
  // 所以这里另记一份，只为把光标换成十字——不换的话，没人会想到
  // 「先按住空格」这回事，功能等于不存在。
  //
  // 输入框里不接管：那里的空格就是空格（React Flow 也是这么判断的，
  // 两边规则保持一致，才不会出现"光标变十字但实际在打字"）。
  const [spaceHeld, setSpaceHeld] = useState(false);
  useEffect(() => {
    const typing = (t: EventTarget | null) => {
      const el = t as HTMLElement | null;
      const tag = el?.tagName;
      return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || !!el?.isContentEditable;
    };
    const down = (e: KeyboardEvent) => {
      if (e.code !== "Space" || typing(e.target)) return;
      setSpaceHeld(true);
    };
    const up = (e: KeyboardEvent) => {
      if (e.code === "Space") setSpaceHeld(false);
    };
    // 切走窗口时空格松不掉（keyup 丢在别的窗口），必须兜一层
    const reset = () => setSpaceHeld(false);
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    window.addEventListener("blur", reset);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", reset);
    };
  }, []);

  // ---------------------------------------------------------------- 编辑

  const addNode = useCallback(
    (type: string, at?: { x: number; y: number }, prefill?: Record<string, unknown>) => {
      // 面板已把未实现节点置灰，这里再挡一道（防止将来别的入口绕过去）。
      if (specOf(type).unimplemented) {
        console.warn(`[macrpa] 节点 ${type} 引擎尚未实现，已忽略`);
        return;
      }
      snapshot();
      const id = uniqueNodeId(nodes, type);
      // 拖拽落点优先；点击添加仍走自动排位
      const pos = at ?? nextPosition(nodes);
      // prefill 是「已安装插件」这类入口带的预置字段（server / tool / args），
      // 合并时机必须在 makeNode 之后：makeNode 的 defaults 会把它盖掉。
      const node = { ...makeNode(type, id, pos), ...(prefill ?? {}) };
      // 新节点必须同时置 `selected: true`：只改本地 selectedId 的话，
      // React Flow 的 onSelectionChange 会立刻带着"空选择"回调一次，
      // 属性面板刚打开就被关掉（点了节点面板什么都没发生）。
      setNodes((nds) => [
        ...nds.map((n) => (n.selected ? { ...n, selected: false } : n)),
        {
          id,
          type: "macrpa" as const,
          position: pos,
          selected: true,
          data: { node, isEntry: id === entryId },
        },
      ]);
      setSelectedId(id);
      setDirty(true);
      if (!entryId) setEntryId(id);
    },
    [nodes, entryId, setNodes, snapshot]
  );

  // ---- 从节点面板拖拽进来 ----
  //
  // 拖拽本身由 NodePalette 用 Pointer Events 实现（见那里的注释：WKWebView
  // 不触发 HTML5 dragstart）。这里只负责把屏幕坐标换算成画布坐标，
  // 并让节点中心落在松手的位置。
  const dropNodeAt = useCallback(
    (
      type: string,
      clientX: number,
      clientY: number,
      prefill?: Record<string, unknown>
    ) => {
      const p = rf.screenToFlowPosition({ x: clientX, y: clientY });
      addNode(type, { x: p.x - NODE_WIDTH / 2, y: p.y - 20 }, prefill);
    },
    [rf, addNode]
  );

  // 侧边栏命令句柄：镜像最新的 addNode / dropNodeAt（回调随状态重建，
  // 句柄里经 ref 间接调用，保证外壳拿到的方法永远是最新闭包）
  const addNodeRef = useRef(addNode);
  addNodeRef.current = addNode;
  const dropNodeAtRef = useRef(dropNodeAt);
  dropNodeAtRef.current = dropNodeAt;
  useImperativeHandle(
    innerRef,
    () => ({
      addNode: (type: string, prefill?: Record<string, unknown>) =>
        addNodeRef.current(type, undefined, prefill),
      dropNodeAt: (
        type: string,
        clientX: number,
        clientY: number,
        prefill?: Record<string, unknown>
      ) => dropNodeAtRef.current(type, clientX, clientY, prefill),
    }),
    []
  );

  const patchNode = useCallback(
    (id: string, patch: Record<string, unknown>) => {
      // 同一个节点的连续编辑合并成一条撤销记录（见 `typing`）
      snapshot(`node:${id}`);
      setNodes((nds) =>
        nds.map((n) =>
          n.id === id
            ? { ...n, data: { ...n.data, node: { ...n.data.node, ...patch } } }
            : n
        )
      );
      setDirty(true);
    },
    [setNodes, snapshot]
  );

  /**
   * 清空选中。
   *
   * **必须同时清掉画布节点的 selected**：React Flow 每次渲染都会用
   * 当前选中集重新调一次 onSelectionChange（handler 是内联函数，引用必变），
   * 只改本地 state 的话，它马上带着原选中集回调，面板"关了又开"——
   * 用户看到的就是收起按钮点了没反应。addNode 的注释里有同一族教训。
   */
  const clearSelection = useCallback(() => {
    setSelectedId(null);
    setSelectedIds([]);
    setNodes((nds) => nds.map((n) => (n.selected ? { ...n, selected: false } : n)));
  }, [setNodes]);

  /**
   * React Flow 的选中集变化。
   *
   * ⚠️ 引用必须稳定，且内容没变时**不能** setState——两条缺一条都会变成
   * 渲染死循环：RF 每次渲染后都会重调一次这个回调（它把回调放进 effect 依赖），
   * 内联箭头函数每次渲染都是新引用 → effect 重跑 → `sel.map()` 造出新数组 →
   * `setSelectedIds` 认为值变了 → 再渲染 → 再调…… 循环里 DOM 没有任何变化，
   * 所以界面看起来完全正常，只是主线程被吃满（实测空闲时 100% CPU），
   * 键盘输入、拖拽全部要排队等它，表现出来就是"打字明显卡顿"。
   *
   * 修法：useCallback 固定引用 + 内容相等时原样返回旧数组，让 React 直接跳过。
   */
  const handleSelectionChange = useCallback(
    ({ nodes: sel }: { nodes: { id: string }[] }) => {
      const ids = sel.map((n) => n.id);
      setSelectedIds((prev) =>
        prev.length === ids.length && prev.every((v, i) => v === ids[i]) ? prev : ids
      );
      // 单选才开属性面板；多选交给下面的批量操作条
      setSelectedId(sel.length === 1 ? sel[0].id : null);
    },
    []
  );

  /** 弹确认框，而不是直接删。检查器按钮、批量操作条与 Delete 键走同一条路径。 */
  const requestDelete = useCallback((ids: string[], edgeIds: string[] = []) => {
    const nodes = ids
      .map((id) => nodesRef.current.find((n) => n.id === id))
      .filter((n): n is CanvasNode => Boolean(n))
      .map((n) => ({ id: n.id, label: n.data.node.label }));
    // 只删连线不确认：连一条线两秒，删错重连即可，为它挡一次点击不值
    if (!nodes.length) return;
    setPendingDelete({ nodes, edges: edgeIds });
  }, []);

  const confirmDelete = useCallback(() => {
    if (!pendingDelete) return;
    snapshot();
    const nodeIds = new Set(pendingDelete.nodes.map((n) => n.id));
    const edgeIds = new Set(pendingDelete.edges);
    setNodes((nds) => nds.filter((n) => !nodeIds.has(n.id)));
    // 连带删掉与这些节点相连的连线；单独选中的连线也要删
    setEdges((eds) =>
      eds.filter(
        (e) => !edgeIds.has(e.id) && !nodeIds.has(e.source) && !nodeIds.has(e.target)
      )
    );
    clearSelection();
    setDirty(true);
    setPendingDelete(null);
  }, [pendingDelete, setNodes, setEdges, snapshot, clearSelection]);

  // 确认框的键盘路径：Esc 取消 / Enter 删除。
  // 用捕获阶段 + stopImmediatePropagation，抢在画布的全局快捷键之前。
  useEffect(() => {
    if (!pendingDelete) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        setPendingDelete(null);
      } else if (e.key === "Enter") {
        e.preventDefault();
        e.stopImmediatePropagation();
        confirmDelete();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [pendingDelete, confirmDelete]);

  /**
   * 关闭属性面板。选中态与画布节点的 selected 标记一起清
   * （见 clearSelection 的注释：只改本地 state 会被 React Flow 立刻回调盖回来）。
   */
  const closeInspector = clearSelection;

  /**
   * Esc 取消选择：框选出一片之后想放弃，第一反应就是按 Esc。
   * 焦点在输入框里时不接管（那里 Esc 有自己的含义）。
   * 删除确认框开着时不会走到这里——那个 handler 用捕获阶段 + 
   * stopImmediatePropagation 抢在前面。
   */
  useEffect(() => {
    if (!selectedIds.length) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      const el = e.target as HTMLElement | null;
      const tag = el?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || el?.isContentEditable) return;
      clearSelection();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selectedIds.length, clearSelection]);

  const onConnect = useCallback(
    (c: Connection) => {
      if (!c.source || !c.target || c.source === c.target) return;
      const label = (c.sourceHandle as string | undefined) ?? undefined;
      const id = `${c.source}::${label ?? "next"}::${c.target}`;
      // 重复连线不是编辑，别在撤销栈里留一帧空改动
      if (edgesRef.current.some((e) => e.id === id)) return;

      snapshot();
      setEdges((eds) => {
        if (eds.some((e) => e.id === id)) return eds;
        // 同一出口只允许一条边（条件节点的 true/false 各一条）
        const cleaned = eds.filter(
          (e) => !(e.source === c.source && (e.sourceHandle ?? undefined) === label)
        );
        return [...cleaned, buildEdge(id, c.source!, c.target!, label)];
      });
      setDirty(true);
    },
    [setEdges, snapshot]
  );

  // ---------------------------------------------------------------- 动作

  const build = useCallback(
    () => fromCanvas({ ...flow, entry: entryId, variables: params }, nodes, edges),
    [flow, entryId, params, nodes, edges]
  );

  /**
   * 保存。`silent` 给自动保存用：写盘成功不弹「已保存」，
   * 免得编辑过程中每停一下都在画布上闪一条提示。
   */
  const save = useCallback(
    async (opts?: { silent?: boolean }) => {
      const captured = build();
      setSaving(true);
      try {
        await onSave(captured);
        setDirty(false);
        failedSave.current = null;
        if (!opts?.silent) {
          setToast(t("已保存"));
          window.setTimeout(() => setToast(null), 1600);
        }
      } catch (e) {
        if (opts?.silent) failedSave.current = JSON.stringify(captured);
        setErrors([String(e)]);
      } finally {
        setSaving(false);
      }
    },
    [build, onSave, t]
  );

  /**
   * 自动保存：改动停下 800ms 后静默写盘。
   *
   * 以前只有 ⌘S / 「保存」按钮才写内容，编辑一半切去别的流程，回来发现改动
   * 全没了。坐标早就是自动保存的，内容没道理还要人记着按快捷键。
   * 用防抖而不是每次变更都写：拖拽、连续输入都会在短时间内触发很多次。
   */
  useEffect(() => {
    if (!dirty || saving) return;
    const pending = JSON.stringify(build());
    // 这份内容已经自动保存失败过：等用户改动（指纹变化）后再试
    if (failedSave.current === pending) return;
    const timer = window.setTimeout(() => void save({ silent: true }), 800);
    return () => window.clearTimeout(timer);
  }, [dirty, saving, build, save]);

  // ⌘S / Ctrl+S 保存。输入框里也接管——按保存时不该被"正在打字"拦住；
  // preventDefault 顺便挡掉 WebView 自带的"保存网页"。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.key.toLowerCase() !== "s") return;
      e.preventDefault();
      if (!saving) void save();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [save, saving]);

  const run = useCallback(async () => {
    try {
      // 断点一直生效：有断点就停在第一个断点（和 IDE 的 F5 一致），
      // 不该因为"这次点的是运行而不是调试"就把断点忽略掉。
      await onRun(build(), { dryRun, breakpoints });
      setDirty(false);
    } catch (e) {
      setErrors([String(e)]);
    }
  }, [build, onRun, dryRun, breakpoints]);

  /** 单步运行：第一个节点之前就停，之后每点一次「单步」走一个节点。 */
  const stepRun = useCallback(async () => {
    try {
      await onRun(build(), { dryRun, debug: true });
      setDirty(false);
    } catch (e) {
      setErrors([String(e)]);
    }
  }, [build, onRun, dryRun]);

  /**
   * 从某个节点起跑：跳过它全部上游，只调这一段。
   * 上游产生的变量会缺失，引擎会在日志第一行列出来——这是"只跑一段"的代价，
   * 说清楚比让用户在几步之后撞上"变量不存在"要好。
   */
  const runFrom = useCallback(
    async (nodeId: string) => {
      try {
        await onRun(build(), { startFrom: nodeId, dryRun, breakpoints });
        setDirty(false);
      } catch (e) {
        setErrors([String(e)]);
      }
    },
    [build, onRun, dryRun, breakpoints]
  );

  /**
   * 试跑一个节点：`startFrom = stopAfter = 该节点`。
   * 调一个 HTTP / 邮件节点时不用把后面的节点全跑一遍。
   */
  const runOne = useCallback(
    async (nodeId: string) => {
      try {
        await onRun(build(), {
          startFrom: nodeId,
          stopAfter: nodeId,
          dryRun,
        });
        setDirty(false);
      } catch (e) {
        setErrors([String(e)]);
      }
    },
    [build, onRun, dryRun]
  );

  const toggleBreakpoint = useCallback((nodeId: string) => {
    setBreakpoints((bps) =>
      bps.some((b) => b.node_id === nodeId)
        ? bps.filter((b) => b.node_id !== nodeId)
        : [...bps, { node_id: nodeId }]
    );
  }, []);


  const bpApi = useMemo<BreakpointApi>(
    () => ({
      has: (id: string) => breakpoints.some((b) => b.node_id === id),
      toggle: toggleBreakpoint,
      pausedAt: paused?.paused ? paused.node_id : null,
    }),
    [breakpoints, toggleBreakpoint, paused]
  );

  const validate = useCallback(async () => {
    const local: string[] = [];

    for (const n of nodes) {
      const spec = specOf(n.data.node.type);
      // 按第一个 target 字段校验：拖拽节点的起点是 from，不是 target
      const tf = spec.fields.find((f) => f.kind === "target");
      if (tf) {
        const t = n.data.node[tf.key] as
          | { selector?: { candidates?: unknown[] } }
          | undefined;
        if (!t?.selector?.candidates?.length) {
          local.push(`「${n.data.node.label}」还没配置目标元素，运行时会定位失败`);
        }
      }
    }

    const targets = new Set(edges.map((e) => e.target));
    for (const n of nodes) {
      if (n.id !== entryId && !targets.has(n.id)) {
        local.push(`「${n.data.node.label}」没有上游连线，永远不会被执行`);
      }
    }

    const remote = await onValidate(build());
    setErrors([...local, ...remote]);
  }, [build, onValidate, nodes, edges, entryId]);

  // ---------------------------------------------------------------- 渲染

  return (
    <div className="canvas-layout">
      <div className="canvas-main">
        <div className="canvas-toolbar">
          {/* 主页按钮：画布模式下侧边栏被节点库占用，这是回到概览主页的显眼入口 */}
          {onNav && (
            <Button
              size="sm"
              variant="ghost"
              className="shrink-0"
              title={t("回到概览主页")}
              aria-label={t("回到概览主页")}
              onClick={() => onNav("dashboard")}
            >
              <Icon name="grid" size={14} strokeWidth={2} />
            </Button>
          )}
          {/* 导航入口收进这个 ☰ 菜单（概览之外的所有页面） */}
          {onNav && (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button
                  size="sm"
                  variant="ghost"
                  className="shrink-0"
                  title={t("导航：概览 / RPABot / 模板库 / 录制器 / 定时任务 / 插件市场 / 拾取器 / 全局变量 / 设置")}
                  aria-label={t("导航")}
                >
                  <Icon name="collapse" size={14} strokeWidth={2} />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="start">
                <DropdownMenuItem onSelect={() => onNav("dashboard")}>
                  <Icon name="grid" size={12} strokeWidth={1.9} />
                  <span>{t("概览")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onNav("rpabot")}>
                  <Icon name="robot" size={12} strokeWidth={1.9} />
                  <span>{t("RPABot")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onNav("templates")}>
                  <Icon name="layers" size={12} strokeWidth={1.9} />
                  <span>{t("模板库")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onNav("recorder")}>
                  <Icon name="record" size={12} strokeWidth={1.9} />
                  <span>{t("录制器")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onNav("schedules")}>
                  <Icon name="clock" size={12} strokeWidth={1.9} />
                  <span>{t("定时任务")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onNav("market")}>
                  <Icon name="plug" size={12} strokeWidth={1.9} />
                  <span>{t("插件市场")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onNav("inspector")}>
                  <Icon name="crosshair" size={12} strokeWidth={1.9} />
                  <span>{t("拾取器")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onNav("globals")}>
                  <Icon name="variable" size={12} strokeWidth={1.9} />
                  <span>{t("全局变量")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onNav("settings")}>
                  <Icon name="settings" size={12} strokeWidth={1.9} />
                  <span>{t("设置")}</span>
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  onSelect={() => {
                    if (hasLink(LINKS.docs)) void api.openExternal(LINKS.docs).catch(() => {});
                  }}
                >
                  <Icon name="book" size={12} strokeWidth={1.9} />
                  <span>{t("使用文档")}</span>
                </DropdownMenuItem>
                <DropdownMenuItem
                  onSelect={() => {
                    if (hasLink(LINKS.repo)) void api.openExternal(LINKS.repo).catch(() => {});
                  }}
                >
                  <Icon name="github" size={12} strokeWidth={1.9} />
                  <span>{t("GitHub 仓库")}</span>
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          )}
          <span className="canvas-title">{flow.name}</span>
          {dirty && (
            <Badge variant="outline" className="border-[var(--warn)]/30 bg-[var(--warn-soft)] text-[var(--warn)]">
              <span className="dot" />
              {t("未保存")}
            </Badge>
          )}
          <div className="spacer" />
          <span className="faint tiny" style={{ marginRight: 2 }}>
            {t("{n} 节点 · {e} 连线", { n: nodes.length, e: edges.length })}
          </span>
          {/* 撤销/重做只放图标：工具栏已经有 6 个按钮，再写两个字会挤到换行。
              键盘路径（⌘Z / ⇧⌘Z）才是主入口，按钮是可发现性的兜底。 */}
          <Button
            size="icon-sm"
            variant="ghost"
            onClick={undo}
            disabled={!canUndo}
            title={t("撤销（⌘Z）")}
            aria-label={t("撤销")}
          >
            <Icon name="undo" size={13} strokeWidth={2} />
          </Button>
          <Button
            size="icon-sm"
            variant="ghost"
            onClick={redo}
            disabled={!canRedo}
            title={t("重做（⇧⌘Z）")}
            aria-label={t("重做")}
          >
            <Icon name="redo" size={13} strokeWidth={2} />
          </Button>
          <Button
            size="sm"
            variant="outline"
            onClick={() => setParamsOpen(true)}
            title={t("流程入参：运行时弹窗填，webhook / 链接按名注入")}
          >
            <Icon name="variable" size={12} strokeWidth={2.2} />
            {t("入参")}
            {params.length > 0 && (
              <span className="faint tiny" style={{ marginLeft: 3 }}>
                {params.length}
              </span>
            )}
          </Button>
          <Button size="sm" variant="outline" onClick={validate}>
            <Icon name="check" size={12} strokeWidth={2.2} />
            {t("校验")}
          </Button>
          <Button
            size="sm"
            variant={histOpen ? "secondary" : "outline"}
            onClick={onOpenHistory}
            title={t("版本历史：每次保存自动存一份，可随时回退")}
          >
            <Icon name="history" size={12} strokeWidth={2.2} />
            {t("历史")}
          </Button>
          <Button
            size="sm"
            variant="outline"
            className={dryRun ? WARN : undefined}
            onClick={() => setDryRun((v) => !v)}
            title={t("演练：只解析目标，不真的点击 / 输入 / 写文件")}
          >
            <Icon name="shield" size={12} />
            {dryRun ? t("演练中") : t("演练")}
          </Button>
          <Button size="sm" variant="outline" onClick={() => void save()} disabled={saving || !dirty}>
            <Icon name="save" size={12} />
            {saving ? t("保存中") : t("保存")}
          </Button>
          {/* 单步调试：一步一步跑，每点一次走一个节点。
              以前只有图标，用户反馈"找不到调试入口"，所以补上两个字。 */}
          {!running && (
            <Button
              size="sm"
              variant="outline"
              onClick={stepRun}
              title={t("单步调试：在第一个节点前停下，之后每点一次「单步」走一个节点，画布会高亮当前节点")}
            >
              <Icon name="step" size={13} strokeWidth={2} />
              {t("单步")}
            </Button>
          )}
          {/* 唯一那颗实心按钮留给"运行"——它才是这一屏真正要用户做的动作。
              实心按钮用品牌靛蓝（Button 的 default 变体）；
              演练模式换琥珀色，和真跑一眼分得开。 */}
          <Button
            size="sm"
            className={dryRun ? WARN : undefined}
            onClick={run}
            disabled={running}
          >
            <Icon name="play" size={10} strokeWidth={2.6} />
            {running ? t("运行中") : dryRun ? t("演练运行") : t("运行")}
          </Button>
          {/* 只有运行中才出现「停止」。常驻一个灰按钮会让工具栏更吵，
              而且"点了没反应"比"看不到按钮"更糟。 */}
          {running && onStop && (
            <Button
              size="sm"
              variant="ghost"
              className="text-[var(--danger)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
              onClick={onStop}
              disabled={stopping}
              title={t("在当前节点执行完后停下（正在进行的单次系统调用不会被打断）")}
            >
              <Icon name="stop" size={11} strokeWidth={2.2} />
              {stopping ? t("中止中…") : t("停止")}
            </Button>
          )}
        </div>

        {errors.length > 0 && (
          <Alert variant="destructive" className="mt-2.5 mx-3">
            <Icon name="alert" size={14} />
            <div>
              <strong>{t("流程有问题")}</strong>
              <ul style={{ margin: "4px 0 0", paddingLeft: 18 }}>
                {errors.map((e, i) => (
                  <li key={i}>{e}</li>
                ))}
              </ul>
              <Button
                size="xs"
                variant="ghost"
                className="mt-1.5 ml-[-9px] text-[var(--danger)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                onClick={() => setErrors([])}
              >
                {t("知道了")}
              </Button>
            </div>
          </Alert>
        )}

        {/* 断点暂停时的操作条。放在画布上方而不是工具栏里：
            暂停是一个"需要你看一眼"的状态，藏在按钮堆里会被当成没反应。 */}
        {paused?.paused && (
          <div className="pause-banner">
            <Badge variant="outline" className="border-[var(--warn)]/30 bg-[var(--warn-soft)] text-[var(--warn)]">
              <span className="dot" />
              {t("已暂停")}
            </Badge>
            <span className="small">
              {t("停在「{name}」执行之前", {
                name: pausedNodeLabel(nodes, paused.node_id),
              })}
            </span>
            <div className="spacer" />
            <VarChips vars={paused.variables} />
            {onSetVar && <PauseVarEditor onSet={onSetVar} />}
            {/* 「继续」和「运行」是同一个动作的两个入口（暂停后恢复 / 从头跑），
                所以用同一颗品牌靛蓝实心按钮，视觉上就是"接着跑"。 */}
            <Button size="sm" onClick={onResume}>
              <Icon name="play" size={10} strokeWidth={2.6} />
              {t("继续")}
            </Button>
            <Button size="sm" variant="outline" onClick={onStep}>
              <Icon name="arrow-right" size={12} strokeWidth={2.2} />
              {t("单步")}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              className="text-[var(--danger)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
              onClick={onStop}
            >
              <Icon name="stop" size={11} strokeWidth={2.2} />
              {t("停止")}
            </Button>
            {breakpoints.length > 0 && (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => setBreakpoints([])}
                title={t("删掉所有断点，下次运行就不再停")}
              >
                {t("清除断点")}
              </Button>
            )}
          </div>
        )}

        <div
          className={`canvas-flow${spaceHeld ? " selecting" : ""}`}
          // 右键拖动现在是平移。不拦掉 contextmenu 的话，一松手就弹系统菜单，
          // 平移完还得多按一次 Esc。画布上没有自定义右键菜单，直接吃掉。
          onContextMenu={(e) => e.preventDefault()}
        >
          <ErrorBoundary
            // 画布整体崩了就降级成 JSON 只读视图：数据必须能交到用户手里
            fallback={() => (
              <CanvasFallback dump={() => JSON.stringify(build(), null, 2)} />
            )}
          >
          <RunFromContext.Provider value={running ? null : runFrom}>
          <BreakpointContext.Provider value={bpApi}>
          <RunCursorContext.Provider value={cursor}>
          <ReactFlow
            nodes={nodes}
            edges={edges}
            nodeTypes={nodeTypes}
            onNodesChange={(ch) => {
              // Delete 键删节点走的是这条通道（不经过 deleteNode），
              // 所以快照要在这里补一次，且必须在应用变更之前
              if (ch.some((c) => c.type === "remove")) snapshot();
              onNodesChange(ch);
              // 拖动节点不再算"未保存"：坐标已经在 persistLayout 里自动落盘，
              // 让角标一直写着「未保存」反而误导用户去按保存。
              // 只有宿主没给 onSaveLayout（拿不到自动保存能力）时才退回旧行为。
              if (ch.some((c) => c.type === "remove")) setDirty(true);
              else if (!onSaveLayout && ch.some((c) => c.type === "position")) setDirty(true);
            }}
            onEdgesChange={(ch) => {
              if (ch.some((c) => c.type === "remove")) snapshot();
              onEdgesChange(ch);
              setDirty(true);
            }}
            // 删除前先弹确认框。返回 false 拦住 React Flow 的默认删除，
            // 确认后再由 confirmDelete 统一改状态（这样快照/连线清理只写一遍）。
            onBeforeDelete={async ({ nodes: delNodes, edges: delEdges }) => {
              if (!delNodes.length) return true; // 只删连线：不拦
              requestDelete(
                delNodes.map((n) => n.id),
                delEdges.map((e) => e.id)
              );
              return false;
            }}
            // 拖拽过程中会连发几十次 position 变更，只在开始时记一帧。
            // 多选整体移动也走这里：拖任意一个选中节点，React Flow 会带着
            // 其余选中节点一起走，撤销栈只需要一帧。
            onNodeDragStart={() => snapshot()}
            // 松手立刻存坐标：从 React Flow 自己的 store 取（state 可能还差一帧）
            onNodeDragStop={() => persistLayout(rf.getNodes() as CanvasNode[])}
            onConnect={onConnect}
            onSelectionChange={handleSelectionChange}
            // ---- 框选 / 平移的手势分配 ----
            // 直接拖 = 平移，空格 + 拖 = 框选。
            //
            // 这么分是因为平移是高频无意识动作（看流程时手一直在拖），
            // 框选是低频有意识动作——低频的加一个修饰键不心疼，高频的加了
            // 就变成"每次挪视角都要按空格"。中键 / 右键拖动同样能平移。
            //
            // 关键点：`selectionKeyCode` 一按下，React Flow 内部会把传给
            // XYPanZoom 的 panOnDrag 置 false（源码里是
            // `panOnDrag: !selectionKeyPressed && panOnDrag`），所以空格按住时
            // 左键拖不会既平移又框选。`panActivationKeyCode` 默认也是 Space，
            // 那会让空格同时具备"激活平移"的含义，必须显式关掉。
            selectionOnDrag={false}
            selectionKeyCode="Space"
            panActivationKeyCode={null}
            panOnDrag
            // Partial = 框碰到就算选中。Full（整块包住才算）在节点大小不一时
            // 经常"明明框住了却没选上"，手感差很多。
            selectionMode={SelectionMode.Partial}
            // ⌘/Ctrl 点击加选是 React Flow 默认；再补 Shift——
            // 从别的软件过来的人几乎都会先按 Shift。
            multiSelectionKeyCode={["Meta", "Control", "Shift"]}
            deleteKeyCode={["Backspace", "Delete"]}
            fitView
            // padding 是「按较长边比例留白」，0.25 会让三五个节点的流程缩到 0.5 倍左右，
            // 小流程打开就一片空旷。0.12 刚好留出视觉呼吸感又不至于缩得太小。
            fitViewOptions={{ padding: 0.12, maxZoom: 1 }}
            minZoom={0.25}
            maxZoom={1.8}
            proOptions={{ hideAttribution: true }}
            defaultEdgeOptions={{ type: "smoothstep" }}
          >
            <Background variant={BackgroundVariant.Dots} gap={16} size={1} color="#dcdce2" />
            <Controls showInteractive={false} position="bottom-left" />
          </ReactFlow>
          </RunCursorContext.Provider>
          </BreakpointContext.Provider>
          </RunFromContext.Provider>
          </ErrorBoundary>

          {toast && <div className="canvas-toast">{toast}</div>}

          {paramsOpen && (
            <ParamsDialog
              params={params}
              onClose={(next) => {
                setParamsOpen(false);
                if (next) {
                  setParams(next);
                  setDirty(true); // build() 里已带上，提示用户别忘了保存
                }
              }}
            />
          )}

          {/* 多选：底部一条批量操作条。只在多选时出现——
              单选走属性面板，两个浮层同时压着画布谁也看不清。 */}
          {selectedIds.length > 1 ? (
            <div className="multi-bar">
              <span className="multi-bar-count">
                {t("已选 {n} 个节点", { n: selectedIds.length })}
              </span>
              <span className="multi-bar-hint">{t("拖动任一节点可整体移动")}</span>
              <div className="spacer" />
              <Button
                size="sm"
                variant="ghost"
                className="text-[var(--danger)] hover:bg-[var(--danger-soft)] hover:text-[var(--danger)]"
                onClick={() => requestDelete(selectedIds)}
                title={t("删除所选（Delete）")}
              >
                <Icon name="trash" size={11} strokeWidth={2.2} />
                {t("删除所选")}
              </Button>
              <Button size="sm" variant="ghost" onClick={clearSelection}>
                {t("取消选择")}
              </Button>
            </div>
          ) : (
            // 手势换了之后必须有个地方说清楚，否则没人会想到框选要先按空格
            <div className="canvas-tip">
              {t("框选：按住空格拖动 · 平移：直接拖动（或中键 / 右键）")}
            </div>
          )}
        </div>
      </div>

      {/* 删除确认。放在画布根节点上，盖住属性面板与工具栏 */}
      <AlertDialog
        open={!!pendingDelete}
        onOpenChange={(open) => {
          if (!open) setPendingDelete(null);
        }}
      >
        <AlertDialogContent
          className="max-w-[440px] gap-0 rounded-[12px] border border-[var(--line)] bg-[var(--panel)] p-0"
          onOpenAutoFocus={(e) => e.preventDefault()}
        >
          <AlertDialogHeader className="px-5 pt-5">
            <AlertDialogTitle className="text-[13px] font-medium text-[var(--ink)]">
              {pendingDelete && pendingDelete.nodes.length > 1
                ? t("删除 {n} 个节点？", { n: pendingDelete.nodes.length })
                : t("删除节点？")}
            </AlertDialogTitle>
            <div className="confirm-list mt-2 flex flex-wrap gap-1">
              {pendingDelete?.nodes.slice(0, 8).map((n) => (
                <span className="confirm-chip" key={n.id}>
                  {n.label}
                </span>
              ))}
              {pendingDelete && pendingDelete.nodes.length > 8 && (
                <span className="confirm-chip">+{pendingDelete.nodes.length - 8}</span>
              )}
            </div>
            <p className="small faint confirm-tip mt-2">
              {t("与它们相连的连线也会一起删除。删错了可以按 ⌘Z 撤销。")}
            </p>
          </AlertDialogHeader>
          <AlertDialogFooter className="mt-3 gap-2 px-5 pb-5">
            <AlertDialogCancel
              className="h-[26px] rounded-[8px] border border-[var(--line-2)] bg-[var(--panel)] px-[11px] text-[12px] font-medium text-[var(--ink)] shadow-none hover:bg-[var(--panel-2)]"
              onClick={() => setPendingDelete(null)}
            >
              {t("取消")}
            </AlertDialogCancel>
            <AlertDialogAction
              className="h-[26px] rounded-[8px] bg-destructive px-[11px] text-[12px] font-medium text-white shadow-none hover:bg-[var(--danger-fill)]"
              onClick={(e) => {
                e.preventDefault();
                confirmDelete();
              }}
            >
              {t("删除")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      {selected && (
        <NodeInspector
          node={selected.data.node}
          apps={apps}
          // 自己不在候选里：调自己必然无限递归
          flows={flows.filter((f) => f.id !== flow.id)}
          varNames={flowVars}
          isEntry={selected.id === entryId}
          onChange={(patch) => patchNode(selected.id, patch)}
          onDelete={() => requestDelete([selected.id])}
          onRunNode={() => runOne(selected.id)}
          onSetEntry={() => {
            snapshot();
            setEntryId(selected.id);
            setDirty(true);
          }}
          bp={breakpoints.find((b) => b.node_id === selected.id) ?? null}
          onBpSet={(spec) => {
            // 断点存 localStorage、不进流程 JSON：编辑它不影响"未保存"标记
            setBreakpoints((bps) => {
              const rest = bps.filter((b) => b.node_id !== selected.id);
              return spec ? [...rest, spec] : rest;
            });
          }}
          onClose={closeInspector}
        />
      )}
    </div>
  );
}

/** 暂停时改变量：名字 + 值两个小输入框，回车或点按钮生效 */
function PauseVarEditor({ onSet }: { onSet: (name: string, value: string) => void }) {
  const { t } = useI18n();
  const [name, setName] = useState("");
  const [value, setValue] = useState("");
  const submit = () => {
    if (!name.trim()) return;
    onSet(name.trim(), value);
    setName("");
    setValue("");
  };
  return (
    <span className="row" style={{ gap: 4, alignItems: "center" }}>
      <Input
        className="mono"
        style={{ width: 110, height: 26, fontSize: 11 }}
        placeholder={t("变量名")}
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      <Input
        style={{ width: 150, height: 26, fontSize: 11 }}
        placeholder={t("新值（数字/true 自动识别）")}
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") submit();
        }}
      />
      <Button size="sm" variant="outline" onClick={submit} title={t("下次放行时生效")}>
        {t("改变量")}
      </Button>
    </span>
  );
}

// ---------------------------------------------------------------- 断点存储

const BP_KEY = "macrpa.breakpoints";

/**
 * 断点规格。localStorage 里可能还躺着旧版的 id 数组——
 * 读到就当成"无条件普通断点"迁移过来，不丢用户点过的点。
 */
function loadBreakpoints(flowId: string): BreakpointSpec[] {
  try {
    const all = JSON.parse(localStorage.getItem(BP_KEY) ?? "{}") as Record<string, unknown>;
    const list = all[flowId];
    if (!Array.isArray(list)) return [];
    return list.flatMap((x): BreakpointSpec[] => {
      if (typeof x === "string") return [{ node_id: x }];
      if (x && typeof x === "object" && typeof (x as BreakpointSpec).node_id === "string") {
        return [x as BreakpointSpec];
      }
      return [];
    });
  } catch {
    return [];
  }
}

function saveBreakpoints(flowId: string, bps: BreakpointSpec[]) {
  try {
    const all = JSON.parse(localStorage.getItem(BP_KEY) ?? "{}") as Record<string, unknown>;
    if (bps.length) all[flowId] = bps;
    else delete all[flowId];
    localStorage.setItem(BP_KEY, JSON.stringify(all));
  } catch {
    // 隐私模式下 localStorage 会抛异常——断点丢一次不该挡住运行，静默即可
  }
}

/** 暂停条上的节点名。节点可能刚被删掉，那就退回显示 id。 */
function pausedNodeLabel(nodes: CanvasNode[], id: string | null): string {
  if (!id) return "未知节点";
  return nodes.find((n) => n.id === id)?.data.node.label ?? id;
}

// ---------------------------------------------------------------- 辅助

/**
 * 画布布局的指纹：只有坐标参与，选中态 / 运行高亮都不算变化。
 *
 * 取整后再拼，是因为拖拽过程会产生 123.4567 这种小数；
 * 而这些值的唯一用途是"和上次写盘的那份比一比"，亚像素差别没有意义。
 */
function layoutSignature(nodes: CanvasNode[]): string {
  return nodes
    .map((n) => `${n.id}:${Math.round(n.position.x)},${Math.round(n.position.y)}`)
    .join("|");
}

function buildEdge(id: string, source: string, target: string, label?: string): RFEdge {
  const color =
    label === "true"
      ? "#34a853"
      : label === "false"
      ? "#d13b30"
      : label === "body"
      ? "#8b5cf6"
      : "#b9b9c0";

  const text =
    label === "true" ? "是" : label === "false" ? "否" : label === "body" ? "循环体" : undefined;

  return {
    id,
    source,
    target,
    sourceHandle: label,
    label: text,
    type: "smoothstep",
    style: { stroke: color, strokeWidth: 1.6 },
    labelStyle: { fontSize: 11, fill: color },
    labelBgStyle: { fill: "#ffffff", fillOpacity: 0.9 },
    labelBgPadding: [4, 2],
    labelBgBorderRadius: 3,
  };
}

export type { FlowEdge };
