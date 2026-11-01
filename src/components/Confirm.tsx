/**
 * 应用内确认框。
 *
 * **为什么不用 `window.confirm()`**：Tauri 的 WKWebView 没有实现
 * `webView:runJavaScriptConfirmPanelWithMessage:`（wry 里根本没有这个 UI delegate
 * 方法），WebKit 的默认行为是**当作点了取消**——`confirm()` 永远返回 `false`，
 * 也不报任何错。表现出来就是"右键删除点了没反应"，而且没有任何线索可查。
 *
 * 所以自己画一个。用法和 `confirm()` 一样，只是异步：
 *
 * ```ts
 * if (!(await askConfirm(t("删掉这条流程？"), { ok: "删除" }))) return;
 * ```
 *
 * 宿主 `<ConfirmHost/>` 挂在 App 根上，因此组件树之外的代码（数据层回调、
 * 定时器、事件监听）也能调用——这是不用 Context 的原因。
 *
 * 没挂宿主时**一律返回 false**：宁可什么都不做，也绝不因为"确认框没出来"
 * 就悄悄执行删除。
 *
 * 外观用 shadcn/ui 的 AlertDialog：焦点陷阱、Esc 关闭、遮罩点击都由 Radix 处理，
 * 不用自己再兜一遍键盘事件。
 */

import { useCallback, useEffect, useState } from "react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { t } from "../lib/i18n";

interface Ask {
  /** 正文，可含 `\n`（用 pre-wrap 渲染） */
  text: string;
  /** 确认按钮文案（中文原文，渲染时翻） */
  ok: string;
  /** 危险操作：确认按钮走红色 */
  danger: boolean;
  resolve: (v: boolean) => void;
}

/** 排队：连续触发两次确认时，前一个不该被后一个顶掉 */
const queue: Ask[] = [];
/** 宿主注册的"队列变了"通知。null = 宿主没挂载 */
let notify: (() => void) | null = null;

export function askConfirm(
  text: string,
  opts: { ok?: string; danger?: boolean } = {}
): Promise<boolean> {
  return new Promise<boolean>((resolve) => {
    if (!notify) {
      // 宿主没挂上：当作"没确认"，绝不默认放行
      resolve(false);
      return;
    }
    queue.push({
      text,
      ok: opts.ok ?? "确定",
      danger: opts.danger ?? true,
      resolve,
    });
    notify();
  });
}

export function ConfirmHost() {
  const [, bump] = useState(0);
  const rerender = useCallback(() => bump((n) => n + 1), []);

  useEffect(() => {
    notify = rerender;
    // 挂载前可能已经有排队的（理论上不会，防御一下）
    rerender();
    return () => {
      notify = null;
      // 宿主被卸载时把悬着的 Promise 全部按"取消"收掉，别让调用方永远 await
      while (queue.length) queue.shift()!.resolve(false);
    };
  }, [rerender]);

  const cur = queue[0] ?? null;

  const answer = useCallback(
    (v: boolean) => {
      queue.shift()?.resolve(v);
      bump((n) => n + 1);
    },
    []
  );

  // 键盘：Esc 取消 / Enter 确认。捕获阶段抢在画布的全局快捷键之前。
  useEffect(() => {
    if (!cur) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        answer(false);
      } else if (e.key === "Enter") {
        e.preventDefault();
        e.stopImmediatePropagation();
        answer(true);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [cur, answer]);

  if (!cur) return null;

  return (
    <AlertDialog
      open
      onOpenChange={(open) => {
        // Radix 侧来的关闭（Esc / 点遮罩）一律按"取消"处理
        if (!open) answer(false);
      }}
    >
      <AlertDialogContent
        className="max-w-[420px] gap-0 rounded-[12px] border border-[var(--line)] bg-[var(--panel)] p-0 shadow-[var(--shadow-3)]"
        onOpenAutoFocus={(e) => {
          // 默认焦点落在「取消」上：危险操作不该一个回车就执行
          e.preventDefault();
        }}
      >
        <AlertDialogHeader className="px-5 pt-5">
          <AlertDialogTitle className="text-[13px] font-medium leading-[1.55] whitespace-pre-wrap text-[var(--ink)]">
            {cur.text}
          </AlertDialogTitle>
        </AlertDialogHeader>
        <AlertDialogFooter className="mt-4 gap-2 px-5 pb-5">
          <AlertDialogCancel
            className="h-[26px] rounded-[8px] border border-[var(--line-2)] bg-[var(--panel)] px-[11px] text-[12px] font-medium text-[var(--ink)] shadow-none hover:bg-[var(--panel-2)]"
            onClick={() => answer(false)}
          >
            {t("取消")}
          </AlertDialogCancel>
          <AlertDialogAction
            className={
              cur.danger
                ? "h-[26px] rounded-[8px] bg-destructive px-[11px] text-[12px] font-medium text-white shadow-none hover:bg-[var(--danger-fill)]"
                : "h-[26px] rounded-[8px] bg-brand px-[11px] text-[12px] font-medium text-white shadow-none hover:bg-brand-deep"
            }
            onClick={(e) => {
              // AlertDialogAction 默认会自己关掉弹层，但队列里的 Promise
              // 得由 answer() 收口，所以这里先拦住默认行为。
              e.preventDefault();
              answer(true);
            }}
          >
            {t(cur.ok)}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
