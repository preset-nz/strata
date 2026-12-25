import { formatBytes } from "@/lib/format-bytes"
import { DATE_FORMAT } from "@/lib/format-date"
import type { Pair, Review } from "./api"

// As the File section writes it, and to the second only when the minute is the
// same: within one second there is nothing to tell.
const TO_MINUTE = new Intl.DateTimeFormat(undefined, DATE_FORMAT)
const TO_SECOND = new Intl.DateTimeFormat(undefined, {
  ...DATE_FORMAT,
  second: "2-digit",
})

const arrow = (name: string, { other, this: mine }: Pair<string>) =>
  `${name}: ${other} → ${mine}`

/** The panel's account of what differs, older image first, and the sentence
 * above it when no setting does. */
export function reviewText(review: Review): {
  note: string | null
  lines: string[]
} {
  const lines = review.settings.map((s) =>
    arrow(s.name, { other: s.other ?? "not set", this: s.this ?? "not set" })
  )
  const { filename, byte_size, imported_at } = review
  if (filename.other !== filename.this) lines.push(arrow("Filename", filename))
  if (byte_size.other !== byte_size.this) {
    const rounded = {
      other: formatBytes(byte_size.other),
      this: formatBytes(byte_size.this),
    }
    const exact = {
      other: `${byte_size.other.toLocaleString("en-NZ")} bytes`,
      this: `${byte_size.this.toLocaleString("en-NZ")} bytes`,
    }
    lines.push(arrow("Size", rounded.other === rounded.this ? exact : rounded))
  }
  const dates = (format: Intl.DateTimeFormat) => ({
    other: format.format(new Date(imported_at.other)),
    this: format.format(new Date(imported_at.this)),
  })
  let when = dates(TO_MINUTE)
  if (when.other === when.this) when = dates(TO_SECOND)
  if (when.other !== when.this) lines.push(arrow("Imported", when))

  if (review.settings.length > 0) return { note: null, lines }
  return {
    note:
      lines.length === 0
        ? "Nothing differs but the file's bytes."
        : "No generation setting differs.",
    lines,
  }
}
