// The Description group's fields. The panel itself stays read-only (facets
// has one `readOnly` per panel), so these draw their own controls and call
// `describe_edit` directly: an edit is one undo step in Rust, and the pane
// reloads the row from `image-details`.

import type { FieldRenderer } from "@preset.nz/facets"
import { FieldShell, ReadOnlyText } from "@preset.nz/facets"
import { currentPreferences } from "@preset.nz/preferences"
import { useQueryClient } from "@tanstack/react-query"
import { invoke } from "@tauri-apps/api/core"
import { useEffect, useState } from "react"
import { Button } from "@/components/ui/button"
import {
  type DescribeEdit,
  describeEdit,
  type ImageDetails,
} from "@/features/contact-sheet/api"
import { MODEL } from "@/features/describe/prefs"
import {
  sourceCaption,
  statusView,
  withoutTag,
  withTags,
} from "@/features/describe/properties"
import { useSearchRequest } from "@/stores/search-request"

const details = (ctx: { details?: unknown }) =>
  ctx.details as ImageDetails | undefined

/** Edits one field and reloads the pane's rows; a refusal is logged. */
function useDescribeEdit(imageId: string | undefined) {
  const queryClient = useQueryClient()
  return async (edit: DescribeEdit) => {
    if (!imageId) return
    try {
      await describeEdit(imageId, edit)
    } catch (e) {
      console.error("describe_edit failed:", e)
    }
    await queryClient.invalidateQueries({ queryKey: ["image-details"] })
  }
}

/** Describes one image; with no model set, opens Settings instead. */
export async function describeOne(id: string): Promise<void> {
  const model = currentPreferences()?.values[MODEL]
  if (typeof model !== "string" || model.trim() === "") {
    await invoke("describe_open_settings")
    return
  }
  await invoke("describe_start", { ids: [id], again: false })
}

export const DescribeSourceRenderer: FieldRenderer = ({ ctx }) => {
  const caption = sourceCaption(details(ctx)?.description ?? null)
  if (!caption) return null
  return <p className="text-muted-foreground text-[11px]">{caption}</p>
}

export const DescribeStatusRenderer: FieldRenderer = ({ ctx }) => {
  const d = details(ctx)
  const view = statusView(d?.description ?? null)
  if (!d || view.kind === "none") return null
  return (
    <div className="flex items-center gap-2">
      <p className="text-muted-foreground min-w-0 flex-1 text-xs">
        {view.kind === "undescribed" ? "Not described yet" : view.reason}
      </p>
      <Button
        type="button"
        variant="outline"
        size="sm"
        onClick={() => void describeOne(d.id)}
      >
        {view.button}
      </Button>
    </div>
  )
}

export const DescribeTextRenderer: FieldRenderer = ({
  field,
  value,
  view,
  ctx,
}) => {
  const d = details(ctx)
  const edit = useDescribeEdit(d?.id)
  const stored = typeof value === "string" ? value : ""
  const [draft, setDraft] = useState(stored)
  // Undo, a re-run or another image changes what is stored.
  useEffect(() => setDraft(stored), [stored])
  if (d?.description?.state !== "ok") return null
  const commit = () => {
    if (draft.trim() !== stored.trim())
      void edit({ field: "description", value: draft })
  }
  return (
    <FieldShell label={field.label ?? field.id} view={view} above>
      <textarea
        aria-label="Description"
        rows={4}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        className="border-border text-foreground focus:border-ring w-full resize-y border bg-transparent px-2 py-1.5 text-xs outline-none"
      />
    </FieldShell>
  )
}

/** Editable chips: a click on a tag searches for it, the x removes it. */
export const DescribeTagsRenderer: FieldRenderer = ({
  field,
  value,
  view,
  ctx,
}) => {
  const d = details(ctx)
  const edit = useDescribeEdit(d?.id)
  const request = useSearchRequest((s) => s.request)
  const [typed, setTyped] = useState("")
  const tags = Array.isArray(value) ? (value as string[]) : []
  if (d?.description?.state !== "ok") return null
  const add = () => {
    if (typed.trim() === "") return
    const next = withTags(tags, typed)
    setTyped("")
    if (next.length !== tags.length) void edit({ field: "tags", value: next })
  }
  return (
    <FieldShell label={field.label ?? field.id} view={view} top>
      <div className="flex flex-wrap items-center gap-1 py-1.5">
        {tags.map((tag) => (
          <span
            key={tag}
            className="border-border bg-muted/40 text-foreground inline-flex items-center border text-[11px]"
          >
            <button
              type="button"
              title={`Search for ${tag}`}
              onClick={() => request(tag)}
              className="hover:bg-muted px-1.5 py-0.5"
            >
              {tag}
            </button>
            <button
              type="button"
              aria-label={`Remove ${tag}`}
              title={`Remove ${tag}`}
              onClick={() =>
                void edit({ field: "tags", value: withoutTag(tags, tag) })
              }
              className="text-muted-foreground hover:bg-muted hover:text-foreground px-1 py-0.5"
            >
              ×
            </button>
          </span>
        ))}
        <input
          aria-label="Add a tag"
          placeholder="Add a tag"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === ",") {
              e.preventDefault()
              add()
            }
          }}
          onBlur={add}
          className="placeholder:text-muted-foreground min-w-16 flex-1 bg-transparent px-1 py-0.5 text-[11px] outline-none"
        />
      </div>
    </FieldShell>
  )
}

/** Kind, read-only, shown only for a described image. */
export const DescribeKindRenderer: FieldRenderer = ({
  field,
  value,
  view,
  ctx,
}) => {
  if (details(ctx)?.description?.state !== "ok") return null
  return (
    <FieldShell label={field.label ?? field.id} view={view}>
      <ReadOnlyText>
        <span className="capitalize">{String(value ?? "—")}</span>
      </ReadOnlyText>
    </FieldShell>
  )
}
