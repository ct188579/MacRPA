/**
 * AI小助手抽屉：对话式搭建 / 排查工作流。
 *
 * 三条产品决策：
 * - **不做权限档位**。用户说"帮我做一个…"就是命令，助手直接生成流程；
 *   真正需要防的是"流程文件打不开"，那由后端生成后的 JSON 语法复核兜底。
 * - **思考过程单独折叠**。推理模型的 reasoning 与正文分两条通道流式到达，
 *   思考区默认展开、收完自动折叠，用户想回看再点开。
 * - **会话落在本地**。每次提问都会写入 localStorage，右上角「历史」能翻回
 *   任意一轮继续问；不然关掉面板就等于把上下文丢了。
 *
 * 面板本身有两个形态：默认是右下角浮层，点标题栏的放大按钮（关闭左边）
 * 变成贴住窗口右侧的整高侧栏——写长需求、看生成结果时更好读。
 */

import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
} from "react";
import { motion } from "motion/react";
import Icon, { type IconName } from "./Icon";
import { Button } from "@/components/ui/button";
import { Alert } from "@/components/ui/alert";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import brandIcon from "../assets/brand-icon.png";
import Markdown from "./Markdown";
import { t } from "../lib/i18n";
import { api, errText } from "../lib/api";
import { isTauri } from "../lib/mock";
import { unwrapReply, claimsBuiltFlow, stripThinkTags } from "../lib/reply";
import type {
  AssistantAction,
  AssistantModelView,
  AssistantStreamEvent,
  AssistantTurn,
  FlowProposalResult,
} from "../lib/types";

/**
 * 页头那排 26px 方键的统一样式。
 *
 * shadcn Button 的 outline 变体本身是"品牌靛蓝浅底"的悬停态，
 * 这里改回中性悬停（面板-3 灰底 + 深墨字）——这一排键在浮层右上角，
 * 用品牌色悬停会跟"品牌色=可点击的主操作"抢注意力。
 * 按下态（aria-pressed）用同一套中性底色，告诉用户"这层已经开着"。
 */
const ICON_BTN_CLS =
  "border-[var(--line)] text-[var(--ink-2)] hover:border-[var(--line-2)] hover:bg-[var(--panel-3)] hover:text-[var(--ink)] aria-pressed:border-[var(--line-2)] aria-pressed:bg-[var(--panel-3)] aria-pressed:text-[var(--ink)]";

interface Msg {
  role: "user" | "assistant";
  content: string;
  /** 用户这一轮附带的图片（data URL），只用于气泡里回显 */
  images?: string[];
  /** 推理模型的思考过程（折叠展示） */
  thinking?: string;
  /** 思考区是否展开 */
  thinkOpen?: boolean;
  /** 正在流式接收：显示光标与"思考中" */
  streaming?: boolean;
  /**
   * 正在等某个慢动作（生成工作流）的占位文案。
   *
   * 和 `streaming` 分开：流式是"模型在说"，这个是"说完了、活儿还在干"。
   * 生成一条流程要几十秒，中间没有可见反馈，用户会以为点空了。
   */
  pending?: string;
  /** 占位开始的时间戳：气泡里显示已等了几秒，让人知道它没死 */
  pendingAt?: number;
  /** 已执行完的动作（生成流程等），渲染成结果卡片 */
  proposal?: FlowProposalResult;
}

interface Session {
  id: string;
  title: string;
  /** 最后更新时间（毫秒），历史列表按它倒序 */
  at: number;
  msgs: Msg[];
  /** 发给模型的历史（不含开场白，也不含流式占位） */
  history: AssistantTurn[];
}

const STORE_KEY = "macrpa.assist.sessions";
const ACTIVE_KEY = "macrpa.assist.active";
/** 输入框右下角选的模型 id；空 = 对话默认模型 */
const MODEL_KEY = "macrpa.assistant.model";
const MAX_SESSIONS = 30;
/** 一轮最多带几张图：再多 token 也吃不消，模型侧的上下文窗口比 4 张图贵得多 */
const MAX_IMAGES = 4;
/** 单张上限。超过 8MB 的截图转成 data URL 会把请求体撑爆 */
const MAX_IMAGE_BYTES = 8 * 1024 * 1024;

const GREETING =
  "我是 MacRPA AI小助手。用一句话告诉我你想自动化的东西，我直接帮你生成可运行的工作流，并存进左侧的工作目录；想放进某个子文件夹就说「放到报表里」。节点用法、字段含义、跑失败的原因也可以问我。";

/** 输入区上方的快捷提问：短标签点到即发，内容仍是完整的一句需求。 */
const QUICK: { icon: IconName; label: string; prompt: string }[] = [
  { icon: "flow", label: "搭个流程", prompt: "帮我搭一条自动化流程" },
  {
    icon: "folder",
    label: "整理文件",
    prompt: "把下载目录里这个月的 PDF 归档到按月份命名的文件夹",
  },
  { icon: "clock", label: "定时截图", prompt: "每天 9 点截图保存到桌面并弹一条通知" },
  { icon: "file", label: "处理表格", prompt: "读取一个 CSV，按金额排序后写成新的表格" },
];

function newId(): string {
  return `s-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

function greeting(): Msg {
  return { role: "assistant", content: t(GREETING) };
}

/**
 * 生成中的占位：三个点 + 一句"在做什么" + 已经等了几秒。
 *
 * 秒数每秒跳一次，是"它没死"最便宜的证明——静止的三个点看十秒就像卡住了。
 * 3 秒以内不显示：快的时候闪一下就消失的计时反而像故障。
 */
function PendingBubble({ label, at }: { label: string; at?: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, []);
  const secs = at ? Math.max(0, Math.round((now - at) / 1000)) : 0;
  return (
    <div className="bubble-pending">
      <span className="thinking-dots" aria-hidden="true">
        <i />
        <i />
        <i />
      </span>
      <span>{label}</span>
      {secs >= 3 && <span className="pending-secs mono">{secs}s</span>}
    </div>
  );
}

function loadSessions(): Session[] {
  try {
    const raw = localStorage.getItem(STORE_KEY);
    if (!raw) return [];
    const list = JSON.parse(raw) as Session[];
    if (!Array.isArray(list)) return [];
    // 上次留下的 streaming 标记必须清掉，否则重开面板会看到永远转圈的气泡。
    // 顺手洗一遍正文：旧版本遇到「模型把 JSON 写两遍」会把协议原文当回复存下来，
    // 这里按同样的规则取出 reply，历史记录才算能看。
    return list
      .filter((s) => s && typeof s.id === "string" && Array.isArray(s.msgs))
      .map((s) => ({
        ...s,
        msgs: s.msgs.map((m) => ({
          ...m,
          streaming: false,
          // 生成中的占位气泡不能留：重开面板会看到永远转圈的"正在生成工作流…"
          pending: undefined,
          content: m.role === "assistant" ? unwrapReply(m.content) : m.content,
          thinking: m.thinking ? stripThinkTags(m.thinking) : m.thinking,
        })),
      }));
  } catch {
    return [];
  }
}

function loadActiveId(): string | null {
  return localStorage.getItem(ACTIVE_KEY);
}

export default function AssistantPanel({
  onClose,
  onOpenFlow,
  anchor,
  page = false,
}: {
  onClose: () => void;
  onOpenFlow: (id: string) => void;
  /**
   * 悬浮球在视口里的位置与尺寸（px）。
   *
   * 抽屉要贴着球开：球能被拖到任意位置，抽屉还钉死在右下角的话，两者就是
   * 两件互不相干的东西——球拖到画布中间，点开却从右下角冒出来。
   * 传 null 表示还没量到（首帧），退回原来的右下角。
   */
  anchor?: { x: number; y: number; w: number; h: number } | null;
  /** 作为导航里的 RPABot 整页渲染（不悬浮、不贴窗口边），对话逻辑完全共用 */
  page?: boolean;
}) {
  const [sessions, setSessions] = useState<Session[]>(() => {
    const list = loadSessions();
    const active = loadActiveId();
    if (active && list.some((s) => s.id === active)) return list;
    if (list.length > 0) return list;
    return [
      {
        id: newId(),
        title: t("新对话"),
        at: Date.now(),
        msgs: [greeting()],
        history: [],
      },
    ];
  });
  const [activeId, setActiveId] = useState<string>(() => loadActiveId() ?? "");
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  /** 忙的是"生成流程"而不是"聊天"：状态行要说清在干什么，否则看起来像卡死 */
  const [flowPhase, setFlowPhase] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  /** 待发送的图片（data URL）。发出后清空，历史里只留文本 */
  const [images, setImages] = useState<string[]>([]);
  /** 设置页配置的小助手可选模型；空 = 只有对话默认模型 */
  const [models, setModels] = useState<AssistantModelView[]>([]);
  /** 对话档的模型名，用作页头/底部的当前模型展示 */
  const [defaultModel, setDefaultModel] = useState("");
  const [modelId, setModelId] = useState<string>(
    () => localStorage.getItem(MODEL_KEY) ?? ""
  );
  /** 等待确认删除的历史会话；null = 没有待确认的删除 */
  const [pendingDelete, setPendingDelete] = useState<{ id: string; title: string } | null>(
    null
  );

  const fileRef = useRef<HTMLInputElement>(null);
  const taRef = useRef<HTMLTextAreaElement>(null);
  /**
   * 输入法组字状态。
   *
   * 只信 `isComposing` 不够：WKWebView（打包版）里中文输入法按 Enter 选词时，
   * keydown 上的 `isComposing` 经常已经是 false（compositionend 先到），
   * 于是"打英文选词"的 Enter 被当成发送。这里自己记一遍：
   * - compositionstart/end 维护一个 ref（键盘松开后仍可能是组字中）；
   * - 再加 60ms 宽限：Chromium 是 compositionend → keydown 的顺序，
   *   只靠 ref 会漏掉这一次选词。
   */
  const composingRef = useRef(false);
  const composeEndAt = useRef(0);
  const [expanded, setExpanded] = useState(false);
  // 放大 / 还原的目标几何要按窗口实时量：写死 600px 时，小窗口会撑出屏，
  // 大窗口又变成一条窄缝。resize 时跟着更新，动画端点才不会跳。
  const [viewport, setViewport] = useState(() => ({
    w: window.innerWidth,
    h: window.innerHeight,
  }));
  useEffect(() => {
    const onResize = () => setViewport({ w: window.innerWidth, h: window.innerHeight });
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  // 可选模型来自设置页。每次打开面板拉一次：用户在设置里加完模型回来就能切换。
  // 已选的 id 被删掉了就退回对话默认模型，否则下拉会显示一个空选项。
  useEffect(() => {
    api
      .aiSettings()
      .then((v) => {
        setModels(v.assistant_models);
        setDefaultModel(v.model);
        setModelId((cur) =>
          v.assistant_models.some((m) => m.id === cur) ? cur : ""
        );
      })
      .catch(() => {
        /* 设置读不到不该挡住聊天：下拉只剩默认项 */
      });
  }, []);

  useEffect(() => {
    if (modelId) localStorage.setItem(MODEL_KEY, modelId);
    else localStorage.removeItem(MODEL_KEY);
  }, [modelId]);

  // 输入框随内容长高，封顶 5 行。textarea 不会自己长，需要每次改完手量。
  // 空输入时清掉内联高度，交给 CSS 的 min-height：否则 scrollHeight 会把
  // 占位提示折行后的行数也算进去，窄窗口下胶囊会被撑成三行高的方块。
  useEffect(() => {
    const el = taRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = input.trim()
      ? `${Math.min(el.scrollHeight, 108)}px`
      : "";
  }, [input]);

  /** 页头与底部展示的当前模型：选中的预设优先，否则对话档 */
  const activeModel = models.find((m) => m.id === modelId);
  const modelLabel = activeModel
    ? activeModel.name || activeModel.model
    : defaultModel || t("默认模型");

  const floatW = Math.min(440, viewport.w - 40);
  const floatH = Math.min(580, viewport.h - 128);
  const railW = Math.min(600, viewport.w * 0.46);

  /**
   * 浮层形态的落点：贴着悬浮球。
   *
   * 规则分三档，按优先级：
   * 1. 球上方放得下整个抽屉 → 开在上方（球像气泡的尾巴，最自然）
   * 2. 上方放不下、下方放得下 → 翻到球下方
   * 3. 两边都塞不下（球飘到屏幕中间就是这个情况）→ 挑空间大的一侧，
   *    高度收到能放下为止，绝不让抽屉压住球——压住就点不到了。
   *
   * 水平方向让抽屉右边和球右边对齐，再夹进视口。
   * 球在默认右下角时传 null，沿用 CSS 的 right:20 / bottom:64：
   * 那个组合本来就是「球上方 10px、右边对齐」，不必在 JS 里重算一遍。
   */
  const ANCHOR_GAP = 10;
  const EDGE = 8;
  const anchored = (() => {
    if (!anchor) return null;
    const right = Math.min(
      Math.max(EDGE, viewport.w - (anchor.x + anchor.w)),
      Math.max(EDGE, viewport.w - floatW - EDGE)
    );
    const spaceAbove = anchor.y - ANCHOR_GAP - EDGE;
    const spaceBelow = viewport.h - (anchor.y + anchor.h) - ANCHOR_GAP - EDGE;
    // bottom = 抽屉底边到窗口底的距离
    const bottomAbove = viewport.h - anchor.y + ANCHOR_GAP;
    const bottomBelow = (h: number) =>
      viewport.h - h - (anchor.y + anchor.h) - ANCHOR_GAP;

    if (spaceAbove >= floatH) return { right, height: floatH, bottom: bottomAbove };
    if (spaceBelow >= floatH) return { right, height: floatH, bottom: bottomBelow(floatH) };

    // 两边都装不下：挑大的那侧，把高度收进去（留一点下限，别收成一条缝）
    if (spaceAbove >= spaceBelow) {
      const h = Math.max(240, spaceAbove);
      return { right, height: h, bottom: bottomAbove };
    }
    const h = Math.max(240, spaceBelow);
    return { right, height: h, bottom: bottomBelow(h) };
  })();

  const geometry = expanded
    ? {
        width: railW,
        height: viewport.h,
        right: 0,
        bottom: 0,
        borderRadius: viewport.w > 900 ? "16px 0 0 16px" : 0,
      }
    : {
        width: floatW,
        height: anchored?.height ?? floatH,
        right: anchored?.right ?? 20,
        bottom: anchored?.bottom ?? 64,
        borderRadius: 16,
      };
  const [showHistory, setShowHistory] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);
  const streamIdRef = useRef<string | null>(null);

  // activeId 指向的会话可能被删了：兜底到最新的那条
  const current = (() => {
    const found = sessions.find((s) => s.id === activeId);
    if (found) return found;
    if (sessions.length > 0) return [...sessions].sort((a, b) => b.at - a.at)[0];
    return {
      id: activeId,
      title: t("新对话"),
      at: Date.now(),
      msgs: [greeting()],
      history: [],
    };
  })();

  // activeId 指向的会话可能被删了：兜底到最新的那条，并把 activeId 拉回来，
  // 否则后续"新建 / 删除"会基于一个不存在的 id 反复建会话
  useEffect(() => {
    if (sessions.length === 0) return;
    if (!sessions.some((s) => s.id === activeId)) {
      setActiveId([...sessions].sort((a, b) => b.at - a.at)[0].id);
    }
  }, [activeId, sessions]);

  useEffect(() => {
    localStorage.setItem(ACTIVE_KEY, current.id);
  }, [current.id]);

  // 会话落盘：连同开场白一起存，重开面板能接着看。
  // 图片不落盘：一张截图转成 data URL 就几 MB，存进去会把 localStorage 配额撑爆，
  // 之后连文字消息都存不下来。历史只留文本，图片随本轮请求发完就丢。
  useEffect(() => {
    try {
      const trimmed = [...sessions]
        .sort((a, b) => b.at - a.at)
        .slice(0, MAX_SESSIONS)
        .map((s) => ({
          ...s,
          msgs: s.msgs.map((m) => {
            const next: Msg = { ...m, streaming: false };
            delete next.images;
            return next;
          }),
        }));
      localStorage.setItem(STORE_KEY, JSON.stringify(trimmed));
    } catch {
      // 配额满了不该影响聊天，静默失败即可
    }
  }, [sessions]);

  /**
   * 消息列表是否"贴住底部"。
   *
   * 只靠 `scrollTo(bottom)` 不够：列表高度一变（放大 / 还原 / 拖窗口），
   * 浏览器会把 `scrollTop` 夹到新的上限。放大时容器变高、上限变小，
   * scrollTop 被夹下来；再缩回去上限变大，scrollTop 却停在原处——
   * 于是聊天记录停在内容中间。所以高度一变就要重新贴底。
   *
   * 用户自己往上翻看历史时不能拽回来，否则流式输出每来一个 token 都在抢滚动条。
   */
  const pinnedRef = useRef(true);
  /** 上一次"程序化滚动"的时刻。平滑滚动会连发几十个中间态 scroll 事件 */
  const progAtRef = useRef(0);

  const pinToBottom = (smooth: boolean) => {
    const el = listRef.current;
    if (!el) return;
    progAtRef.current = performance.now();
    el.scrollTo({ top: el.scrollHeight, behavior: smooth ? "smooth" : "auto" });
  };

  /**
   * 强行让 WebKit 重绘一遍消息区。
   *
   * 打包版跑在 WKWebView 上：抽屉的 width / height 是用内联样式逐帧改的，
   * 动画结束后内层这个 overflow-y:auto 的滚动区经常还是旧画面——第一次放大时
   * 表现就是「整片空白，随手滚一下就全出来了」。Chromium 没有这个问题。
   * 用 1px 的来回滚动触发一次真正的滚动事件，WebKit 才会重新栅格化。
   * 幅度 1px，肉眼不可见，也不会把 pinnedRef 判成"用户翻上去了"（有 24px 容差）。
   */
  const nudgeRepaint = () => {
    const el = listRef.current;
    if (!el) return;
    if (pinnedRef.current) pinToBottom(false);
    const max = el.scrollHeight - el.clientHeight;
    if (max <= 0) return;
    const y = el.scrollTop;
    el.scrollTop = y < max ? y + 1 : y - 1;
    el.scrollTop = y;
  };

  const onListScroll = () => {
    const el = listRef.current;
    if (!el) return;
    // 24px 容差：缩放 / 小数像素会让 scrollTop 差一点点，严格比较会误判成"翻上去了"
    const nearBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
    // 平滑滚动的中间帧离底部还很远，那时不能判成"用户翻上去了"，
    // 否则自动跟随会把自己关掉，后面再来消息就不跟了。
    if (!nearBottom && performance.now() - progAtRef.current < 900) return;
    pinnedRef.current = nearBottom;
  };

  useEffect(() => {
    if (!pinnedRef.current) return;
    pinToBottom(true);
  }, [current.msgs, busy]);

  // 切会话时回到最新一条：上一轮可能正翻着历史（pinned = false），
  // 带着这个状态进新会话会停在顶部。
  useEffect(() => {
    pinnedRef.current = true;
    pinToBottom(false);
  }, [current.id]);

  // 容器尺寸变化（放大↔还原、窗口 resize、底部输入框长高）时保持贴底。
  // 用 RO 而不是给 expanded 加依赖：真正变的是内容区高度，它的来源不止一个。
  useEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      if (pinnedRef.current) pinToBottom(false);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // 放大 / 还原切换的那一帧先补一次：动画期间 WebKit 可能一直拿着旧画面，
  // 等它的弹簧播完（onAnimationComplete）才补，用户会先看到一片空白。
  useLayoutEffect(() => {
    const raf = requestAnimationFrame(() => nudgeRepaint());
    return () => cancelAnimationFrame(raf);
  }, [expanded]);

  /** 改当前会话（所有消息/历史更新都走这里，避免各写一份状态） */
  const patchCurrent = (fn: (s: Session) => Session) =>
    setSessions((prev) => {
      const has = prev.some((s) => s.id === current.id);
      if (!has) return [...prev, fn({ ...current })];
      return prev.map((s) => (s.id === current.id ? fn(s) : s));
    });

  const pushMsg = (m: Msg) =>
    patchCurrent((s) => ({ ...s, at: Date.now(), msgs: [...s.msgs, m] }));

  const updateMsg = (index: number, fn: (m: Msg) => Msg) =>
    patchCurrent((s) => ({
      ...s,
      at: Date.now(),
      msgs: s.msgs.map((m, i) => (i === index ? fn(m) : m)),
    }));

  /**
   * 用结果替换最后一条"生成中"占位。
   *
   * 不按索引定位：占位是异步 push 进去的，`current.msgs` 那份渲染快照
   * 在等待期间可能已经落后，按索引会改到别的消息上。认标记最稳。
   */
  const resolvePending = (next: Msg) =>
    patchCurrent((s) => {
      let at = -1;
      for (let i = s.msgs.length - 1; i >= 0; i -= 1) {
        if (s.msgs[i].pending) {
          at = i;
          break;
        }
      }
      const msgs =
        at < 0
          ? [...s.msgs, next]
          : s.msgs.map((m, i) => (i === at ? next : m));
      return { ...s, at: Date.now(), msgs };
    });

  /** 失败时把占位撤掉，不留一个永远转圈的气泡 */
  const dropPending = () =>
    patchCurrent((s) =>
      s.msgs.some((m) => m.pending)
        ? { ...s, msgs: s.msgs.filter((m) => !m.pending) }
        : s
    );

  /** 新一轮对话 */
  const startNew = () => {
    if (busy) return;
    const s: Session = {
      id: newId(),
      title: t("新对话"),
      at: Date.now(),
      msgs: [greeting()],
      history: [],
    };
    setSessions((prev) => [...prev, s]);
    setActiveId(s.id);
    setShowHistory(false);
    setInput("");
    setImages([]);
    setErr(null);
  };

  const openSession = (id: string) => {
    if (busy) return;
    setActiveId(id);
    setShowHistory(false);
    setInput("");
    setImages([]);
    setErr(null);
  };

  const removeSession = (id: string) => {
    // 流式进行中删会话，增量会落进一条已经不存在的记录里
    if (busy) return;
    setSessions((prev) => prev.filter((s) => s.id !== id));
    if (id === current.id) {
      const rest = sessions.filter((s) => s.id !== id);
      if (rest.length > 0) {
        setActiveId([...rest].sort((a, b) => b.at - a.at)[0].id);
      } else {
        const s: Session = {
          id: newId(),
          title: t("新对话"),
          at: Date.now(),
          msgs: [greeting()],
          history: [],
        };
        setSessions([s]);
        setActiveId(s.id);
      }
    }
  };

  /** 删除前先确认：历史会话删掉就找不回来了 */
  const askRemoveSession = (id: string) => {
    if (busy) return;
    const s = sessions.find((x) => x.id === id);
    setPendingDelete({ id, title: s?.title || t("新对话") });
  };

  /** 流式增量写入当前那条占位消息 */
  const appendStream = (id: string, ev: AssistantStreamEvent) => {
    if (streamIdRef.current !== id) return;
    patchCurrent((s) => {
      const idx = s.msgs.findIndex((m) => m.streaming);
      if (idx < 0) return s;
      const m = s.msgs[idx];
      const next =
        ev.kind === "reasoning"
          ? { ...m, thinking: (m.thinking ?? "") + ev.text }
          : { ...m, content: m.content + ev.text };
      return {
        ...s,
        msgs: s.msgs.map((x, i) => (i === idx ? next : x)),
      };
    });
  };

  const removeImage = (i: number) =>
    setImages((prev) => prev.filter((_, j) => j !== i));

  /** 选文件 / 粘贴共用：过滤非图片，按张数上限与单张体积兜底 */
  const addFiles = (files: FileList | File[] | null) => {
    if (!files) return;
    const picked = Array.from(files).filter((f) => f.type.startsWith("image/"));
    if (picked.length === 0) return;

    const room = MAX_IMAGES - images.length;
    if (room <= 0) {
      setErr(t("一轮最多带 {n} 张图片", { n: MAX_IMAGES }));
      return;
    }
    if (picked.some((f) => f.size > MAX_IMAGE_BYTES)) {
      setErr(t("单张图片不要超过 8MB"));
    }

    picked
      .filter((f) => f.size <= MAX_IMAGE_BYTES)
      .slice(0, room)
      .forEach((f) => {
        const reader = new FileReader();
        reader.onload = () => {
          const url = String(reader.result ?? "");
          if (!url) return;
          // 异步读完时可能已经被别的文件填满了，这里再夹一次
          setImages((cur) => (cur.length >= MAX_IMAGES ? cur : [...cur, url]));
        };
        reader.readAsDataURL(f);
      });
  };

  /** 粘贴截图：截图工具复制出来的就是 image 类型的 file */
  const onPaste = (e: ClipboardEvent) => {
    const items = e.clipboardData?.items;
    if (!items) return;
    const files: File[] = [];
    for (const it of Array.from(items)) {
      if (it.kind === "file" && it.type.startsWith("image/")) {
        const f = it.getAsFile();
        if (f) files.push(f);
      }
    }
    if (files.length === 0) return;
    e.preventDefault();
    addFiles(files);
  };

  /** 聊一轮。助手给出的动作直接执行，不再逐项确认。 */
  const send = async (text: string) => {
    // 只贴了图没打字也允许发送：图片本身就是需求（"照这个界面做一个"）
    const message = text.trim() || (images.length > 0 ? t("请看这张图。") : "");
    if (!message || busy) return;
    const attached = images;
    setInput("");
    setImages([]);
    setErr(null);
    setBusy(true);

    const title = message.length > 28 ? `${message.slice(0, 28)}…` : message;
    patchCurrent((s) => ({
      ...s,
      // 第一条用户消息决定历史列表里的标题
      title: s.history.length === 0 ? title : s.title,
      at: Date.now(),
      msgs: [
        ...s.msgs,
        { role: "user", content: message, images: attached.length > 0 ? attached : undefined },
      ],
    }));

    const placeholderIndex = current.msgs.length + 1;
    const placeholder: Msg = {
      role: "assistant",
      content: "",
      thinking: "",
      thinkOpen: true,
      streaming: true,
    };
    pushMsg(placeholder);

    const sid = current.id;
    streamIdRef.current = sid;
    let streamed = false;

    try {
      let r;
      try {
        r = await api.assistantChatStream(
          current.history,
          message,
          (ev) => {
            streamed = true;
            appendStream(sid, ev);
          },
          { modelId: modelId || null, images: attached }
        );
      } catch (e) {
        // 端点不支持 SSE（或代理截断）时退回非流式：已有内容保留，重发一次拿完整结果
        if (!streamed) {
          r = await api.assistantChat(current.history, message, {
            modelId: modelId || null,
            images: attached,
          });
        } else {
          throw e;
        }
      }

      // 收尾：用完整文本覆盖（流式解码出的前缀可能少几个尾部字符）。
      // 再过一遍 unwrapReply：后端解析失败降级时，这里仍能剥掉协议 JSON 外壳。
      const answer = unwrapReply(r.text);
      updateMsg(placeholderIndex, (m) => ({
        ...m,
        content: answer,
        streaming: false,
        // 收完自动折叠，想看再点开
        thinkOpen: false,
      }));

      patchCurrent((s) => ({
        ...s,
        at: Date.now(),
        history: [
          ...s.history,
          { role: "user", content: message },
          { role: "assistant", content: answer },
        ],
      }));

      if (r.action && r.action.type !== "chat") {
        await executeAction(r.action, message);
      } else if (claimsBuiltFlow(answer)) {
        // 嘴上说「已为您生成流程」但 action 是空的：照它说的真做一次。
        // 让用户照着这句话去画布上找一个不存在的流程，比多做一次生成糟得多。
        await executeAction({ type: "build_flow", requirement: message }, message);
      }
    } catch (e) {
      // 失败的占位气泡要撤掉，否则会留一条永远空着的消息
      updateMsg(placeholderIndex, (m) => ({
        ...m,
        streaming: false,
        content: m.content || t("这轮没能拿到回复。"),
      }));
      setErr(errText(e));
    } finally {
      streamIdRef.current = null;
      setBusy(false);
    }
  };

  /** 执行一个动作。生成流程是主路径；修复 / 诊断需要运行上下文，这里给出入口提示。 */
  const executeAction = async (action: AssistantAction, fallbackRequirement: string) => {
    if (action.type === "build_flow") {
      const requirement = action.requirement.trim() || fallbackRequirement;
      setBusy(true);
      setFlowPhase(true);
      // 先占位：模型那句"已生成"到文件真正写好之间要几十秒
      // （自愈重试 + 大 token），这段时间界面上什么都没有，看起来就是卡死
      pushMsg({
        role: "assistant",
        content: "",
        pending: t("正在生成工作流…"),
        pendingAt: Date.now(),
      });
      try {
        const p = await api.assistantBuildFlow(
          requirement,
          action.path ?? undefined,
          modelId || undefined
        );
        if (p.saved_path) {
          // 文件已经写进工作目录：让流程页重拉列表，左侧目录树立刻能看到
          window.dispatchEvent(new Event("macrpa:flows-changed"));
        }
        resolvePending({
          role: "assistant",
          content:
            p.explanation ||
            (p.issues.length > 0
              ? t("这次没能生成可用的流程，原因见下。")
              : t("流程已生成，检查没问题就可以保存。")),
          proposal: p,
        });
      } catch (e) {
        dropPending();
        setErr(errText(e));
      } finally {
        setBusy(false);
        setFlowPhase(false);
      }
      return;
    }
    if (action.type === "fix_flow" || action.type === "diagnose") {
      pushMsg({
        role: "assistant",
        content: t(
          "诊断与修复需要流程和报错上下文：到「流程」页运行一次，失败后的运行面板里有「AI 诊断」按钮，那里能一键诊断、修复并应用。"
        ),
      });
    }
  };

  /** 把提案保存为流程库里的新流程（用户指定了文件的不再走这里）。 */
  const saveProposal = async (p: FlowProposalResult) => {
    setBusy(true);
    try {
      const created = await api.createFlow(p.flow.name);
      await api.saveFlow({
        ...created,
        name: p.flow.name,
        description: p.flow.description,
        variables: p.flow.variables,
        nodes: p.flow.nodes,
        edges: p.flow.edges,
        entry: p.flow.entry,
        triggers: p.flow.triggers,
      });
      pushMsg({
        role: "assistant",
        content: t("已保存为新流程「{name}」，正在打开画布…", { name: p.flow.name }),
      });
      onOpenFlow(created.id);
      onClose();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const sortedSessions = useMemo(
    () => [...sessions].sort((a, b) => b.at - a.at),
    [sessions]
  );

  /** 右侧历史栏：按"今天 / 昨天 / 7 天 / 30 天 / 更早"分组，和主流聊天产品一致 */
  const sessionGroups = useMemo(() => {
    const day = 86400000;
    const buckets: { label: string; items: Session[] }[] = [
      { label: t("今天"), items: [] },
      { label: t("昨天"), items: [] },
      { label: t("7 天内"), items: [] },
      { label: t("30 天内"), items: [] },
      { label: t("更早"), items: [] },
    ];
    for (const s of sortedSessions) {
      const days = Math.floor((Date.now() - s.at) / day);
      const idx = days <= 0 ? 0 : days === 1 ? 1 : days < 7 ? 2 : days < 30 ? 3 : 4;
      buckets[idx].items.push(s);
    }
    return buckets.filter((b) => b.items.length > 0);
  }, [sortedSessions]);

  /**
   * 语音输入。
   *
   * 桌面端走系统 Speech.framework（WKWebView 没有 Web Speech API），
   * 浏览器预览里退回 Web Speech API。两边的回调最终都写进输入框：
   * 识别器每次都返回整句，所以开录前的文字要留一份底稿拼回去。
   */
  const [listening, setListening] = useState(false);
  const recogRef = useRef<{ stop: () => void } | null>(null);
  const voiceBase = useRef("");

  const toggleVoice = () => {
    if (isTauri()) {
      if (listening) {
        setListening(false);
        void api.speechStop().catch(() => {});
        return;
      }
      voiceBase.current = input.trim() ? `${input.trim()} ` : "";
      setErr(null);
      setListening(true);
      void api.speechStart().catch((e) => {
        setListening(false);
        setErr(errText(e));
      });
      return;
    }

    const w = window as unknown as Record<string, unknown>;
    const SR = (w.SpeechRecognition ?? w.webkitSpeechRecognition) as
      | (new () => {
          lang: string;
          interimResults: boolean;
          continuous: boolean;
          start: () => void;
          stop: () => void;
          onresult: ((e: unknown) => void) | null;
          onend: (() => void) | null;
          onerror: (() => void) | null;
        })
      | undefined;
    if (!SR) {
      setErr(t("当前环境不支持语音输入，可以直接打字"));
      return;
    }
    if (listening) {
      recogRef.current?.stop();
      return;
    }
    const rec = new SR();
    rec.lang = navigator.language || "zh-CN";
    rec.interimResults = true;
    rec.continuous = false;
    // 语音转写每次都返回整句，只能覆盖；把开始前已输入的内容当底稿拼回去
    const base = input.trim() ? `${input.trim()} ` : "";
    rec.onresult = (e: unknown) => {
      const ev = e as { results: ArrayLike<ArrayLike<{ transcript: string }>> };
      let text = "";
      for (let i = 0; i < ev.results.length; i++) text += ev.results[i][0].transcript;
      setInput(base + text);
    };
    rec.onend = () => setListening(false);
    rec.onerror = () => setListening(false);
    recogRef.current = rec;
    setListening(true);
    setErr(null);
    rec.start();
  };

  // 原生识别的结果走事件通道推回来（桌面端才注册）
  useEffect(() => {
    if (!isTauri()) return;
    let dead = false;
    const offs: Array<() => void> = [];
    void (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      const offPartial = await listen<string>("speech://partial", (e) => {
        if (dead) return;
        setInput(`${voiceBase.current}${String(e.payload ?? "")}`);
      });
      const offEnd = await listen("speech://end", () => {
        if (dead) return;
        setListening(false);
        // 识别完成 / 出错后释放麦克风，绿灯别一直亮着
        void api.speechStop().catch(() => {});
      });
      const offError = await listen<string>("speech://error", (e) => {
        if (dead) return;
        setListening(false);
        setErr(String(e.payload ?? "语音识别失败"));
      });
      if (dead) {
        offPartial();
        offEnd();
        offError();
        return;
      }
      offs.push(offPartial, offEnd, offError);
    })();
    return () => {
      dead = true;
      for (const off of offs) off();
    };
  }, []);

  useEffect(
    () => () => {
      recogRef.current?.stop();
      if (isTauri()) void api.speechStop().catch(() => {});
    },
    []
  );

  /**
   * 模型选择器。
   *
   * 浮层形态放在底部状态行（用户定的位置：输入框右下角）；整页形态没有那行
   * 状态栏，就把它挪到页头右侧——和截图里的位置一致。控件只有这一份，
   * 两种形态各自决定挂在哪。
   */
  const modelPicker = (
    // 往上弹：这行贴着窗口底边，往下弹会被裁掉。
    // z-[80]：抽屉本体 z-70 且不透明，portal 弹层默认 z-50 会被它整个盖住——
    // 这就是"点模型没反应"的原因。
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          className="assistant-model-chip"
          disabled={busy}
          title={t("本轮用哪个模型回答")}
        >
          {/* 滑杆图标：模型选择是"配置"，不是"魔法" */}
          <Icon name="settings" size={10} strokeWidth={1.8} />
          <span className="assistant-model-name">{modelLabel}</span>
          <Icon name="chevron" size={11} className="assistant-model-chev" />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        side="top"
        className="z-[80] min-w-[176px] max-w-[240px] gap-0.5 p-1"
      >
        {[{ id: "", name: defaultModel || t("默认模型") }, ...models].map((m) => (
          <DropdownMenuItem
            key={m.id || "__default"}
            onSelect={() => setModelId(m.id)}
            className="justify-between gap-2 rounded-[7px] px-2 py-1.5 text-[11.5px] text-[var(--ink-2)] data-[highlighted]:bg-brand-soft data-[highlighted]:text-brand-ink"
          >
            <span className="assistant-model-opt-name">{m.name}</span>
            {modelId === m.id && <Icon name="check" size={12} />}
          </DropdownMenuItem>
        ))}
        {models.length === 0 && (
          <div className="assistant-model-empty tiny faint px-2 py-1.5">
            {t("可以在设置里添加更多模型")}
          </div>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );

  return (
    <motion.div
      className={
        page ? "rpabot-page" : `assistant-drawer ${expanded ? "expanded" : ""}`
      }
      initial={page ? false : { opacity: 0, y: 16, scale: 0.98 }}
      animate={page ? {} : { opacity: 1, y: 0, scale: 1, ...geometry }}
      onAnimationComplete={nudgeRepaint}
      exit={page ? undefined : { opacity: 0, y: 12, scale: 0.98 }}
      // 几何用 spring 才有「展开」的惯性感；透明度和位移跟着 0.2s 收口，
      // 不然透明度拖到弹簧结束会显得发闷。
      transition={{
        width: { type: "spring", stiffness: 320, damping: 34, mass: 0.9 },
        height: { type: "spring", stiffness: 320, damping: 34, mass: 0.9 },
        right: { type: "spring", stiffness: 320, damping: 34, mass: 0.9 },
        bottom: { type: "spring", stiffness: 320, damping: 34, mass: 0.9 },
        borderRadius: { duration: 0.24, ease: [0.4, 0, 0.2, 1] },
        default: { duration: 0.2, ease: [0.32, 0.72, 0, 1] },
      }}
      role="dialog"
      aria-label={t("AI小助手")}
    >
      {!page && (
      <div className="assistant-head">
        <span className="assistant-logo">
          <img src={brandIcon} alt="" aria-hidden="true" />
        </span>
        <div className="assistant-id">
          <span className="assistant-title">{t("AI小助手")}</span>
          <span className="assistant-sub">
            <i className="assistant-live-dot" aria-hidden="true" />
            {modelLabel}
          </span>
        </div>
        <div className="spacer" />
        {/* 三个图标键 + 关闭键统一用 shadcn Button（outline + icon-sm = 26px 方键）：
            描边、悬停底色、按下态、焦点环都走同一套 token，
            跟面板右上角那个关闭键（Sheet.tsx）看起来是同一种零件。 */}
        <Button
          variant="outline"
          size="icon-sm"
          className={ICON_BTN_CLS}
          onClick={startNew}
          disabled={busy}
          title={t("新对话")}
          aria-label={t("新对话")}
        >
          <Icon name="plus" size={14} />
        </Button>
        <Button
          variant="outline"
          size="icon-sm"
          className={ICON_BTN_CLS}
          onClick={() => setShowHistory((v) => !v)}
          title={t("聊天历史")}
          aria-label={t("聊天历史")}
          aria-pressed={showHistory}
        >
          <Icon name="history" size={14} />
        </Button>
        {/* 放大按钮：紧挨关闭按钮左侧，展开成贴住窗口右侧的整高侧栏 */}
        <Button
          variant="outline"
          size="icon-sm"
          className={ICON_BTN_CLS}
          onClick={() => setExpanded((v) => !v)}
          title={expanded ? t("还原为浮层") : t("放大到窗口右侧")}
          aria-label={expanded ? t("还原为浮层") : t("放大到窗口右侧")}
          aria-pressed={expanded}
        >
          <Icon name={expanded ? "collapse" : "expand"} size={14} />
        </Button>
        <Button
          variant="outline"
          size="icon-sm"
          className={ICON_BTN_CLS}
          onClick={onClose}
          title={t("关闭")}
          aria-label={t("关闭")}
        >
          <Icon name="x" size={13} />
        </Button>
      </div>
      )}

      {showHistory && (
        <div className="assistant-history">
          <div className="ah-head">
            <span className="ah-title">{t("聊天历史")}</span>
            <Button size="sm" variant="outline" onClick={startNew} disabled={busy}>
              <Icon name="plus" size={12} />
              {t("新对话")}
            </Button>
          </div>
          <div className="ah-list">
            {sortedSessions.map((s) => (
              <div
                key={s.id}
                className={`ah-item ${s.id === current.id ? "active" : ""}`}
              >
                <button className="ah-open" onClick={() => openSession(s.id)}>
                  <span className="ah-item-title">{s.title}</span>
                  <span className="ah-item-meta">
                    {new Date(s.at).toLocaleString()} ·{" "}
                    {t("{n} 条消息", {
                      n: s.msgs.filter((m) => m.role === "user").length,
                    })}
                  </span>
                </button>
                <button
                  className="ah-del"
                  onClick={() => askRemoveSession(s.id)}
                  title={t("删除这条记录")}
                  aria-label={t("删除这条记录")}
                >
                  <Icon name="trash" size={12} />
                </button>
              </div>
            ))}
            {sortedSessions.length === 0 && (
              <div className="ah-empty">{t("还没有历史记录")}</div>
            )}
          </div>
        </div>
      )}

      <div className="assistant-msgs" ref={listRef} onScroll={onListScroll} aria-live="polite">
        {page && current.msgs.length > 0 && (
          <div className="rpabot-day">{t("今天")}</div>
        )}
        {current.msgs.map((m, i) => (
          <div key={i} className={`assistant-row ${m.role}`}>
            {m.role === "assistant" && (
              <span className="assistant-avatar" aria-hidden="true">
                <img src={brandIcon} alt="" />
              </span>
            )}
            <div className="assistant-body">
              {m.role === "assistant" && (m.thinking?.length ?? 0) > 0 && (
                <div className={`assistant-think ${m.streaming ? "streaming" : ""}`}>
                  <button
                    className="think-toggle"
                    onClick={() =>
                      updateMsg(i, (x) => ({ ...x, thinkOpen: !x.thinkOpen }))
                    }
                    aria-expanded={!!m.thinkOpen}
                  >
                    {/* 思考区不加图标：标签 + 箭头够了，sparkle 那种"AI 味"装饰
                        在这条生产工具里只会显得轻浮 */}
                    <span>{m.streaming ? t("正在思考…") : t("已完成思考")}</span>
                    <Icon
                      name="chevron"
                      size={12}
                      className={`think-chevron ${m.thinkOpen ? "open" : ""}`}
                    />
                  </button>
                  {m.thinkOpen && <div className="think-body">{m.thinking}</div>}
                </div>
              )}
              <div className={`bubble ${m.role}`}>
                {m.pending ? (
                  // 等生成结果的几十秒里，这里是唯一的反馈：三个点 + 一句说明
                  <PendingBubble label={m.pending} at={m.pendingAt} />
                ) : m.role === "assistant" ? (
                  // AI 输出是 Markdown：标题 / 列表 / 代码块 / 表格都要能看。
                  // 光标作为 trailing 传进去，贴在最后一段文字末尾，不另起一行。
                  <div className="bubble-text md">
                    <Markdown
                      text={m.content}
                      trailing={
                        m.streaming && m.content ? (
                          <span className="assistant-caret" aria-hidden="true" />
                        ) : null
                      }
                    />
                  </div>
                ) : (
                  <>
                    {(m.images?.length ?? 0) > 0 && (
                      <div className="bubble-images">
                        {m.images!.map((src, k) => (
                          <img
                            key={k}
                            className="bubble-image"
                            src={src}
                            alt={t("用户上传的图片")}
                          />
                        ))}
                      </div>
                    )}
                    {m.content && <span className="bubble-text">{m.content}</span>}
                  </>
                )}
                {/* 光标只在真的有正文时出现：思考中的三个点旁边跟着一根竖线，
                    看起来像在打字，其实什么都没打出来 */}
                {m.role === "user" && m.streaming && m.content && (
                  <span className="assistant-caret" aria-hidden="true" />
                )}
                {m.streaming && !m.content && !m.thinking && (
                  <span className="thinking-dots" aria-hidden="true">
                    <i />
                    <i />
                    <i />
                  </span>
                )}
              </div>

              {/* 生成结果单独成卡、占满宽度：这是对话里唯一需要用户动手的地方 */}
              {m.proposal && (
                <div className="assistant-card">
                  <div className="ac-head">
                    <span className="ac-badge">
                      <Icon name="flow" size={13} />
                    </span>
                    <div className="ac-title-wrap">
                      <span className="ac-title">{m.proposal.flow.name}</span>
                      {m.proposal.flow.nodes.length > 0 && (
                        <span className="ac-meta">
                          {t("{n} 节点", { n: m.proposal.flow.nodes.length })} ·{" "}
                          {t("{n} 边", { n: m.proposal.flow.edges.length })}
                        </span>
                      )}
                    </div>
                  </div>

                  {m.proposal.issues.length > 0 ? (
                    <div className="ac-issues">
                      <div className="ac-issues-head">
                        <Icon name="alert" size={12} />
                        <span>{t("生成结果有问题")}</span>
                      </div>
                      <ul className="ac-issues-list">
                        {m.proposal.issues.map((x, j) => (
                          <li key={j}>{x}</li>
                        ))}
                      </ul>
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={busy}
                        onClick={() => {
                          const req =
                            [...current.msgs].reverse().find((x) => x.role === "user")
                              ?.content ?? t("重试生成");
                          void executeAction(
                            { type: "build_flow", requirement: req },
                            req
                          );
                        }}
                      >
                        {t("带着问题重试")}
                      </Button>
                    </div>
                  ) : m.proposal.saved_path ? (
                    <>
                      <div className="ac-saved">
                        <Icon name="check" size={12} />
                        <span>{t("已存进工作目录")}</span>
                        <code className="mono">{m.proposal.saved_path}</code>
                      </div>
                      {m.proposal.saved_note && (
                        <div className="ac-note">{m.proposal.saved_note}</div>
                      )}
                      {m.proposal.model_switched_from && (
                        <div className="ac-note">
                          {t("生成用的是 {model}——{from} 是推理模型，出 JSON 要慢好几倍", {
                            model: m.proposal.model,
                            from: m.proposal.model_switched_from,
                          })}
                        </div>
                      )}
                      <div className="ac-actions">
                        <Button
                          size="sm"
                          disabled={busy}
                          onClick={() => {
                            onOpenFlow(m.proposal!.flow.id);
                            onClose();
                          }}
                        >
                          <Icon name="flow" size={12} />
                          {t("打开画布")}
                        </Button>
                      </div>
                    </>
                  ) : (
                    <Button
                      size="sm"
                      disabled={busy}
                      onClick={() => saveProposal(m.proposal!)}
                    >
                      <Icon name="save" size={12} />
                      {t("保存为新流程")}
                    </Button>
                  )}
                </div>
              )}
            </div>
          </div>
        ))}
      </div>

      {/* 底部：错误 → 提示条 → 快捷提问 → 输入卡片 → 状态行。
          输入卡片装"写什么 + 传图 + 发送"，状态行右下角是模型选择器
          （用户要求的位置：输入框下面右下角）。 */}
      <div className="assistant-foot">
        {err && (
          <Alert variant="destructive" className="assistant-err">
            <Icon name="alert" size={13} />
            <div className="tiny mono">{err}</div>
          </Alert>
        )}

        {current.msgs.length === 1 && !busy && (
          <div className="assistant-quick">
            {QUICK.map((q) => (
              <button
                key={q.label}
                type="button"
                className="assistant-chip"
                onClick={() => void send(t(q.prompt))}
              >
                <Icon name={q.icon} size={12} strokeWidth={1.8} />
                {t(q.label)}
              </button>
            ))}
          </div>
        )}

        <form
          className={`assistant-composer${page ? " rpabot-composer" : ""}`}
          onSubmit={(e) => {
            e.preventDefault();
            void send(input);
          }}
          onPaste={onPaste}
          onDragOver={(e) => e.preventDefault()}
          onDrop={(e) => {
            e.preventDefault();
            addFiles(e.dataTransfer?.files ?? null);
          }}
        >
          {/* 待发图片：缩略图排在输入框上方，发出去之前能一眼确认贴对没贴对 */}
          {images.length > 0 && (
            <div className="assistant-thumbs">
              {images.map((src, i) => (
                <div key={i} className="assistant-thumb">
                  <img src={src} alt={t("待发送的图片")} />
                  <button
                    type="button"
                    className="assistant-thumb-x"
                    onClick={() => removeImage(i)}
                    title={t("移除这张图")}
                    aria-label={t("移除这张图")}
                  >
                    <Icon name="x" size={10} strokeWidth={2.6} />
                  </button>
                </div>
              ))}
            </div>
          )}

          {/* 整页形态：文件按钮在胶囊最左边 */}
          {page && (
            <button
              type="button"
              className="assistant-attach"
              onClick={() => fileRef.current?.click()}
              disabled={busy}
              title={t("上传图片，或直接把截图粘到输入框")}
              aria-label={t("上传图片")}
            >
              <Icon name="plus" size={16} strokeWidth={1.8} />
            </button>
          )}

          <textarea
            ref={taRef}
            className="assistant-input"
            rows={1}
            placeholder={t(
              page
                ? "告诉我你想做什么…（可粘贴图片，Enter 发送）"
                : "告诉我你想做什么…（可粘贴、拖拽或上传图片，Enter 发送，Shift + Enter 换行）"
            )}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onCompositionStart={() => {
              composingRef.current = true;
            }}
            onCompositionEnd={() => {
              composingRef.current = false;
              composeEndAt.current = Date.now();
            }}
            onKeyDown={(e) => {
              if (e.key !== "Enter" || e.shiftKey) return;
              // 组字中的 Enter 是选词，不能当发送。
              // 三道判断缺一不可：ref 兜住"compositionend 还没来"的情况，
              // keyCode 229 是 WebKit 组字按键的稳定信号，60ms 宽限兜住
              // "compositionend 先于 keydown"的浏览器（Chromium）。
              const composing =
                composingRef.current ||
                e.nativeEvent.isComposing ||
                e.keyCode === 229 ||
                Date.now() - composeEndAt.current < 60;
              if (composing) return;
              e.preventDefault();
              void send(input);
            }}
            disabled={busy}
          />

          <div className="assistant-composer-bar">
            {!page && (
              <button
                type="button"
                className="assistant-attach"
                onClick={() => fileRef.current?.click()}
                disabled={busy}
                title={t("上传图片，或直接把截图粘到输入框")}
                aria-label={t("上传图片")}
              >
                <Icon name="clip" size={14} strokeWidth={1.8} />
              </button>
            )}
            {/* 整页形态的右端顺序：模型 → 语音 → 发送 */}
            {page && modelPicker}
            {page && (
              <button
                type="button"
                className={`rpabot-mic${listening ? " listening" : ""}`}
                onClick={toggleVoice}
                title={t("语音输入")}
                aria-label={t("语音输入")}
                aria-pressed={listening}
              >
                <Icon name="mic" size={14} strokeWidth={1.9} />
              </button>
            )}
            <button
              className="assistant-send"
              type="submit"
              disabled={busy || (!input.trim() && images.length === 0)}
              title={t("发送")}
              aria-label={t("发送")}
            >
              <Icon name="send" size={13} strokeWidth={1.9} />
            </button>
          </div>
        </form>

        <div className="assistant-status">
          <span className="assistant-status-left">
            <i className={`assistant-live-dot ${busy ? "busy" : ""}`} aria-hidden="true" />
            {busy
              ? flowPhase
                ? t("正在生成工作流…")
                : t("正在思考…")
              : t("小助手已就绪")}
          </span>
          <div className="assistant-model-wrap">{page ? null : modelPicker}</div>
        </div>

        <input
          ref={fileRef}
          type="file"
          accept="image/*"
          multiple
          hidden
          onChange={(e) => {
            addFiles(e.target.files);
            // 清掉 value，否则同一张图选第二次不触发 change
            e.target.value = "";
          }}
        />
      </div>

      {/* 整页形态的左侧历史栏：品牌在最上，下面新对话 + 按时间分组的会话 */}
      {page && (
        <aside className="rpabot-side">
          <div className="rpabot-brand">
            <img src={brandIcon} alt="" aria-hidden="true" />
            <span>RPABot</span>
          </div>
          <button
            type="button"
            className="rpabot-new"
            onClick={startNew}
            disabled={busy}
          >
            <Icon name="plus" size={14} strokeWidth={2} />
            {t("新对话")}
          </button>
          <div className="rpabot-sessions">
            {sessionGroups.map((g) => (
              <div key={g.label} className="rpabot-group">
                <div className="rpabot-group-label">{g.label}</div>
                {g.items.map((s) => (
                  <div
                    key={s.id}
                    className={`rpabot-item${s.id === current.id ? " active" : ""}`}
                  >
                    <button
                      type="button"
                      className="rpabot-item-open"
                      onClick={() => openSession(s.id)}
                      disabled={busy}
                      title={s.title}
                    >
                      {s.title || t("新对话")}
                    </button>
                    {/* 悬停/键盘进入这一行时出现：平时不占视觉，避免列表被一排叉号糊住 */}
                    <button
                      type="button"
                      className="rpabot-item-del"
                      onClick={() => askRemoveSession(s.id)}
                      disabled={busy}
                      title={t("删除这条记录")}
                      aria-label={t("删除这条记录")}
                    >
                      <Icon name="trash" size={12} strokeWidth={1.8} />
                    </button>
                  </div>
                ))}
              </div>
            ))}
            {sortedSessions.length === 0 && (
              <div className="rpabot-empty">{t("还没有历史记录")}</div>
            )}
          </div>
        </aside>
      )}

      {/* 删除历史会话：弹一次确认，避免误点后整段对话找不回来 */}
      <Dialog
        open={pendingDelete !== null}
        onOpenChange={(open) => {
          if (!open) setPendingDelete(null);
        }}
      >
        <DialogContent className="sm:max-w-[400px]">
          <DialogHeader>
            <DialogTitle>{t("删除这条历史记录？")}</DialogTitle>
            <DialogDescription className="leading-[1.7]">
              {t("「{title}」删除后无法恢复。", { title: pendingDelete?.title ?? "" })}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setPendingDelete(null)}>
              {t("取消")}
            </Button>
            <Button
              variant="destructive"
              onClick={() => {
                if (pendingDelete) removeSession(pendingDelete.id);
                setPendingDelete(null);
              }}
            >
              {t("删除")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </motion.div>
  );
}
