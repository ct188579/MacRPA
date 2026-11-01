import { Handle, Position, type NodeProps } from "@xyflow/react";
import type { CanvasNode as CanvasNodeType } from "../../lib/flowAdapter";
import { categoryColor, specOfFlowNode } from "../../lib/nodeCatalog";
import { useBreakpoints, useRunCursor, useRunFrom } from "./runFrom";
import { t } from "../../lib/i18n";
import { Badge } from "@/components/ui/badge";

/** 界面类节点如果还没配选择器，运行必然失败，先在卡片上标出来 */
function needsTarget(node: Record<string, unknown> & { type: string }): boolean {
  const spec = specOfFlowNode(node);
  // 按**第一个 target 字段**取，而不是写死 node.target：
  // 拖拽节点的起点叫 from，终点叫 to（可选），写死字段名会误报「未配目标」
  const field = spec.fields.find((f) => f.kind === "target");
  if (!field) return false;
  const tgt = node[field.key] as { selector?: { candidates?: unknown[] } } | undefined;
  return !tgt?.selector?.candidates?.length;
}

export default function MacRpaNode({ id, data, selected }: NodeProps<CanvasNodeType>) {
  const node = data.node;
  const spec = specOfFlowNode(node);
  const color = categoryColor(spec.category);
  const summary = spec.summary(node);
  // 节点名可以是用户改过的；没改过就（等于类型名）用类型名，类型名要跟着语言走。
  // 判等时比的是中文原文：老流程里存的就是 "设置变量" 这种默认值，
  // 别把它当成用户起的名字，否则切英文后节点名还挂着中文。
  const stored = node.label?.trim();
  const own = stored && stored !== spec.label ? stored : "";
  const label = own || t(spec.label);
  const missingTarget = needsTarget(node);
  const runFrom = useRunFrom();
  const bps = useBreakpoints();
  // 入口节点本身就是整条流程的起点，不需要"从这里跑"
  const canRunFrom = Boolean(runFrom) && !data.isEntry;
  const isBp = bps?.has(id) ?? false;
  const isPausedHere = bps?.pausedAt === id;

  // 运行中：当前节点描边+脉冲，跑过的节点打勾，失败的红框。
  // 只看当前这一次运行——上一次的绿勾留着会让人以为刚跑过。
  const cursor = useRunCursor();
  const isRunningHere = cursor?.current === id;
  const isDoneHere = !isRunningHere && (cursor?.done.has(id) ?? false);
  const isFailedHere = cursor?.failed === id;

  return (
    <div
      className={`rf-node${selected ? " rf-node-selected" : ""}${
        missingTarget ? " rf-node-warn" : ""
      }${isPausedHere ? " rf-node-paused" : ""}${
        isRunningHere ? " rf-node-running" : ""
      }${isDoneHere ? " rf-node-done" : ""}${isFailedHere ? " rf-node-failed" : ""}`}
      style={{ borderColor: selected ? color : undefined }}
    >
      <Handle type="target" position={Position.Left} className="rf-handle" />

      {/* 断点：贴在卡片左上角外侧的小圆点。点一下就切换，
          不占节点内容也不影响拖拽（nodrag）。 */}
      {bps && (
        <button
          className={`rf-bp nodrag${isBp ? " on" : ""}`}
          title={isBp ? t("取消断点") : t("在这里加断点（运行到这里会停下来）")}
          aria-label={isBp ? t("取消断点") : t("加断点")}
          onClick={(e) => {
            e.stopPropagation();
            bps.toggle(id);
          }}
        />
      )}

      {canRunFrom && (
        <button
          className="rf-runfrom nodrag"
          title={t("从这里运行（跳过上游节点）")}
          onClick={(e) => {
            e.stopPropagation();
            runFrom?.(id);
          }}
        >
          <svg viewBox="0 0 24 24" width="11" height="11" aria-hidden>
            <path d="M8 5.5v13l11-6.5z" fill="currentColor" />
          </svg>
        </button>
      )}

      <div className="rf-node-bar" style={{ background: color }} />
      <div className="rf-node-body">
        <div className="rf-node-head">
          <span className="rf-node-label" title={label}>
            {label}
          </span>
          {data.isEntry && (
            <Badge className="rf-entry h-[15px] rounded-[5px] bg-brand-soft px-[5px] py-0 text-[9.5px] leading-[13px] font-semibold text-brand-ink">
              {t("入口")}
            </Badge>
          )}
          {isRunningHere && (
            <Badge className="rf-run-tag h-[15px] rounded-[5px] bg-brand px-[5px] py-0 text-[9.5px] leading-[13px] font-semibold text-primary-foreground">
              {t("运行中")}
            </Badge>
          )}
          {isFailedHere && (
            <Badge
              variant="destructive"
              className="rf-fail-tag h-[15px] rounded-[5px] px-[5px] py-0 text-[9.5px] leading-[13px] font-semibold"
            >
              {t("失败")}
            </Badge>
          )}
          {missingTarget && (
            <Badge className="rf-warn-tag h-[15px] rounded-[5px] bg-[var(--warn-soft)] px-[5px] py-0 text-[9.5px] leading-[13px] font-semibold text-[var(--warn)]">
              {t("未配置目标")}
            </Badge>
          )}
        </div>
        <div className="rf-node-sub">
          {/* 新建节点时 label 默认等于类型名，再显示一遍类型就重复了 */}
          {own && (
            <span className="rf-type" style={{ color }}>
              {t(spec.label)}
            </span>
          )}
          <span className="rf-summary" title={summary}>
            {summary}
          </span>
        </div>
      </div>

      {spec.branch ? (
        <>
          <Handle
            id="true"
            type="source"
            position={Position.Right}
            className="rf-handle rf-handle-true"
            style={{ top: "34%" }}
          />
          <Handle
            id="false"
            type="source"
            position={Position.Right}
            className="rf-handle rf-handle-false"
            style={{ top: "74%" }}
          />
          <span className="rf-handle-tag" style={{ right: -34, top: "26%" }}>
            {t("是")}
          </span>
          <span className="rf-handle-tag" style={{ right: -34, top: "66%" }}>
            {t("否")}
          </span>
        </>
      ) : (
        <Handle type="source" position={Position.Right} className="rf-handle" />
      )}

      {spec.hasBody && (
        <>
          <Handle
            id="body"
            type="source"
            position={Position.Bottom}
            className="rf-handle rf-handle-body"
          />
          <span className="rf-handle-tag" style={{ bottom: -18, left: "50%" }}>
            {t("循环体")}
          </span>
        </>
      )}
    </div>
  );
}
