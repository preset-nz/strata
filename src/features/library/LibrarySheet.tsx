import { splashReady } from "@preset.nz/app-kit"
import { CardGrid } from "@preset.nz/ux-kit"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import { useCallback, useEffect, useRef, useState } from "react"
import {
  CardContextMenu,
  type GroupMenu,
} from "@/components/image-card/CardContextMenu"
import type { SortKey } from "@/components/shell/sort-keys"
import { SnackbarViewport } from "@/components/ui/snackbar"
import { MarkedImageCard } from "@/features/curation/MarkedImageCard"
import { putRows } from "@/features/curation/marks"
import type { Document } from "@/features/documents/api"
import { useDocumentCards } from "@/features/documents/DocumentCards"
import type { Documents } from "@/features/documents/use-documents"
import { nextAfter } from "@/features/duplicates/rules"
import { Quickview } from "@/features/quickview/Quickview"
import type { Orientation } from "@/lib/orientation"
import type { Vga16Bucket } from "@/lib/vga16"
import { useQuickview } from "@/stores/quickview"
import { selectedImageIds, useSelection } from "@/stores/selection"
import type { ImportedRow } from "../contact-sheet/api"
import { copyPaths } from "../paths/copy-paths"
import { listImages, type SortDirection } from "./api"
import { useMoveToTrash } from "./use-move-to-trash"

type Cell = {
  key: string
  hash: string
  filename: string
  status: string
  row: ImportedRow
}

const PAGE_SIZE = 100
const NO_DOCUMENTS: Document[] = []

function toCell(row: ImportedRow): Cell {
  return {
    key: row.id,
    hash: row.content_hash,
    filename: row.title,
    status: row.thumbnails_status,
    row,
  }
}

/** What an empty grid says. Under a search or a filter it means nothing
 * matched, not an empty library: a meaning search the reranker empties
 * lands here. */
export function emptyLabelFor(f: {
  query?: string
  buckets: unknown[]
  orientations: unknown[]
  labels?: string[]
  batchId?: string | null
  collectionId?: string | null
  projectKey?: string | null
  inReview?: boolean
}): string {
  const narrowed =
    (f.query?.trim() ?? "") !== "" ||
    f.buckets.length > 0 ||
    f.orientations.length > 0 ||
    (f.labels?.length ?? 0) > 0 ||
    f.batchId != null ||
    f.collectionId != null ||
    f.projectKey != null ||
    f.inReview === true
  return narrowed
    ? "No images match."
    : "Nothing imported yet — drop a folder or click Add."
}

type Props = {
  sort: SortKey
  direction: SortDirection
  buckets: Vga16Bucket[]
  orientations: Orientation[]
  batchId?: string | null
  /** "favourite" and colour labels, any of. */
  labels?: string[]
  /** Show only this collection's images. */
  collectionId?: string | null
  query?: string
  /** Typing has paused: whole words and meaning. False while the user types. */
  settled?: boolean
  /** Change it to reload: membership changed, or Undo / Redo ran. */
  reloadToken?: number
  /** The context menu's Add to … submenus, given the images it acts on. */
  groupMenus?: (imageIds: string[]) => GroupMenu[]
  /** The open project's documents, ahead of its pictures in the grid. */
  documents?: Document[]
  documentCommands: Documents
  /** Show only this project's images. */
  projectKey?: string | null
  /** Show only the pixel duplicates waiting for a decision. */
  inReview?: boolean
  cellSize?: number
  onLibraryChanged?: () => void
}

export function LibrarySheet({
  sort,
  direction,
  buckets,
  orientations,
  batchId,
  labels,
  collectionId,
  query,
  settled,
  reloadToken,
  groupMenus,
  projectKey,
  inReview,
  cellSize,
  onLibraryChanged,
  documents = NO_DOCUMENTS,
  documentCommands,
}: Props) {
  const documentCells = useDocumentCards(documents, documentCommands)
  const [items, setItems] = useState<Cell[]>([])
  const [hasMore, setHasMore] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const loadingRef = useRef(false)
  const offsetRef = useRef(0)
  // Counts queries. An answer for an older query than the current one is
  // dropped, so a slow search can't land over the one typed after it.
  const queryGenRef = useRef(0)
  const queryRef = useRef({
    sort,
    direction,
    buckets,
    orientations,
    batchId,
    labels,
    collectionId,
    projectKey,
    query,
    settled,
    inReview,
  })
  // The grid's ids as they stand, for the listeners below.
  const gridRef = useRef<string[]>([])
  gridRef.current = items.map((c) => c.key)
  const pendingUndoRef = useRef<Map<string, { cell: Cell; idx: number }>>(
    new Map()
  )
  const { selection, selectImage, toggleImage, selectImages } = useSelection()
  const selectedIds = selectedImageIds(selection)
  const moveToTrash = useMoveToTrash()
  const quickviewId = useQuickview((s) => s.openId)
  const quickviewIndex =
    quickviewId === null ? -1 : items.findIndex((c) => c.key === quickviewId)
  const closeQuickview = useQuickview((s) => s.close)
  const openQuickview = useQuickview((s) => s.open)
  // An image that is no longer in the grid (trashed, filtered out) leaves
  // nothing to show; so does leaving the library.
  useEffect(() => {
    if (quickviewId !== null && quickviewIndex < 0) closeQuickview()
  }, [quickviewId, quickviewIndex, closeQuickview])
  useEffect(() => closeQuickview, [closeQuickview])

  const loadNext = useCallback(async () => {
    if (loadingRef.current || !hasMore) return
    loadingRef.current = true
    const gen = queryGenRef.current
    try {
      const opts = queryRef.current
      const rows = await listImages(offsetRef.current, PAGE_SIZE, opts)
      if (gen !== queryGenRef.current) return
      putRows(rows)
      offsetRef.current += rows.length
      setItems((prev) => prev.concat(rows.map(toCell)))
      if (rows.length < PAGE_SIZE) setHasMore(false)
      setError(null)
    } catch (e) {
      if (gen === queryGenRef.current) setError(String(e))
    } finally {
      if (gen === queryGenRef.current) loadingRef.current = false
    }
  }, [hasMore])

  // The current images stay on screen until the new query's first page
  // arrives and replaces them in one go, so the grid doesn't blank between
  // searches. Paging is held meanwhile (`loadingRef`), since the offset now
  // belongs to the new query.
  const reset = useCallback(async () => {
    const gen = ++queryGenRef.current
    offsetRef.current = 0
    loadingRef.current = true
    pendingUndoRef.current.clear()
    try {
      const opts = queryRef.current
      const rows = await listImages(0, PAGE_SIZE, opts)
      if (gen !== queryGenRef.current) return
      putRows(rows)
      offsetRef.current = rows.length
      setItems(rows.map(toCell))
      setHasMore(rows.length >= PAGE_SIZE)
      setError(null)
    } catch (e) {
      if (gen === queryGenRef.current) setError(String(e))
    } finally {
      if (gen === queryGenRef.current) loadingRef.current = false
      // The grid has its first rows, or is empty, or failed: nothing more is coming.
      splashReady()
    }
  }, [])

  // biome-ignore lint/correctness/useExhaustiveDependencies: reloadToken re-runs the query when membership changes under the same filter
  useEffect(() => {
    queryRef.current = {
      sort,
      direction,
      buckets,
      orientations,
      batchId,
      labels,
      collectionId,
      projectKey,
      query,
      settled,
      inReview,
    }
    // `reset` must zero `offsetRef` and hold `loadingRef` in the same commit
    // that kicks off the fetch: deferring that past an await lets a
    // scroll-driven `loadNext` page against the old offset and concat
    // stale-order rows onto the new query.
    void reset()
  }, [
    reset,
    sort,
    direction,
    buckets,
    orientations,
    batchId,
    labels,
    collectionId,
    projectKey,
    query,
    settled,
    inReview,
    reloadToken,
  ])

  useEffect(() => {
    let off: UnlistenFn | undefined
    ;(async () => {
      off = await listen("ingest://batch-done", () => {
        void reset()
        onLibraryChanged?.()
      })
    })()
    return () => off?.()
  }, [reset, onLibraryChanged])

  // In To review, a decided image hands its selection to the next one. An id
  // that wasn't in the grid may be the older image the others are compared
  // with, which changes who waits: ask again.
  const decided = useCallback(
    (ids: Set<string>) => {
      if (!queryRef.current.inReview) return
      const sel = useSelection.getState().selection
      if (sel.kind === "image") {
        const next = nextAfter(gridRef.current, [...ids], sel.id)
        if (next) useSelection.getState().selectImage(next)
      }
      if ([...ids].some((id) => !gridRef.current.includes(id))) void reset()
    },
    [reset]
  )

  useEffect(() => {
    const offs: UnlistenFn[] = []
    let cancelled = false
    ;(async () => {
      offs.push(
        await listen<string[]>("library://images-kept", (e) => {
          if (!queryRef.current.inReview) return
          const ids = new Set(e.payload)
          decided(ids)
          setItems((prev) => {
            const next = prev.filter((c) => !ids.has(c.key))
            offsetRef.current = Math.max(
              0,
              offsetRef.current - (prev.length - next.length)
            )
            return next
          })
        })
      )
      offs.push(
        await listen<string[]>("library://images-trashed", (e) => {
          const ids = new Set(e.payload)
          if (ids.size === 0) return
          decided(ids)
          setItems((prev) => {
            const next: Cell[] = []
            prev.forEach((cell, idx) => {
              if (ids.has(cell.key)) {
                pendingUndoRef.current.set(cell.key, { cell, idx })
              } else {
                next.push(cell)
              }
            })
            offsetRef.current = Math.max(
              0,
              offsetRef.current - (prev.length - next.length)
            )
            return next
          })
          const sel = useSelection.getState().selection
          const kept = selectedImageIds(sel).filter((id) => !ids.has(id))
          if (kept.length !== selectedImageIds(sel).length) {
            useSelection.getState().selectImages(kept)
          }
          onLibraryChanged?.()
        })
      )
      offs.push(
        await listen<string[]>("library://images-restored", (e) => {
          const ids = e.payload
          if (ids.length === 0) return
          // Who waits is worked out again, so ask rather than put back. So
          // is an image trashed before the grid was last reloaded, as when
          // the last decision has just closed To review.
          const known = (id: string) =>
            pendingUndoRef.current.has(id) || gridRef.current.includes(id)
          if (queryRef.current.inReview || !ids.every(known)) {
            void reset()
            onLibraryChanged?.()
            return
          }
          setItems((prev) => {
            const next = [...prev]
            const captured = ids
              .map((id) => pendingUndoRef.current.get(id))
              .filter((x): x is { cell: Cell; idx: number } => x !== undefined)
              .sort((a, b) => a.idx - b.idx)
            let added = 0
            captured.forEach(({ cell, idx }) => {
              if (next.some((c) => c.key === cell.key)) return
              next.splice(Math.min(idx, next.length), 0, cell)
              pendingUndoRef.current.delete(cell.key)
              added += 1
            })
            offsetRef.current += added
            return next
          })
          onLibraryChanged?.()
        })
      )
      if (cancelled) for (const o of offs) o()
    })()
    return () => {
      cancelled = true
      for (const o of offs) o()
    }
  }, [onLibraryChanged, decided, reset])

  // Plain click selects one, Cmd+click toggles, Shift+click takes the range
  // from the anchor in grid order.
  const clickCard = (e: React.MouseEvent, idx: number, id: string) => {
    const anchor = useSelection.getState().anchor
    const from = anchor ? items.findIndex((c) => c.key === anchor) : -1
    if (e.shiftKey && from >= 0) {
      const [lo, hi] = from < idx ? [from, idx] : [idx, from]
      selectImages(items.slice(lo, hi + 1).map((c) => c.key))
    } else if (e.metaKey || e.ctrlKey) {
      toggleImage(id)
    } else {
      selectImage(id)
    }
  }

  // Right-click and the menu act on the selection when the card is part of it,
  // otherwise on that card alone.
  const emptyLabel = emptyLabelFor({
    query,
    buckets,
    orientations,
    labels,
    batchId,
    collectionId,
    projectKey,
    inReview,
  })

  const targetsFor = (id: string) =>
    selectedIds.includes(id) ? selectedIds : [id]

  return (
    <section className="relative flex min-h-0 flex-1 flex-col gap-2">
      {error && (
        <p className="text-destructive text-xs">
          Error: <span className="select-text">{error}</span>
        </p>
      )}
      <CardGrid
        items={[...documentCells, ...items]}
        cellSize={cellSize}
        emptyLabel={emptyLabel}
        onEndReached={loadNext}
        renderCell={(it, at) => {
          if ("node" in it) return it.node()
          // Its place among the pictures.
          const idx = at - documentCells.length
          return (
            <CardContextMenu
              mode="library"
              onOpen={() => {
                if (!selectedIds.includes(it.row.id)) selectImage(it.row.id)
              }}
              onMoveToTrash={() => void moveToTrash(targetsFor(it.row.id))}
              onCopyPath={() =>
                void copyPaths(targetsFor(it.row.id), "library")
              }
              onCopySourcePath={() =>
                void copyPaths(targetsFor(it.row.id), "source")
              }
              groups={groupMenus?.(targetsFor(it.row.id))}
            >
              <MarkedImageCard
                id={it.row.id}
                onMarked={onLibraryChanged}
                draggable
                hash={it.hash}
                filename={it.filename}
                status={it.status}
                selected={selectedIds.includes(it.key)}
                onSelect={(e) => clickCard(e, idx, it.row.id)}
              />
            </CardContextMenu>
          )
        }}
      />
      {quickviewIndex >= 0 && (
        <Quickview
          items={items}
          index={quickviewIndex}
          onClose={closeQuickview}
          onIndexChange={(i) => openQuickview(items[i].key)}
        />
      )}
      <SnackbarViewport />
    </section>
  )
}
