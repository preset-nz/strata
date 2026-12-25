import { notify } from "@preset.nz/ux-kit"
import { invoke } from "@tauri-apps/api/core"
import { writeText } from "@tauri-apps/plugin-clipboard-manager"

/** Strata's own copy, or the file the image was imported from. */
export type PathKind = "library" | "source"

export type ImagePaths = {
  library: string
  source: string | null
  source_missing: boolean
}

/** The clipboard text, one path per line, and what there is to say about it. */
export function pathsToCopy(rows: ImagePaths[], kind: PathKind) {
  const paths = rows.flatMap((r) => (r[kind] ? [r[kind]] : []))
  const unrecorded = rows.length - paths.length
  const missing =
    kind === "source" ? rows.filter((r) => r.source_missing).length : 0
  const name = kind === "source" ? "source path" : "path"
  const notes: string[] = []
  if (unrecorded > 0 && paths.length > 0) {
    notes.push(`${unrecorded} of ${rows.length} have no source path recorded.`)
  }
  if (missing > 0) {
    notes.push(
      paths.length === 1
        ? "The source file is no longer there."
        : `${missing} of ${paths.length} source files are no longer there.`
    )
  }
  return {
    text: paths.join("\n"),
    message:
      paths.length === 0
        ? `No ${name} is recorded`
        : paths.length === 1
          ? `Copied the ${name}`
          : `Copied ${paths.length} ${name}s`,
    description: notes.join(" ") || undefined,
  }
}

/** Put the images' paths on the clipboard, and say what happened. */
export async function copyPaths(ids: string[], kind: PathKind): Promise<void> {
  if (ids.length === 0) return
  try {
    const rows = await invoke<ImagePaths[]>("image_paths", { ids })
    const { text, message, description } = pathsToCopy(rows, kind)
    // Nothing to copy leaves the clipboard as it was.
    if (!text) {
      notify({ message, kind: "warning" })
      return
    }
    await writeText(text)
    notify({ message, description })
  } catch (error) {
    notify({
      message: "Couldn't copy to the clipboard",
      description: String(error),
      kind: "error",
    })
  }
}
