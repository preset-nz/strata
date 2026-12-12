// When the library is queried while the user types. 150 ms after the last
// keystroke the words answer, the last one as a prefix so results follow the
// typing. Once the text has been still for SETTLE_MS, or at once on Enter,
// the query is asked again as settled: the last word must match whole ("car"
// no longer finds "carpet"), and the meaning tier (embed the query, then
// rerank, up to a second) joins. The backend skips meaning for a query under
// three characters (`describe::meaning_hits`).

/** How long the typing must be still before the words answer. */
export const WORD_DELAY_MS = 150

/** How long it must be still before the query counts as settled. */
export const SETTLE_MS = 400

export interface SearchRequest {
  /** The trimmed text the library is queried with. */
  query: string
  /** Typing has paused or Enter was pressed: whole words, and meaning too. */
  settled: boolean
}

/** What a query asks for once nothing is pending. */
export function settled(text: string): SearchRequest {
  return { query: text.trim(), settled: true }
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
 * clicked, a saved search), which is settled at once. `emit` is called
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
          () => emit({ query: text.trim(), settled: false }),
          WORD_DELAY_MS
        ),
        timers.set(() => emit(settled(text)), SETTLE_MS),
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
