import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

/**
 * shadcn/ui 的类名合并器。
 *
 * 语义 = clsx 的条件类名 + tailwind-merge 的冲突消解：
 * 后写的工具类会顶掉同族里冲突的那个（`p-2` 覆盖 `p-4`，
 * `bg-primary` 覆盖 `bg-secondary`），但 `text-sm` 和 `text-muted-foreground`
 * 这种不同族（字号 vs 颜色）的会共存。
 */
export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}
