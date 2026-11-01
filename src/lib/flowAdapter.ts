// Flow（后端模型） ⇄ React Flow（画布模型）的双向转换。
//
// 关键约定：
// - 节点的完整配置存在 `data.node` 里，画布只负责位置与选中态，
//   避免字段散落在两处导致保存时丢失。
// - 边的标签映射到 sourceHandle：条件节点有 true/false 两个出口，
//   循环节点额外有一个 body 出口。

import type { Edge as RFEdge, Node as RFNode } from "@xyflow/react";
import type { Flow, FlowEdge, FlowNode } from "./types";
import { t } from "./i18n";
import { specOf } from "./nodeCatalog";

export interface CanvasNodeData extends Record<string, unknown> {
  node: FlowNode;
  isEntry: boolean;
}

export type CanvasNode = RFNode<CanvasNodeData, "macrpa">;

export const NODE_WIDTH = 208;
export const NODE_HEIGHT = 64;

const V_GAP = 92;
const H_GAP = 76;

// ---------------------------------------------------------------- Flow → 画布

export function toCanvasNodes(flow: Flow): CanvasNode[] {
  const positions = resolvePositions(flow);
  return flow.nodes.map((n) => ({
    id: n.id,
    type: "macrpa" as const,
    position: positions[n.id] ?? { x: 0, y: 0 },
    data: { node: n, isEntry: n.id === flow.entry },
    selected: false,
  }));
}

export function toCanvasEdges(flow: Flow): RFEdge[] {
  return flow.edges.map((e) => ({
    id: edgeId(e),
    source: e.from,
    target: e.to,
    sourceHandle: e.label ?? undefined,
    label: edgeLabel(e),
    type: "smoothstep",
    animated: false,
    style: { stroke: edgeColor(e.label), strokeWidth: 1.6 },
    labelStyle: { fontSize: 11, fill: edgeColor(e.label) },
    labelBgStyle: { fill: "#ffffff", fillOpacity: 0.9 },
    labelBgPadding: [4, 2] as [number, number],
    labelBgBorderRadius: 3,
  }));
}

function edgeId(e: FlowEdge): string {
  return `${e.from}::${e.label ?? "next"}::${e.to}`;
}

function edgeLabel(e: FlowEdge): string | undefined {
  if (!e.label) return undefined;
  if (e.label === "true") return t("是");
  if (e.label === "false") return t("否");
  if (e.label === "body") return t("循环体");
  if (e.label === "error") return t("出错");
  return e.label;
}

function edgeColor(label?: string | null): string {
  if (label === "true") return "#34a853";
  if (label === "false") return "#d13b30";
  if (label === "body") return "#8b5cf6";
  if (label === "error") return "#f59e0b";
  return "#b9b9c0";
}

// ---------------------------------------------------------------- 画布 → Flow

export function fromCanvas(
  base: Flow,
  nodes: CanvasNode[],
  edges: RFEdge[]
): Flow {
  const flowNodes: FlowNode[] = nodes.map((n) => {
    const original = n.data.node;
    const updated: FlowNode = {
      ...original,
      position: [Math.round(n.position.x), Math.round(n.position.y)],
    };
    // 循环节点的 body_entry 由 body 边决定
    if (original.type === "loop") {
      const bodyEdge = edges.find((e) => e.source === n.id && e.sourceHandle === "body");
      if (bodyEdge) {
        updated.body_entry = bodyEdge.target;
      }
    }
    return updated;
  });

  const flowEdges: FlowEdge[] = edges.map((e) => {
    const label = (e.sourceHandle as string | undefined) ?? undefined;
    return {
      from: e.source,
      to: e.target,
      ...(label ? { label } : {}),
    };
  });

  return {
    ...base,
    nodes: flowNodes,
    edges: flowEdges,
    // 入口节点被删掉时兜底到第一个节点
    entry: flowNodes.some((n) => n.id === base.entry)
      ? base.entry
      : flowNodes[0]?.id ?? "",
  };
}

// ---------------------------------------------------------------- 导入兜底

/**
 * 导入兜底：有坐标的节点保持不动，没坐标的（手写 JSON / 外部导入）
 * 按简单网格铺开，避免全部叠在 (0,0)。
 */
export function resolvePositions(flow: Flow): Record<string, { x: number; y: number }> {
  const out: Record<string, { x: number; y: number }> = {};
  let next = 0;
  for (const n of flow.nodes) {
    if (Array.isArray(n.position) && n.position.length === 2) {
      out[n.id] = { x: n.position[0], y: n.position[1] };
    } else {
      out[n.id] = {
        x: 80 + (next % 5) * (NODE_WIDTH + H_GAP),
        y: 80 + Math.floor(next / 5) * (NODE_HEIGHT + V_GAP),
      };
      next++;
    }
  }
  return out;
}

// ---------------------------------------------------------------- 辅助

export function nodeSpecOf(n: FlowNode) {
  return specOf(n.type);
}

/** 新节点默认放在哪个位置：已有节点右侧偏移 */
export function nextPosition(nodes: CanvasNode[]): { x: number; y: number } {
  if (nodes.length === 0) return { x: 120, y: 80 };
  const maxX = Math.max(...nodes.map((n) => n.position.x));
  const maxY = Math.max(...nodes.map((n) => n.position.y));
  const last = nodes.find((n) => n.position.y === maxY) ?? nodes[0];
  return { x: Math.min(maxX + NODE_WIDTH + 60, 1400), y: last.position.y + 24 };
}

/** 生成不冲突的节点 id */
export function uniqueNodeId(nodes: CanvasNode[], type: string): string {
  const base = type.replace(/[^a-z0-9]/gi, "_");
  let i = 1;
  let id = `${base}_${i}`;
  const used = new Set(nodes.map((n) => n.id));
  while (used.has(id)) {
    i += 1;
    id = `${base}_${i}`;
  }
  return id;
}
