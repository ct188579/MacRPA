import * as React from "react"
import { cn } from "@/lib/utils"

/** 转发 ref：占位骨架偶尔要被滚动进视野，外部要拿到节点。 */
const Skeleton = React.forwardRef<
  HTMLDivElement,
  React.ComponentProps<"div">
>(({ className, ...props }, ref) => {
  return (
    <div
      ref={ref}
      data-slot="skeleton"
      className={cn("animate-pulse rounded-md bg-accent", className)}
      {...props}
    />
  )
})
Skeleton.displayName = "Skeleton"

export { Skeleton }
