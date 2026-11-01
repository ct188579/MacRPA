import { createContext, useContext } from "react";

/**
 * 「从该节点起跑」的回调。
 *
 * 用 context 而不是塞进 node.data：React Flow 的 data 会被序列化/比较，
 * 塞函数进去既污染数据模型，也会让 `fromCanvas()` 的反向转换多一层过滤。
 */
export const RunFromContext = createContext<((nodeId: string) => void) | null>(null);

export function useRunFrom() {
  return useContext(RunFromContext);
}

export interface BreakpointApi {
  /** 这个节点上有断点吗 */
  has: (nodeId: string) => boolean;
  toggle: (nodeId: string) => void;
  /** 当前暂停在哪个节点之前（没有就是 null），用来高亮 */
  pausedAt: string | null;
}

/**
 * 断点状态。
 *
 * 断点属于"我怎么调这条流程"，不是流程本身的行为，所以**不写进流程 JSON**：
 * 分享出去的流程不该带着别人的断点，一打开就停住。
 * 存在 localStorage（按 flow id 分组），换台机器就重新点一次，符合预期。
 */
export const BreakpointContext = createContext<BreakpointApi | null>(null);

export function useBreakpoints() {
  return useContext(BreakpointContext);
}

/**
 * 运行光标：此刻跑到哪、哪些已经跑完。
 *
 * 和断点一样走 context 而不是塞进 `node.data`：这是"这次运行的状态"，
 * 不是流程内容。塞进 data 会让 `fromCanvas()` 把临时状态写回流程文件，
 * 也会让每次轮询都触发整张画布的节点数据比较。
 */
export interface RunCursor {
  /** 正在执行的节点 id */
  current: string | null;
  /** 已经跑完的节点 id */
  done: Set<string>;
  /** 失败的节点 id */
  failed: string | null;
}

export const RunCursorContext = createContext<RunCursor | null>(null);

export function useRunCursor() {
  return useContext(RunCursorContext);
}
