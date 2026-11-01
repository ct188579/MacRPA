/**
 * 导入流程前的安全清单。
 *
 * 流程 JSON 里可以携带任意 shell / AppleScript 命令，而导入只校验结构、
 * 不校验内容（那才是「校验」按钮的职责）。别人分享的流程可能藏着
 * `rm -rf` 或者往陌生地址 POST 数据——所以导入前把"会改动系统或
 * 外部世界"的节点逐条列出来，让用户看清楚再确认。
 *
 * 扫描规则与 Rust 侧 `NodeKind::is_destructive()` 同源；这里只做**展示**，
 * 不拦运行——用户确认导入之后，运行时还有演练模式和 Agent 审批两道闸。
 */

import type { FlowNode } from "./types";

export interface RiskItem {
  /** 节点名（用户在画布上看到的 label） */
  node: string;
  /** 一句人话：这一步会做什么 */
  what: string;
}

/** 截到一行能读完：命令行可能很长，塞进确认框会糊 */
function clip(s: unknown, n = 90): string {
  const t = String(s ?? "").replace(/\s+/g, " ").trim();
  return t.length > n ? `${t.slice(0, n)}…` : t;
}

function str(d: Record<string, unknown>, key: string): string {
  const v = d[key];
  return v == null ? "" : String(v);
}

/** 单个节点会做的事（没有风险就返回 null） */
function riskOf(n: FlowNode): string | null {
  const d = n as unknown as Record<string, unknown>;
  const type = String(n.type ?? "");
  switch (type) {
    case "shell": {
      const args = Array.isArray(d.args) ? ` ${d.args.join(" ")}` : "";
      return `运行命令：${clip(str(d, "program") + args)}`;
    }
    case "apple_script":
      return `执行 AppleScript：${clip(d.script)}`;
    case "shortcuts":
      return `运行快捷指令「${clip(d.name)}」（内容未知，可能删文件、发消息）`;
    case "ssh":
      return `SSH 到 ${clip(d.host)} 执行：${clip(d.command)}`;
    case "custom": {
      // exec 在清单里，前端这里没有清单——只提示"有定义"，别装作知道内容
      return `自定义节点「${clip(d.node)}」（执行清单里定义的命令 / 接口 / 插件）`;
    }
    case "email_send":
      return `发送邮件：${clip(d.subject)}`;
    case "mcp_call":
      return `调用插件工具 ${clip(d.server)}.${clip(d.tool)}`;
    case "agent":
    case "agent_start":
      return `AI 智能体${d.allow_destructive === true ? "（已允许写操作：可操作界面、调工具）" : ""}`;
    case "http": {
      const method = str(d, "method") || "GET";
      if (/^get$/i.test(method.trim())) return null; // GET 只读
      return `HTTP ${method.toUpperCase()} ${clip(d.url)}`;
    }
    case "file_op": {
      const op = str(d, "op").toLowerCase();
      if (op !== "delete") return null;
      return `删除文件 / 目录：${clip(d.from)}`;
    }
    case "mac_util": {
      const action = str(d, "action").toLowerCase();
      if (action === "empty_trash") return "清倒废纸篓（不可恢复）";
      if (action === "trash") return `移入废纸篓：${clip(d.input)}`;
      return null;
    }
    case "power": {
      const action = str(d, "action").toLowerCase();
      if (action === "shutdown") return "关机";
      if (action === "restart") return "重启";
      if (action === "logout") return "注销当前用户";
      return null;
    }
    default:
      return null;
  }
}

/** 从流程 JSON 文本里扫出风险清单；解析不了就返回空（导入时由后端报错） */
export function scanImportJson(text: string): RiskItem[] {
  let tree: unknown;
  try {
    tree = JSON.parse(text);
  } catch {
    return [];
  }
  const nodes = (tree as { nodes?: unknown })?.nodes;
  if (!Array.isArray(nodes)) return [];
  const out: RiskItem[] = [];
  for (const raw of nodes) {
    if (!raw || typeof raw !== "object") continue;
    const n = raw as FlowNode;
    const what = riskOf(n);
    if (what) out.push({ node: String(n.label ?? n.id ?? "?"), what });
  }
  return out;
}

/** 拼成确认框的正文 */
export function riskSummary(risks: RiskItem[]): string {
  const shown = risks.slice(0, 12).map((r) => `· ${r.node}：${r.what}`);
  const more =
    risks.length > 12 ? `\n… 还有 ${risks.length - 12} 处，导入后可在画布上逐个检查` : "";
  return `这个流程里有 ${risks.length} 处会改动系统或外部世界的操作：\n${shown.join(
    "\n"
  )}${more}\n\n来源不明的流程请先读一遍这些命令。`;
}
