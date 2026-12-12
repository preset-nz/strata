import { PropertyPanel, registerBuiltinRenderers } from "@preset.nz/facets"
import { useQueryClient } from "@tanstack/react-query"
import { useEffect, useMemo } from "react"
import { useDescribe } from "@/features/describe/use-describe"
import { useSelection } from "@/stores/selection"
import { DescribeSummary } from "./DescribeSummary"
import { registerStrataRenderers } from "./renderers"
import { registerStrataScopes } from "./scopes"
import { useBatchDetails } from "./useBatchDetails"
import { useImageDetails } from "./useImageDetails"

registerBuiltinRenderers()
registerStrataRenderers()
registerStrataScopes()

const EMPTY_CTX = Object.freeze({})

export function PropertiesPane() {
  const { selection } = useSelection()

  const imageId = selection.kind === "image" ? selection.id : null
  const batchId = selection.kind === "batch" ? selection.id : null

  // The pass writes rows behind the pane: reload them as it advances.
  const queryClient = useQueryClient()
  const { done, state } = useDescribe((s) => s.progress)
  // biome-ignore lint/correctness/useExhaustiveDependencies: done and state are the triggers
  useEffect(() => {
    void queryClient.invalidateQueries({ queryKey: ["image-details"] })
    void queryClient.invalidateQueries({ queryKey: ["describe-summary"] })
  }, [done, state, queryClient])

  const details = useImageDetails(imageId)
  const batch = useBatchDetails(batchId)

  const title = useMemo(() => {
    if (selection.kind === "image") return "Image"
    if (selection.kind === "images") return "Images"
    if (selection.kind === "batch") return "Batch"
    return "Properties"
  }, [selection.kind])

  const ctx = useMemo(() => {
    if (selection.kind === "image") return details ? { details } : EMPTY_CTX
    if (selection.kind === "batch") return batch ? { batch } : EMPTY_CTX
    return EMPTY_CTX
  }, [selection.kind, details, batch])

  return (
    <aside
      data-testid="properties-pane"
      className="bg-background flex min-h-0 flex-1 flex-col"
    >
      <header className="border-border flex h-9 shrink-0 items-center border-b px-3">
        <h2 className="text-muted-foreground text-[11px] font-semibold tracking-wider uppercase">
          {title}
        </h2>
      </header>
      <div className="flex-1 overflow-auto">
        {selection.kind === "images" ? (
          <div>
            <p className="text-muted-foreground p-3 text-xs">
              {selection.ids.length} images selected.
            </p>
            <DescribeSummary ids={selection.ids} />
          </div>
        ) : selection.kind === "none" ? (
          <div className="flex h-full items-center justify-center p-6 text-center">
            <p className="text-muted-foreground text-xs">
              Select an image or a batch to see its properties.
            </p>
          </div>
        ) : (
          <PropertyPanel
            scopeKey={selection.kind}
            selection={selection}
            ctx={ctx}
            readOnly
          />
        )}
      </div>
    </aside>
  )
}
