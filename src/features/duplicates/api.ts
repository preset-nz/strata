import { invoke } from "@tauri-apps/api/core"
import { undoTrash } from "@/features/library/api"

/** One fact about both images: the older one's and the waiting one's. */
export type Pair<T> = { other: T; this: T }

export type Difference = {
  name: string
  /** `null` when that image has no such setting. */
  other: string | null
  this: string | null
}

export type Review = {
  other_id: string
  other_title: string
  /** The generation settings that differ; empty when none do. */
  settings: Difference[]
  filename: Pair<string>
  byte_size: Pair<number>
  imported_at: Pair<string>
}

export function duplicateCount(): Promise<number> {
  return invoke<number>("duplicate_count")
}

/** `null` when the image isn't waiting. */
export function duplicateReview(id: string): Promise<Review | null> {
  return invoke<Review | null>("duplicate_review", { id })
}

/** One undo step on the Rust side. */
export function keepBoth(id: string): Promise<string[]> {
  return invoke<string[]>("duplicate_keep_both", { ids: [id] })
}

/** Move to Trash as the decision; one undo step. Resolves with how to take it
 * back from the snackbar. */
export async function trashDuplicate(id: string): Promise<() => unknown> {
  const step = await invoke<number | null>("duplicate_trash", { id })
  if (step === null) throw new Error("it is no longer waiting for review")
  return () => undoTrash([id], step)
}
