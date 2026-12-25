import { describe, expect, it } from "vitest"
import type { Review } from "./api"
import { reviewText } from "./review-text"

const same: Review = {
  other_id: "a",
  other_title: "lichen-colony",
  settings: [],
  filename: { other: "lichen.png", this: "lichen.png" },
  byte_size: { other: 2_000_000, this: 2_000_000 },
  imported_at: {
    other: "2026-11-02T10:15:30.100+00:00",
    this: "2026-11-02T10:15:30.200+00:00",
  },
}

describe("what differs", () => {
  it("lists each setting, other to this", () => {
    const text = reviewText({
      ...same,
      settings: [
        { name: "Guidance Scale", other: "10", this: "50" },
        { name: "Hires Fix", other: null, this: "true" },
      ],
    })
    expect(text.note).toBeNull()
    expect(text.lines).toEqual([
      "Guidance Scale: 10 → 50",
      "Hires Fix: not set → true",
    ])
  })

  it("says so when only the bytes differ", () => {
    expect(reviewText(same)).toEqual({
      note: "Nothing differs but the file's bytes.",
      lines: [],
    })
  })

  it("adds filename, size and date where they differ", () => {
    const text = reviewText({
      ...same,
      filename: { other: "lichen.png", this: "lichen (2).png" },
      byte_size: { other: 2048, this: 4096 },
      imported_at: {
        other: "2026-11-02T10:15:30+00:00",
        this: "2026-12-14T08:00:00+00:00",
      },
    })
    expect(text.note).toBe("No generation setting differs.")
    expect(text.lines.slice(0, 2)).toEqual([
      "Filename: lichen.png → lichen (2).png",
      "Size: 2.0 KB → 4.0 KB",
    ])
    expect(text.lines[2]).toMatch(/^Imported: .*Nov.* → .*Dec/)
  })

  it("gives the seconds when the minute is the same", () => {
    const text = reviewText({
      ...same,
      imported_at: {
        other: "2026-11-02T10:15:30+00:00",
        this: "2026-11-02T10:15:42+00:00",
      },
    })
    expect(text.lines[0]).toMatch(/^Imported: .*:30.* → .*:42/)
  })

  it("counts in bytes when the rounded sizes read the same", () => {
    const text = reviewText({
      ...same,
      byte_size: { other: 2_000_000, this: 2_000_007 },
    })
    expect(text.lines).toEqual(["Size: 2,000,000 bytes → 2,000,007 bytes"])
  })
})
