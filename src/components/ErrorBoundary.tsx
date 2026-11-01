import { Component, type ErrorInfo, type ReactNode } from "react";

/**
 * 错误边界。
 *
 * React 里一个未捕获异常会让整棵树卸载 —— 用户看到白屏，既不知道发生了什么，
 * 也没法保存已经编辑的内容。**"编辑了半小时的东西没了"是最伤信任的失败模式**，
 * 比"功能没做"严重得多。
 *
 * 所以这里的分层不是为了好看，每一层兜的是不同的损失：
 *
 * | 层 | 崩了之后 | 用户还能做什么 |
 * |---|---|---|
 * | 路由级 | 只剩这一页的卡片 | 切到别的页、重试 |
 * | 画布级 | 降级成流程 JSON 只读视图 | **复制/导出 JSON**（最关键的兜底） |
 * | 节点级 | 只有那一张卡片显示"渲染失败" | 其它节点照常编辑 |
 *
 * 注意：边界只能捕获**子树渲染期**的异常，捕获不到事件回调里的异步异常。
 * 事件回调的错误仍要靠各自的 try/catch（运行流程那条路径已经有）。
 */

interface Props {
  /** 出错时渲染什么。`reset` 会清空错误状态并重新挂载子树 */
  fallback: (error: Error, reset: () => void) => ReactNode;
  /** 出错时的额外回调（上报/埋点） */
  onError?: (error: Error, info: ErrorInfo) => void;
  children: ReactNode;
}

interface State {
  error: Error | null;
}

export default class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    // 卡片上只放摘要，完整堆栈留在控制台 —— 报错要能查，但不能糊用户一脸
    console.error("[macrpa] 界面渲染出错", error, info.componentStack);
    this.props.onError?.(error, info);
  }

  reset = () => this.setState({ error: null });

  render() {
    if (this.state.error) {
      return this.props.fallback(this.state.error, this.reset);
    }
    return this.props.children;
  }
}

/** 把错误对象压成一句能读的话（`Error: xxx` 去掉前缀，太长的截断） */
export function errorText(e: unknown): string {
  const raw = e instanceof Error ? e.message || e.name : String(e);
  const s = raw.trim() || "未知错误";
  return s.length > 240 ? `${s.slice(0, 240)}…` : s;
}
