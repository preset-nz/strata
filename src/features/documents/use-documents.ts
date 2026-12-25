import { notify } from "@preset.nz/ux-kit"
import { listen } from "@tauri-apps/api/event"
import { writeText } from "@tauri-apps/plugin-clipboard-manager"
import { useCallback, useEffect, useMemo, useState } from "react"

import { HISTORY_CHANGED } from "@/features/curation/marks"
import {
  DOCUMENTS_CHANGED,
  type Document,
  listDocuments,
  openDocument,
  removeDocuments,
  revealDocument,
  scanDocuments,
} from "./api"

const say = (message: string) => (error: unknown) =>
  notify({ message, description: String(error), kind: "error" })

/**
 * The documents Strata lists, and their commands. The folders are looked
 * through when the window opens and each time it gets the focus again, so a
 * file saved in another app is there on coming back.
 */
export function useDocuments() {
  const [documents, setDocuments] = useState<Document[]>([])

  const reload = useCallback(async () => {
    try {
      setDocuments(await listDocuments())
    } catch (e) {
      say("Couldn\u{2019}t list the documents")(e)
    }
  }, [])

  useEffect(() => {
    const scan = () =>
      void scanDocuments().catch(say("Couldn\u{2019}t look for documents"))
    const offs = [
      listen(DOCUMENTS_CHANGED, () => void reload()),
      listen(HISTORY_CHANGED, () => void reload()),
    ]
    // Listening first, so the first scan's news isn't missed.
    void Promise.all(offs).then(() => {
      void reload()
      scan()
    })
    window.addEventListener("focus", scan)
    return () => {
      window.removeEventListener("focus", scan)
      for (const off of offs) void off.then((u) => u())
    }
  }, [reload])

  const open = useCallback((docs: Document[]) => {
    for (const d of docs) {
      void openDocument(d.id).catch(say(`Couldn\u{2019}t open ${d.name}`))
    }
  }, [])
  const reveal = useCallback((d: Document) => {
    void revealDocument(d.id).catch(say("Couldn\u{2019}t show it in Finder"))
  }, [])
  const copyPaths = useCallback((docs: Document[]) => {
    const text = docs.map((d) => d.path).join("\n")
    void writeText(text).then(
      () =>
        notify({
          message:
            docs.length === 1
              ? "Copied the path"
              : `Copied ${docs.length} paths`,
        }),
      say("Couldn\u{2019}t copy to the clipboard")
    )
  }, [])
  const remove = useCallback((docs: Document[]) => {
    void removeDocuments(docs.map((d) => d.id)).catch(
      say("Couldn\u{2019}t remove it")
    )
  }, [])

  return useMemo(
    () => ({ documents, open, reveal, copyPaths, remove }),
    [documents, open, reveal, copyPaths, remove]
  )
}

export type Documents = ReturnType<typeof useDocuments>
