/**
 * 面板（Sheet）。
 *
 * 应用里没有侧边栏了：概览、录制器、定时任务、插件市场、拾取器、设置
 * 都是「从顶栏按钮点开、盖在画布上的一层」。它们原来各占一个整页，
 * 但用起来的真实顺序是「在画布里干活 → 偶尔去设一下 → 回来」，
 * 整页切换会把画布连同运行结果一起卸载掉，回来还得重新找位置。
 *
 * 这层壳用 shadcn/ui 的 Dialog 搭：换来的是 Radix 的 Esc 分层处理、
 * 滚动锁定和 portal 挂载。
 *
 * 刻意**不自带标题栏**：每个页面自己就有 `.topbar`（标题 + 说明 + 动作
 * 按钮），再套一层头会重复。所以这层壳只负责遮罩、卡片、右上角关闭按钮，
 * 页面原样塞进来即可。
 *
 * **但它必须是非模态的（modal={false}）**：面板是"盖在画布上的一层"，
 * 不是"接管了整个应用的对话框"。Radix 的模态 Dialog 会给 body 加
 * `pointer-events: none`，把画布、顶栏、AI 助手统统变成不可点——
 * 用户在面板开着的时候点画布上的按钮，第一次点击只是把面板关掉，
 * 第二次才点得中，看起来就是"按钮要点两下"。
 * 改成非模态后，遮罩不再吃指针事件，点别处照样关面板（Radix 的
 * outside-interaction 仍然生效），但这一次点击同时也落在真正想点的按钮上。
 */

import { useEffect, type ReactNode } from "react";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import Icon from "./Icon";
import { t } from "../lib/i18n";

interface Props {
  /** 无障碍标签：这一层是什么（页面自己的标题在内容里） */
  label: string;
  width?: number;
  /** 点遮罩、点右上角 ✕、按 Esc 都走这里 */
  onClose: () => void;
  /**
   * 内嵌模式：不做浮层（不 portal、无遮罩、无定位），作为普通区块
   * 填满父容器——侧边栏导航切换的主区域视图用这个形态。
   * 关闭按钮与 Esc 行为保持一致。
   */
  inline?: boolean;
  /**
   * 面板左边那道 3px 靛蓝电轨（画布节点同款语言）。
   * 设置页这类整页管理界面不需要，默认开着，按需关掉。
   */
  rail?: boolean;
  children: ReactNode;
}

/** Esc 关闭：非 inline 形态由 Radix 兜，inline 形态自己监听 */
function useEscape(onClose: () => void, enabled: boolean) {
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose, enabled]);
}

export default function Sheet({
  label,
  width = 940,
  onClose,
  rail = true,
  inline = false,
  children,
}: Props) {
  // Esc 关闭两条形态共用
  useEscape(onClose, inline);

  if (inline) {
    return (
      <section
        role="region"
        aria-label={label}
        className={[
          "relative flex min-h-0 flex-1 flex-col overflow-hidden",
          "bg-[var(--panel)]",
          rail
            ? "before:absolute before:left-0 before:top-0 before:h-full before:w-[2px] before:bg-brand before:content-['']"
            : "",
        ].join(" ")}
      >
        <Button
          variant="ghost"
          size="icon-sm"
          className="absolute right-[14px] top-[14px] z-30 rounded-[8px] text-[var(--ink-3)] hover:bg-brand-soft hover:text-brand-ink"
          onClick={onClose}
          title={t("关闭（Esc）")}
          aria-label={t("关闭")}
        >
          <Icon name="x" size={13} strokeWidth={2.2} />
        </Button>
        <div className="sheet-body">{children}</div>
      </section>
    );
  }

  return (
    <Dialog
      open
      /* 非模态：面板是"盖在画布上的一层"，不是接管整个应用的对话框。
         模态模式下 Radix 会锁住 body（pointer-events: none），
         画布和顶栏就都点不动了。 */
      modal={false}
      // Radix 自己不会把 open 改掉（这里恒为 true），它只是在"用户想关"时通知我们，
      // 于是关面板这件事仍然只有 onClose 一条路径。
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        overlay={false}
        aria-label={label}
        style={{ width }}
        /* 遮罩只负责压暗 + 磨砂，不吃指针事件：这样点画布/顶栏时
           这一次点击既关掉面板，又落在真正想点的按钮上（单击即达）。
           pointer-events: none 之后，Radix 仍在 document 上监听 pointerdown，
           点在面板外依然会触发关闭。 */
        overlayClassName="pointer-events-none"
        className={[
          /* 顶栏之下留 4vh：面板从上面落下来，而不是垂直居中吊在半空 */
          "left-1/2 top-[4vh] max-h-[92vh] -translate-x-1/2 translate-y-0",
          "w-[940px] max-w-[calc(100%-2rem)] sm:max-w-[94vw]",
          /* 必须用纵向 flex，不能沿用 shadcn DialogContent 的 grid：
             .sheet-body 靠 `flex:1; min-height:0` 拿到受约束的高度，
             里面的 .content 再靠 `flex:1; overflow:auto` 成为滚动容器。
             在 grid 里这两条 flex 规则不生效，行高会被内容撑开，
             外层的 max-h + overflow-hidden 就把多出来的内容裁掉了——
             表现是"下面还有内容，但既没有滚动条也滚不动"。 */
          "flex flex-col",
          "gap-0 overflow-hidden rounded-[16px] border border-[var(--line-2)] bg-[var(--panel)] p-0",
          "shadow-[var(--shadow-3)]",
          /* 签名元素：面板左边一道 3px 靛蓝电轨。
             画布上的节点也是一道 3px 颜色轨（按节点类别分色），
             这里用同一套语言说"这层是接在这台工作台上的"。
             rail={false} 可以关掉——设置页这类整页管理界面不需要这层"接在工作台上"的暗示。 */
          rail
            ? "before:absolute before:left-0 before:top-0 before:h-full before:w-[3px] before:bg-brand before:content-['']"
            : "",
          "data-[state=open]:fade-in-0 data-[state=open]:zoom-in-[0.97]",
          "data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-[0.97]",
        ].join(" ")}
      >
        {/* 关闭键用 shadcn Button：尺寸/圆角/悬停态和顶栏那排 icon 按钮同一套，
            键盘 Tab 到它时也有统一的品牌色焦点环。 */}
        <Button
          variant="ghost"
          size="icon-sm"
          className="absolute right-[14px] top-[14px] z-30 rounded-[8px] text-[var(--ink-3)] hover:bg-brand-soft hover:text-brand-ink"
          onClick={onClose}
          title={t("关闭（Esc）")}
          aria-label={t("关闭")}
        >
          <Icon name="x" size={13} strokeWidth={2.2} />
        </Button>
        <div className="sheet-body">{children}</div>
      </DialogContent>
    </Dialog>
  );
}
