import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import {
  createSearchTiming,
  MEANING_SETTLE_MS,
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

  it("answers with words after the word delay and joins meaning after the settle", () => {
    const { got, timing } = setup()
    timing.type("dog on a beach ")
    vi.advanceTimersByTime(WORD_DELAY_MS - 1)
    expect(got).toEqual([])
    vi.advanceTimersByTime(1)
    expect(got).toEqual([{ query: "dog on a beach", meaning: false }])
    vi.advanceTimersByTime(MEANING_SETTLE_MS - WORD_DELAY_MS)
    expect(got).toEqual([
      { query: "dog on a beach", meaning: false },
      { query: "dog on a beach", meaning: true },
    ])
  })

  it("a keystroke restarts both waits, so a half-typed word never asks for meaning", () => {
    const { got, timing } = setup()
    timing.type("do")
    vi.advanceTimersByTime(300)
    timing.type("dog")
    vi.advanceTimersByTime(300)
    // "do" got its word answer at 150; "dog" has had 300 ms, not 400.
    expect(got).toEqual([
      { query: "do", meaning: false },
      { query: "dog", meaning: false },
    ])
    vi.advanceTimersByTime(100)
    expect(got.at(-1)).toEqual({ query: "dog", meaning: true })
    expect(got.filter((r) => r.meaning)).toHaveLength(1)
  })

  it("Enter runs the meaning tier at once and cancels what was waiting", () => {
    const { got, timing } = setup()
    timing.type("dog")
    timing.enter()
    expect(got).toEqual([{ query: "dog", meaning: true }])
    vi.advanceTimersByTime(MEANING_SETTLE_MS * 2)
    expect(got).toHaveLength(1)
  })

  it("a query that arrives whole runs both tiers at once", () => {
    const { got, timing } = setup()
    timing.jump(" lichen mist ")
    expect(got).toEqual([{ query: "lichen mist", meaning: true }])
  })

  it("the same words again asks nothing new", () => {
    const { got, timing } = setup()
    timing.jump("lichen mist")
    timing.type("lichen mist")
    timing.type("lichen mist ")
    vi.advanceTimersByTime(MEANING_SETTLE_MS * 2)
    expect(got).toEqual([{ query: "lichen mist", meaning: true }])
  })

  it("asks for meaning only from three characters", () => {
    expect(settled("do")).toEqual({ query: "do", meaning: false })
    expect(settled(" dog ")).toEqual({ query: "dog", meaning: true })
    expect(settled("  ")).toEqual({ query: "", meaning: false })
  })

  it("cancel drops what is waiting", () => {
    const { got, timing } = setup()
    timing.type("dog")
    timing.cancel()
    vi.advanceTimersByTime(MEANING_SETTLE_MS * 2)
    expect(got).toEqual([])
  })
})
