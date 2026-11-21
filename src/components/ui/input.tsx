import * as React from "react"
import { cn } from "@/lib/utils"

/**
 * 转发 ref：变量自动补全（VarComplete）要拿输入框的 DOM 节点来算候选项的位置、
 * 聚焦和滚动。少了 forwardRef，React 会报
 * "Function components cannot be given refs"，那几个交互就静默失效了。
 */
const Input = React.forwardRef<HTMLInputElement, React.ComponentProps<"input">>(
  ({ className, type, ...props }, ref) => {
    return (
      <input
        ref={ref}
        type={type}
        data-slot="input"
        className={cn(
          "h-[30px] w-full min-w-0 rounded-md border border-transparent bg-field px-[10px] text-[13px] shadow-none transition-[color,border-color,box-shadow] duration-150 ease-out outline-none selection:bg-brand/20 selection:text-foreground file:inline-flex file:h-7 file:border-0 file:bg-transparent file:text-[13px] file:font-medium file:text-foreground placeholder:text-muted-foreground disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50 md:text-[13px] dark:bg-input/30",
          "hover:bg-field-hover focus-visible:border-[var(--line-2)] focus-visible:bg-background focus-visible:ring-0",
          "aria-invalid:border-destructive aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40",
          className
        )}
        {...props}
      />
    )
  }
)
Input.displayName = "Input"

export { Input }
