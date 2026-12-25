import { beforeEach, describe, expect, it } from "vitest"
import { isTypingTarget } from "@/lib/keyboard"
import { quickLookTarget, toggleQuickLook, useQuickview } from "./quickview"
import type { Selection } from "./selection"

const none: Selection = { kind: "none" }
const one: Selection = { kind: "image", id: "a" }
const many: Selection = { kind: "images", ids: ["a", "b", "c"] }

beforeEach(() => useQuickview.getState().close())

describe("Space opens Quickview", () => {
  it("on the selected image", () => {
    toggleQuickLook(one, "a")
    expect(useQuickview.getState().openId).toBe("a")
  })

  it("on the last clicked image of a multi-selection", () => {
    expect(quickLookTarget(many, "b")).toBe("b")
    toggleQuickLook(many, "b")
    expect(useQuickview.getState().openId).toBe("b")
  })

  it("on the last selected when the anchor left the selection", () => {
    expect(quickLookTarget(many, "z")).toBe("c")
    expect(quickLookTarget(many, null)).toBe("c")
  })

  it("does nothing without a selection", () => {
    toggleQuickLook(none, null)
    expect(useQuickview.getState().openId).toBeNull()
  })

  it("closes again on a second Space", () => {
    toggleQuickLook(one, "a")
    toggleQuickLook(one, "a")
    expect(useQuickview.getState().openId).toBeNull()
  })
})

describe("typing targets keep their Space", () => {
  const el = (tagName: string, isContentEditable = false) =>
    ({ tagName, isContentEditable }) as unknown as EventTarget

  it("inputs, textareas and contenteditable are typing targets", () => {
    expect(isTypingTarget(el("INPUT"))).toBe(true)
    expect(isTypingTarget(el("TEXTAREA"))).toBe(true)
    expect(isTypingTarget(el("DIV", true))).toBe(true)
    expect(isTypingTarget(el("BUTTON"))).toBe(false)
  })
})

describe("an EXR channel", () => {
  it("shows until the picture or another image is opened", () => {
    const { open, close } = useQuickview.getState()
    open("a", "mask")
    expect(useQuickview.getState().channel).toBe("mask")
    open("a")
    expect(useQuickview.getState().channel).toBeNull()
    open("a", "depth")
    close()
    expect(useQuickview.getState().channel).toBeNull()
  })
})
