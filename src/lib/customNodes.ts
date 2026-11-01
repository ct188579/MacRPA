// 自定义节点的加载与注册。
//
// 为什么单独一个模块：清单是**运行时**注入到节点目录里的，所以有三处要知道
// "目录变了"——启动时加载、设置页保存后重新加载、节点面板要重新渲染。
// 用一个极小的外部 store（版本号 + 订阅）把它们串起来，比把 prop 从 App
// 一层层传到面板干净。

import { api } from "./api";
import { registerCustomSpecs } from "./nodeCatalog";
import type { CustomNodesView } from "./types";

let version = 0;
const listeners = new Set<() => void>();

function bump(): void {
  version += 1;
  for (const fn of listeners) fn();
}

/** 供 `useSyncExternalStore` 订阅 */
export function subscribeCustomNodes(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** 供 `useSyncExternalStore` 取快照：目录每注册一次就 +1 */
export function customNodesVersion(): number {
  return version;
}

/**
 * 重新拉清单并注册。
 *
 * 读失败时**注册空表**而不是保留旧的：文件被删掉 / 换机器之后，
 * 面板上还挂着几个跑不起来的节点，比"它们消失"更难查。
 * 引擎侧遇到不存在的 id 会点名报错，所以不会静默跑错。
 */
export async function reloadCustomNodes(): Promise<CustomNodesView | null> {
  try {
    const view = await api.customNodesView();
    registerCustomSpecs(view.nodes);
    bump();
    return view;
  } catch (e) {
    console.warn("[macrpa] 自定义节点清单读取失败，按空表处理：", e);
    registerCustomSpecs([]);
    bump();
    return null;
  }
}
