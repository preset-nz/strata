import { describe, expect, it } from "vitest"
import { makeQuery, type SavedQuery, suggestName } from "./query"

function query(filters: Partial<SavedQuery>): SavedQuery {
  return makeQuery({
    text: "",
    buckets: [],
    orientations: [],
    labels: [],
    batchId: null,
    collectionId: null,
    projectKey: null,
    sort: "imported",
    direction: "desc",
    ...filters,
  })
}

describe("suggestName", () => {
  it("names a project-only search after the project", () => {
    expect(suggestName(query({ projectKey: "k1" }), "Bark study")).toBe(
      "Bark study"
    )
  })

  it("adds the project after the words and the other filters", () => {
    const q = query({
      text: "lichen",
      orientations: ["landscape"],
      collectionId: "c1",
      projectKey: "k1",
    })
    expect(suggestName(q, "Bark study")).toBe(
      "lichen, Landscape, one collection, Bark study"
    )
  })

  it("leaves out a project whose name isn't known", () => {
    const q = query({ text: "lichen", projectKey: "k1" })
    for (const name of [undefined, "", "  "]) {
      expect(suggestName(q, name)).toBe("lichen")
      expect(suggestName(query({ projectKey: "k1" }), name)).toBe("")
    }
  })

  it("ignores a project name when the search has no project filter", () => {
    expect(suggestName(query({ text: "lichen" }), "Bark study")).toBe("lichen")
  })
})
