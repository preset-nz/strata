import { describe, expect, it } from "vitest"
import { quickLookTarget } from "@/stores/quickview"
import { selectedImageIds } from "@/stores/selection"
import type { Document } from "./api"
import {
  arrowTarget,
  documentCommands,
  projectDocuments,
  projectNameOf,
  searchDocuments,
  sortDocuments,
} from "./view"

function doc(name: string, over: Partial<Document> = {}): Document {
  return {
    id: name,
    path: `/docs/preset.nz/Shard/${name}`,
    kind: "shard",
    name,
    size: 1,
    modified: "2026-12-01T00:00:00Z",
    seen: "2026-12-01T00:00:00Z",
    missing_since: null,
    problem: null,
    ...over,
  }
}

const names = (docs: Document[]) => docs.map((d) => d.name)

describe("searchDocuments", () => {
  const docs = [doc("Rain Loop.shard"), doc("Cafe\u0301 map.campaign")]

  it("finds every typed word in the name, whatever its case or accents", () => {
    expect(names(searchDocuments(docs, "loop RAIN"))).toEqual([
      "Rain Loop.shard",
    ])
    expect(searchDocuments(docs, "café")).toHaveLength(1)
    expect(searchDocuments(docs, "rain map")).toEqual([])
    expect(searchDocuments(docs, "  ")).toHaveLength(2)
  })
})

describe("sortDocuments", () => {
  const docs = [
    doc("b", { modified: "2026-12-02T00:00:00Z" }),
    doc("a", { modified: "2026-12-01T00:00:00Z" }),
  ]

  it("sorts by save date or by name, either way", () => {
    expect(names(sortDocuments(docs, "updated", "desc"))).toEqual(["b", "a"])
    expect(names(sortDocuments(docs, "updated", "asc"))).toEqual(["a", "b"])
    expect(names(sortDocuments(docs, "filename", "asc"))).toEqual(["a", "b"])
  })
})

describe("a project's documents", () => {
  const docs = [
    doc("in", { path: "/p/Bark/Shard/in.shard" }),
    doc("sibling", { path: "/p/Bark Two/sibling.shard" }),
    doc("loose"),
  ]
  const none = { query: "", pictureFilters: 0 }

  it("are the ones under its folder", () => {
    expect(names(projectDocuments(docs, "/p/Bark", none))).toEqual(["in"])
    expect(projectDocuments(docs, undefined, none)).toEqual([])
  })

  it("narrow with the search, and hide under a filter only pictures have", () => {
    const at = (f: Partial<typeof none>) =>
      projectDocuments(docs, "/p/Bark", { ...none, ...f })
    expect(at({ query: "nothing" })).toEqual([])
    expect(at({ pictureFilters: 1 })).toEqual([])
  })

  it("name their project", () => {
    const projects = [{ name: "Bark", folder: "/p/Bark" }]
    expect(projectNameOf("/p/Bark/a.fault", projects)).toBe("Bark")
    expect(projectNameOf("/p/Bark Two/a.fault", projects)).toBeNull()
  })
})

describe("commands with documents selected", () => {
  it("leaves the picture commands with nothing to act on", () => {
    const selection = { kind: "documents" as const, ids: ["a"] }
    expect(selectedImageIds(selection)).toEqual([])
    expect(quickLookTarget(selection, "a")).toBeNull()
  })

  it("opens and shows only files that are there", () => {
    const gone = doc("gone", { missing_since: "2026-12-02T00:00:00Z" })
    expect(documentCommands([])).toEqual({
      open: false,
      reveal: false,
      copyPath: false,
      remove: false,
    })
    expect(documentCommands([gone])).toEqual({
      open: false,
      reveal: false,
      copyPath: true,
      remove: true,
    })
    expect(documentCommands([doc("a"), doc("b")])).toMatchObject({
      open: true,
      reveal: false,
    })
  })
})

describe("arrowTarget", () => {
  it("steps by one along a row and by the columns between rows", () => {
    expect(arrowTarget("ArrowRight", 0, 5, 3)).toBe(1)
    expect(arrowTarget("ArrowDown", 1, 5, 3)).toBe(4)
    expect(arrowTarget("ArrowUp", 4, 5, 3)).toBe(1)
    expect(arrowTarget("ArrowLeft", 0, 5, 3)).toBeNull()
    expect(arrowTarget("ArrowDown", 3, 5, 3)).toBeNull()
    expect(arrowTarget("a", 0, 5, 3)).toBeNull()
  })
})
