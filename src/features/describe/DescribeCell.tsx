import { Pause, Play } from "@phosphor-icons/react"
import { usePreference } from "@preset.nz/preferences"
import { Progress } from "@preset.nz/ux-kit"
import { invoke } from "@tauri-apps/api/core"
import { useEffect, useState } from "react"
import { useSelection } from "@/stores/selection"
import { cellView } from "./format"
import { BASE_URL } from "./prefs"
import { togglePause, useDescribe } from "./use-describe"

type KnownServer = { name: string; baseUrl: string }

/** The name of the server the model is set up on, for "still loaded in …". */
function useServerName(wanted: boolean): string | undefined {
  const base = usePreference<string>(BASE_URL, "")
  const [name, setName] = useState<string>()
  useEffect(() => {
    if (!wanted) return
    invoke<KnownServer[]>("describe_servers")
      .then((servers) => setName(servers.find((s) => s.baseUrl === base)?.name))
      .catch(() => {})
  }, [wanted, base])
  return name
}

/**
 * The statusbar cell for the describing pass (describe-ux.md, UI/UX). Draws
 * nothing when the pass has finished with no failures.
 */
export function DescribeCell() {
  const progress = useDescribe((s) => s.progress)
  const server = useServerName(progress.still_loaded)
  const view = cellView(progress, server)
  if (!view) return null

  if (view.kind === "failures") {
    return (
      <button
        type="button"
        className="hover:text-foreground underline-offset-2 hover:underline"
        onClick={async () => {
          const ids = await invoke<string[]>("describe_failed_ids")
          useSelection.getState().selectImages(ids)
        }}
      >
        {view.text}
      </button>
    )
  }

  const Icon = view.button === "resume" ? Play : Pause
  const label =
    view.button === "resume" ? "Resume Describing" : "Pause Describing"
  return (
    <span className="flex items-center gap-1.5 tabular-nums">
      <span>{view.text}</span>
      <Progress
        value={Math.round(view.bar * 100)}
        label="Describing progress"
        className="w-16"
      />
      {view.button ? (
        <button
          type="button"
          aria-label={label}
          title={label}
          className="hover:bg-accent hover:text-foreground rounded-sm p-0.5"
          onClick={() => void togglePause(progress)}
        >
          <Icon size={12} weight="fill" />
        </button>
      ) : null}
    </span>
  )
}
