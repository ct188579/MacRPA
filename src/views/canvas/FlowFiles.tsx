import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { api, errText } from "../../lib/api";
import { useI18n } from "../../lib/i18n";
import type { FlowTree, FlowTreeNode } from "../../lib/types";
import Icon, { type IconName } from "../../components/Icon";
import { askConfirm } from "../../components/Confirm";
import { Alert } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

interface Props {
  /** 当前打开的流程 id（树里高亮） */
  selectedId: string | null;
  onOpen: (id: string) => void;
  /**
   * 数据版本。外层流程列表变了（新建 / 导入 / 删除）就换一个值，
   * 这里重新拉一次树——目录树不自己轮询，避免和编辑动作抢文件。
   */
  version?: string;
  /** 树操作改了流程归属 / 删了文件夹，通知外层刷新流程列表 */
  onChanged?: () => void;
}

/** 移动多少像素才算拖，低于它仍然当点击 */
const DRAG_THRESHOLD = 4;

/** 右键点的是谁：某条流程 / 某个文件夹 / 空白处（根目录） */
type CtxTarget =
  | { kind: "flow"; rel: string; name: string; id: string }
  | { kind: "dir"; rel: string; name: string }
  | { kind: "root" };

interface MenuItem {
  label: string;
  icon: IconName;
  run: () => void;
  danger?: boolean;
  disabled?: boolean;
  /** 在这条之前画一条分隔线 */
  sepBefore?: boolean;
}

/**
 * 流程文件目录。
 *
 * 树就是磁盘：`root` 下的文件夹与 `.json` 文件，没有任何虚拟层。
 * 因此这里的操作都是文件操作（新建、改名、复制粘贴、移动、删除），
 * 文件名跟随流程名——用户在访达里看到的和界面上看到的是同一份东西。
 *
 * 用法照抄访达：**能右键的都在右键菜单里**。以前这些操作散在顶栏
 * （新建流程）和行内小按钮（删除）上，右键菜单把"对着哪个东西做操作"
 * 这件事说清楚了——顶栏的删除按钮永远不知道你想删哪一个。
 *
 * 拖拽沿用节点面板那套**鼠标事件 + 矩形命中**（不用 HTML5 DnD）：
 * WKWebView 里 `draggable` 时灵时不灵，`dataTransfer` 在 drop 阶段
 * 经常读回空串。矩形命中还不受覆盖层影响。
 */
export default function FlowFiles({ selectedId, onOpen, version, onChanged }: Props) {
  const { t } = useI18n();
  const [tree, setTree] = useState<FlowTree | null>(null);
  const [err, setErr] = useState<string | null>(null);
  /** 正向提示（导出到哪了）：和 err 分开，避免成功消息被红色样式渲染 */
  const [msg, setMsg] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [creating, setCreating] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  /** 行内改名：和新建文件夹共用一套输入框逻辑 */
  const [renaming, setRenaming] = useState<{
    rel: string;
    kind: "flow" | "dir";
    id?: string;
    /** 原名，用来判断"其实没改" */
    orig: string;
    value: string;
  } | null>(null);
  const [confirmDel, setConfirmDel] = useState<string | null>(null);
  const [dropRel, setDropRel] = useState<string | null>(null);
  const [ghost, setGhost] = useState<{ name: string; x: number; y: number } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; target: CtxTarget } | null>(null);
  /** 应用内剪贴板：只记住"复制了哪条流程"，粘贴时再向后端要一份副本 */
  const [clip, setClip] = useState<{ id: string; name: string } | null>(null);
  /** 刚操作完的那一行闪一下：粘贴 / 新建之后要能看出东西落在哪 */
  const [flash, setFlash] = useState<string | null>(null);
  const [q, setQ] = useState("");

  const drag = useRef<{ id: string; name: string; x: number; y: number; active: boolean } | null>(
    null
  );
  /** 拖完紧跟一次 click，不压掉会「拖一个、开一个」 */
  const swallow = useRef(false);

  const load = useCallback(async () => {
    try {
      setTree(await api.flowTree());
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  }, []);

  useEffect(() => {
    load();
  }, [load, version]);

  // 首次拿到树时把根下的文件夹展开：默认全折叠会让人以为目录是空的
  useEffect(() => {
    if (!tree) return;
    setExpanded((prev) => {
      if (prev.size > 0) return prev;
      const next = new Set<string>();
      for (const n of tree.nodes) if (n.kind === "dir") next.add(n.rel);
      return next;
    });
  }, [tree]);

  useEffect(() => {
    if (!flash) return;
    const t = window.setTimeout(() => setFlash(null), 1400);
    return () => window.clearTimeout(t);
  }, [flash]);

  useEffect(() => {
    if (!msg) return;
    const t = window.setTimeout(() => setMsg(null), 6000);
    return () => window.clearTimeout(t);
  }, [msg]);

  // ---------------------------------------------------------------- 拖拽移动

  /** 把流程移进某个文件夹（`target` 空串 = 根目录）。 */
  const moveTo = async (id: string, target: string) => {
    try {
      setTree(await api.moveFlow(id, target));
      setErr(null);
      if (target) setExpanded((s) => new Set(s).add(target));
    } catch (e) {
      setErr(errText(e));
    }
  };

  useEffect(() => {
    const folderAt = (x: number, y: number): string | null => {
      const rows = document.querySelectorAll<HTMLElement>("[data-drop-rel]");
      for (const el of Array.from(rows)) {
        const r = el.getBoundingClientRect();
        if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
          // 根行是 ""，它同时也是"合法目标"，所以用 null 表示"没命中"
          return el.dataset.dropRel ?? null;
        }
      }
      return null;
    };

    const move = (e: MouseEvent) => {
      const d = drag.current;
      if (!d) return;
      if (!d.active) {
        if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < DRAG_THRESHOLD) return;
        d.active = true;
        swallow.current = true;
        document.body.classList.add("node-dragging");
      }
      setGhost({ name: d.name, x: e.clientX, y: e.clientY });
      setDropRel(folderAt(e.clientX, e.clientY));
      e.preventDefault();
    };

    const up = (e: MouseEvent) => {
      const d = drag.current;
      drag.current = null;
      if (!d?.active) {
        setGhost(null);
        setDropRel(null);
        return;
      }
      const target = folderAt(e.clientX, e.clientY);
      document.body.classList.remove("node-dragging");
      setGhost(null);
      setDropRel(null);
      if (target !== null) void moveTo(d.id, target);
      window.setTimeout(() => {
        swallow.current = false;
      }, 0);
    };

    const cancel = () => {
      if (!drag.current) return;
      drag.current = null;
      document.body.classList.remove("node-dragging");
      setGhost(null);
      setDropRel(null);
      swallow.current = false;
    };

    window.addEventListener("mousemove", move);
    // 捕获阶段：画布 / 弹窗内部会 stopPropagation，冒泡阶段收不到
    window.addEventListener("mouseup", up, true);
    window.addEventListener("blur", cancel);
    return () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up, true);
      window.removeEventListener("blur", cancel);
      document.body.classList.remove("node-dragging");
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // 右键菜单：点别处 / Esc / 滚动 / 失焦就关掉
  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    // 捕获阶段能收到所有点击，所以必须自己放过落在菜单里的那一下——
    // 否则 mousedown 先把菜单关掉，click 根本没机会落到按钮上
    const onDown = (e: MouseEvent) => {
      const el = e.target as HTMLElement | null;
      if (el?.closest?.(".ctx-menu")) return;
      close();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("scroll", close, true);
    window.addEventListener("resize", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("scroll", close, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [menu]);

  // ---------------------------------------------------------------- 操作

  const createFolder = async (parent: string, name: string) => {
    try {
      setTree(await api.createFolder(parent, name));
      setCreating(null);
      setDraft("");
      setExpanded((s) => new Set(s).add(parent));
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  };

  const removeFolder = async (rel: string) => {
    // 删除是破坏性的：第一次点只切到「确认」态，第二次才真删
    if (confirmDel !== rel) {
      setConfirmDel(rel);
      return;
    }
    setConfirmDel(null);
    try {
      setTree(await api.deleteFolder(rel, true));
      setErr(null);
      onChanged?.();
    } catch (e) {
      setErr(errText(e));
    }
  };

  const changeRoot = async () => {
    try {
      const next = await api.setWorkspaceRoot();
      // null = 用户在系统面板里点了取消，不是错误
      if (!next) return;
      setTree(next);
      setExpanded(new Set());
      setErr(null);
      onChanged?.();
    } catch (e) {
      setErr(errText(e));
    }
  };

  /** 在某个文件夹里新建一条流程：建完直接打开，省一次点击 */
  const createFlowIn = async (parent: string) => {
    try {
      const f = await api.createFlowIn(parent);
      await load();
      // 先告诉外层"打开哪条"，再让它刷新列表：
      // 反过来的话，外层那次"刷新后重读当前流程"读到的是**上一条**的 id，
      // 它的结果晚回来会把刚打开的新流程顶掉（画布停在旧流程上）。
      onOpen(f.id);
      onChanged?.();
      if (parent) setExpanded((s) => new Set(s).add(parent));
      setFlash(f.id);
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  };

  /** 粘贴 = 让后端复制一份到目标文件夹（副本必须换 id） */
  const paste = async (target: string) => {
    if (!clip) return;
    try {
      const f = await api.duplicateFlow(clip.id, target);
      await load();
      onChanged?.();
      if (target) setExpanded((s) => new Set(s).add(target));
      setFlash(f.id);
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  };

  const removeFlow = async (id: string, name: string) => {
    // 用应用内确认框而不是 window.confirm：WKWebView 没实现 confirm 面板，
    // 原生 confirm 会**静默返回 false**（表现就是"点了删除没反应"）
    const ok = await askConfirm(
      t("确定删除流程「{name}」？\n（文件会从工作目录里删掉）", { name }),
      { ok: "删除" }
    );
    if (!ok) return;
    try {
      await api.deleteFlow(id);
      await load();
      onChanged?.();
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  };

  const commitRename = async () => {
    if (!renaming) return;
    const name = renaming.value.trim();
    if (!name || name === renaming.orig) {
      setRenaming(null);
      return;
    }
    try {
      if (renaming.kind === "flow" && renaming.id) {
        await api.renameFlow(renaming.id, name);
        await load();
      } else {
        setTree(await api.renameFolder(renaming.rel, name));
      }
      setRenaming(null);
      setErr(null);
      onChanged?.();
    } catch (e) {
      setErr(errText(e));
    }
  };

  // ---------------------------------------------------------------- 右键菜单

  const openMenu = (e: ReactMouseEvent, target: CtxTarget) => {
    e.preventDefault();
    e.stopPropagation();
    drag.current = null;
    setMenu({ x: e.clientX, y: e.clientY, target });
  };

  const menuItems = (cur: CtxTarget): MenuItem[] => {
    if (cur.kind === "flow") {
      return [
        { label: t("打开"), icon: "play", run: () => onOpen(cur.id) },
        {
          label: t("重命名…"),
          icon: "save",
          sepBefore: true,
          run: () =>
            setRenaming({ rel: cur.rel, kind: "flow", id: cur.id, orig: cur.name, value: cur.name }),
        },
        { label: t("拷贝"), icon: "copy", run: () => setClip({ id: cur.id, name: cur.name }) },
        { label: t("导出 JSON…"), icon: "download", run: () => void exportFlow(cur.id, cur.name) },
        { label: t("在访达中显示"), icon: "folder", run: () => void reveal(cur.rel) },
        {
          label: t("删除"),
          icon: "trash",
          danger: true,
          sepBefore: true,
          run: () => void removeFlow(cur.id, cur.name),
        },
      ];
    }
    const startCreate = (parent: string) => {
      setCreating(parent);
      setDraft("");
      if (parent) setExpanded((s) => new Set(s).add(parent));
    };
    const pasteLabel = clip ? t("粘贴「{name}」", { name: clip.name }) : t("粘贴");

    if (cur.kind === "dir") {
      // 对着文件夹右键：所有"往这里放东西"的操作都在前排
      return [
        { label: t("新建工作流"), icon: "plus", run: () => void createFlowIn(cur.rel) },
        { label: t("新建文件夹"), icon: "folder", run: () => startCreate(cur.rel) },
        {
          label: pasteLabel,
          icon: "copy",
          disabled: !clip,
          run: () => void paste(cur.rel),
        },
        {
          label: t("重命名…"),
          icon: "save",
          sepBefore: true,
          run: () => setRenaming({ rel: cur.rel, kind: "dir", orig: cur.name, value: cur.name }),
        },
        { label: t("在访达中显示"), icon: "folder", run: () => void reveal(cur.rel) },
        {
          label: t("删除文件夹"),
          icon: "trash",
          danger: true,
          run: () => void removeFolderConfirm(cur.rel),
        },
      ];
    }

    // 空白处右键 = 根目录
    return [
      { label: t("新建工作流"), icon: "plus", run: () => void createFlowIn("") },
      { label: t("新建文件夹"), icon: "folder", run: () => startCreate("") },
      {
        label: pasteLabel,
        icon: "copy",
        disabled: !clip,
        run: () => void paste(""),
      },
      { label: t("刷新"), icon: "refresh", sepBefore: true, run: () => void load() },
      { label: t("在访达中打开"), icon: "folder", run: () => void reveal("") },
      { label: t("更改工作目录…"), icon: "settings", run: () => void changeRoot() },
    ];
  };

  /**
   * 导出流程 JSON：先弹系统保存面板让用户挑位置，取消就什么都不做。
   * 默认文件名用流程名（非法字符换成 `-`），后缀固定 `.macrpa.json`。
   */
  const exportFlow = async (id: string, name: string) => {
    try {
      const target = await api.pickSavePath(
        t("导出流程 JSON"),
        `${name.replace(/[/\\:*?"<>|]/g, "-")}.macrpa.json`
      );
      // 系统面板里点了取消：不是失败，不弹任何提示
      if (!target) return;
      const path = await api.exportFlow(id, target);
      // 导出成功走中性提示：写成红色错误条会让人以为失败了
      setMsg(t("已导出到 {path}", { path }));
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  };

  const reveal = async (rel: string) => {
    try {
      await api.revealPath(rel);
    } catch (e) {
      setErr(errText(e));
    }
  };

  /** 菜单里的删除文件夹：菜单本身就是"确认过要动这个"的动作，但仍问一句 */
  const removeFolderConfirm = async (rel: string) => {
    const ok = await askConfirm(
      t("确定删除文件夹「{name}」？\n里面的流程会一起删掉。", {
        name: rel.split("/").pop() ?? rel,
      }),
      { ok: "删除" }
    );
    if (!ok) return;
    try {
      setTree(await api.deleteFolder(rel, true));
      setErr(null);
      onChanged?.();
    } catch (e) {
      setErr(errText(e));
    }
  };

  // ---------------------------------------------------------------- 渲染

  const keyword = q.trim().toLowerCase();
  const visible = (n: FlowTreeNode): boolean => {
    if (!keyword) return true;
    if (n.name.toLowerCase().includes(keyword)) return true;
    return n.children.some(visible);
  };

  const renderLevel = (nodes: FlowTreeNode[], depth: number, parentRel: string): ReactNode[] => {
    const out: ReactNode[] = [];
    const shown = nodes.filter(visible);

    for (const n of shown) {
      const pad = { paddingLeft: 7 + depth * 13 };

      if (n.kind === "dir") {
        // 搜索时强制展开：否则命中的文件藏在折叠的文件夹里，看起来像没结果
        const open = keyword ? true : expanded.has(n.rel);
        const dropping = dropRel === n.rel;
        out.push(
          <div
            key={`d:${n.rel}`}
            data-drop-rel={n.rel}
            className={`ft-row ft-dir ${dropping ? "is-drop" : ""} ${
              flash === n.rel ? "is-flash" : ""
            }`}
            style={pad}
            role="button"
            tabIndex={0}
            onClick={() => {
              setExpanded((s) => {
                const next = new Set(s);
                if (next.has(n.rel)) next.delete(n.rel);
                else next.add(n.rel);
                return next;
              });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                (e.currentTarget as HTMLElement).click();
              }
            }}
            onContextMenu={(e) =>
              openMenu(e, { kind: "dir", rel: n.rel, name: n.name })
            }
            onMouseLeave={() => {
              if (confirmDel === n.rel) setConfirmDel(null);
            }}
            title={n.rel}
          >
            <span className={`ft-caret ${open ? "open" : ""}`}>
              <Icon name="chevron" size={10} strokeWidth={2.4} />
            </span>
            <span className="ft-ico">
              <Icon name="folder" size={12} strokeWidth={1.8} />
            </span>
            {renaming?.rel === n.rel ? (
              <input
                className="ft-input"
                autoFocus
                value={renaming.value}
                onChange={(e) => setRenaming({ ...renaming, value: e.target.value })}
                onClick={(e) => e.stopPropagation()}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void commitRename();
                  if (e.key === "Escape") setRenaming(null);
                }}
                onBlur={() => void commitRename()}
              />
            ) : (
              <span className="ft-name">{n.name}</span>
            )}
            <span className="ft-meta">{countFiles(n)}</span>
            <span className="ft-acts">
              <Button
                size="icon-xs"
                variant="ghost"
                className="text-[var(--ink-3)]"
                title={t("在这里新建子文件夹")}
                aria-label={t("新建子文件夹")}
                onClick={(e) => {
                  e.stopPropagation();
                  setCreating(n.rel);
                  setDraft("");
                  setExpanded((s) => new Set(s).add(n.rel));
                }}
              >
                <Icon name="plus" size={10} strokeWidth={2.6} />
              </Button>
              <Button
                size={confirmDel === n.rel ? "xs" : "icon-xs"}
                variant={confirmDel === n.rel ? "destructive" : "ghost"}
                className={
                  confirmDel === n.rel ? "h-[21px] w-auto px-[5px]" : "text-[var(--ink-3)]"
                }
                title={
                  confirmDel === n.rel
                    ? t("再点一次确认删除（含里面的流程）")
                    : t("删除文件夹")
                }
                aria-label={t("删除文件夹")}
                onClick={(e) => {
                  e.stopPropagation();
                  void removeFolder(n.rel);
                }}
              >
                {confirmDel === n.rel ? (
                  <span className="ft-confirm">{t("删")}</span>
                ) : (
                  <Icon name="trash" size={10} />
                )}
              </Button>
            </span>
          </div>
        );
        if (open) out.push(...renderLevel(n.children, depth + 1, n.rel));
        continue;
      }

      const clickable = !!n.id;
      const editing = renaming?.rel === n.rel;
      out.push(
        <div
          key={`f:${n.rel}`}
          role="button"
          tabIndex={0}
          className={`ft-row ft-file ${n.id && n.id === selectedId ? "active" : ""} ${
            n.kind === "bad" ? "is-bad" : ""
          } ${dropRel === n.rel ? "is-drop" : ""} ${
            (n.id && flash === n.id) || flash === n.rel ? "is-flash" : ""
          }`}
          style={pad}
          title={`${n.rel}\n${t("{n} 节点", { n: n.node_count })} · ${n.trigger}\n${t("右键：重命名 / 拷贝 / 删除")}`}
          onMouseDown={(e) => {
            if (!clickable || e.button !== 0 || editing) return;
            drag.current = {
              id: n.id!,
              name: n.name,
              x: e.clientX,
              y: e.clientY,
              active: false,
            };
          }}
          onClick={() => {
            if (swallow.current || editing) return;
            if (n.id) onOpen(n.id);
            else setErr(n.error ?? t("这个文件解析不出流程"));
          }}
          onContextMenu={(e) =>
            n.id
              ? openMenu(e, { kind: "flow", rel: n.rel, name: n.name, id: n.id })
              : e.preventDefault()
          }
          onKeyDown={(e) => {
            if ((e.key === "Enter" || e.key === " ") && n.id) {
              e.preventDefault();
              onOpen(n.id);
            }
          }}
        >
          <span className="ft-caret" />
          <span className="ft-ico">
            <Icon name="file" size={11} strokeWidth={1.8} />
          </span>
          {editing ? (
            <input
              className="ft-input"
              autoFocus
              value={renaming.value}
              onChange={(e) => setRenaming({ ...renaming, value: e.target.value })}
              onClick={(e) => e.stopPropagation()}
              onKeyDown={(e) => {
                if (e.key === "Enter") void commitRename();
                if (e.key === "Escape") setRenaming(null);
              }}
              onBlur={() => void commitRename()}
            />
          ) : (
            <span className="ft-name">{n.name}</span>
          )}
          {n.kind === "bad" ? (
            <Badge
              variant="destructive"
              className="ft-bad h-[15px] rounded-[5px] px-[5px] py-0 text-[9px] font-semibold"
            >
              {t("坏文件")}
            </Badge>
          ) : (
            <span className="ft-meta">{n.node_count}</span>
          )}
        </div>
      );
    }

    // 新建文件夹的输入框挂在**所属层级**的末尾：只在这一层插一次，
    // 递归里不会再各插一次
    if (creating === parentRel) out.push(inputRow(parentRel, depth));
    return out;
  };

  const inputRow = (parent: string, depth: number) => (
    <div key={`new:${parent}`} className="ft-row ft-dir is-new" style={{ paddingLeft: 7 + depth * 13 }}>
      <span className="ft-caret" />
      <span className="ft-ico">
        <Icon name="folder" size={12} strokeWidth={1.8} />
      </span>
      <input
        className="ft-input"
        autoFocus
        value={draft}
        placeholder={t("文件夹名")}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && draft.trim()) void createFolder(parent, draft.trim());
          if (e.key === "Escape") {
            setCreating(null);
            setDraft("");
          }
        }}
        onBlur={() => {
          // 失焦即放弃：误点别的地方不该留下一个空输入框
          if (!draft.trim()) setCreating(null);
        }}
      />
    </div>
  );

  const rootName = tree ? tree.root.split("/").filter(Boolean).pop() ?? tree.root : "";

  const items = menu ? menuItems(menu.target) : [];
  // 菜单落在哪：先按指针位置画，挂载后量真实尺寸再夹回视口内。
  // 用估算高度（行数 × 28）不行——标题行、分隔线、内边距加起来差几十像素，
  // 靠近底边时最后一项会被窗口裁掉。
  const menuRef = useRef<HTMLDivElement>(null);
  const [menuPos, setMenuPos] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    if (!menu || !menuRef.current) {
      setMenuPos(null);
      return;
    }
    const el = menuRef.current;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    setMenuPos({
      left: Math.max(8, Math.min(menu.x, window.innerWidth - w - 8)),
      top: Math.max(8, Math.min(menu.y, window.innerHeight - h - 8)),
    });
  }, [menu]);

  const menuStyle: CSSProperties = menu
    ? {
        left: menuPos?.left ?? menu.x,
        top: menuPos?.top ?? menu.y,
        // 量尺寸那一帧不能给人看见，否则会看到菜单先跳一下
        visibility: menuPos ? "visible" : "hidden",
      }
    : {};

  return (
    <div className="flow-files">
      <div className="ft-head">
        <div
          className={`ft-root ${dropRel === "" ? "is-drop" : ""}`}
          data-drop-rel=""
          title={`${tree?.root ?? ""}\n${t("拖到这里 = 移到根目录")}\n${t("右键：新建 / 粘贴 / 换目录")}`}
          onContextMenu={(e) => openMenu(e, { kind: "root" })}
          onMouseLeave={() => confirmDel === "" && setConfirmDel(null)}
        >
          <Icon name="folder" size={12} strokeWidth={1.8} />
          <span className="ft-root-name">{rootName || t("工作目录")}</span>
          <span className="ft-meta">{tree?.count ?? 0}</span>
        </div>
        <div className="ft-tools">
          <Button
            size="icon-xs"
            variant="ghost"
            className="text-[var(--ink-3)]"
            title={t("新建工作流")}
            aria-label={t("新建工作流")}
            onClick={() => void createFlowIn("")}
          >
            <Icon name="plus" size={11} strokeWidth={2.6} />
          </Button>
          <Button
            size="icon-xs"
            variant="ghost"
            className="text-[var(--ink-3)]"
            title={t("新建文件夹")}
            aria-label={t("新建文件夹")}
            onClick={() => {
              setCreating("");
              setDraft("");
            }}
          >
            <Icon name="folder" size={11} strokeWidth={1.8} />
          </Button>
          <Button
            size="icon-xs"
            variant="ghost"
            className="text-[var(--ink-3)]"
            title={t("刷新")}
            aria-label={t("刷新")}
            onClick={() => void load()}
          >
            <Icon name="refresh" size={11} />
          </Button>
          <Button
            size="icon-xs"
            variant="ghost"
            className="text-[var(--ink-3)]"
            title={t("在访达中打开工作目录")}
            aria-label={t("在访达中打开")}
            onClick={() => void reveal("")}
          >
            <Icon name="share" size={11} />
          </Button>
          <Button
            size="icon-xs"
            variant="ghost"
            className="text-[var(--ink-3)]"
            title={t("更改工作目录…")}
            aria-label={t("更改工作目录")}
            onClick={() => void changeRoot()}
          >
            <Icon name="settings" size={11} />
          </Button>
        </div>
      </div>

      <div className="ft-search">
        <span className="palette-search-icon">
          <Icon name="search" size={11} />
        </span>
        <Input
          className="h-[27px] pl-[25px] text-[12px]"
          placeholder={t("搜索文件…")}
          value={q}
          onChange={(e) => setQ(e.target.value)}
        />
      </div>

      <div
        className="ft-scroll"
        onContextMenu={(e) => {
          // 只在空白处弹根菜单：点在行上时行自己处理过了
          if (e.target === e.currentTarget) openMenu(e, { kind: "root" });
        }}
      >
        {!tree ? (
          <div className="empty">{t("读取目录…")}</div>
        ) : tree.nodes.length === 0 && !creating ? (
          <div className="empty" style={{ padding: "22px 12px" }}>
            {t("这个目录还没有流程")}
            <br />
            <span className="tiny">{t("右键新建一条，或换一个目录")}</span>
          </div>
        ) : (
          <>
            {tree.nodes.filter(visible).length === 0 && creating === null && keyword && (
              <div className="empty" style={{ padding: "22px 12px" }}>
                {t("没有匹配的文件")}
              </div>
            )}
            {renderLevel(tree.nodes, 0, "")}
          </>
        )}
      </div>

      {err && (
        <Alert
          variant="destructive"
          className="mx-[9px] mb-1.5 mt-0 grid-cols-[1fr] max-h-[46px] overflow-hidden rounded-[7px] px-2 py-1 text-[10.5px] leading-[1.45]"
          title={err}
        >
          {err}
        </Alert>
      )}

      {msg && !err && (
        <Alert
          variant="success"
          className="mx-[9px] mb-1.5 mt-0 grid-cols-[1fr] max-h-[46px] overflow-hidden rounded-[7px] px-2 py-1 text-[10.5px] leading-[1.45]"
          title={msg}
        >
          {msg}
        </Alert>
      )}

      <div className="ft-foot">
        {tree ? (
          <span title={tree.root}>{t("右键：新建 / 重命名 / 拷贝粘贴 / 删除")}</span>
        ) : (
          <span>{t("读取中…")}</span>
        )}
      </div>

      {menu &&
        createPortal(
          <div
            ref={menuRef}
            className="ctx-menu"
            style={menuStyle}
            onMouseDown={(e) => e.stopPropagation()}
            onContextMenu={(e) => e.preventDefault()}
          >
            <div className="ctx-head">
              {menu.target.kind === "root" ? rootName : menu.target.name}
            </div>
            {items.map((it) => (
              <button
                key={it.label}
                className={`ctx-item ${it.danger ? "is-danger" : ""} ${
                  it.sepBefore ? "sep" : ""
                }`}
                disabled={it.disabled}
                onClick={() => {
                  setMenu(null);
                  it.run();
                }}
              >
                <Icon name={it.icon} size={12} strokeWidth={1.8} />
                <span>{it.label}</span>
              </button>
            ))}
          </div>,
          document.body
        )}

      {ghost &&
        createPortal(
          <div className="ft-ghost" style={{ left: ghost.x, top: ghost.y }}>
            <Icon name="file" size={11} strokeWidth={1.8} />
            <span>{ghost.name}</span>
            <span className="ft-ghost-hint">
              {dropRel === null ? t("拖到文件夹") : dropRel === "" ? t("移到根目录") : t("移到这里")}
            </span>
          </div>,
          document.body
        )}
    </div>
  );
}

/** 文件夹里的流程总数（含子文件夹），显示在目录行右侧 */
function countFiles(n: FlowTreeNode): number {
  return n.children.reduce((sum, c) => sum + (c.kind === "dir" ? countFiles(c) : 1), 0);
}
