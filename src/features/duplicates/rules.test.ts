import { describe, expect, it } from "vitest"
import { nextAfter, reviewRow } from "./rules"

describe("the To review row", () => {
  it("shows only when something is waiting", () => {
    expect(reviewRow(0, false).shown).toBe(false)
    expect(reviewRow(2, false)).toEqual({ shown: true, open: false })
  })

  it("is open while its images are on screen", () => {
    expect(reviewRow(2, true)).toEqual({ shown: true, open: true })
  })

  it("closes when the last one is decided, back to Library", () => {
    expect(reviewRow(0, true)).toEqual({ shown: false, open: false })
  })
})

describe("nextAfter a decision", () => {
  const grid = ["a", "b", "c"]

  it("takes the image that moves into its place", () => {
    expect(nextAfter(grid, ["b"], "b")).toBe("c")
  })

  it("takes the one before when the last goes", () => {
    expect(nextAfter(grid, ["c"], "c")).toBe("b")
  })

  it("has nothing when the grid empties", () => {
    expect(nextAfter(["a"], ["a"], "a")).toBeNull()
  })

  it("leaves a selection that stays, or isn't in the grid", () => {
    expect(nextAfter(grid, ["b"], "a")).toBeNull()
    expect(nextAfter(grid, ["z"], "z")).toBeNull()
  })
})
