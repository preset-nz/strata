import { Popover } from "@base-ui/react/popover"
import { cn } from "@/lib/utils"
import { COLOUR_LABELS, COLOUR_SWATCH, type ColourLabel } from "./colour-label"

type Props = {
  value: ColourLabel | null
  onChange: (next: ColourLabel | null) => void
}

export function ColourLabelSwatch({ value, onChange }: Props) {
  return (
    <Popover.Root>
      <Popover.Trigger
        aria-label={value ? `Colour label: ${value}` : "Set colour label"}
        onClick={(e) => e.stopPropagation()}
        className={cn(
          "inline-flex size-4 items-center justify-center rounded-full transition-opacity outline-none",
          "focus-visible:ring-ring focus-visible:ring-1",
          value ? "opacity-100" : "opacity-0 group-hover/card:opacity-100"
        )}
      >
        <span
          className={cn(
            "block size-3 rounded-full",
            value
              ? COLOUR_SWATCH[value]
              : "border-muted-foreground/60 border border-dashed"
          )}
        />
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner sideOffset={6} align="center">
          <Popover.Popup
            onClick={(e) => e.stopPropagation()}
            className="border-border bg-popover z-50 flex items-center gap-1 rounded-sm border p-1.5 shadow-md outline-none"
          >
            {COLOUR_LABELS.map((c) => (
              <button
                key={c}
                type="button"
                aria-label={c}
                aria-pressed={value === c}
                onClick={() => onChange(c)}
                className={cn(
                  "size-4 rounded-full transition-transform outline-none hover:scale-110",
                  "focus-visible:ring-ring focus-visible:ring-1",
                  COLOUR_SWATCH[c],
                  value === c && "ring-foreground/40 ring-2"
                )}
              />
            ))}
            <button
              type="button"
              aria-label="clear"
              onClick={() => onChange(null)}
              className={cn(
                "border-muted-foreground/60 ml-1 size-4 rounded-full border border-dashed transition-transform outline-none hover:scale-110",
                "focus-visible:ring-ring focus-visible:ring-1"
              )}
            />
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  )
}
