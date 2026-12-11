import { invoke } from "@tauri-apps/api/core"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import { useEffect } from "react"
import { create } from "zustand"
import { type DescribeProgress, IDLE } from "./format"

/** Emitted by the pass (src-tauri/src/describe/pass.rs, `PROGRESS_EVENT`). */
const PROGRESS_EVENT = "describe://progress"

type DescribeStore = {
  progress: DescribeProgress
  set: (p: DescribeProgress) => void
}

export const useDescribe = create<DescribeStore>()((set) => ({
  progress: IDLE,
  set: (progress) => set({ progress }),
}))

/**
 * Feeds the store: the pass's progress events, and one read of
 * `describe_status` on mount, since a window that opens mid-run missed the
 * events before it. Events are cumulative, so the next one corrects any gap.
 */
export function useDescribeFeed(): void {
  useEffect(() => {
    let off: UnlistenFn | undefined
    let cancelled = false
    ;(async () => {
      const unlisten = await listen<DescribeProgress>(PROGRESS_EVENT, (e) =>
        useDescribe.getState().set(e.payload)
      )
      if (cancelled) return unlisten()
      off = unlisten
      const status = await invoke<DescribeProgress>("describe_status")
      if (!cancelled) useDescribe.getState().set(status)
    })().catch((e) => console.error("describe feed failed:", e))
    return () => {
      cancelled = true
      off?.()
    }
  }, [])
}

/** Pause, or resume when paused: the one control the menu and the cell share. */
export async function togglePause(p: DescribeProgress): Promise<void> {
  try {
    await invoke(p.state === "paused" ? "describe_resume" : "describe_pause")
  } catch (e) {
    console.error("describe pause/resume failed:", e)
  }
}
