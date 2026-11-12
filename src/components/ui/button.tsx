import * as React from "react"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "@/lib/utils"
import { Slot } from "radix-ui"

const buttonVariants = cva(
  "inline-flex shrink-0 items-center justify-center gap-2 rounded-md text-[13px] font-medium whitespace-nowrap transition-colors outline-none focus-visible:border-brand focus-visible:ring-[3px] focus-visible:ring-brand/20 disabled:pointer-events-none disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
  {
    variants: {
      variant: {
        default: "bg-brand text-white shadow-none hover:bg-brand-deep",
        destructive:
          "bg-destructive text-white shadow-none hover:bg-[var(--danger-fill)] focus-visible:ring-destructive/20",
        outline:
          "border border-[var(--line-2)] bg-[var(--panel)] shadow-none hover:bg-brand-soft hover:text-brand-ink",
        secondary:
          "bg-brand-soft text-brand-ink hover:bg-brand-soft-2",
        ghost:
          "text-[var(--ink-2)] hover:bg-brand-soft hover:text-brand-ink",
        link: "text-brand-ink underline-offset-4 hover:underline",
      },
      size: {
        default: "h-[30px] px-3 has-[>svg]:px-2.5",
        xs: "h-[22px] gap-1 rounded-sm px-2 text-[11px] has-[>svg]:px-1.5",
        sm: "h-[26px] gap-1.5 rounded-md px-[11px] text-[12px] has-[>svg]:px-2",
        lg: "h-[34px] rounded-md px-4 has-[>svg]:px-3",
        icon: "size-[30px]",
        "icon-xs": "size-[22px] rounded-sm",
        "icon-sm": "size-[26px]",
        "icon-lg": "size-[34px]",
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
