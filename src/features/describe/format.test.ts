import { describe, expect, it } from "vitest"
import {
  againText,
  canPause,
  cellView,
  type DescribeProgress,
  embedText,
  firstRunText,
  IDLE,
  languageText,
  timeLeftText,
} from "./format"

const at = (over: Partial<DescribeProgress>): DescribeProgress => ({
  ...IDLE,
  ...over,
})
const min = (m: number) => m * 60

describe("timeLeftText", () => {
  it("says a few minutes under ten", () => {
    expect(timeLeftText(min(5))).toBe("a few minutes")
    expect(timeLeftText(min(9))).toBe("a few minutes")
  })
  it("rounds to the nearest quarter hour up to two hours", () => {
    expect(timeLeftText(min(10))).toBe("about 15 min")
    expect(timeLeftText(min(50))).toBe("about 45 min")
    expect(timeLeftText(min(60 + 7))).toBe("about 1 h")
    expect(timeLeftText(min(60 + 8))).toBe("about 1 h 15 min")
    expect(timeLeftText(min(120))).toBe("about 2 h")
  })
  it("rounds to whole hours above two hours", () => {
    expect(timeLeftText(min(130))).toBe("about 2 h")
    expect(timeLeftText(min(6 * 60 + 40))).toBe("about 7 h")
    expect(timeLeftText(min(4 * 60 + 10))).toBe("about 4 h")
  })
})

describe("cellView", () => {
  it("times the first images, then names the time left", () => {
    const early = cellView(at({ state: "running", done: 3, total: 8412 }))
    expect(early).toEqual({
      kind: "text",
      text: "Describing 4 of 8,412 · timing the first images",
      button: "pause",
      bar: 3 / 8412,
    })
    const later = cellView(
      at({ state: "running", done: 1203, total: 8412, seconds_left: 4 * 3600 })
    )
    expect(later).toMatchObject({
      text: "Describing 1,204 of 8,412 · about 4 h left",
    })
  })
  it("says when the model is loading", () => {
    const v = cellView(at({ state: "running", total: 10, loading: true }))
    expect(v).toMatchObject({ text: "Describing 1 of 10 · loading the model" })
  })
  it("shows paused with a resume button", () => {
    expect(cellView(at({ state: "paused", done: 1204, total: 8412 }))).toEqual({
      kind: "text",
      text: "Describing paused · 1,204 of 8,412",
      button: "resume",
      bar: 1204 / 8412,
    })
  })
  it("names the server when it could not unload the model", () => {
    const p = at({ state: "paused", done: 1, total: 2, still_loaded: true })
    expect(cellView(p, "LM Studio")).toMatchObject({
      text: "Describing paused · the model is still loaded in LM Studio",
    })
  })
  it("shows waiting and offline, both with a pause button", () => {
    expect(cellView(at({ state: "waiting", total: 5 }))).toMatchObject({
      text: "Describing waits for segmentation",
      button: "pause",
    })
    expect(cellView(at({ state: "offline", total: 5 }))).toMatchObject({
      text: "Describing paused · the model server isn't answering",
    })
  })
  it("draws the bar from the images done, empty before a total", () => {
    expect(
      cellView(at({ state: "waiting", done: 5, total: 20 }))
    ).toMatchObject({ bar: 0.25 })
    expect(cellView(at({ state: "offline", total: 0 }))).toMatchObject({
      bar: 0,
    })
  })
  it("shows failures as a button when finished, and nothing when clean", () => {
    expect(
      cellView(at({ state: "idle", done: 10, total: 10, failed: 3 }))
    ).toEqual({
      kind: "failures",
      text: "3 images couldn't be described",
    })
    expect(cellView(at({ state: "idle", failed: 1 }))).toMatchObject({
      text: "1 image couldn't be described",
    })
    expect(cellView(at({ state: "idle", done: 10, total: 10 }))).toBeNull()
  })
})

describe("the menu's pause toggle", () => {
  it("is enabled whenever a pass exists", () => {
    expect(canPause("idle")).toBe(false)
    for (const s of ["running", "paused", "waiting", "offline"] as const)
      expect(canPause(s)).toBe(true)
  })
})

describe("the questions", () => {
  it("names the hours only when the model has a rate", () => {
    expect(firstRunText(8412)).toContain("8,412 images")
    expect(firstRunText(8412)).toContain("shows how long it needs")
    expect(firstRunText(8412, 6 * 3600)).toBe(
      "Describe 8,412 images? It runs in the background and needs about 6 h."
    )
  })
  it("names the Search model and the count", () => {
    expect(embedText(8412, "qwen3-embedding")).toBe(
      "Embed 8,412 descriptions with qwen3-embedding? Until then, search by meaning finds only what is already embedded."
    )
    expect(embedText(1, "m")).toContain("1 description ")
  })
  it("says which model search keeps using meanwhile", () => {
    expect(embedText(40, "new", "old")).toBe(
      "Embed 40 descriptions with new? Until then, search keeps using old."
    )
  })
  it("counts the described images", () => {
    expect(againText(12)).toBe(
      "12 of these are already described. Describe them again?"
    )
    expect(againText(1)).toBe(
      "1 of these is already described. Describe it again?"
    )
  })
})

describe("languageText", () => {
  it("asks with the count, and the hours once they are known", () => {
    expect(languageText(8412)).toBe("Describe 8,412 images in Deutsch too?")
    expect(languageText(8412, 17 * 3600)).toBe(
      "Describe 8,412 images in Deutsch too? About 17 h."
    )
    expect(languageText(1)).toBe("Describe 1 image in Deutsch too?")
    expect(languageText(30, 120)).toBe(
      "Describe 30 images in Deutsch too? A few minutes."
    )
  })
})
