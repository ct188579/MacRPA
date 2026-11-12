/**
 * 变量展示。
 *
 * 运行结果里一直有 `variables`（引擎每步都在维护上下文），但界面从来没显示过——
 * 调试时最想知道的就是"这一步的变量到底长什么样"。两个形态：
 *
 * - `VarChips`：暂停条上的紧凑版，一行塞进几个 `$name = 值`。
 * - `VarTable`：运行结果面板里的完整版，长文本/表格都能看。
 */

import { useState } from "react";
import { t } from "../lib/i18n";
import Icon from "./Icon";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

/**
 * 后端 `Value` 是 tagged enum，序列化出来长这样：`{"type":"str","value":"…"}`。
 *
 * 那是**内部表示**，直接 `JSON.stringify` 摆给用户看，一个字符串就变成
 * `{"type":"str","value":"…"}`，套进对象再叠一层：
 *
 * ```json
 * {"type":"map","value":{"data":{"type":"map","value":{"value":{"type":"str","value":"…"}}}}}
 * ```
 *
 * 用户看到五六层括号，数据本身反而找不着了（还容易以为流程出了错）。
 * 这里先还原成普通 JSON，再交给后面的格式化。
 *
 * 表格不展开成对象：`{columns, rows}` 那种结构渲染出来是一坨，交给 `isTable`
 * 走「表格 N 行」的摘要。
 */
function unwrap(raw: unknown): unknown {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return raw;
  const o = raw as { type?: unknown; value?: unknown };
  if (typeof o.type !== "string") return raw;
  // unit variant 没有 value 字段
  if (o.type === "null") return null;
  if (!("value" in o)) return raw;
  switch (o.type) {
    case "bool":
    case "int":
    case "float":
    case "str":
      return o.value;
    case "list":
      return Array.isArray(o.value) ? o.value.map(unwrap) : o.value;
    case "map": {
      const m = o.value;
      if (!m || typeof m !== "object" || Array.isArray(m)) return m;
      const out: Record<string, unknown> = {};
      for (const [k, x] of Object.entries(m as Record<string, unknown>)) out[k] = unwrap(x);
      return out;
    }
    case "table":
      return o.value;
    default:
      return raw;
  }
}

function isTable(v: unknown): v is { rows: Record<string, unknown>[] } {
  return Boolean(v && typeof v === "object" && Array.isArray((v as { rows?: unknown }).rows));
}

/** 一行能读懂的表示：字符串不加引号，对象压成 JSON，表格写行数 */
export function prettyValue(raw: unknown, max = 60): string {
  const v = unwrap(raw);
  if (v === null || v === undefined) return "—";
  if (typeof v === "string") return v.length > max ? `${v.slice(0, max)}…` : v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  if (isTable(v)) return t("表格 {n} 行", { n: v.rows.length });
  if (Array.isArray(v)) return t("列表 {n} 项", { n: v.length });
  try {
    const s = JSON.stringify(v);
    return s.length > max ? `${s.slice(0, max)}…` : s;
  } catch {
    return String(v);
  }
}

/**
 * 不截断的完整值。对象按缩进排版——展开后一长串单行 JSON 还是没法读。
 * 表格 / 列表仍然只给摘要（展开成几千行没有意义），和 `prettyValue` 保持一致。
 */
function fullValue(raw: unknown): string {
  const v = unwrap(raw);
  if (v === null || v === undefined) return "—";
  if (typeof v === "string") return v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  if (isTable(v)) return t("表格 {n} 行", { n: v.rows.length });
  if (Array.isArray(v)) return t("列表 {n} 项", { n: v.length });
  try {
    return JSON.stringify(v, null, 2);
  } catch {
    return String(v);
  }
}

export function VarChips({ vars }: { vars: Record<string, unknown> }) {
  const entries = Object.entries(vars ?? {});
  if (!entries.length) return <span className="faint tiny">{t("还没有变量")}</span>;
  const shown = entries.slice(0, 5);
  return (
    <div className="var-chips">
      {shown.map(([k, v]) => (
        <span className="var-chip" key={k} title={`$${k} = ${fullValue(v)}`}>
          <b>${k}</b> = {prettyValue(v, 22)}
        </span>
      ))}
      {entries.length > shown.length && (
        <span className="faint tiny">+{entries.length - shown.length}</span>
      )}
    </div>
  );
}

export function VarTable({ vars }: { vars: Record<string, unknown> }) {
  const entries = Object.entries(vars ?? {});
  /** 展开过完整值的变量名。默认收起，长值不再被 `…` 吃掉 */
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const toggle = (k: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(k)) next.delete(k);
      else next.add(k);
      return next;
    });
  if (!entries.length) {
    return (
      <div className="faint small" style={{ padding: "8px 12px" }}>
        {t("这次运行没有留下变量（流程里没有 set_var / mcp_call / http 这类产出变量的节点）")}
      </div>
    );
  }
  return (
    <Table className="var-table">
      <TableHeader>
        <TableRow>
          <TableHead style={{ width: 150 }}>{t("变量")}</TableHead>
          <TableHead style={{ width: 70 }}>{t("类型")}</TableHead>
          <TableHead>{t("值")}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {entries.map(([k, v]) => {
          const shown = prettyValue(v, 600);
          // prettyValue 截断时会多出一个 `…`，长度因此超过 600
          const truncated = shown.length > 600;
          const open = truncated && expanded.has(k);
          return (
            <TableRow key={k}>
              <TableCell className="mono">${k}</TableCell>
              <TableCell className="faint tiny">{typeOf(v)}</TableCell>
              <TableCell className="mono" style={{ whiteSpace: "pre-wrap", wordBreak: "break-word" }}>
                <div
                  style={
                    open
                      ? { maxHeight: 360, overflowY: "auto", whiteSpace: "pre-wrap", wordBreak: "break-word" }
                      : undefined
                  }
                >
                  {open ? fullValue(v) : shown}
                </div>
                {truncated && (
                  <Button
                    size="xs"
                    variant="ghost"
                    className="mt-1 h-5 px-1.5 text-[11px]"
                    onClick={() => toggle(k)}
                  >
                    <Icon
                      name="chevron"
                      size={11}
                      style={{ transform: open ? "rotate(180deg)" : undefined }}
                    />
                    {open ? t("收起") : t("展开")}
                  </Button>
                )}
              </TableCell>
            </TableRow>
          );
        })}
      </TableBody>
    </Table>
  );
}

function typeOf(raw: unknown): string {
  // 不展开的话每个变量都是 tagged 对象，类型列会全显示成「对象」——
  // `$count` 明明是整数、`$json_value` 明明是文本。
  const v = unwrap(raw);
  if (v === null || v === undefined) return "null";
  if (isTable(v)) return t("表格");
  if (Array.isArray(v)) return t("列表");
  if (typeof v === "object") return t("对象");
  if (typeof v === "number") return Number.isInteger(v) ? t("整数") : t("小数");
  if (typeof v === "boolean") return t("布尔");
  return t("文本");
}
