/**
 * 应用外壳。
 *
 * 没有侧边栏了。整个应用只有一个常驻视图：流程画布。其余功能
 * （概览 / 录制器 / 定时任务 / 插件市场 / 拾取器 / 设置）都是画布右上角
 * 按钮点开的一层面板——理由见 `components/Sheet.tsx`。
 *
 * 这么改的直接好处：切去设置再切回来，画布、运行结果、选中节点都还在。
 * 之前整页切换会把 FlowCanvas 整个卸载，回来还得重新找位置。
 */

import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, errText } from "./lib/api";
import { reloadCustomNodes } from "./lib/customNodes";
import { checkForUpdate, subscribeUpdate, updateState } from "./lib/updater";
import { useSyncExternalStore } from "react";
import { isTauri } from "./lib/mock";
import { useI18n } from "./lib/i18n";
import type { PermissionStatus } from "./lib/types";
import Icon, { type IconName } from "./components/Icon";
import brandIcon from "./assets/brand-icon.png";
import ErrorBoundary from "./components/ErrorBoundary";
import { PageFallback } from "./components/Boundaries";
import CommandPalette, { type Command } from "./components/CommandPalette";
import AssistantPanel from "./components/AssistantPanel";
import Announcement, { shouldShowAnnouncement } from "./components/Announcement";
import { ConfirmHost } from "./components/Confirm";
import { Button } from "@/components/ui/button";
import { Alert } from "@/components/ui/alert";
import Flows, { type PanelKey } from "./views/Flows";

/** 从 URL hash 里取深链的流程 id（`#flows/demo-table`）。 */
function readFlowId(): string | null {
  const raw = (typeof location !== "undefined" ? location.hash : "").replace(/^#\/?/, "");
  const [head, ...rest] = raw.split("/");
  return head === "flows" ? rest[0] || null : null;
}

/** 悬浮球被拖到哪儿（没拖过 = null，留在默认的右下角）。 */
const PILL_POS_KEY = "macrpa.assistant.pill";

/** 球还没被量过时的尺寸（≈ "AI小助手" 的实际渲染宽度），只用来算首帧位置 */
const PILL_SIZE_FALLBACK = { w: 104, h: 36 };

/**
 * 球的位置**按比例存**，不存绝对像素。
 *
 * 存像素踩过的坑：1600 宽的窗口里球在右下角（x≈1490），把窗口缩到 900 时
 * 越界夹取把它按到 x≈788，再放大回 1600——球就停在 788，在 1600 宽的窗口
 * 里看着就是「跑到画布中间了」。位置本身没动，是视口变了，而像素值记的是
 * 上一帧的坐标系。
 *
 * 存比例就没有这个问题：缩放窗口时球始终待在同一个相对角落。而且比例天然
 * 落在 [0,1]，越界夹取也不用再单独做一遍。
 */
interface PillPos {
  /** 0 = 贴左边，1 = 贴右边 */
  rx: number;
  /** 0 = 贴上边，1 = 贴下边 */
  ry: number;
}

const clamp01 = (v: number) => Math.min(1, Math.max(0, v));

/** 可移动范围的跨度。窗口比球还小时退化成 0：球钉在左上留白处（允许溢出） */
function pillSpan(vp: number, size: number): number {
  return Math.max(0, vp - size - PILL_MARGIN * 2);
}

/** 比例 → 绝对坐标 */
function resolvePill(
  p: PillPos,
  size: { w: number; h: number },
  vp: { w: number; h: number }
): { x: number; y: number } {
  return {
    x: PILL_MARGIN + p.rx * pillSpan(vp.w, size.w),
    y: PILL_MARGIN + p.ry * pillSpan(vp.h, size.h),
  };
}

/** 绝对坐标 → 比例（拖拽落点时用） */
function toRatio(
  x: number,
  y: number,
  size: { w: number; h: number },
  vp: { w: number; h: number }
): PillPos {
  const sx = pillSpan(vp.w, size.w);
  const sy = pillSpan(vp.h, size.h);
  return {
    rx: sx > 0 ? clamp01((x - PILL_MARGIN) / sx) : 0,
    ry: sy > 0 ? clamp01((y - PILL_MARGIN) / sy) : 0,
  };
}

function readPillPos(): PillPos | null {
  try {
    const raw = localStorage.getItem(PILL_POS_KEY);
    if (!raw) return null;
    const p = JSON.parse(raw) as {
      rx?: unknown;
      ry?: unknown;
      x?: unknown;
      y?: unknown;
    };
    if (typeof p?.rx === "number" && typeof p?.ry === "number") {
      return { rx: clamp01(p.rx), ry: clamp01(p.ry) };
    }
    // 旧版本存的是绝对像素。按当前视口折算一次，别把用户拖过的位置弄丢；
    // 折算完立刻写回新格式，否则每次启动都拿旧值重算一遍（宽度只能猜，会偏十几像素）。
    if (typeof p?.x === "number" && typeof p?.y === "number") {
      const vp =
        typeof window !== "undefined"
          ? { w: window.innerWidth, h: window.innerHeight }
          : { w: 1280, h: 800 };
      const next = toRatio(p.x, p.y, PILL_SIZE_FALLBACK, vp);
      try {
        localStorage.setItem(PILL_POS_KEY, JSON.stringify(next));
      } catch {
        // 写不进去也无所谓，位置在本次会话里是对的
      }
      return next;
    }
    return null;
  } catch {
    // 隐私模式 / 损坏的记录：当成没拖过，不影响启动
    return null;
  }
}

/** 拖拽会话：起手时的抓取偏移 + 起点坐标（用来区分"点一下"和"拖一段"）。 */
interface PillDrag {
  pointerId: number;
  /** 指针相对球左上角的偏移，拖动时保持不变，球才不会"跳"到指针中心 */
  dx: number;
  dy: number;
  /** 按下时的屏幕坐标，用于判断有没有超过拖动阈值 */
  sx: number;
  sy: number;
  moved: boolean;
}

/** 拖动阈值：小于这个距离仍然算点击，否则手指/触控板的轻微抖动会让球"点不动" */
const PILL_DRAG_SLOP = 4;
/** 球离窗口边缘至少留这么多，别贴着边抠不出来 */
const PILL_MARGIN = 8;

export default function App() {
  /**
   * 桌面端才画标题栏占位条：WebView 的窗口用 `titleBarStyle: overlay`，
   * 内容会一直铺到红绿灯底下，得自己让出那条的高度（顺便当拖拽区）。
   * 浏览器里（`npm run dev`）没有红绿灯，画出来只是一条空白。
   */
  const desktop = isTauri();
  const { t, lang } = useI18n();
  const [deepFlowId, setDeepFlowId] = useState<string | null>(readFlowId);
  const [perm, setPerm] = useState<PermissionStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [cmd, setCmd] = useState(false);
  /** AI小助手抽屉。⌘K 仍是命令面板；悬浮球打开这里（球可拖动）。 */
  const [assist, setAssist] = useState(false);
  /** 启动公告：点「不再提示」后写本机，之后不再自动弹 */
  const [notice, setNotice] = useState(shouldShowAnnouncement);
  /**
   * 当前打开的面板；null = 只看画布。
   * 启动落在「概览」：新用户第一眼需要知道这软件能干什么，画布留给他们
   * 主动进入。深链（#flows/xxx）是明确要来画布的，照旧直达。
   */
  const [panel, setPanel] = useState<PanelKey | null>(() =>
    readFlowId() ? null : "dashboard",
  );

  // ---------------------------------------------------------------- 悬浮球拖拽
  //
  // 球默认钉在右下角，正好压在运行结果表格的右下区域——那里往往就是用户
  // 最想看的那几行。所以给它加拖拽：拖到不碍事的地方，位置记在 localStorage，
  // 下次打开还在原地。
  const [pillPos, setPillPos] = useState<PillPos | null>(readPillPos);
  const [pillDragging, setPillDragging] = useState(false);
  const pillRef = useRef<HTMLButtonElement | null>(null);
  /**
   * 球的尺寸（不含 transform）。
   *
   * 只量尺寸、不量位置：`getBoundingClientRect()` 会把入场动画的 translateY
   * 和 hover 的 -2px 一起算进去，拿它当锚点会让抽屉整体偏十几像素
   * （实测偏 12px，抽屉压住球 4px）。ResizeObserver 报的是 border-box，
   * 不受 transform 影响，位置则直接用比例 + 视口推，两边都准。
   */
  const [pillSize, setPillSize] = useState(PILL_SIZE_FALLBACK);
  /**
   * 视口尺寸。球的位置 = 比例 × 视口，所以窗口一变大变小就必须重算一遍；
   * 没有这份 state 的话，拖拽位置只在 resize 事件里被动修正，缩放过程中
   * 会看到球停在旧坐标系的位置上。
   */
  const [vp, setVp] = useState(() => ({
    w: typeof window !== "undefined" ? window.innerWidth : 1280,
    h: typeof window !== "undefined" ? window.innerHeight : 800,
  }));
  const pillDrag = useRef<PillDrag | null>(null);
  /** 刚拖完的那一次 pointerup 会紧跟着触发 click，得吃掉，否则一松手抽屉就弹出来 */
  const pillJustDragged = useRef(false);

  useEffect(() => {
    const onResize = () => {
      const next = { w: window.innerWidth, h: window.innerHeight };
      setVp((prev) => (prev.w === next.w && prev.h === next.h ? prev : next));
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const onPillPointerDown = (e: React.PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return; // 只认左键；右键留给系统
    const r = e.currentTarget.getBoundingClientRect();
    pillDrag.current = {
      pointerId: e.pointerId,
      dx: e.clientX - r.left,
      dy: e.clientY - r.top,
      sx: e.clientX,
      sy: e.clientY,
      moved: false,
    };
    pillJustDragged.current = false;
    // 捕获指针：拖到球外面（甚至窗口边缘）也能继续收到 move，不会中途丢事件
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onPillPointerMove = (e: React.PointerEvent<HTMLButtonElement>) => {
    const d = pillDrag.current;
    if (!d || d.pointerId !== e.pointerId) return;
    if (!d.moved) {
      if (Math.hypot(e.clientX - d.sx, e.clientY - d.sy) < PILL_DRAG_SLOP) return;
      d.moved = true;
      setPillDragging(true);
    }
    const el = e.currentTarget;
    setPillPos(
      toRatio(
        e.clientX - d.dx,
        e.clientY - d.dy,
        { w: el.offsetWidth, h: el.offsetHeight },
        { w: window.innerWidth, h: window.innerHeight }
      )
    );
  };

  const endPillDrag = (e: React.PointerEvent<HTMLButtonElement>) => {
    const d = pillDrag.current;
    if (!d || d.pointerId !== e.pointerId) return;
    pillDrag.current = null;
    setPillDragging(false);
    try {
      e.currentTarget.releasePointerCapture(e.pointerId);
    } catch {
      // 指针已经不在这个元素上了，正常情况，忽略
    }
    if (!d.moved) return; // 只是点了一下，交给 onClick
    pillJustDragged.current = true;
    // 这里重新算一遍而不是读 state：state 要等下一次渲染才更新，
    // 松手这一帧读到的还是上一个位置，会把球记偏几像素。
    const el = e.currentTarget;
    const p = toRatio(
      e.clientX - d.dx,
      e.clientY - d.dy,
      { w: el.offsetWidth, h: el.offsetHeight },
      { w: window.innerWidth, h: window.innerHeight }
    );
    setPillPos(p);
    try {
      localStorage.setItem(PILL_POS_KEY, JSON.stringify(p));
    } catch {
      // 存不下就算了，本次会话内仍然能拖
    }
  };

  /**
   * 量球的尺寸。换语言（"AI小助手" ↔ "AI Assistant"）时宽度会变，
   * ResizeObserver 能跟上；尺寸没变就返回旧对象，不让测量本身触发渲染。
   */
  useEffect(() => {
    const el = pillRef.current;
    if (!el) return;
    const apply = (w: number, h: number) => {
      setPillSize((prev) =>
        Math.abs(prev.w - w) < 0.5 && Math.abs(prev.h - h) < 0.5 ? prev : { w, h }
      );
    };
    const ro = new ResizeObserver(([entry]) => {
      const box = entry?.borderBoxSize?.[0];
      apply(box ? box.inlineSize : el.offsetWidth, box ? box.blockSize : el.offsetHeight);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  /**
   * 球的绝对坐标：比例 × 当前视口。窗口缩放时自动跟着变，
   * 球永远待在那个相对角落，不会再出现"放大后跑到画布中间"。
   */
  const pillXY = pillPos ? resolvePill(pillPos, pillSize, vp) : null;

  /**
   * 抽屉的锚点：只有"球被拖过"才给。
   *
   * 没拖过时球在 CSS 的 `right:20 / bottom:18`，而抽屉默认 `right:20 / bottom:64`
   * 正好是「球上方 10px、右边对齐」——本来就贴合，传 null 沿用原值最准，
   * 也省掉在 JS 里复算视口尺寸。
   */
  const pillAnchor = pillXY
    ? { x: pillXY.x, y: pillXY.y, w: pillSize.w, h: pillSize.h }
    : null;

  const refreshPerm = async () => {
    try {
      const next = await api.permissionStatus();
      // 值没变就别换引用：这里每 4 秒跑一次，而 App 没有 memo，
      // 一旦 setPerm 换掉对象，整棵树（Flows → FlowCanvas → 所有节点）
      // 会跟着重渲染一次——打字打到一半正好撞上就是一次可见的顿挫。
      setPerm((prev) =>
        prev &&
        prev.accessibility === next.accessibility &&
        prev.screen_recording === next.screen_recording &&
        prev.automation === next.automation
          ? prev
          : next
      );
      setError(null);
    } catch (e) {
      setError(errText(e));
    }
  };

  // 自定义节点清单：启动时注册一次（注册完会通知节点面板重算分组）
  useEffect(() => {
    void reloadCustomNodes();
  }, []);

  /**
   * macrpa:// 深链：启动时取走冷启动期间排队的动作；之后后端每收到一个
   * 新 URL 就发一次不带载荷的 poke 事件，这里统一取走、转成 DOM 事件。
   * Flows 是动作的消费者（运行 / 打开），取走即清空保证不会被处理两次。
   */
  useEffect(() => {
    if (!desktop) return;
    const drain = async () => {
      try {
        const acts = await api.takePendingUrlActions();
        for (const a of acts) {
          window.dispatchEvent(new CustomEvent("macrpa:url-action", { detail: a }));
        }
      } catch {
        // 旧版后端没有这个命令时忽略
      }
    };
    void drain();
    let stop: (() => void) | undefined;
    let dead = false;
    void (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const un = await listen("deep-link://pending", () => void drain());
        if (dead) un();
        else stop = un;
      } catch {
        // 浏览器预览里没有事件通道，静默跳过
      }
    })();
    return () => {
      dead = true;
      stop?.();
    };
  }, [desktop]);

  useEffect(() => {
    refreshPerm();
    // 用户从系统设置切回来时自动刷新权限状态
    const onFocus = () => refreshPerm();
    window.addEventListener("focus", onFocus);
    const timer = window.setInterval(refreshPerm, 4000);
    return () => {
      window.removeEventListener("focus", onFocus);
      window.clearInterval(timer);
    };
  }, []);

  /**
   * 页头拖拽。
   *
   * 原来只有 30px 的 `.titlebar` 能拖（红绿灯那条）。用户习惯抓的是标题文字
   * 所在的 `.topbar`，那里不响应拖拽，只能把鼠标顶到窗口最边缘；再往上一蹭
   * 就撞上 macOS 的顶部贴边分屏，看起来像"一拖就放大"。
   *
   * 这里把整条页头都当拖动区，只排除真正可点的控件。`.titlebar` 仍然交给
   * `data-tauri-drag-region` 走原生路径，两边互不重叠。
   */
  useEffect(() => {
    if (!desktop) return;
    const win = getCurrentWindow();
    // 这些元素上的按下要留给它们自己（按钮、输入框、页签……）
    const INTERACTIVE =
      "button, a, input, textarea, select, label, [role='button'], [role='tab'], [contenteditable='true'], [data-no-drag]";
    const onDown = (e: MouseEvent) => {
      if (e.button !== 0) return;
      const el = e.target as HTMLElement | null;
      if (!el || !el.closest(".topbar, .sidebar-head") || el.closest(INTERACTIVE)) return;
      // 不拦的话拖动时会把标题文字选出一片蓝
      e.preventDefault();
      win.startDragging().catch(() => {});
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [desktop]);

  // ⌘K / Ctrl+K 打开命令面板
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setCmd((v) => !v);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // 在线热更新：启动 6 秒后静默检查一次（silent = 已是最新不弹提示）。
  // 发现新版本时左下角出一个小 pill，点它进设置完成下载与重启。
  const update = useSyncExternalStore(subscribeUpdate, updateState);
  useEffect(() => {
    if (!desktop) return;
    const timer = window.setTimeout(() => void checkForUpdate(true), 6000);
    return () => window.clearTimeout(timer);
  }, [desktop]);

  /**
   * 菜单栏「MacRPA → 设置…」（也支持 ⌘,）。
   *
   * 菜单是本机原生菜单，点它不会经过 React，所以后端把点击事件转发到这里。
   * 只做一件事：把设置面板打开——和右上角齿轮按钮走同一条路径。
   */
  useEffect(() => {
    if (!desktop) return;
    let stop: (() => void) | undefined;
    let dead = false;
    void (async () => {
      try {
        const { listen } = await import("@tauri-apps/api/event");
        const un = await listen("menu://open-settings", () => setPanel("settings"));
        if (dead) un();
        else stop = un;
      } catch {
        // 浏览器预览里没有事件通道，静默跳过
      }
    })();
    return () => {
      dead = true;
      stop?.();
    };
  }, [desktop]);

  /** 菜单改成中文还是英文，由前端说了算——切换语言时通知后端重画一次。 */
  useEffect(() => {
    if (!desktop) return;
    void api.setMenuLanguage(lang).catch(() => {
      /* 旧版后端没有这个命令时忽略 */
    });
  }, [desktop, lang]);

  /**
   * 悬浮球只属于画布。
   *
   * 从画布切到任何面板时把抽屉一起关掉：抽屉贴在右侧，面板页里留着它
   * 会盖住正文，而且面板页本身已经有 RPABot。
   */
  useEffect(() => {
    if (panel !== null) setAssist(false);
  }, [panel]);

  const commands = useMemo<Command[]>(() => {
    const panels: { key: PanelKey; label: string; hint: string; icon: IconName }[] = [
      { key: "dashboard", label: t("概览"), hint: t("权限、最近运行、环境"), icon: "grid" },
      { key: "rpabot", label: t("RPABot"), hint: t("和 AI 对话搭建 / 排查流程"), icon: "robot" },
      { key: "recorder", label: t("录制器"), hint: t("录一遍操作生成流程"), icon: "record" },
      { key: "schedules", label: t("定时任务"), hint: t("定时触发与全局热键"), icon: "clock" },
      { key: "market", label: t("插件市场"), hint: t("安装 MCP 服务扩展能力"), icon: "plug" },
      { key: "inspector", label: t("拾取器"), hint: t("检查元素与选择器"), icon: "crosshair" },
      { key: "settings", label: t("设置"), hint: t("权限与偏好"), icon: "settings" },
    ];
    const open = panels.map<Command>((p) => ({
      id: `panel-${p.key}`,
      label: t("打开{name}", { name: p.label }),
      hint: p.hint,
      icon: p.icon,
      run: () => setPanel(p.key),
    }));
    const actions: Command[] = [
      {
        id: "assistant",
        label: t("打开 AI小助手"),
        hint: t("对话式搭建 / 排查工作流"),
        icon: "sparkle",
        // 悬浮球只挂在画布上：从任何面板进来都先切回画布，否则命令看起来"没反应"
        run: () => {
          setPanel(null);
          setAssist(true);
        },
      },
      {
        id: "new-flow",
        label: t("新建流程"),
        hint: t("空白画布"),
        icon: "plus",
        run: () => {
          setPanel(null);
          setDeepFlowId(null);
        },
      },
      {
        id: "perm",
        label: t("重新检测权限"),
        hint: perm?.accessibility ? t("已授权") : t("未授权"),
        icon: "shield",
        run: refreshPerm,
      },
    ];
    return [...open, ...actions];
  }, [perm, lang]);

  return (
    <div className="app">
      <main className="main">
        {/* 红绿灯所在的那一条：透明标题栏下这里显示的就是应用自己的背景，
            所以和下方的渐变完全连续。双击也能像原生窗口一样缩放。 */}
        {desktop && <div className="titlebar" data-tauri-drag-region />}
        {error && (
          <div style={{ padding: "14px 22px 0" }}>
            <Alert variant="destructive">
              <Icon name="alert" size={14} />
              <div>
                <strong>{t("无法连接后端")}</strong>
                <div className="mono text-[12px]">{error}</div>
              </div>
            </Alert>
          </div>
        )}

        <ErrorBoundary fallback={(_e, reset) => <PageFallback onRetry={reset} />}>
          <Flows
            perm={perm}
            initialFlowId={deepFlowId}
            onOpened={() => setDeepFlowId(null)}
            panel={panel}
            onPanel={setPanel}
            onRefreshPerm={refreshPerm}
          />
        </ErrorBoundary>
      </main>

      {update.status === "available" && (
        <Button
          size="sm"
          variant="outline"
          className="fixed bottom-4 left-4 z-[60] cursor-pointer border-[var(--ok)]/30 bg-[var(--ok-soft)] text-[var(--ok)] hover:bg-[var(--ok-soft)] hover:text-[var(--ok)]"
          onClick={() => setPanel("settings")}
          title={t("点这里去下载并安装")}
        >
          <span className="dot" />
          {t("有新版本 {v}", { v: update.version ?? "" })}
        </Button>
      )}

      {/* 悬浮球只在画布页出现：面板页（尤其是 RPABot）里它是多余的 */}
      {panel === null && (
      <motion.button
        ref={pillRef}
        className={`assistant-pill${pillDragging ? " is-dragging" : ""}`}
        onClick={() => {
          // 拖完松手也会触发 click，那一下不该把抽屉打开
          if (pillJustDragged.current) {
            pillJustDragged.current = false;
            return;
          }
          setAssist((v) => !v);
        }}
        onPointerDown={onPillPointerDown}
        onPointerMove={onPillPointerMove}
        onPointerUp={endPillDrag}
        onPointerCancel={endPillDrag}
        // 不带这张网的话，指针捕获被浏览器收走（例如从图标上起了原生图片拖拽）
        // 会收不到 pointerup，拖拽状态留在原地——松手后球还会跟着 hover 走。
        onLostPointerCapture={() => {
          if (pillDrag.current) {
            pillDrag.current = null;
            setPillDragging(false);
          }
        }}
        // 图标是 <img>，浏览器默认可拖，会在按下后转成原生图片拖拽、吞掉 pointerup
        onDragStart={(e) => e.preventDefault()}
        // 拖过就用算出来的绝对坐标；没拖过继续用 CSS 里的 right/bottom 定位
        style={
          pillXY
            ? { left: pillXY.x, top: pillXY.y, right: "auto", bottom: "auto" }
            : undefined
        }
        initial={{ opacity: 0, y: 12 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ delay: 0.25, type: "spring", stiffness: 400, damping: 30 }}
        whileHover={pillDragging ? undefined : { y: -2 }}
        whileTap={pillDragging ? undefined : { scale: 0.97 }}
        aria-expanded={assist}
        title={t("AI小助手：对话式搭建 / 排查工作流（可以拖到别处，免得挡住结果）")}
      >
        <span className="assistant-dot">
          <img src={brandIcon} alt="" aria-hidden="true" draggable={false} />
        </span>
        {t("AI小助手")}
      </motion.button>
      )}

      {/* 应用内确认框的宿主。挂在最外层：数据层回调（组件树外）也能调 askConfirm */}
      <ConfirmHost />

      {notice && <Announcement onClose={() => setNotice(false)} />}

      <AnimatePresence>
        {cmd && <CommandPalette commands={commands} onClose={() => setCmd(false)} />}
      </AnimatePresence>

      <AnimatePresence>
        {assist && panel === null && (
          <AssistantPanel
            onClose={() => setAssist(false)}
            anchor={pillAnchor}
            onOpenFlow={(id) => {
              setPanel(null);
              setDeepFlowId(id);
            }}
          />
        )}
      </AnimatePresence>
    </div>
  );
}
