import { splashReady } from "@preset.nz/app-kit"
import { CardGrid } from "@preset.nz/ux-kit"
import { useEffect } from "react"

import { SnackbarViewport } from "@/components/ui/snackbar"
import type { Document } from "./api"
import { useDocumentCards } from "./DocumentCards"
import type { Documents } from "./use-documents"

type Props = {
  shown: Document[]
  commands: Documents
  /** A search that matched nothing says so, rather than where to look. */
  searching: boolean
  cellSize?: number
}

export function DocumentsSheet({
  shown,
  commands,
  searching,
  cellSize,
}: Props) {
  const cells = useDocumentCards(shown, commands)
  useEffect(() => splashReady(), [])
  return (
    <section className="relative flex min-h-0 flex-1 flex-col gap-2">
      <CardGrid
        items={cells}
        cellSize={cellSize}
        emptyLabel={
          searching
            ? "No documents match."
            : "No documents yet. Strata looks in the Shard, Oblique, Fault and Map & Territory folders in ~/Documents/preset.nz, and in ~/Documents/preset.nz/Projects."
        }
        renderCell={(cell) => cell.node()}
      />
      <SnackbarViewport />
    </section>
  )
}
