// What Properties says about a description, kept free of React so vitest
// covers it. The row itself is `DescriptionDetails` (contact-sheet/api.ts).

import type { DescriptionDetails } from "@/features/contact-sheet/api"

/** The muted caption: who wrote the text now. `null` when nothing is written. */
export function sourceCaption(d: DescriptionDetails | null): string | null {
  if (!d || d.state !== "ok") return null
  if (d.edited) return "Edited"
  return d.model ? `Drafted by ${d.model}` : "Drafted by the model"
}

export type StatusView =
  | { kind: "none" }
  | { kind: "undescribed"; button: "Describe" }
  | { kind: "failed"; reason: string; button: "Try Again" }

/** What the status row shows: nothing once the image is described. */
export function statusView(d: DescriptionDetails | null): StatusView {
  if (!d) return { kind: "undescribed", button: "Describe" }
  if (d.state === "failed") {
    return {
      kind: "failed",
      reason: d.error?.trim() || "It couldn't be described",
      button: "Try Again",
    }
  }
  return { kind: "none" }
}

/** Tags as Rust cleans them (`describe::edit::normalise_tags`). */
export function normaliseTags(tags: string[]): string[] {
  const out: string[] = []
  for (const tag of tags) {
    const t = tag.trim().toLowerCase()
    if (t !== "" && !out.includes(t)) out.push(t)
  }
  return out
}

/** The tags after typing `typed` (one, or several split by commas). */
export function withTags(tags: string[], typed: string): string[] {
  return normaliseTags([...tags, ...typed.split(",")])
}

export function withoutTag(tags: string[], tag: string): string[] {
  return tags.filter((t) => t !== tag)
}

/** "Described: 37 of 40" for a multi-selection. */
export function summaryText(described: number, total: number): string {
  return `Described: ${described.toLocaleString("en-NZ")} of ${total.toLocaleString("en-NZ")}`
}
