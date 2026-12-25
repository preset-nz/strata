import { Crosshair } from "@phosphor-icons/react"
import { QuickView } from "@preset.nz/ux-kit"
import { ChannelView } from "@/features/channels/ChannelView"
import { registerOverlay } from "@/lib/overlay"
import { thumbUrl, useThumbRevision } from "@/lib/thumb"
import { cn } from "@/lib/utils"
import { useQuickview } from "@/stores/quickview"
import { MarkerOverlay } from "./MarkerOverlay"
import {
  MARKER_COUNTS,
  paletteMarkers,
  usePaletteMarkers,
} from "./palette-markers"

type Item = {
  /** The image id. */
  key: string
  hash: string
  filename: string
  status: string
}

type Props = {
  items: Item[]
  index: number
  onClose: () => void
  onIndexChange: (next: number) => void
}

// Strata's Quickview: the shell's frame and keys, with the thumbnail, the
// palette markers and the overlay registration (panel shortcuts stand down)
// that belong to this app.
export function Quickview({ items, index, onClose, onIndexChange }: Props) {
  const markers = usePaletteMarkers()
  const revision = useThumbRevision()
  const { channel, open } = useQuickview()
  return (
    <QuickView
      items={items}
      index={index}
      onClose={onClose}
      onIndexChange={onIndexChange}
      onOverlay={registerOverlay}
      title={(item) =>
        channel ? `${item.filename}: ${channel}` : item.filename
      }
      tools={
        channel ? null : (
          <>
            <button
              type="button"
              aria-pressed={markers.on}
              onClick={paletteMarkers.toggle}
              title="Palette markers  ⇧⌘M"
              className={cn(
                "inline-flex h-7 items-center gap-1 rounded-sm px-1.5 text-xs",
                markers.on
                  ? "bg-muted text-foreground"
                  : "text-muted-foreground hover:bg-muted hover:text-foreground"
              )}
            >
              <Crosshair weight="bold" />
            </button>
            {markers.on &&
              MARKER_COUNTS.map((n) => (
                <button
                  key={n}
                  type="button"
                  aria-pressed={markers.count === n}
                  onClick={() => paletteMarkers.setCount(n)}
                  className={cn(
                    "h-7 rounded-sm px-1.5 text-xs tabular-nums",
                    markers.count === n
                      ? "bg-muted text-foreground"
                      : "text-muted-foreground hover:bg-muted"
                  )}
                >
                  {n}
                </button>
              ))}
          </>
        )
      }
      renderItem={(item) =>
        channel ? (
          <ChannelView
            key={`${item.key}/${channel}`}
            id={item.key}
            name={channel}
            onBack={() => open(item.key)}
          />
        ) : item.status === "ready" ? (
          // The wrapper shrinks to the image, so markers placed in fractions
          // of it land on the picture, not on letterbox space.
          <div className="relative max-h-full max-w-full">
            <img
              src={thumbUrl(item.hash, 1024, revision)}
              alt={item.filename}
              className="block max-h-[calc(100svh-7rem)] max-w-full shadow-2xl"
            />
            {markers.on && (
              <MarkerOverlay imageId={item.key} count={markers.count} />
            )}
          </div>
        ) : (
          <p className="text-muted-foreground text-sm">no thumb</p>
        )
      }
    />
  )
}
