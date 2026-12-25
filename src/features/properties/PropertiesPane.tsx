import { PropertyPanel, registerBuiltinRenderers } from "@preset.nz/facets"
import { useQueryClient } from "@tanstack/react-query"
import { useEffect, useMemo } from "react"
import { ChannelPanel } from "@/features/channels/ChannelPanel"
import { useDescribe } from "@/features/describe/use-describe"
import type { Document } from "@/features/documents/api"
import { DuplicatePanel } from "@/features/duplicates/DuplicatePanel"
import { DATE_FORMAT } from "@/lib/format-date"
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
  documents,
  documentProject,
  hideEmpty,
  canPreview,
}: {
  /** The selected documents, and the project holding the one of them. */
  documents: Document[]
  documentProject: string | null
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
    if (selection.kind === "documents") {
      return selection.ids.length === 1 ? "Document" : "Documents"
    }
    return "Properties"
  }, [selection])

  const document = documents.length === 1 ? documents[0] : null
  const scope = selection.kind === "documents" ? "document" : selection.kind

  const ctx = useMemo(() => {
    if (selection.kind === "documents") {
      return document ? { document, project: documentProject } : EMPTY_CTX
    }
    if (selection.kind === "image") return details ? { details } : EMPTY_CTX
    if (selection.kind === "batch") return batch ? { batch } : EMPTY_CTX
    return EMPTY_CTX
  }, [selection.kind, details, batch, document, documentProject])

  // Before the first details arrive every row looks empty: draw nothing yet.
  const loaded = ctx !== EMPTY_CTX
  const filled = useMemo(
    () => (hideEmpty && loaded ? filledScope(scope, selection, ctx) : null),
    [hideEmpty, loaded, scope, selection, ctx]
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
        {document && <DocumentNotice document={document} />}
        {selection.kind === "images" ? (
          <div>
            <p className="text-muted-foreground p-3 text-xs">
              {selection.ids.length} images selected.
            </p>
            <DescribeSummary ids={selection.ids} />
          </div>
        ) : selection.kind === "documents" && !document ? (
          <p className="text-muted-foreground p-3 text-xs">
            {selection.ids.length} documents selected.
          </p>
        ) : selection.kind === "none" ? (
          <div className="flex h-full items-center justify-center p-6 text-center">
            <p className="text-muted-foreground text-xs">
              Select an image, a document or a batch to see its properties.
            </p>
          </div>
        ) : hideEmpty && !filled ? null : (
          <PropertyPanel
            scopeKey={filled?.scopeKey ?? scope}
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

/** Why a listed document has a marked tile. */
function DocumentNotice({ document }: { document: Document }) {
  const why = document.missing_since
    ? `Missing since ${new Date(document.missing_since).toLocaleDateString(undefined, DATE_FORMAT)}. Strata picks it up again when the file is back.`
    : document.problem
  if (!why) return null
  return (
    <p className="border-border text-destructive border-b p-3 text-xs select-text">
      {why}
    </p>
  )
}
