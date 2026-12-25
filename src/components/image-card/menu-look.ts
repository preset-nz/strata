// How the cards' context menus look, shared by pictures and documents.
import { cn } from "@/lib/utils"

export const popup =
  "z-50 min-w-44 rounded-sm border border-border bg-popover p-1 text-xs shadow-md outline-none"
export const separator = "my-1 h-px bg-border"

export const menuItem = cn(
  "flex w-full cursor-default items-center rounded-xs px-2 py-1 text-xs outline-none select-none",
  "data-[highlighted]:bg-muted data-[highlighted]:text-foreground",
  "data-[disabled]:text-muted-foreground/50"
)
