import { invoke } from "@tauri-apps/api/core"

export type DocumentKind = "shard" | "oblique" | "fault" | "campaign"

/** One of the apps' documents, listed where it is (`documents.rs`). */
export type Document = {
  id: string
  path: string
  kind: DocumentKind
  name: string
  size: number
  modified: string
  /** When Strata first listed it. */
  seen: string
  missing_since: string | null
  /** Why a listed file can no longer be read. */
  problem: string | null
}

/** Emitted when a scan or a removal changed the list. */
export const DOCUMENTS_CHANGED = "documents://changed"

export const listDocuments = () => invoke<Document[]>("documents_list")
export const scanDocuments = () => invoke<void>("documents_scan")
export const removeDocuments = (ids: string[]) =>
  invoke<void>("documents_remove", { ids })
export const openDocument = (id: string) =>
  invoke<void>("document_open", { id })
export const revealDocument = (id: string) =>
  invoke<void>("document_reveal", { id })
