import { useCallback } from "react"
import { useSnackbar } from "@/components/ui/use-snackbar"
import { deleteImages, undoTrash } from "./api"

/** Moves the images and resolves with how to take that back. */
type TrashRoute = (ids: string[]) => Promise<() => unknown>

const toTrash: TrashRoute = async (ids) => {
  const step = await deleteImages(ids)
  if (step === null) throw new Error("already in the Trash")
  return () => undoTrash(ids, step)
}

/**
 * Centralised soft-delete orchestration. Both the right-click "Move to Trash"
 * and the drag-onto-Trash-rail gestures end here. UI-side state (optimistic
 * removal, count refresh) is driven by the `library://images-trashed` and
 * `library://images-restored` Tauri events that the backend emits — this hook
 * stays focused on the API call and the Undo snackbar. Either is one Edit ›
 * Undo step. A duplicate's decision passes its own route, with its own title.
 */
export function useMoveToTrash() {
  const { show } = useSnackbar()
  return useCallback(
    async (ids: string[], route: TrashRoute = toTrash) => {
      if (ids.length === 0) return
      try {
        const takeBack = await route(ids)
        const count = ids.length
        const message =
          count === 1 ? "Moved to Trash" : `Moved ${count} to Trash`
        show({
          message,
          action: {
            label: "Undo",
            onClick: () => {
              void takeBack()
            },
          },
        })
      } catch (e) {
        show({ message: `Could not delete: ${String(e)}` })
      }
    },
    [show]
  )
}
