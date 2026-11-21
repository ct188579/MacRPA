/**
 * 应用侧边栏（agentic 布局的左列）。
 *
 * 结构自上而下：
 * 1. 品牌头（macOS 红绿灯下方，作为拖拽区）+ 收起/展开按钮；
 * 2. 导航：概览 / 模板库 / 录制器 / 定时任务 / 插件市场 / 拾取器，
 *    末尾四项固定为设置、全局变量、使用文档、GitHub 仓库；
 *    ——点击后主区域整块切换；再点一次当前项回到画布；
 * 3. 主体：**仅在画布视图**显示 NodePalette（当前流程卡 + 文件树 + 节点库）
 *    ——面板视图不需要拖拽源，侧边栏只留导航；
 * 4. 底部工具：全局变量、文档、GitHub。
 *
 * 收起状态（图标轨）：只显示品牌图与导航图标，文字/角标/节点库全部隐藏；
 * 状态记 localStorage，画布与面板视图共用同一份收起状态。
 */

import { useEffect, useState } from "react";
import type { RefObject } from "react";
import { api } from "../lib/api";
import brandIcon from "../assets/brand-icon.png";
import { LINKS, hasLink } from "../lib/links";
import { t } from "../lib/i18n";
import type { PanelKey } from "../views/Flows";
import type { FlowCanvasApi } from "../views/canvas/FlowCanvas";
import type { PermissionStatus } from "../lib/types";
import Icon, { type IconName } from "./Icon";
import NodePalette from "../views/canvas/NodePalette";

/**
 * 导航项定义（概览在第一位：用户开机后最常确认的页面）。
 * 带 href 的项是外链（系统默认浏览器打开），没有激活态。
 */
const NAV_ITEMS: {
  label: string;
  icon: IconName;
  view?: PanelKey;
  href?: string;
}[] = [
  { view: "dashboard", label: "概览", icon: "grid" },
  { view: "rpabot", label: "RPABot", icon: "robot" },
  { view: "templates", label: "模板库", icon: "layers" },
  { view: "recorder", label: "录制器", icon: "record" },
  { view: "schedules", label: "定时任务", icon: "clock" },
  { view: "market", label: "插件市场", icon: "plug" },
  { view: "inspector", label: "拾取器", icon: "crosshair" },
  { view: "globals", label: "全局变量", icon: "variable" },
  { view: "settings", label: "设置", icon: "settings" },
  { href: LINKS.docs, label: "使用文档", icon: "book" },
  { href: LINKS.repo, label: "GitHub 仓库", icon: "github" },
];

/** 收起状态持久化 */
const LS_COLLAPSED = "macrpa.sidebar-collapsed";

function initialCollapsed(): boolean {
  try {
    return localStorage.getItem(LS_COLLAPSED) === "1";
  } catch {
    return false;
  }
}

interface Props {
  /** 当前主区域视图；null = 画布 */
  view: PanelKey | null;
  onNav: (v: PanelKey | null) => void;
  perm: PermissionStatus | null;
  /** 画布命令句柄：节点库添加/拖放转发给画布 */
  canvasApi: RefObject<FlowCanvasApi | null>;
  /** 当前流程名（当前流程卡显示） */
  currentFlowName: string | null;
  selectedFlowId: string | null;
  onOpenFlow: (id: string) => void;
  flowsVersion: string;
  /** 目录树变更后让外层刷新流程列表 */
  onFlowsChanged: () => void;
  /** 模板数量（模板库导航项的角标） */
  templatesCount: number;
}

export default function AppSidebar({
  view,
  onNav,
  perm,
  canvasApi,
  currentFlowName,
  selectedFlowId,
  onOpenFlow,
  flowsVersion,
  onFlowsChanged,
  templatesCount,
}: Props) {
  const [baseCollapsed, setBaseCollapsed] = useState(initialCollapsed);
  /**
   * 进入 RPABot 页面时自动收起侧边栏。
   *
   * 收起只作用于这一次进入：用户在 RPABot 里手动展开了就记下来，离开再回来重置。
   * 也不写 localStorage——否则"看一眼聊天页"会把全局偏好永久改成收起，
   * 下次启动应用在概览页上看到的也是一条图标轨。
   */
  const onRpabot = view === "rpabot";
  const [rpabotExpanded, setRpabotExpanded] = useState(false);
  useEffect(() => {
    setRpabotExpanded(false);
  }, [onRpabot]);
  const collapsed = onRpabot ? !rpabotExpanded : baseCollapsed;

  const toggleCollapsed = () => {
    if (onRpabot) {
      setRpabotExpanded((v) => !v);
      return;
    }
    setBaseCollapsed((v) => {
      try {
        localStorage.setItem(LS_COLLAPSED, v ? "0" : "1");
      } catch {
        /* 隐私模式写不了，无所谓 */
      }
      return !v;
    });
  };

  const nav = (target: PanelKey) => {
    // 点击已选中的导航项保持当前视图不变——回画布走面板里的
    // 「打开画布」/ 关闭按钮，导航项只负责切换视图。
    onNav(target);
  };

  const openLink = (url: string) => {
    if (!hasLink(url)) return;
    void api.openExternal(url).catch(() => {});
  };

  // 画布视图：侧边栏整条就是节点库 + 文件（品牌头/导航让位），
  // 底部保留文档 / GitHub 两个外链入口。
  if (view === null) {
    return (
      <aside className="sidebar sidebar-canvas">
        <NodePalette
          onAdd={(type, prefill) => canvasApi.current?.addNode(type, prefill)}
          onDropAt={(type, clientX, clientY, prefill) =>
            canvasApi.current?.dropNodeAt(type, clientX, clientY, prefill)
          }
          currentFlowName={currentFlowName}
          selectedFlowId={selectedFlowId}
          onOpenFlow={onOpenFlow}
          flowsVersion={flowsVersion}
          onFlowsChanged={onFlowsChanged}
        />
        <div className="sidebar-foot">
          <button
            type="button"
            className="sidebar-foot-btn"
            onClick={() => openLink(LINKS.docs)}
            title={t("使用文档")}
          >
            <Icon name="book" size={13} />
            <span>{t("使用文档")}</span>
          </button>
          <button
            type="button"
            className="sidebar-foot-btn"
            onClick={() => openLink(LINKS.repo)}
            title={t("GitHub 仓库")}
          >
            <Icon name="github" size={13} />
            <span>{t("GitHub 仓库")}</span>
          </button>
        </div>
      </aside>
    );
  }

  return (
    <aside className={`sidebar${collapsed ? " is-collapsed" : ""}`}>
      {/* 品牌头：红绿灯下方的一条，兼作窗口拖拽区；右侧是收起/展开按钮 */}
      <div className="sidebar-head" data-tauri-drag-region>
        <img className="brand-mark" src={brandIcon} alt="" aria-hidden draggable={false} />
        <span className="sidebar-title">MacRPA</span>
        <button
          type="button"
          className="sidebar-collapse-btn"
          onClick={toggleCollapsed}
          title={collapsed ? t("展开侧边栏") : t("收起侧边栏")}
          aria-label={collapsed ? t("展开侧边栏") : t("收起侧边栏")}
          aria-expanded={!collapsed}
        >
          <Icon
            name="chevron"
            size={12}
            strokeWidth={2.4}
            style={{
              transform: collapsed ? "rotate(-90deg)" : "rotate(90deg)",
              transition: "transform .2s cubic-bezier(.32,.72,0,1)",
            }}
          />
        </button>
      </div>

      <nav className="sidebar-nav" aria-label={t("导航")}>
        {NAV_ITEMS.map((item) => {
          const active = item.view != null && view === item.view;
          return (
            <button
              key={item.label}
              type="button"
              className={`sidebar-nav-item${active ? " is-active" : ""}`}
              onClick={() => (item.href ? openLink(item.href) : nav(item.view as PanelKey))}
              title={collapsed ? t(item.label) : undefined}
            >
              <Icon name={item.icon} size={14} strokeWidth={1.9} />
              <span className="sidebar-nav-label">{t(item.label)}</span>
              {item.label === "模板库" && templatesCount > 0 && (
                <span className="sidebar-nav-badge">{templatesCount}</span>
              )}
              {item.view === "settings" && !perm?.accessibility && !collapsed && (
                <span className="dot-bad" aria-label={t("辅助功能未授权")} />
              )}
            </button>
          );
        })}
      </nav>

      {/* 画布视图走上面的专用分支；这里只在面板视图渲染（纯导航） */}
      {view === null && (
        <div className="sidebar-body">
          <NodePalette
            onAdd={(type, prefill) => canvasApi.current?.addNode(type, prefill)}
            onDropAt={(type, clientX, clientY, prefill) =>
              canvasApi.current?.dropNodeAt(type, clientX, clientY, prefill)
            }
            currentFlowName={currentFlowName}
            selectedFlowId={selectedFlowId}
            onOpenFlow={onOpenFlow}
            flowsVersion={flowsVersion}
            onFlowsChanged={onFlowsChanged}
          />
        </div>
      )}

    </aside>
  );
}
