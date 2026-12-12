import { Thumbnail } from "@/features/contact-sheet/Thumbnail"
import { cn } from "@/lib/utils"
import { ColourLabelSwatch } from "./ColourLabelSwatch"
import type { ColourLabel } from "./colour-label"
import { FavouriteToggle } from "./FavouriteToggle"
import { useDraggableCard } from "./use-draggable-card"

type Props = {
  id?: string
  hash: string
  filename: string
  status: "ready" | "missing" | "failed" | string
  isFavourite?: boolean
  colourLabel?: ColourLabel | null
  selected?: boolean
  draggable?: boolean
  badge?: React.ReactNode
  onFavouriteToggle?: () => void
  onColourLabelChange?: (next: ColourLabel | null) => void
  onSelect?: (e: React.MouseEvent) => void
}

export function ImageCard({
  id,
  hash,
  filename,
  status,
  isFavourite = false,
  colourLabel = null,
  selected = false,
  draggable = false,
  badge,
  onFavouriteToggle,
  onColourLabelChange,
  onSelect,
}: Props) {
  const dragProps = useDraggableCard({ id: id ?? "" })
  const dragHandlers = draggable && id ? dragProps : null
  return (
    <div
      {...(dragHandlers ?? {})}
      className={cn(
        "group/card relative flex h-full w-full cursor-pointer flex-col",
        "bg-card rounded-sm border p-1 shadow-sm",
        "transition-[box-shadow,border-color,background-color] duration-150 ease-out",
        selected
          ? "border-foreground/60 shadow"
          : "border-border/70 hover:bg-muted hover:shadow"
      )}
    >
      <div className="bg-muted/30 relative aspect-square w-full overflow-hidden">
        <Thumbnail hash={hash} filename={filename} status={status} />
        {onSelect && (
          <button
            type="button"
            aria-label={filename}
            aria-pressed={selected}
            onClick={onSelect}
            className="focus-visible:ring-ring absolute inset-0 cursor-pointer focus-visible:ring-1 focus-visible:outline-none"
          />
        )}
        {badge && (
          <div className="pointer-events-none absolute top-1 right-1">
            {badge}
          </div>
        )}
      </div>
      <div className="mt-1 flex h-4 items-center justify-between px-0.5">
        <ColourLabelSwatch
          value={colourLabel}
          onChange={(next) => onColourLabelChange?.(next)}
        />
        <FavouriteToggle
          isFavourite={isFavourite}
          onToggle={() => onFavouriteToggle?.()}
        />
      </div>
    </div>
  )
}
