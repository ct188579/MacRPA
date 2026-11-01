import * as React from "react"
import { cn } from "@/lib/utils"

/** 转发 ref：输入框常常要被外部聚焦（自动补全、面板打开时定位光标）。 */
const Textarea = React.forwardRef<
  HTMLTextAreaElement,
  React.ComponentProps<"textarea">
>(({ className, ...props }, ref) => {
  return (
    <textarea
      ref={ref}
      data-slot="textarea"
      className={cn(
        "flex field-sizing-content min-h-[54px] w-full rounded-md border border-transparent bg-field px-[10px] py-1.5 text-[13px] shadow-none resize-y transition-[color,box-shadow] outline-none placeholder:text-muted-foreground hover:bg-field-hover focus-visible:border-brand focus-visible:bg-background focus-visible:ring-[3px] focus-visible:ring-brand/20 disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-destructive/20 md:text-[13px] dark:bg-input/30 dark:aria-invalid:ring-destructive/40",
        className
      )}
      {...props}
    />
  )
})
Textarea.displayName = "Textarea"

export { Textarea }
