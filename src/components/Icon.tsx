import type { CSSProperties } from "react";

// 内联 SVG 图标：比字符字形更锐利，也避免不同字体下高度不一致。
// 统一 24×24 视图框、1.7 描边、currentColor，尺寸由 size 控制。

export type IconName =
  | "grid"
  | "flow"
  | "record"
  | "clock"
  | "crosshair"
  | "settings"
  | "plug"
  | "search"
  | "play"
  | "stop"
  | "step"
  | "undo"
  | "redo"
  | "history"
  | "download"
  | "upload"
  | "save"
  | "plus"
  | "trash"
  | "sparkle"
  | "check"
  | "alert"
  | "keyboard"
  | "layers"
  | "arrow-right"
  | "send"
  | "clip"
  | "refresh"
  | "shield"
  | "wand"
  | "x"
  | "chevron"
  | "collapse"
  | "expand"
  | "power"
  | "share"
  | "copy"
  | "variable"
  | "folder"
  | "file"
  | "book"
  | "bell"
  | "mic"
  | "robot"
  | "smartphone"
  | "arrow-left"
  | "home"
  | "github";

const PATHS: Record<IconName, string> = {
  // 机器人：天线 + 圆角方头 + 两只竖条眼睛 + 一条嘴 + 两侧耳线（RPABot 的专属符号）
  robot:
    "M12 3.2V6M9 6h6a3.5 3.5 0 0 1 3.5 3.5v5A3.5 3.5 0 0 1 15 18H9a3.5 3.5 0 0 1-3.5-3.5v-5A3.5 3.5 0 0 1 9 6zM9.6 10.6v2M14.4 10.6v2M9.8 15h4.4M4.2 11v3M19.8 11v3",
  // 手机：屏幕镜像面板用
  smartphone: "M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM11 18h2",
  "arrow-left": "M19 12H5M11 6l-6 6 6 6",
  home: "M4 11l8-7 8 7v9a1 1 0 0 1-1 1h-5v-6H10v6H5a1 1 0 0 1-1-1z",
  // 麦克风：语音输入。话筒 + 底座弧线 + 支架，和系统录音图标同形
  mic: "M12 15a3 3 0 0 0 3-3V6a3 3 0 1 0-6 0v6a3 3 0 0 0 3 3zM19 12a7 7 0 0 1-14 0M12 19v3",
  // 铃铛：通知。一个钟形 + 底下一声"响"（短横线）
  bell: "M18 15V10a6 6 0 1 0-12 0v5l-1.6 2.4A.6.6 0 0 0 4.9 18h14.2a.6.6 0 0 0 .5-.6L18 15zM9.5 21a2.6 2.6 0 0 0 5 0",
  // 分享：三节点两连线（各平台通用的 share 符号）
  share: "M18 5a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM6 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM18 13a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM8.6 13.5l6.8 4M15.4 6.5l-6.8 4",
  copy: "M9 9h11v11H9zM15 9V4H4v11h5",
  grid: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
  flow: "M6 3v12M15 6a3 3 0 1 0 6 0 3 3 0 1 0-6 0M3 18a3 3 0 1 0 6 0 3 3 0 1 0-6 0M18 9a9 9 0 0 1-9 9",
  record: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 15.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7z",
  clock: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7.5V12l3 1.8",
  crosshair: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 3v3M12 18v3M3 12h3M18 12h3M12 14.2a2.2 2.2 0 1 0 0-4.4 2.2 2.2 0 0 0 0 4.4z",
  settings:
    "M4 7h6.8M17.2 7H20M4 17h2.8M11.2 17H20M8.8 7a2.2 2.2 0 1 0 4.4 0 2.2 2.2 0 1 0-4.4 0M6.8 17a2.2 2.2 0 1 0 4.4 0 2.2 2.2 0 1 0-4.4 0",
  search: "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM16.2 16.2 20 20",
  play: "M8 5.5v13l11-6.5z",
  // 停止用方块（媒体控制的通行符号），比叉号更不容易和"关闭"混淆
  stop: "M7.5 7.5h9v9h-9z",
  // 单步：播放三角 + 竖条（媒体播放器里"下一段"的符号），
  // 一眼是"走一步"，又不会被当成"运行"
  step: "M7 5.5v13l9.5-6.5zM18.6 5.5v13",
  // 撤销 / 重做：一根回头的箭头 + 下方一段"历史"弧线
  undo: "M4 10h9a5 5 0 0 1 0 10h-4M4 10l4-4M4 10l4 4",
  redo: "M20 10h-9a5 5 0 0 0 0 10h4M20 10l-4-4M20 10l-4 4",
  // 版本历史：逆时针回到起点的弧 + 表盘指针。
  // 顶栏原来「历史」和「定时任务」都用 clock，两个按钮的图标一模一样，
  // 只能靠位置记忆区分——这是不该出现的歧义。
  history: "M3.2 12a8.8 8.8 0 1 0 2.6-6.2M3.2 4.6V10h5.4M12 7.6V12l3.4 2",
  // 导出 = 往下落进托盘；导入 = 往上离开托盘
  download: "M12 4v10M8 10l4 4 4-4M5 19h14",
  upload: "M12 15V5M8 9l4-4 4 4M5 19h14",
  save: "M5 4h10l4 4v12H5zM8 4v5h7M8 20v-6h8v6",
  plus: "M12 5v14M5 12h14",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5",
  sparkle: "M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9zM18.5 15.5l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8z",
  check: "M5 12.5 9.5 17 19 7",
  alert: "M12 4 2.8 20h18.4zM12 10v4M12 17v.01",
  keyboard: "M3 7h18v10H3zM7 11h.01M10.5 11h.01M14 11h.01M17.5 11h.01M8 14h8",
  layers: "M12 3 3 8l9 5 9-5zM3 13l9 5 9-5",
  "arrow-right": "M4 12h15M13 6l6 6-6 6",
  // 发送：纸飞机（聊天输入区的主动作）
  send: "M21 3 10.5 13.5M21 3l-6.8 18-3.7-7.5L3 9.8 21 3z",
  // 附件：回形针
  clip: "M20.5 11.5 12 20a5.7 5.7 0 0 1-8-8l8.7-8.7a3.8 3.8 0 0 1 5.4 5.4l-8.6 8.6a1.9 1.9 0 0 1-2.7-2.7l7.9-7.9",
  refresh: "M20 12a8 8 0 1 1-2.5-5.8M20 4v4h-4",
  shield: "M12 3 5 6v6c0 4 3 7 7 9 4-2 7-5 7-9V6zM9 12l2 2 4-4",
  wand: "M4 20 15 9M14 4l1 2 2 1-2 1-1 2-1-2-2-1 2-1zM19 11l.7 1.3L21 13l-1.3.7L19 15l-.7-1.3L17 13l1.3-.7z",
  chevron: "M6 9.5 12 15.5 18 9.5",
  collapse: "M11 17l-5-5 5-5M18 17l-5-5 5-5",
  expand: "M13 17l5-5-5-5M6 17l5-5-5-5",
  // 电源：顶部竖线 + 缺口圆弧，登录项/常驻这类"一直开着"的语义
  power: "M12 3.5v8M7.6 6.4a7 7 0 1 0 8.8 0",
  x: "M6 6l12 12M18 6 6 18",
  // 插件：一块插排 + 两根引脚，比"拼图"更容易在小尺寸下认出来
  plug: "M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4",
  // 全局变量：一对花括号 + 中间的等号，和代码里的 ${x} 同构
  variable: "M8 4H6.5A1.5 1.5 0 0 0 5 5.5v13A1.5 1.5 0 0 0 6.5 20H8M16 4h1.5A1.5 1.5 0 0 1 19 5.5v13a1.5 1.5 0 0 1-1.5 1.5H16M9.5 12h5",
  // 文件夹 / 文件：共享列表里区分类型
  folder: "M3 7.5A2.5 2.5 0 0 1 5.5 5h3.2l2 2h7.8A2.5 2.5 0 0 1 21 9.5v8A2.5 2.5 0 0 1 18.5 20h-13A2.5 2.5 0 0 1 3 17.5z",
  file: "M6 3h7l5 5v13H6zM13 3v5h5",
  // 使用文档：一本翻开的书（中缝 + 两侧书页）
  book: "M12 6.5C10.4 5 7.6 4 4.5 4v14C7.6 18 10.4 19 12 20.5M12 6.5C13.6 5 16.4 4 19.5 4v14C16.4 18 13.6 19 12 20.5M12 6.5v14",
  // GitHub 的猫是实心形状，描边版会变成认不出的轮廓 —— 见 FILLED_ICONS
  github:
    "M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12",
};

/**
 * 实心渲染的图标。
 *
 * 品牌标志本身就是一块实心形状，用 1.7 描边画出来只剩一个空洞的轮廓。
 * 这类图标在 `PATHS` 里放同一条路径，但渲染时切 `fill`。
 */
const FILLED_ICONS: IconName[] = ["github"];

interface Props {
  name: IconName;
  size?: number;
  strokeWidth?: number;
  style?: CSSProperties;
  className?: string;
}

export default function Icon({ name, size = 16, strokeWidth = 1.7, style, className }: Props) {
  const filled = FILLED_ICONS.includes(name);
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill={filled ? "currentColor" : "none"}
      stroke={filled ? "none" : "currentColor"}
      strokeWidth={filled ? 0 : strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className={className}
      /* 尺寸走内联 style 而不是 width/height 属性：
         shadcn 组件里有 `[&_svg]:size-4` 这类工具类，会盖掉 SVG 的宽高属性，
         内联 style 才能保证每个图标还是它自己声明的那个尺寸。 */
      style={{ width: size, height: size, flex: "0 0 auto", display: "block", ...style }}
    >
      <path d={PATHS[name]} />
    </svg>
  );
}
