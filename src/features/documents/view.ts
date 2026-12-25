import type { SortDirection, SortKey } from "@/components/shell/sort-keys"
import type { Document, DocumentKind } from "./api"

export const APP_NAME: Record<DocumentKind, string> = {
  shard: "Shard",
  oblique: "Oblique",
  fault: "Fault",
  campaign: "Map & Territory",
}

/** The sorts that mean something for a document; "updated" is its save date. */
export const DOCUMENT_SORT_KEYS: SortKey[] = ["updated", "filename"]

export function folderOf(path: string): string {
  return path.slice(0, path.lastIndexOf("/"))
}

export function isUnder(path: string, folder: string): boolean {
  return path.startsWith(`${folder.replace(/\/+$/, "")}/`)
}

// macOS may hand back a name with its accents apart; a typed one has them on.
const folded = (text: string) => text.normalize("NFC").toLocaleLowerCase()

/** Every typed word is somewhere in the file name. */
export function searchDocuments(docs: Document[], query: string): Document[] {
  const words = folded(query).split(/\s+/).filter(Boolean)
  if (words.length === 0) return docs
  return docs.filter((d) => {
    const name = folded(d.name)
    return words.every((w) => name.includes(w))
  })
}

export function sortDocuments(
  docs: Document[],
  key: SortKey,
  direction: SortDirection
): Document[] {
  const by =
    key === "filename"
      ? (a: Document, b: Document) => a.name.localeCompare(b.name)
      : (a: Document, b: Document) =>
          Date.parse(a.modified) - Date.parse(b.modified)
  const sign = direction === "asc" ? 1 : -1
  return [...docs].sort((a, b) => sign * by(a, b))
}

/** What the library's filters leave of a project's documents, shown with its
 * pictures. Colour, orientation, label, import, collection and review are
 * things only a picture has, so any of them leaves none. */
export function projectDocuments(
  docs: Document[],
  folder: string | undefined,
  filters: { query: string; pictureFilters: number }
): Document[] {
  if (!folder || filters.pictureFilters > 0) return []
  return searchDocuments(
    docs.filter((d) => isUnder(d.path, folder)),
    filters.query
  )
}

/** The project whose folder holds the file, if any. */
export function projectNameOf(
  path: string,
  projects: { name: string; folder: string }[]
): string | null {
  return projects.find((p) => isUnder(path, p.folder))?.name ?? null
}

/** Which commands the selected documents allow. */
export function documentCommands(selected: Document[]) {
  const there = selected.filter((d) => d.missing_since === null)
  return {
    open: there.length > 0,
    reveal: selected.length === 1 && there.length === 1,
    copyPath: selected.length > 0,
    remove: selected.length > 0,
  }
}

/** Where an arrow key goes in a grid of `count` cards, or null to stay. */
export function arrowTarget(
  key: string,
  index: number,
  count: number,
  columns: number
): number | null {
  const step = {
    ArrowLeft: -1,
    ArrowRight: 1,
    ArrowUp: -columns,
    ArrowDown: columns,
  }[key]
  if (step === undefined) return null
  const next = index + step
  return next >= 0 && next < count ? next : null
}
