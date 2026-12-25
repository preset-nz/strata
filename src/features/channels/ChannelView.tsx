import { useQuery } from "@tanstack/react-query"
import { useEffect, useState } from "react"

import { exrChannel } from "./api"

// One channel, large. A click on it goes back to the picture.
export function ChannelView({
  id,
  name,
  onBack,
}: {
  id: string
  name: string
  onBack: () => void
}) {
  const { data, isError } = useQuery({
    queryKey: ["exr-channel", id, name],
    queryFn: () => exrChannel(id, name),
    staleTime: Number.POSITIVE_INFINITY,
  })
  const [url, setUrl] = useState<string | null>(null)
  useEffect(() => {
    if (!data) return
    const next = URL.createObjectURL(new Blob([data], { type: "image/png" }))
    setUrl(next)
    return () => URL.revokeObjectURL(next)
  }, [data])

  if (isError)
    return (
      <p className="text-muted-foreground text-sm">
        This channel couldn't be read.
      </p>
    )
  if (!url) return null
  return (
    <button
      type="button"
      title="Back to the picture"
      onClick={onBack}
      className="relative max-h-full max-w-full"
    >
      <img
        src={url}
        alt={name}
        className="block max-h-[calc(100svh-7rem)] max-w-full shadow-2xl"
      />
    </button>
  )
}
