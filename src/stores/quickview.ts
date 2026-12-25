import { create } from "zustand"
import { type Selection, selectedImageIds } from "./selection"

interface QuickviewStore {
  /** The image Quickview shows, or null while it is closed. */
  openId: string | null
  /** The EXR channel shown in place of its picture, or null. */
  channel: string | null
  open: (id: string, channel?: string) => void
  close: () => void
}

export const useQuickview = create<QuickviewStore>()((set) => ({
  openId: null,
  channel: null,
  open: (id, channel) => set({ openId: id, channel: channel ?? null }),
  close: () => set({ openId: null, channel: null }),
}))

/**
 * The image Space looks at: the selected one, or in a multi-selection the last
 * one clicked (the anchor) when it is still selected, else the last selected.
 * Null when nothing is selected.
 */
export function quickLookTarget(
  selection: Selection,
  anchor: string | null
): string | null {
  const ids = selectedImageIds(selection)
  if (ids.length === 0) return null
  if (anchor && ids.includes(anchor)) return anchor
  return ids[ids.length - 1]
}

/** Space: close when open, else open on the current image; nothing without one. */
export function toggleQuickLook(
  selection: Selection,
  anchor: string | null
): void {
  const { openId, open, close } = useQuickview.getState()
  if (openId !== null) {
    close()
    return
  }
  const target = quickLookTarget(selection, anchor)
  if (target) open(target)
}
