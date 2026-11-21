import {
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import { addableCount, groupedSpecs, POPULAR_TYPES } from "../../lib/nodeCatalog";
import { customNodesVersion, subscribeCustomNodes } from "../../lib/customNodes";
import { pinyinIndex } from "../../lib/pinyin";
import { t, useI18n } from "../../lib/i18n";
import { api } from "../../lib/api";
import { MCP_PRESETS, type McpPresetTool } from "../../lib/mcpPresets";
import type { McpOption } from "../../lib/types";
import Icon from "../../components/Icon";
import FlowFiles from "./FlowFiles";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";

interface Props {
  /** data 是预填字段（「已安装插件」用它把 server / tool / args 一次写好） */
  onAdd: (type: string, data?: Record<string, unknown>) => void;
  /** 当前打开的流程名：顶部「当前流程卡」显示它（null = 没有打开任何流程） */
  currentFlowName?: string | null;
  /**
   * 拖到画布松手。坐标是**屏幕坐标**，由画布换算成 flow 坐标——
   * 面板拿不到 React Flow 的 viewport，也不该拿。
   */
  onDropAt?: (
    type: string,
    clientX: number,
    clientY: number,
    data?: Record<string, unknown>
  ) => void;
  /** 「文件」页签：当前打开的流程（树里高亮） */
  selectedFlowId?: string | null;
  onOpenFlow?: (id: string) => void;
  /** 流程列表的版本标记，变了就重新拉目录树 */
  flowsVersion?: string;
  /** 目录树里删了文件夹 / 换了工作目录 → 外层刷新流程列表 */
  onFlowsChanged?: () => void;
}

type Tab = "all" | "popular";

/** 当前流程卡是否展开（展开后显示完整文件树） */
const LS_FILES_OPEN = "macrpa.palette.files-open";

function initialFilesOpen(): boolean {
  try {
    return localStorage.getItem(LS_FILES_OPEN) === "1";
  } catch {
    return false;
  }
}


/** 移动多少像素才算「拖」，低于它仍然当点击 */
const DRAG_THRESHOLD = 4;

interface DragState {
  type: string;
  label: string;
  color: string;
  x0: number;
  y0: number;
  active: boolean;
  data?: Record<string, unknown>;
}

/** 「已安装插件」里的一行：一个服务的一个工具 */
interface PluginItem {
  key: string;
  /** 画布上显示的名字 */
  label: string;
  server: string;
  tool: string;
  /** 预填的 JSON 参数（按工具 schema 的必填项生成） */
  args: string;
  hint: string;
}

/** 单个 Schema 属性的示例值：枚举取首项，其次 default / example，最后按类型给空值 */
function sampleOf(prop: Record<string, unknown> | undefined): unknown {
  const p = prop ?? {};
  if (Array.isArray(p.enum) && p.enum.length > 0) return p.enum[0];
  if (p.default !== undefined) return p.default;
  if (Array.isArray(p.examples) && p.examples.length > 0) return p.examples[0];
  if (p.example !== undefined) return p.example;
  const type = Array.isArray(p.type) ? p.type[0] : p.type;
  switch (type) {
    case "number":
    case "integer":
      return 0;
    case "boolean":
      return false;
    case "array": {
      const items = p.items as Record<string, unknown> | undefined;
      return items ? [sampleOf(items)] : [];
    }
    case "object":
      return {};
    default:
      return "";
  }
}

/**
 * 按工具 Schema 生成初始参数：**所有声明的参数都放进去**。
 *
 * 只取 `required` 是不够的——很多工具（tavily-search 就是一例）的 required
 * 为空，列表里就只剩一个 `{}`，用户反而不知道能填什么。可选参数给占位值，
 * 不想要就删掉那一行。
 *
 * 返回 null 表示这个工具没有声明任何参数（服务端 schema 是空对象）。
 */
function schemaArgs(schema: Record<string, unknown> | undefined): Record<string, unknown> | null {
  const props = (schema?.properties ?? {}) as Record<string, Record<string, unknown>>;
  const names = Object.keys(props);
  if (names.length === 0) return null;
  const required = Array.isArray(schema?.required) ? (schema!.required as string[]) : [];
  const ordered = [
    ...required.filter((n) => n in props),
    ...names.filter((n) => !required.includes(n)),
  ];
  const out: Record<string, unknown> = {};
  for (const name of ordered) out[name] = sampleOf(props[name]);
  return out;
}

function presetTool(server: string, tool: string): McpPresetTool | undefined {
  return MCP_PRESETS[server]?.find((p) => p.name === tool);
}

/**
 * Schema 里给不出好值的字段（字符串占位是空串、数组是空数组），
 * 用文档示例补上——用户拖出来就能直接点运行，改值即可。
 * 只补 Schema 里也声明过的键，不会凭空加参数。
 */
function withPreset(
  args: Record<string, unknown>,
  preset: Record<string, unknown> | undefined
): Record<string, unknown> {
  if (!preset) return args;
  const out = { ...args };
  for (const [k, v] of Object.entries(preset)) {
    if (!(k in out)) continue;
    const cur = out[k];
    const blank = cur === "" || cur === null || (Array.isArray(cur) && cur.length === 0);
    if (blank) out[k] = v;
  }
  return out;
}

/**
 * 把已安装的插件摊成可点的节点。
 *
 * 为什么不是「一个服务一个节点」：真正决定参数的是工具，
 * 用户要的是「点一下就在画布上拿到填好 server / tool / args 的节点」，
 * 而不是再加一个还得自己选工具的空壳。
 *
 * 参数来源按优先级：服务端真实 Schema（+ 文档示例补空位）→ 内置示例 → `{}`。
 */
function pluginItems(opts: McpOption[]): PluginItem[] {
  const out: PluginItem[] = [];
  for (const o of opts) {
    const presets = MCP_PRESETS[o.id] ?? [];
    if (o.tools.length === 0) {
      // 没点过「测试连接」：用内置示例保证"装上就能拖、参数不是空的"
      if (presets.length > 0) {
        for (const p of presets) {
          out.push({
            key: `${o.id}::${p.name}`,
            label: p.name,
            server: o.id,
            tool: p.name,
            args: JSON.stringify(p.args, null, 2),
            hint: p.what,
          });
        }
      } else {
        out.push({
          key: `${o.id}::`,
          label: o.name,
          server: o.id,
          tool: "",
          args: "{}",
          hint: t("尚未探测到工具：到插件市场点「测试连接」，这里会列出每个工具"),
        });
      }
      continue;
    }
    for (const tool of o.tools) {
      const preset = presetTool(o.id, tool.name);
      const args = withPreset(schemaArgs(tool.schema) ?? preset?.args ?? {}, preset?.args);
      out.push({
        key: `${o.id}::${tool.name}`,
        label: tool.name,
        server: o.id,
        tool: tool.name,
        args: JSON.stringify(args, null, 2),
        hint: tool.description || t("插件「{name}」的工具", { name: o.name }),
      });
    }
  }
  return out;
}


/**
 * 节点面板。
 *
 * 拖拽**不用 HTML5 Drag & Drop**：WKWebView（Tauri 的 webview）里
 * `draggable` 元素经常根本不触发 `dragstart`，`dataTransfer` 在 drop 阶段
 * 也常读回空串。之前几版都在这个坑里打转——Chrome 里能拖，打包后拖不动。
 *
 * 现在用**鼠标事件 + 矩形判断**：
 * - `mousedown` 记录起点，移动超过阈值进入拖拽，画一张跟着指针的幽灵卡片；
 * - `mouseup`（**捕获阶段**，画布内部的 stopPropagation 拦不住）时用
 *   画布的 `getBoundingClientRect()` 判断落点；
 * - 不用 `elementFromPoint().closest()`：只要指针底下有任何一个覆盖层，
 *   判断就会失败，症状正是「拖得动、松手放不下」。
 */
export default function NodePalette({
  onAdd,
  onDropAt,
  selectedFlowId,
  onOpenFlow,
  flowsVersion,
  onFlowsChanged,
  currentFlowName,
}: Props) {
  const { t } = useI18n();
  const [filesOpen, setFilesOpen] = useState(initialFilesOpen);
  const [q, setQ] = useState("");
  const [tab, setTab] = useState<Tab>("all");
  // 分类默认全部折叠：118 个节点一次性铺开时，用户得从头扫到尾才找得到，
  // 先给分类标题、点开再看具体节点；有搜索词时一律展开。
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>(() => ({
    // 「已安装插件」和节点分类一样默认收起，用户点标题才展开
    __plugins: true,
    ...Object.fromEntries(groupedSpecs().map((g) => [g.category, true])),
  }));
  // 「已安装插件」：服务与工具清单来自插件市场，装了什么这里就有什么。
  // 拉失败（比如 Web 预览没有后端）就当没装，不影响普通节点。
  const [mcpOpts, setMcpOpts] = useState<McpOption[]>([]);
  useEffect(() => {
    let alive = true;
    const pull = () => {
      api
        .mcpOptions()
        .then((o) => {
          if (alive) setMcpOpts(o);
        })
        .catch(() => {});
    };
    pull();
    // 插件市场里装了 / 删了 / 探测出新工具都会广播这个事件，
    // 只在挂载时拉一次的话，用户装完插件回到画布会看到空列表。
    window.addEventListener("macrpa:mcp-changed", pull);
    return () => {
      alive = false;
      window.removeEventListener("macrpa:mcp-changed", pull);
    };
  }, []);
  const [ghost, setGhost] = useState<
    { label: string; color: string; x: number; y: number; over: boolean } | null
  >(null);

  const drag = useRef<DragState | null>(null);
  /** 拖完紧跟着会派发一次 click，不压掉就会「拖一个、点一个」加两个节点 */
  const swallowClick = useRef(false);

  const keyword = q.trim().toLowerCase();
  // 自定义节点是运行时注册进目录的：版本变了就得重算分组，
  // 否则用户刚在设置里加完节点，回到面板还是看不到
  const catalogVersion = useSyncExternalStore(subscribeCustomNodes, customNodesVersion);

  const groups = useMemo(
    () =>
      groupedSpecs()
        .map((g) => ({
          ...g,
          items: g.items.filter((s) => {
            if (tab === "popular" && !POPULAR_TYPES.includes(s.type)) return false;
            if (!keyword) return true;
            if (s.label.toLowerCase().includes(keyword)) return true;
            // 英文界面下用户会用英文名搜，两套名字都参与匹配
            if (t(s.label).toLowerCase().includes(keyword)) return true;
            if (s.type.toLowerCase().includes(keyword)) return true;
            // 拼音三路：全拼（duqu）、首字母（dq）、中英混排（dkapp）
            const py = pinyinIndex(s.label);
            return py.full.includes(keyword) || py.initials.includes(keyword);
          }),
        }))
        .filter((g) => g.items.length > 0),
    [keyword, tab, catalogVersion]
  );

  const total = groups.reduce((n, g) => n + g.items.length, 0);
  const shown = tab === "popular" || keyword ? total : addableCount();

  // 插件列表跟着搜索词过滤：搜「sqlite」「查询」都能定位到具体工具
  const plugins = useMemo(() => {
    const all = pluginItems(mcpOpts);
    if (!keyword) return all;
    return all.filter(
      (p) =>
        p.label.toLowerCase().includes(keyword) ||
        p.server.toLowerCase().includes(keyword) ||
        p.hint.toLowerCase().includes(keyword)
    );
  }, [mcpOpts, keyword]);
  const pluginsCollapsed = !keyword && collapsed.__plugins;

  // ---------------------------------------------------------------- 指针拖拽

  useEffect(() => {
    const canvasEl = () => document.querySelector<HTMLElement>(".canvas-flow");

    /**
     * 用**矩形包含**判断落点，而不是 `elementFromPoint().closest()`。
     *
     * 后者要求"指针底下的那个元素恰好能顺着祖先走到画布"，一旦中间有任何
     * 覆盖层（滚动容器、隐藏的 overlay、拖拽幽灵、React Flow 自己的 pane）
     * 就会判成"不在画布上"，表现正是**拖得动、松手放不下**。
     * 矩形判断只看几何位置，不依赖 DOM 层级。
     */
    const inCanvas = (x: number, y: number) => {
      const r = canvasEl()?.getBoundingClientRect();
      return !!r && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
    };

    const move = (e: MouseEvent) => {
      const d = drag.current;
      if (!d) return;
      if (!d.active) {
        if (Math.hypot(e.clientX - d.x0, e.clientY - d.y0) < DRAG_THRESHOLD) return;
        d.active = true;
        swallowClick.current = true;
        document.body.classList.add("node-dragging");
      }
      const over = inCanvas(e.clientX, e.clientY);
      canvasEl()?.classList.toggle("drop-target", over);
      setGhost({ label: d.label, color: d.color, x: e.clientX, y: e.clientY, over });
      // 拖拽期间不要选中文字（WebView 里默认会一路刷蓝）
      e.preventDefault();
    };

    const finish = (e: MouseEvent) => {
      const d = drag.current;
      drag.current = null;
      if (!d?.active) {
        setGhost(null);
        return;
      }
      document.body.classList.remove("node-dragging");
      canvasEl()?.classList.remove("drop-target");
      setGhost(null);

      if (inCanvas(e.clientX, e.clientY)) {
        onDropAt?.(d.type, e.clientX, e.clientY, d.data);
      }
      // click 紧跟 mouseup 同步派发；setTimeout(0) 的回调在它之后复位
      window.setTimeout(() => {
        swallowClick.current = false;
      }, 0);
    };

    const cancel = () => {
      if (!drag.current) return;
      drag.current = null;
      document.body.classList.remove("node-dragging");
      canvasEl()?.classList.remove("drop-target");
      setGhost(null);
      swallowClick.current = false;
    };

    window.addEventListener("mousemove", move);
    // mouseup 走**捕获**阶段：画布里的 pane / 节点会 stopPropagation，
    // 挂在冒泡阶段的话在画布上松手就收不到，等于"放不下"
    window.addEventListener("mouseup", finish, true);
    // 指针移出窗口再松开时收不到 mouseup，靠 blur 兜底清掉幽灵
    window.addEventListener("blur", cancel);
    return () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", finish, true);
      window.removeEventListener("blur", cancel);
      document.body.classList.remove("node-dragging");
      canvasEl()?.classList.remove("drop-target");
    };
  }, [onDropAt]);

  const beginDrag = (
    e: ReactMouseEvent<HTMLDivElement>,
    s: { type: string; label: string; unimplemented?: boolean },
    color: string,
    data?: Record<string, unknown>
  ) => {
    if (s.unimplemented || !onDropAt || e.button !== 0) return;
    drag.current = {
      type: s.type,
      label: t(s.label),
      color,
      x0: e.clientX,
      y0: e.clientY,
      active: false,
      data,
    };
  };

  const toggleFilesOpen = () => {
    setFilesOpen((v) => {
      try {
        localStorage.setItem(LS_FILES_OPEN, v ? "0" : "1");
      } catch {
        /* 隐私模式写不了，无所谓 */
      }
      return !v;
    });
  };

  return (
    <div className="palette">
      {/* 当前流程卡：流程上下文常驻，不再随页签消失。
          收起时只占一行（流程名），展开后是完整文件树——
          原「文件」页签的全部能力都在里面。 */}
      <div className="palette-flowcard">
        <button
          type="button"
          className="palette-flowcard-head"
          onClick={toggleFilesOpen}
          aria-expanded={filesOpen}
          title={filesOpen ? t("收起文件目录") : t("展开文件目录")}
        >
          <span
            className="palette-flowcard-caret"
            style={{
              transform: filesOpen ? "none" : "rotate(-90deg)",
              transition: "transform .2s cubic-bezier(.32,.72,0,1)",
            }}
            aria-hidden
          >
            <Icon name="chevron" size={11} strokeWidth={2.2} />
          </span>
          <span className="palette-flowcard-ico" aria-hidden>
            <Icon name="folder" size={12} strokeWidth={1.8} />
          </span>
          <span className="palette-flowcard-name">
            {currentFlowName ?? t("未选择流程")}
          </span>
        </button>
        <AnimatePresence initial={false}>
          {filesOpen && (
            <motion.div
              key="files"
              initial={{ height: 0, opacity: 0 }}
              animate={{ height: "auto", opacity: 1 }}
              exit={{ height: 0, opacity: 0 }}
              transition={{ duration: 0.2, ease: [0.32, 0.72, 0, 1] }}
              style={{ overflow: "hidden" }}
            >
              {/* 固定高度让文件树内部滚动，展开/收起动画可计算 */}
              <div className="palette-flowcard-files">
                <FlowFiles
                  selectedId={selectedFlowId ?? null}
                  onOpen={(id) => onOpenFlow?.(id)}
                  version={flowsVersion}
                  onChanged={onFlowsChanged}
                />
              </div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>

          <div className="palette-head">
        <div className="palette-search">
          <span className="palette-search-icon">
            <Icon name="search" size={12} />
          </span>
          <Input
            className="h-[29px] pl-[26px] text-[12.5px]"
            placeholder={t("搜索节点…（支持拼音 / 首字母）")}
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
        </div>

        <Tabs value={tab} onValueChange={(v) => setTab(v as Tab)}>
          <TabsList className="mt-2 w-full rounded-full">
            <TabsTrigger value="all" className="text-[12px]">
              {t("全部")}
            </TabsTrigger>
            <TabsTrigger value="popular" className="text-[12px]">
              {t("常用")}
            </TabsTrigger>
          </TabsList>
        </Tabs>
      </div>

      <div className="palette-scroll">
        {groups.length === 0 && <div className="empty">{t("没有匹配的节点")}</div>}
        {groups.map((g) => {
          const isCollapsed = !keyword && collapsed[g.category];
          return (
            <div key={g.category} className="palette-group">
              <button
                className="palette-group-title"
                onClick={() =>
                  setCollapsed((c) => ({ ...c, [g.category]: !c[g.category] }))
                }
              >
                <span className="palette-dot" style={{ background: g.color }} />
                {t(g.label)}
                <span className="palette-group-count">{g.items.length}</span>
                <span
                  className="palette-caret"
                  style={{
                    transform: isCollapsed ? "rotate(-90deg)" : "none",
                    transition: "transform .2s cubic-bezier(.32,.72,0,1)",
                  }}
                >
                  <Icon name="chevron" size={11} strokeWidth={2.2} />
                </span>
              </button>

              <AnimatePresence initial={false}>
                {!isCollapsed && (
                  <motion.div
                    key="body"
                    initial={{ height: 0, opacity: 0 }}
                    animate={{ height: "auto", opacity: 1 }}
                    exit={{ height: 0, opacity: 0 }}
                    transition={{ duration: 0.2, ease: [0.32, 0.72, 0, 1] }}
                    style={{ overflow: "hidden" }}
                  >
                    {g.items.map((s) => (
                      <div
                        key={s.type}
                        role="button"
                        tabIndex={s.unimplemented ? -1 : 0}
                        aria-disabled={s.unimplemented}
                        className={`palette-item ${s.unimplemented ? "is-soon" : ""}`}
                        onMouseDown={(e) => beginDrag(e, s, g.color)}
                        onClick={() => {
                          if (swallowClick.current) return;
                          if (!s.unimplemented) onAdd(s.type);
                        }}
                        onKeyDown={(e) => {
                          if (!s.unimplemented && (e.key === "Enter" || e.key === " ")) {
                            e.preventDefault();
                            onAdd(s.type);
                          }
                        }}
                        title={badgeTitle(s)}
                      >
                        {/* 这里原本每行都有一根 3px 的分类色竖条。
                            同一组里 8 行全是同一个颜色，而组标题上已经点了分类色，
                            这条竖条不传达任何信息，只让列表看起来像一堆光标。 */}
                        <span className="palette-item-label">{t(s.label)}</span>
                        {s.unimplemented ? (
                          <Badge
                            variant="secondary"
                            className="palette-item-flag h-[15px] rounded-[5px] px-[5px] py-0 text-[9.5px] font-semibold text-[var(--ink-3)]"
                          >
                            {t("待实现")}
                          </Badge>
                        ) : s.category === "ui" ? (
                          <Badge className="palette-item-flag h-[15px] rounded-[5px] px-[5px] py-0 text-[9.5px] font-semibold">
                            AX
                          </Badge>
                        ) : s.destructive ? (
                          <Badge className="palette-item-flag h-[15px] rounded-[5px] bg-[var(--warn-soft)] px-[5px] py-0 text-[9.5px] font-semibold text-[var(--warn)]">
                            {t("写")}
                          </Badge>
                        ) : null}
                      </div>
                    ))}
                  </motion.div>
                )}
              </AnimatePresence>
            </div>
          );
        })}

        {/* 「已安装插件」放在最后：内置节点是主体，插件是"外部能力"，
            放在底部不抢视线；装完插件的人知道往下找，也不会挤掉节点分类。 */}
        <div className="palette-group">
          <button
            className="palette-group-title"
            onClick={() => setCollapsed((c) => ({ ...c, __plugins: !c.__plugins }))}
          >
            <span className="palette-dot" style={{ background: "var(--brand)" }} />
            {t("已安装插件")}
            <span className="palette-group-count">{plugins.length}</span>
            <span
              className="palette-caret"
              style={{
                transform: pluginsCollapsed ? "rotate(-90deg)" : "none",
                transition: "transform .2s cubic-bezier(.32,.72,0,1)",
              }}
            >
              <Icon name="chevron" size={11} strokeWidth={2.2} />
            </span>
          </button>

          <AnimatePresence initial={false}>
            {!pluginsCollapsed && (
              <motion.div
                key="plugins"
                initial={{ height: 0, opacity: 0 }}
                animate={{ height: "auto", opacity: 1 }}
                exit={{ height: 0, opacity: 0 }}
                transition={{ duration: 0.2, ease: [0.32, 0.72, 0, 1] }}
                style={{ overflow: "hidden" }}
              >
                {plugins.length === 0 ? (
                  <div className="palette-plugin-empty">
                    {mcpOpts.length === 0
                      ? t("还没有安装插件 · 到「插件市场」装一个，这里会列出它的全部工具")
                      : t("没有匹配的插件工具")}
                  </div>
                ) : (
                  plugins.map((p) => {
                    const data = {
                      server: p.server,
                      tool: p.tool,
                      args: p.args,
                      label: p.tool ? `${p.server} · ${p.tool}` : p.server,
                    };
                    return (
                      <div
                        key={p.key}
                        role="button"
                        tabIndex={0}
                        className="palette-item"
                        onMouseDown={(e) =>
                          beginDrag(e, { type: "mcp_call", label: p.label }, "var(--brand)", data)
                        }
                        onClick={() => {
                          if (swallowClick.current) return;
                          onAdd("mcp_call", data);
                        }}
                        onKeyDown={(e) => {
                          if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            onAdd("mcp_call", data);
                          }
                        }}
                        title={`${p.hint}\n${t("点击添加到画布：参数已预填，按需改值")}`}
                      >
                        <span className="palette-item-label">{p.label}</span>
                        <span className="palette-item-sub">{p.server}</span>
                      </div>
                    );
                  })
                )}
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>

      <div className="palette-foot">
        {t("{n} 个节点 · 点击或拖到画布", { n: shown })}
        <br />
        {t("拖动调整位置 · Delete 删除")}
      </div>

      {/* 幽灵卡片挂在 body 上：面板自己有 overflow:hidden，
          留在里面会在拖出面板的瞬间被裁掉 */}
      {ghost &&
        createPortal(
          <div
            className={`drag-ghost ${ghost.over ? "over" : ""}`}
            style={{ left: ghost.x, top: ghost.y }}
          >
            <span className="drag-ghost-bar" style={{ background: ghost.color }} />
            <span className="drag-ghost-label">{ghost.label}</span>
            <span className="drag-ghost-hint">{ghost.over ? t("松手添加") : t("拖到画布")}</span>
          </div>,
          document.body
        )}
    </div>
  );
}

/** 徽标含义：AX = 需要辅助功能权限；写 = 会改动外部数据；待实现 = 引擎还没做 */
function badgeTitle(s: {
  label: string;
  category: string;
  destructive?: boolean;
  unimplemented?: boolean;
}) {
  if (s.unimplemented)
    return t("「{name}」引擎尚未实现，暂不可添加", { name: t(s.label) });
  const tail =
    s.category === "ui"
      ? t("（需要辅助功能权限）")
      : s.destructive
      ? t("（会修改外部数据）")
      : "";
  return t("添加「{name}」{tail}", { name: t(s.label), tail });
}
