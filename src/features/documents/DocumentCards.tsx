import { useEffect } from "react"

import { isTypingTarget } from "@/lib/keyboard"
import { isOverlayOpen } from "@/lib/overlay"
import { selectedDocumentIds, useSelection } from "@/stores/selection"
import type { Document } from "./api"
import { DocumentCard } from "./DocumentCard"
import type { Documents } from "./use-documents"
import { arrowTarget } from "./view"

/**
 * One grid cell per document, with the pictures' click rules (plain selects,
 * Cmd toggles, Shift takes the range), and Enter and the arrow keys while
 * documents are selected. `shown` is the order on screen.
 */
export function useDocumentCards(shown: Document[], commands: Documents) {
  const selection = useSelection((s) => s.selection)
  const selectDocuments = useSelection((s) => s.selectDocuments)
  const ids = selectedDocumentIds(selection)
  const selected = shown.filter((d) => ids.includes(d.id))

  const click = (e: React.MouseEvent, at: number) => {
    const id = shown[at].id
    const anchor = useSelection.getState().anchor
    const from = shown.findIndex((d) => d.id === anchor)
    if (e.shiftKey && from >= 0) {
      const [lo, hi] = from < at ? [from, at] : [at, from]
      selectDocuments(shown.slice(lo, hi + 1).map((d) => d.id))
    } else if (e.metaKey || e.ctrlKey) {
      selectDocuments(
        ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id],
        id
      )
    } else {
      selectDocuments([id], id)
    }
  }

  // On the window, not the card: WebKit doesn't focus a button it clicks.
  const { open } = commands
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || e.defaultPrevented) return
      if (isOverlayOpen() || isTypingTarget(e.target)) return
      const state = useSelection.getState()
      const current = selectedDocumentIds(state.selection)
      if (current.length === 0) return
      const target = e.target as HTMLElement
      if (target.closest?.('[role="menu"], [role="dialog"]')) return
      if (e.key === "Enter") {
        // Enter on some other button presses that button.
        if (target.closest?.("button:not([data-document-card])")) return
        e.preventDefault()
        if (!e.repeat) open(shown.filter((d) => current.includes(d.id)))
        return
      }
      const from = shown.findIndex(
        (d) => d.id === (current.length === 1 ? current[0] : state.anchor)
      )
      const card = document.querySelector(
        `[data-document-card="${shown[from]?.id}"]`
      )
      const row = card?.parentElement?.parentElement
      if (!row) return
      const columns =
        getComputedStyle(row).gridTemplateColumns.split(" ").length
      const next = arrowTarget(e.key, from, shown.length, columns)
      if (next === null) return
      e.preventDefault()
      const id = shown[next].id
      state.selectDocuments([id], id)
      const to = document.querySelector<HTMLElement>(
        `[data-document-card="${id}"]`
      )
      to?.focus({ preventScroll: true })
      to?.scrollIntoView({ block: "nearest" })
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [shown, open])

  return shown.map((d, at) => {
    const targets = ids.includes(d.id) ? selected : [d]
    return {
      key: `document:${d.id}`,
      node: () => (
        <DocumentCard
          document={d}
          selected={ids.includes(d.id)}
          onSelect={(e) => click(e, at)}
          onOpen={() => commands.open([d])}
          onContext={() => {
            if (!ids.includes(d.id)) selectDocuments([d.id], d.id)
          }}
          targets={targets}
          onOpenTargets={() => commands.open(targets)}
          onReveal={() => commands.reveal(d)}
          onCopyPath={() => commands.copyPaths(targets)}
          onRemove={() => commands.remove(targets)}
        />
      ),
    }
  })
}

export type DocumentCell = ReturnType<typeof useDocumentCards>[number]
