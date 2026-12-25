import { getScope, type PropertySchema } from "@preset.nz/facets"
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { afterEach, describe, expect, it, vi } from "vitest"
import {
  filledSchema,
  filledScope,
  HIDE_EMPTY_KEY,
  isEmptyValue,
  useHideEmpty,
} from "./hide-empty"
import { registerStrataScopes } from "./scopes"

registerStrataScopes()

/** The titles and field ids left for an image whose details hold `details`. */
function shown(details: Record<string, unknown>, key = "image") {
  const ctx = key === "image" ? { details } : { batch: details }
  const filled = filledScope(key, { kind: key, id: "a" }, ctx)
  const schema = getScope(filled?.scopeKey ?? "")?.schema as PropertySchema
  return {
    titles: schema.groups.map((g) => g.title),
    fields: schema.groups.flatMap((g) => g.rows.flat().map((f) => f.id)),
  }
}

describe("isEmptyValue", () => {
  it("counts nothing recorded as empty", () => {
    for (const v of [null, undefined, "", [], [null, null]])
      expect(isEmptyValue(v), JSON.stringify(v)).toBe(true)
  })

  it("keeps zero, false, text and a partly known list", () => {
    for (const v of [0, false, "0 B", " ", ["moss"], [null, 0]])
      expect(isEmptyValue(v), JSON.stringify(v)).toBe(false)
  })
})

describe("the image panel with empty rows hidden", () => {
  it("keeps only the editable and tool rows of a bare image", () => {
    const { titles, fields } = shown({ id: "a" })
    // The status row stays for its Describe button.
    expect(fields).toEqual([
      "describeStatus",
      "describeText",
      "describeTags",
      "paletteExtract",
    ])
    expect(titles).toEqual(["Description", "Palette"])
  })

  it("shows a recorded value with its heading, zero included", () => {
    const { titles, fields } = shown({
      id: "a",
      byte_size: 0,
      iso: 0,
      gps_latitude: -36.8,
      gps_longitude: null,
      keywords: [],
    })
    expect(fields).toContain("byteSize")
    expect(fields).toContain("iso")
    expect(fields).toContain("gpsLatLon")
    expect(fields).not.toContain("aperture")
    expect(fields).not.toContain("keywords")
    expect(titles).toEqual(
      expect.arrayContaining(["File", "Exposure", "Location"])
    )
    expect(titles).not.toContain("Caption and keywords")
  })

  it("leaves the registered schema whole, for the setting switched off", () => {
    const before = JSON.stringify(getScope("image")?.schema)
    shown({ id: "a" })
    expect(JSON.stringify(getScope("image")?.schema)).toBe(before)
  })

  it("applies to a batch too", () => {
    const { fields } = shown(
      { id: "b", failed_count: 0, finished_at: null },
      "batch"
    )
    expect(fields).toEqual(["id", "failedCount"])
  })

  it("drops one empty half of a paired row", () => {
    const schema: PropertySchema = {
      version: 1,
      groups: [
        {
          id: "g",
          rows: [
            [
              { kind: "text", id: "a", path: "a" },
              { kind: "text", id: "b", path: "b" },
            ],
          ],
        },
      ],
    }
    expect(filledSchema(schema, { a: "x" }).groups[0].rows).toEqual([
      [{ kind: "text", id: "a", path: "a" }],
    ])
  })
})

describe("the setting", () => {
  afterEach(() => vi.unstubAllGlobals())

  /** What a fresh launch reads, with this in storage. */
  function onLaunch(stored: Record<string, string>): string {
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => stored[k] ?? null,
      setItem: () => {},
    })
    return renderToStaticMarkup(
      createElement(() => createElement("i", null, String(useHideEmpty()[0])))
    )
  }

  it("starts off", () => {
    expect(onLaunch({})).toBe("<i>false</i>")
  })

  it("comes back on after a relaunch", () => {
    expect(onLaunch({ [HIDE_EMPTY_KEY]: "true" })).toBe("<i>true</i>")
  })
})
