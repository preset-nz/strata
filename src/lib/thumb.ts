import { convertFileSrc } from "@tauri-apps/api/core"
import { useSyncExternalStore } from "react"

export type ThumbSize = 256 | 512 | 1024

/**
 * The URL of a stored thumbnail, served by the Rust `thumb` scheme handler.
 * Tauri decides the form per platform: `thumb://localhost/…` on macOS and
 * Linux, `http://thumb.localhost/…` on Windows, where WebView2 refuses
 * custom schemes. A hand-built `thumb://` URL never loads there.
 */
export function thumbUrl(
  hash: string,
  size: ThumbSize,
  revision: number
): string {
  return `${convertFileSrc(`${hash}/${size}.jpg`, "thumb")}?r=${revision}`
}

// A thumbnail keeps its name when it is made again and the webview holds it
// for a day, so what shows one asks under a new URL afterwards. It starts at
// the launch time, or the next launch would ask under the old URL again and
// could get the old picture.
let revision = Date.now()
const listeners = new Set<() => void>()

export function thumbnailsRemade() {
  revision += 1
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function thumbRevision(): number {
  return revision
}

export function useThumbRevision(): number {
  return useSyncExternalStore(subscribe, thumbRevision)
}
