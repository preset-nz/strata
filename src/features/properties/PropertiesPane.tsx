import { PropertyPanel, registerBuiltinRenderers } from "@preset.nz/facets"
import { useQueryClient } from "@tanstack/react-query"
import { useEffect, useMemo } from "react"
import { ChannelPanel } from "@/features/channels/ChannelPanel"
import { useDescribe } from "@/features/describe/use-describe"
import { DuplicatePanel } from "@/features/duplicates/DuplicatePanel"
import { useSelection } from "@/stores/selection"
import { DescribeSummary } from "./DescribeSummary"
import { filledScope } from "./hide-empty"
import { registerStrataRenderers } from "./renderers"
import { registerStrataScopes } from "./scopes"
import { useBatchDetails } from "./useBatchDetails"
import { useImageDetails } from "./useImageDetails"

registerBuiltinRenderers()
registerStrataRenderers()
registerStrataScopes()

const EMPTY_CTX = Object.freeze({})

export function PropertiesPane({
  hideEmpty,
  canPreview,
}: {
  hideEmpty: boolean
  /** Quickview is there to show an EXR channel in. */
  canPreview: boolean
}) {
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

  // With empty rows hidden, the last panel stays up while the next one loads,
  // so rows don't drop out and come back.
  const details = useImageDetails(imageId, hideEmpty)
  const batch = useBatchDetails(batchId, hideEmpty)
  // Still the last image's panel: nothing typed now may reach the next one.
  const stale = details !== null && details.id !== imageId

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

  // Before the first details arrive every row looks empty: draw nothing yet.
  const loaded = ctx !== EMPTY_CTX
  const filled = useMemo(
    () =>
      hideEmpty && loaded ? filledScope(selection.kind, selection, ctx) : null,
    [hideEmpty, loaded, selection, ctx]
  )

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
      <div className="flex-1 overflow-auto" inert={stale}>
        {imageId && <DuplicatePanel key={imageId} id={imageId} />}
        {imageId && <ChannelPanel id={imageId} canShow={canPreview} />}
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
        ) : hideEmpty && !filled ? null : (
          <PropertyPanel
            scopeKey={filled?.scopeKey ?? selection.kind}
            labelWidth={filled?.labelWidth}
            selection={selection}
            ctx={ctx}
            readOnly
          />
        )}
      </div>
    </aside>
  )
}
