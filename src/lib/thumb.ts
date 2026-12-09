import { convertFileSrc } from "@tauri-apps/api/core"

export type ThumbSize = 256 | 512 | 1024

/**
 * The URL of a stored thumbnail, served by the Rust `thumb` scheme handler.
 * Tauri decides the form per platform: `thumb://localhost/…` on macOS and
 * Linux, `http://thumb.localhost/…` on Windows, where WebView2 refuses
 * custom schemes. A hand-built `thumb://` URL never loads there.
 */
export function thumbUrl(hash: string, size: ThumbSize): string {
  return convertFileSrc(`${hash}/${size}.jpg`, "thumb")
}
