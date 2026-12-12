// When the library is queried while the user types. The word tier answers
// 150 ms after the last keystroke. The meaning tier (embed the query, then
// rerank) costs up to a second, and most half-typed queries aren't worth it,
// so it waits until the text has been still for MEANING_SETTLE_MS, or runs at
// once on Enter. Both tiers ask for the same query: the list gains its
// meaning-only rows when the second answer lands.

/** How long the typing must be still before the word tier answers. */
export const WORD_DELAY_MS = 150

/** How long it must be still before the meaning tier joins. */
export const MEANING_SETTLE_MS = 400

/** The shortest query the backend searches by meaning (`describe::meaning_hits`). */
const MEANING_MIN_CHARS = 3

export interface SearchRequest {
  /** The trimmed text the library is queried with. */
  query: string
  /** Whether the meaning tier is asked for too. */
  meaning: boolean
}

/** What a query asks for once nothing is pending: words, and meaning when it is long enough. */
export function settled(text: string): SearchRequest {
  const query = text.trim()
  return { query, meaning: [...query].length >= MEANING_MIN_CHARS }
}

interface Timers {
  set: (fn: () => void, ms: number) => unknown
  clear: (id: unknown) => void
}

const realTimers: Timers = {
  set: (fn, ms) => setTimeout(fn, ms),
  clear: (id) => clearTimeout(id as ReturnType<typeof setTimeout>),
}

/**
 * Turns typing into requests. `type` after each change of the text; `enter`
 * when the user presses Enter; `jump` for a query that arrives whole (a tag
 * clicked, a saved search), which runs both tiers at once. `emit` is called
 * with each request as its time comes; a later keystroke cancels the
 * requests still waiting.
 */
export function createSearchTiming(
  emit: (request: SearchRequest) => void,
  timers: Timers = realTimers
) {
  let text = ""
  let pending: unknown[] = []

  const cancel = () => {
    for (const id of pending) timers.clear(id)
    pending = []
  }

  return {
    type(next: string) {
      // The same words again (a trailing space, or the field filled by `jump`)
      // asks nothing new.
      const same = next.trim() === text.trim()
      text = next
      if (same) return
      cancel()
      pending = [
        timers.set(
          () => emit({ query: text.trim(), meaning: false }),
          WORD_DELAY_MS
        ),
        timers.set(() => emit(settled(text)), MEANING_SETTLE_MS),
      ]
    },
    enter() {
      cancel()
      emit(settled(text))
    },
    jump(next: string) {
      text = next
      cancel()
      emit(settled(text))
    },
    cancel,
  }
}
