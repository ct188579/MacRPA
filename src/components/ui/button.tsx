import * as React from "react"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "@/lib/utils"
import { Slot } from "radix-ui"

/**
 * 按钮视觉内核（纯 Tailwind，Apple 工作台风格）。
 *
 * 设计规则（全应用统一）：
 * - **一屏一实心**：primary 留给当前视图真正要用户执行的那个动作。
 * - **按压 = 色阶加深**，不做缩放（HIG：控件按下不变小）；
 *   hover 与按压走同一条 ramp：brand → brand-deep → brand-700。
 * - **圆角三档**：8px（default/lg/icon）、6px（sm/icon-sm）、5px（xs/icon-xs），
 *   高度越大圆角越大，和 macOS 控件一致。
 * - **时长统一 150ms**（transition-colors + duration-150），和 styles.css
 *   的动效语言对齐；之前 0.12–0.18s 的九种时长全部归一。
 * - 之前变体表里没有 warning / success / line，但代码里有 20+ 处在用——
   cva 不认识的变体会静默回落成 primary（实心品牌色），现在补上真定义。
 */
const buttonVariants = cva(
  "inline-flex shrink-0 items-center justify-center gap-2 whitespace-nowrap font-medium transition-colors duration-150 ease-out select-none outline-none focus-visible:border-brand-400 focus-visible:ring-[3px] focus-visible:ring-brand-400/25 disabled:pointer-events-none disabled:opacity-40 aria-invalid:border-destructive aria-invalid:ring-destructive/20 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
  {
    variants: {
      variant: {
        /* 主操作：实心品牌色。hover/按压沿 ramp 加深一档。 */
        default:
          "bg-brand text-white hover:bg-brand-deep active:bg-brand-700",
        /* 破坏性：红底。hover/按压同理会变色（现有语义色 token）。 */
        destructive:
          "bg-destructive text-white hover:bg-[var(--danger-fill)] active:brightness-95 focus-visible:border-destructive focus-visible:ring-destructive/20",
        /* 描边次操作：中性灰 hover——品牌色只留给"选中"，不留给"悬停"。 */
        outline:
          "border border-[var(--line-2)] bg-[var(--panel)] hover:bg-[var(--panel-2)] active:bg-[var(--panel-3)]",
        /* 灰底次操作（macOS 的 "编辑…" 风）：比 outline 更实一点。 */
        secondary:
          "bg-[var(--field)] text-[var(--ink)] hover:bg-[var(--field-hover)] active:bg-[var(--line)]",
        /* 幽灵：无边框，常用于工具行的低频动作。 */
        ghost:
          "text-[var(--ink-2)] hover:bg-[var(--panel-3)] hover:text-[var(--ink)] active:bg-[var(--line)]",
        /* 链接式：仅变字色，按下加深。 */
        link: "text-brand hover:text-brand-deep active:text-brand-700 underline-offset-4 hover:underline",
        /* 警示实心：演练运行这类"这轮不产生副作用"的主操作。 */
        warning:
          "bg-[var(--warn-fill)] text-white hover:brightness-110 active:brightness-95",
        /* 成功实心：极少用（"连接成功"类的确认动作）。 */
        success:
          "bg-[var(--ok)] text-white hover:brightness-110 active:brightness-95",
        /* 极简描边：设置页的"幽灵行按钮"，无底色只有细框。 */
        line: "border border-[var(--line-2)] bg-transparent text-[var(--ink-2)] hover:text-[var(--ink)] hover:border-[var(--ink-3)] active:bg-[var(--panel-3)]",
      },
      size: {
        default: "h-[30px] rounded-md px-3 has-[>svg]:px-2.5",
        xs: "h-[22px] gap-1 rounded-[5px] px-2 text-[11px] has-[>svg]:px-1.5",
        sm: "h-[26px] gap-1.5 rounded-md px-[11px] text-[12px] has-[>svg]:px-2",
        lg: "h-[34px] rounded-md px-4 has-[>svg]:px-3",
        icon: "size-[30px] rounded-md",
        "icon-xs": "size-[22px] rounded-[5px]",
        "icon-sm": "size-[26px] rounded-md",
        "icon-lg": "size-[34px] rounded-lg",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  }
)

/**
 * 必须转发 ref。
 *
 * Radix 的触发器（DropdownMenuTrigger / PopoverTrigger / DialogTrigger）常用
 * `asChild` 把这个 Button 当成自己：Radix 通过 cloneElement 把自己的 ref 塞进来，
 * 再由这个 Button 转给真实 DOM 节点。没有 forwardRef，ref 就在这里断了——
 * Radix 拿不到锚点元素，浮层就没有定位基准（会停在 translate(0, -200%)），
 * 焦点也没法跟着走。React 18 更是会直接报
 * "Function components cannot be given refs"。
 */
const Button = React.forwardRef<
  HTMLButtonElement,
  React.ComponentProps<"button"> &
    VariantProps<typeof buttonVariants> & {
      asChild?: boolean
    }
>(({ className, variant, size, asChild = false, ...props }, ref) => {
  const Comp = asChild ? Slot.Root : "button"

  return (
    <Comp
      ref={ref}
      data-slot="button"
      data-variant={variant}
      data-size={size}
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  )
})
Button.displayName = "Button"

export { Button, buttonVariants }
