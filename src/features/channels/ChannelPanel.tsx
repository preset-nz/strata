import { useQuery } from "@tanstack/react-query"

import { useQuickview } from "@/stores/quickview"
import { exrChannels } from "./api"

const ROW =
  "hover:bg-muted focus-visible:ring-ring flex justify-between gap-3 rounded-sm px-1.5 py-0.5 text-left focus-visible:ring-1 focus-visible:outline-none disabled:pointer-events-none"

// The channels of an EXR; nothing for other images. A click shows the channel
// large in Quickview, where there is one (`canShow`).
export function ChannelPanel({
  id,
  canShow,
}: {
  id: string
  canShow: boolean
}) {
  const { data } = useQuery({
    queryKey: ["exr-channels", id],
    queryFn: () => exrChannels(id),
    staleTime: Number.POSITIVE_INFINITY,
  })
  const show = useQuickview((s) => s.open)
  if (!data || data.channels.length === 0) return null
  return (
    <section
      aria-label="Channels"
      className="border-border flex flex-col border-b p-3 text-xs"
    >
      <h3 className="text-muted-foreground pb-1 text-[11px] font-semibold tracking-wider uppercase">
        Channels
      </h3>
      {data.picture && (
        <button
          type="button"
          className={ROW}
          disabled={!canShow}
          onClick={() => show(id)}
        >
          Picture
        </button>
      )}
      {data.channels.map((c) => (
        <button
          key={c.name}
          type="button"
          className={ROW}
          disabled={!canShow}
          onClick={() => show(id, c.name)}
        >
          <span className="[overflow-wrap:anywhere]">{c.name}</span>
          <span className="text-muted-foreground shrink-0">{c.stored}</span>
        </button>
      ))}
    </section>
  )
}
