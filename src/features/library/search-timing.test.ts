import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import {
  createSearchTiming,
  SETTLE_MS,
  type SearchRequest,
  settled,
  WORD_DELAY_MS,
} from "./search-timing"

function setup() {
  const got: SearchRequest[] = []
  const timing = createSearchTiming((r) => got.push(r))
  return { got, timing }
}

describe("search timing", () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it("answers with prefix words after the word delay and settles after the pause", () => {
    const { got, timing } = setup()
    timing.type("dog on a beach ")
    vi.advanceTimersByTime(WORD_DELAY_MS - 1)
    expect(got).toEqual([])
    vi.advanceTimersByTime(1)
    expect(got).toEqual([{ query: "dog on a beach", settled: false }])
    vi.advanceTimersByTime(SETTLE_MS - WORD_DELAY_MS)
    expect(got).toEqual([
      { query: "dog on a beach", settled: false },
      { query: "dog on a beach", settled: true },
    ])
  })

  it("a keystroke restarts both waits, so a half-typed word never settles", () => {
    const { got, timing } = setup()
    timing.type("do")
    vi.advanceTimersByTime(300)
    timing.type("dog")
    vi.advanceTimersByTime(300)
    // "do" got its word answer at 150; "dog" has had 300 ms, not 400.
    expect(got).toEqual([
      { query: "do", settled: false },
      { query: "dog", settled: false },
    ])
    vi.advanceTimersByTime(100)
    expect(got.at(-1)).toEqual({ query: "dog", settled: true })
    expect(got.filter((r) => r.settled)).toHaveLength(1)
  })

  it("Enter settles at once and cancels what was waiting", () => {
    const { got, timing } = setup()
    timing.type("dog")
    timing.enter()
    expect(got).toEqual([{ query: "dog", settled: true }])
    vi.advanceTimersByTime(SETTLE_MS * 2)
    expect(got).toHaveLength(1)
  })

  it("a query that arrives whole is settled at once", () => {
    const { got, timing } = setup()
    timing.jump(" lichen mist ")
    expect(got).toEqual([{ query: "lichen mist", settled: true }])
  })

  it("the same words again asks nothing new", () => {
    const { got, timing } = setup()
    timing.jump("lichen mist")
    timing.type("lichen mist")
    timing.type("lichen mist ")
    vi.advanceTimersByTime(SETTLE_MS * 2)
    expect(got).toEqual([{ query: "lichen mist", settled: true }])
  })

  it("a short query settles too, so it stops matching as a prefix", () => {
    const { got, timing } = setup()
    timing.type("ca")
    vi.advanceTimersByTime(SETTLE_MS)
    expect(got).toEqual([
      { query: "ca", settled: false },
      { query: "ca", settled: true },
    ])
    expect(settled("  ")).toEqual({ query: "", settled: true })
  })

  it("cancel drops what is waiting", () => {
    const { got, timing } = setup()
    timing.type("dog")
    timing.cancel()
    vi.advanceTimersByTime(SETTLE_MS * 2)
    expect(got).toEqual([])
  })
})
