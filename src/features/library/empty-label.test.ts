import { describe, expect, it } from "vitest"
import { emptyLabelFor } from "./LibrarySheet"

const none = { buckets: [], orientations: [] }

describe("emptyLabelFor", () => {
  it("says the library is empty with nothing narrowing it", () => {
    expect(emptyLabelFor(none)).toMatch(/^Nothing imported yet/)
    expect(emptyLabelFor({ ...none, query: "  " })).toMatch(/^Nothing imported/)
  })

  it("says nothing matched under a search or any filter", () => {
    const narrowed = [
      { query: "a snowy mountain" },
      { buckets: ["red"] },
      { orientations: ["landscape"] },
      { labels: ["favourite"] },
      { batchId: "b" },
      { collectionId: "c" },
      { projectKey: "p" },
      { inReview: true },
    ]
    for (const f of narrowed) {
      expect(emptyLabelFor({ ...none, ...f })).toBe("No images match.")
    }
  })
})
