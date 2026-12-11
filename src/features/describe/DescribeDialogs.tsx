import {
  currentPreferences,
  usePreference,
  usePreferenceActions,
  usePreferences,
} from "@preset.nz/preferences"
import { ConfirmDialog } from "@preset.nz/ux-kit"
import { useQueryClient } from "@tanstack/react-query"
import { invoke } from "@tauri-apps/api/core"
import { useCallback, useEffect, useRef, useState } from "react"
import { againText, embedText, firstRunText, languageText } from "./format"
import { AUTO, EMBEDDING_MODEL, LANGUAGE, MODEL } from "./prefs"

type FirstRun = { pending: number; seconds?: number }
type EmbedStatus = { model: string; pending: number; keeps: string | null }
type Again = { ids: string[]; described: number }
type LanguageInfo = { missing: number; seconds?: number }

const start = (ids: string[] | null, again: boolean) =>
  invoke<number>("describe_start", { ids, again }).catch((e) =>
    console.error("describe_start failed:", e)
  )

/**
 * Image ▸ Describe and the questions around it (describe-ux.md): the
 * first-run question when a model is first set, the question before
 * describing images again, and the language question when Deutsch is picked. `run` is the menu command's handler; `dialogs`
 * goes anywhere in the tree.
 */
export function useDescribeFlow(selectedImages: string[]) {
  const { set } = usePreferenceActions()
  const [firstRun, setFirstRun] = useState<FirstRun | null>(null)
  const [again, setAgain] = useState<Again | null>(null)
  // Whether Describe Again was chosen, as against Only the Others, Escape or
  // the backdrop: the dialog reports every close the same way.
  const chose = useRef(false)

  const run = useCallback(async () => {
    const model = currentPreferences()?.values[MODEL]
    if (typeof model !== "string" || model.trim() === "") {
      await invoke("describe_open_settings")
      return
    }
    const described = await invoke<number>("describe_described_count", {
      ids: selectedImages,
    })
    if (described === 0) {
      await start(selectedImages, false)
      return
    }
    chose.current = false
    setAgain({ ids: selectedImages, described })
  }, [selectedImages])

  // The first-run question: describe.model going from empty to set.
  const model = usePreference<string>(MODEL, "").trim()
  const loaded = usePreferences() !== null
  const previous = useRef<string | null>(null)
  useEffect(() => {
    if (!loaded) return
    const before = previous.current
    previous.current = model
    if (before === "" && model !== "") {
      invoke<FirstRun | null>("describe_first_run")
        .then((q) => q && setFirstRun(q))
        .catch((e) => console.error("describe_first_run failed:", e))
    }
  }, [model, loaded])

  // The re-embed question: the Search model changed while descriptions wait
  // for a vector from it. Until answered, search keeps using the old model's
  // vectors, and switches once the new one has embedded every description.
  const searchModel = usePreference<string>(EMBEDDING_MODEL, "").trim()
  const [embed, setEmbed] = useState<EmbedStatus | null>(null)
  const lastSearchModel = useRef<string | null>(null)
  useEffect(() => {
    if (!loaded) return
    const before = lastSearchModel.current
    lastSearchModel.current = searchModel
    if (before === null || before === searchModel || searchModel === "") return
    invoke<EmbedStatus | null>("describe_embed_status")
      .then((q) => q && setEmbed(q))
      .catch((e) => console.error("describe_embed_status failed:", e))
  }, [searchModel, loaded])

  // The language question: Language going from English to Deutsch while
  // described images lack German. The answer is kept in Rust, and the pass
  // reads it before each image.
  const language = usePreference<string>(LANGUAGE, "").trim()
  const queryClient = useQueryClient()
  const [switched, setSwitched] = useState<LanguageInfo | null>(null)
  const lastLanguage = useRef<string | null>(null)
  const answered = useRef(false)
  useEffect(() => {
    if (!loaded) return
    const before = lastLanguage.current
    lastLanguage.current = language
    if (before === null || before === language) return
    // Properties shows the row of the language set now.
    void queryClient.invalidateQueries({ queryKey: ["image-details"] })
    void queryClient.invalidateQueries({ queryKey: ["describe-summary"] })
    if (language !== "de") return
    invoke<LanguageInfo>("describe_language_info")
      .then((info) => {
        if (info.missing === 0) return
        answered.current = false
        setSwitched(info)
      })
      .catch((e) => console.error("describe_language_info failed:", e))
  }, [language, loaded, queryClient])

  const dialogs = (
    <>
      <ConfirmDialog
        open={switched !== null}
        onOpenChange={(open) => {
          if (open || !switched) return
          setSwitched(null)
          // Escape and the backdrop mean Only New Images, as in the dialog below.
          if (!answered.current) {
            void invoke("describe_translate", { all: false }).catch((e) =>
              console.error("describe_translate failed:", e)
            )
          }
        }}
        title="Describe in Deutsch?"
        confirmLabel="Describe"
        cancelLabel="Only New Images"
        onConfirm={async () => {
          answered.current = true
          await invoke("describe_translate", { all: true }).catch((e) =>
            console.error("describe_translate failed:", e)
          )
        }}
      >
        {switched ? languageText(switched.missing, switched.seconds) : null}
      </ConfirmDialog>
      <ConfirmDialog
        open={embed !== null}
        onOpenChange={(open) => {
          if (!open) setEmbed(null)
        }}
        title="Search by meaning"
        confirmLabel="Embed"
        cancelLabel="Later"
        onConfirm={async () => {
          await invoke("describe_reembed").catch((e) =>
            console.error("describe_reembed failed:", e)
          )
        }}
      >
        {embed ? embedText(embed.pending, embed.model, embed.keeps) : null}
      </ConfirmDialog>
      <ConfirmDialog
        open={firstRun !== null}
        onOpenChange={(open) => {
          if (!open) setFirstRun(null)
        }}
        title="Describe the library?"
        confirmLabel="Describe"
        cancelLabel="Later"
        onConfirm={async () => {
          // Describe turns automatic description on; Later leaves it off.
          await set(AUTO, true)
          await start(null, false)
        }}
      >
        {firstRun ? firstRunText(firstRun.pending, firstRun.seconds) : null}
      </ConfirmDialog>
      <ConfirmDialog
        open={again !== null}
        onOpenChange={(open) => {
          if (open || !again) return
          const { ids, described } = again
          setAgain(null)
          // Escape and Only the Others both leave the described images alone.
          if (!chose.current && described < ids.length) void start(ids, false)
        }}
        title="Describe again?"
        confirmLabel="Describe Again"
        cancelLabel="Only the Others"
        onConfirm={async () => {
          chose.current = true
          if (again) await start(again.ids, true)
        }}
      >
        {again ? againText(again.described) : null}
      </ConfirmDialog>
    </>
  )

  return { run, dialogs }
}
