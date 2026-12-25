import { thumbUrl, useThumbRevision } from "@/lib/thumb"

type Props = {
  hash: string
  filename: string
  status: "ready" | "missing" | "failed" | string
}

export function Thumbnail({ hash, filename, status }: Props) {
  const revision = useThumbRevision()
  if (status !== "ready") {
    return (
      <div
        title={filename}
        className="bg-muted text-muted-foreground flex h-full w-full items-center justify-center p-1 text-center text-[10px]"
      >
        no thumb
      </div>
    )
  }
  return (
    <img
      src={thumbUrl(hash, 256, revision)}
      alt={filename}
      title={filename}
      loading="lazy"
      className="block h-full w-full object-contain"
    />
  )
}
