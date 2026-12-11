import { describe, expect, it } from "vitest"
import type { DescriptionDetails } from "@/features/contact-sheet/api"
import {
  normaliseTags,
  sourceCaption,
  statusView,
  summaryText,
  withoutTag,
  withTags,
} from "./properties"

const ok: DescriptionDetails = {
  language: "en",
  state: "ok",
  kind: "photo",
  text: "a dog",
  tags: ["dog"],
  model: "Qwen3-VL-8B",
  edited: false,
  error: null,
}

describe("sourceCaption", () => {
  it("names the model, then says Edited once a field was changed", () => {
    expect(sourceCaption(ok)).toBe("Drafted by Qwen3-VL-8B")
    expect(sourceCaption({ ...ok, edited: true })).toBe("Edited")
  })
  it("says nothing without a description", () => {
    expect(sourceCaption(null)).toBeNull()
    expect(sourceCaption({ ...ok, state: "failed" })).toBeNull()
  })
})

describe("statusView", () => {
  it("offers Describe, Try Again with the reason, or nothing", () => {
    expect(statusView(null)).toEqual({
      kind: "undescribed",
      button: "Describe",
    })
    expect(
      statusView({ ...ok, state: "failed", error: "The model took too long" })
    ).toEqual({
      kind: "failed",
      reason: "The model took too long",
      button: "Try Again",
    })
    expect(statusView(ok)).toEqual({ kind: "none" })
  })
})

describe("tags", () => {
  it("are trimmed, lower-cased and kept once", () => {
    expect(normaliseTags([" Dog ", "dog", "", "Sand"])).toEqual(["dog", "sand"])
  })
  it("take typed text, split by commas, and drop one", () => {
    expect(withTags(["dog"], "Beach, DOG ,sun")).toEqual([
      "dog",
      "beach",
      "sun",
    ])
    expect(withoutTag(["dog", "beach"], "dog")).toEqual(["beach"])
  })
})

describe("summaryText", () => {
  it("reads as the multi-select line", () => {
    expect(summaryText(37, 40)).toBe("Described: 37 of 40")
  })
})
