import {
  type Binding,
  useCommands,
  useTextFocus,
} from "@preset.nz/app-kit/core"
import {
  usePersistedState,
  usePreference,
  usePreferences,
  usePreferencesBootstrap,
} from "@preset.nz/preferences"
import {
  CARD_SIZE,
  LibraryStatusBar,
  type PanelState,
  SidePanel,
  usePanelState,
} from "@preset.nz/ux-kit"
import { useQueryClient } from "@tanstack/react-query"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import { open } from "@tauri-apps/plugin-dialog"
import { useCallback, useEffect, useMemo, useRef, useState } from "react"
import type { GroupMenu } from "./components/image-card/CardContextMenu"
import {
  COLOUR_LABELS,
  type ColourLabel,
} from "./components/image-card/colour-label"
import { AppHeader } from "./components/shell/AppHeader"
import { LeftRail } from "./components/shell/LeftRail"
import {
  DEFAULT_DIRECTION,
  LIBRARY_SORT_KEYS,
  type SortDirection,
  type SortKey,
  TRASH_SORT_KEYS,
} from "./components/shell/sort-keys"
import { ThemeSync } from "./components/theme-sync"
import { SnackbarProvider } from "./components/ui/snackbar"
import { CollectionList } from "./features/collections/CollectionList"
import { useCollections } from "./features/collections/use-collections"
import { ContactSheet } from "./features/contact-sheet/ContactSheet"
import {
  HISTORY_CHANGED,
  listLabelCounts,
  setColourLabel,
  setFavourite,
  useMarks,
} from "./features/curation/marks"
import { DescribeCell } from "./features/describe/DescribeCell"
import { useDescribeFlow } from "./features/describe/DescribeDialogs"
import { canPause } from "./features/describe/format"
import {
  togglePause,
  useDescribe,
  useDescribeFeed,
} from "./features/describe/use-describe"
import { DocumentsSheet } from "./features/documents/DocumentsSheet"
import { useDocuments } from "./features/documents/use-documents"
import {
  DOCUMENT_SORT_KEYS,
  documentCommands,
  projectDocuments,
  projectNameOf,
  searchDocuments,
  sortDocuments,
} from "./features/documents/view"
import { duplicateCount } from "./features/duplicates/api"
import { reviewRow } from "./features/duplicates/rules"
import {
  type PrescanSummary,
  prescan,
  startIngest,
} from "./features/ingest/api"
import { DropZone } from "./features/ingest/DropZone"
import { ImportConfirmation } from "./features/ingest/ImportConfirmation"
import { JobProgress } from "./features/ingest/JobProgress"
import {
  type BatchSummary,
  libraryCount,
  listBatches,
  listBucketCounts,
  listOrientationCounts,
} from "./features/library/api"
import { LibrarySheet } from "./features/library/LibrarySheet"
import { createSearchTiming } from "./features/library/search-timing"
import { useMoveToTrash } from "./features/library/use-move-to-trash"
import { copyPaths } from "./features/paths/copy-paths"
import { NewProjectDialog } from "./features/projects/NewProjectDialog"
import { ProjectList } from "./features/projects/ProjectList"
import { useProjects } from "./features/projects/use-projects"
import { useHideEmpty } from "./features/properties/hide-empty"
import { PropertiesPane } from "./features/properties/PropertiesPane"
import {
  paletteMarkers,
  usePaletteMarkers,
} from "./features/quickview/palette-markers"
import { makeQuery, type SavedQuery } from "./features/saved-searches/query"
import { SavedSearchList } from "./features/saved-searches/SavedSearchList"
import { useSavedSearches } from "./features/saved-searches/use-saved-searches"
import { TrashSheet } from "./features/trash/TrashSheet"
import { isTypingTarget } from "./lib/keyboard"
import { ORIENTATIONS, type Orientation } from "./lib/orientation"
import { isOverlayOpen } from "./lib/overlay"
import { thumbnailsRemade } from "./lib/thumb"
import { VGA16_BUCKETS, type Vga16Bucket } from "./lib/vga16"
import {
  quickLookTarget,
  toggleQuickLook,
  useQuickview,
} from "./stores/quickview"
import { useSearchRequest } from "./stores/search-request"
import {
  selectedDocumentIds,
  selectedImageIds,
  useSelection,
} from "./stores/selection"

type View =
  | { kind: "idle" }
  | { kind: "scanning"; path: string }
  | { kind: "scanned"; scan: PrescanSummary }
  | { kind: "running"; batchId: string; total: number }
  | { kind: "error"; message: string }

type LabelSelector = "favourite" | ColourLabel

const EMPTY_BUCKET_COUNTS: Record<Vga16Bucket, number> = Object.fromEntries(
  VGA16_BUCKETS.map((b) => [b, 0])
) as Record<Vga16Bucket, number>

const EMPTY_ORIENTATION_COUNTS: Record<Orientation, number> =
  Object.fromEntries(ORIENTATIONS.map((o) => [o, 0])) as Record<
    Orientation,
    number
  >

const EMPTY_LABEL_COUNTS: Record<LabelSelector, number> = {
  favourite: 0,
  ...(Object.fromEntries(COLOUR_LABELS.map((c) => [c, 0])) as Record<
    ColourLabel,
    number
  >),
}

type Panel = "library" | "documents" | "trash"

type LibraryCounts = {
  total: number
  buckets: Record<Vga16Bucket, number>
  orientations: Record<Orientation, number>
  batches: BatchSummary[]
  trashed: number
  labels: Record<LabelSelector, number>
  waiting: number
}

// Pure fetch — no state. Keeping it outside the component lets the mount
// effect apply the result in a promise callback instead of calling a
// setState-bearing function synchronously.
async function fetchLibraryCounts(): Promise<LibraryCounts> {
  const [total, counts, orientationRows, batches, trashed, labelRows, waiting] =
    await Promise.all([
      libraryCount(),
      listBucketCounts(),
      listOrientationCounts(),
      listBatches(),
      libraryCount({ onlyDeleted: true }),
      listLabelCounts(),
      duplicateCount(),
    ])
  const buckets = { ...EMPTY_BUCKET_COUNTS }
  for (const { bucket, count } of counts) buckets[bucket] = count
  const orientations = { ...EMPTY_ORIENTATION_COUNTS }
  for (const { orientation, count } of orientationRows) {
    orientations[orientation] = count
  }
  const labels = { ...EMPTY_LABEL_COUNTS }
  for (const { label, count } of labelRows) {
    if (label in labels) labels[label as LabelSelector] = count
  }
  return { total, buckets, orientations, batches, trashed, labels, waiting }
}

// Left rail needs ~200px to render its longest section heading without
// ellipsis; the properties pane needs room for a label/value row.
const LEFT_PANEL = { default: 220, min: 180, max: 420 }
const RIGHT_PANEL = { default: 320, min: 240, max: 520 }
// The kit's SidePanel is the sidebar colour; Strata's panels sit on the card tone.
const PANEL_LOOK = "border-border bg-card/40"

// Whether a sort was remembered from a previous session, read before the
// persisted hook writes one. Only a fresh install takes the preference.
function hadStoredSort(): boolean {
  try {
    return localStorage.getItem("strata.library.sort") !== null
  } catch {
    return true
  }
}

function AppShell() {
  usePreferencesBootstrap()
  const queryClient = useQueryClient()
  const { selection, selectBatch, clear } = useSelection()
  const [view, setView] = useState<View>({ kind: "idle" })
  const [panel, setPanel] = useState<Panel>("library")
  const [sortState, setSortState] = usePersistedState<{
    key: SortKey
    direction: SortDirection
  }>("strata.library.sort", { key: "imported", direction: "desc" })
  const [freshSort] = useState(() => !hadStoredSort())
  const defaultSort = usePreference<string>("library.default_sort", "imported")
  const prefsLoaded = usePreferences() !== null
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs once, when preferences first arrive
  useEffect(() => {
    if (!freshSort || !prefsLoaded) return
    const key = defaultSort as SortKey
    if (!(key in DEFAULT_DIRECTION)) return
    setSortState((prev) =>
      prev.key === key ? prev : { key, direction: DEFAULT_DIRECTION[key] }
    )
    // Runs once, when preferences first arrive on a fresh install.
  }, [prefsLoaded])

  const [trashDirection, setTrashDirection] = usePersistedState<SortDirection>(
    "strata.trash.sortDirection",
    "desc"
  )
  const [documentSort, setDocumentSort] = usePersistedState<{
    key: SortKey
    direction: SortDirection
  }>("strata.documents.sort", { key: "updated", direction: "desc" })
  const onSortChange = useCallback(
    (key: SortKey) => {
      if (panel === "trash") return
      const set = panel === "documents" ? setDocumentSort : setSortState
      set({ key, direction: DEFAULT_DIRECTION[key] })
    },
    [panel, setSortState, setDocumentSort]
  )
  const onDirectionToggle = useCallback(() => {
    if (panel === "documents") {
      setDocumentSort((prev) => ({
        ...prev,
        direction: prev.direction === "asc" ? "desc" : "asc",
      }))
    } else if (panel === "trash") {
      setTrashDirection((prev) => (prev === "asc" ? "desc" : "asc"))
    } else {
      setSortState((prev) => ({
        ...prev,
        direction: prev.direction === "asc" ? "desc" : "asc",
      }))
    }
  }, [panel, setSortState, setTrashDirection, setDocumentSort])
  const leftPanel = usePanelState(
    usePersistedState<PanelState>("strata.shell.panel.left", {
      width: LEFT_PANEL.default,
      collapsed: false,
    }),
    LEFT_PANEL
  )
  const rightPanel = usePanelState(
    usePersistedState<PanelState>("strata.shell.panel.right", {
      width: RIGHT_PANEL.default,
      collapsed: false,
    }),
    RIGHT_PANEL
  )

  const [hideEmpty, toggleHideEmpty] = useHideEmpty()

  const toggleLeft = leftPanel.toggle
  const toggleRight = rightPanel.toggle

  const [cardSize, setCardSize] = useState<number>(CARD_SIZE.default)
  const [runningBatchId, setRunningBatchId] = useState<string | null>(null)
  const [selectedBuckets, setSelectedBuckets] = useState<Set<Vga16Bucket>>(
    () => new Set()
  )
  const [labelCounts, setLabelCounts] = useState(EMPTY_LABEL_COUNTS)
  const [selectedLabels, setSelectedLabels] = useState<Set<LabelSelector>>(
    () => new Set()
  )
  const [bucketCounts, setBucketCounts] =
    useState<Record<Vga16Bucket, number>>(EMPTY_BUCKET_COUNTS)
  const [selectedOrientations, setSelectedOrientations] = useState<
    Set<Orientation>
  >(() => new Set())
  const [orientationCounts, setOrientationCounts] = useState<
    Record<Orientation, number>
  >(EMPTY_ORIENTATION_COUNTS)
  const [totalCount, setTotalCount] = useState(0)
  const [queriedCount, setQueriedCount] = useState<number | null>(null)
  // What is typed, and what the library is queried with: the second trails
  // the first so each keystroke doesn't refetch.
  const [searchText, setSearchText] = useState("")
  const [searchQuery, setSearchQuery] = useState("")
  // Whether typing has paused (or Enter was pressed): the last word then
  // matches whole and the meaning tier joins (features/library/search-timing.ts).
  const [searchSettled, setSearchSettled] = useState(false)
  const searchRef = useRef<HTMLInputElement | null>(null)
  const [batches, setBatches] = useState<BatchSummary[]>([])
  const [selectedBatchId, setSelectedBatchId] = useState<string | null>(null)
  const [selectedCollectionId, setSelectedCollectionId] = useState<
    string | null
  >(null)
  const [selectedProjectKey, setSelectedProjectKey] = useState<string | null>(
    null
  )
  // Bumped when membership changed under the library's feet (added to or
  // removed from the collection it shows).
  const [reloadToken, setReloadToken] = useState(0)
  const [trashCount, setTrashCount] = useState(0)
  const [waitingCount, setWaitingCount] = useState(0)
  // The grid shows only the pixel duplicates waiting for a decision.
  const [reviewing, setReviewing] = useState(false)
  const reviewingRef = useRef(reviewing)
  reviewingRef.current = reviewing
  const moveToTrash = useMoveToTrash()
  const onTrashDrop = useCallback(
    (ids: string[]) => {
      void moveToTrash(ids)
    },
    [moveToTrash]
  )

  // Rail navigation is the universal escape hatch from any in-progress
  // ingest view. The backend job continues regardless — leaving the view
  // doesn't cancel the import.
  const leaveIngestView = useCallback(() => {
    setView((v) => (v.kind === "idle" ? v : { kind: "idle" }))
  }, [])

  const handleSelectBatch = useCallback(
    (id: string | null) => {
      leaveIngestView()
      setSelectedBatchId(id)
      setPanel("library")
      if (id === null) {
        if (selection.kind === "batch") clear()
        return
      }
      selectBatch(id)
    },
    [leaveIngestView, selection.kind, selectBatch, clear]
  )

  const onSelectTrash = useCallback(() => {
    leaveIngestView()
    setPanel("trash")
    setReviewing(false)
    setSelectedBatchId(null)
    if (selection.kind !== "none") clear()
  }, [leaveIngestView, selection.kind, clear])

  const onSelectLibrary = useCallback(() => {
    leaveIngestView()
    setPanel("library")
    setReviewing(false)
    setSelectedBatchId(null)
    if (selection.kind === "batch") clear()
  }, [leaveIngestView, selection.kind, clear])

  const onSelectDocuments = useCallback(() => {
    leaveIngestView()
    setPanel("documents")
    setReviewing(false)
    setSelectedBatchId(null)
    if (selection.kind !== "documents") clear()
  }, [leaveIngestView, selection.kind, clear])

  const bucketsForQuery = useMemo(
    () => Array.from(selectedBuckets),
    [selectedBuckets]
  )
  const orientationsForQuery = useMemo(
    () => Array.from(selectedOrientations),
    [selectedOrientations]
  )
  const labelsForQuery = useMemo(
    () => Array.from(selectedLabels),
    [selectedLabels]
  )

  const applyCounts = useCallback((c: LibraryCounts) => {
    setTotalCount(c.total)
    setBucketCounts(c.buckets)
    setOrientationCounts(c.orientations)
    setBatches(c.batches)
    setTrashCount(c.trashed)
    setLabelCounts(c.labels)
    setWaitingCount(c.waiting)
    // The last one decided: nothing left to show, so back to the library.
    setReviewing((prev) => reviewRow(c.waiting, prev).open)
    // list_batches hides batches that no longer have any live images, so a
    // batch can vanish from the rail while it is still the active filter —
    // trash its last image and the row backing the filter is gone. Drop the
    // selection with it, or the catalog shows an empty grid and a filter badge
    // with nothing in the rail to explain or clear them.
    setSelectedBatchId((prev) =>
      prev && c.batches.some((b) => b.id === prev) ? prev : null
    )
  }, [])

  // Imperative refresh, for event listeners and child callbacks.
  const refreshCounts = useCallback(async () => {
    // What a waiting image is compared with moves with the same changes.
    void queryClient.invalidateQueries({ queryKey: ["duplicate-review"] })
    try {
      applyCounts(await fetchLibraryCounts())
    } catch (e) {
      console.error("refreshCounts failed:", e)
    }
  }, [applyCounts, queryClient])

  useEffect(() => {
    let cancelled = false
    fetchLibraryCounts()
      .then((c) => {
        if (!cancelled) applyCounts(c)
      })
      .catch((e) => console.error("initial counts failed:", e))
    return () => {
      cancelled = true
    }
  }, [applyCounts])

  useEffect(() => {
    const offs: UnlistenFn[] = []
    let cancelled = false
    ;(async () => {
      offs.push(
        // Undo and Redo change the catalog behind every view: counts, the
        // grid (through reloadToken) and the filtered count.
        await listen(HISTORY_CHANGED, () => {
          void refreshCounts()
          setReloadToken((t) => t + 1)
          // An undone edit in Properties changes rows behind the pane too.
          void queryClient.invalidateQueries({ queryKey: ["image-details"] })
          void queryClient.invalidateQueries({ queryKey: ["describe-summary"] })
        })
      )
      offs.push(
        await listen("ingest://batch-done", () => {
          setRunningBatchId(null)
          void refreshCounts()
        })
      )
      offs.push(
        await listen("palette://backfill-done", () => {
          void refreshCounts()
        })
      )
      offs.push(
        await listen("thumbnails://remade", () => {
          thumbnailsRemade()
          void refreshCounts()
          void queryClient.invalidateQueries({ queryKey: ["image-details"] })
        })
      )
      offs.push(
        await listen("orientation://backfill-done", () => {
          void refreshCounts()
        })
      )
      offs.push(
        await listen("library://images-kept", () => {
          void refreshCounts()
        })
      )
      offs.push(
        await listen("pixels://backfill-done", () => {
          void refreshCounts()
          if (reviewingRef.current) setReloadToken((t) => t + 1)
        })
      )
      offs.push(
        await listen("library://images-trashed", () => {
          void refreshCounts()
        })
      )
      offs.push(
        await listen("library://images-restored", () => {
          void refreshCounts()
        })
      )
      offs.push(
        await listen("library://images-purged", () => {
          void refreshCounts()
        })
      )
      if (cancelled) for (const o of offs) o()
    })()
    return () => {
      cancelled = true
      for (const o of offs) o()
    }
  }, [refreshCounts, queryClient])

  const searchTiming = useMemo(
    () =>
      createSearchTiming((r) => {
        setSearchQuery(r.query)
        setSearchSettled(r.settled)
      }),
    []
  )
  useEffect(() => {
    searchTiming.type(searchText)
    return searchTiming.cancel
  }, [searchText, searchTiming])
  // Enter settles the query now. The header's field takes no
  // handler for it, so listen on the input itself.
  useEffect(() => {
    const input = searchRef.current
    if (!input) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Enter" && !e.isComposing) searchTiming.enter()
    }
    input.addEventListener("keydown", onKey)
    return () => input.removeEventListener("keydown", onKey)
  }, [searchTiming])

  // A tag clicked in Properties: put its words in the field and run the search.
  const searchNonce = useSearchRequest((s) => s.nonce)
  useEffect(() => {
    if (searchNonce === 0) return
    const text = useSearchRequest.getState().text
    leaveIngestView()
    setPanel("library")
    setSearchText(text)
    searchTiming.jump(text)
    searchRef.current?.focus()
  }, [searchNonce, leaveIngestView, searchTiming])

  const currentQuery = useMemo(
    () =>
      makeQuery({
        text: searchQuery,
        buckets: bucketsForQuery,
        orientations: orientationsForQuery,
        labels: labelsForQuery,
        batchId: selectedBatchId,
        collectionId: selectedCollectionId,
        projectKey: selectedProjectKey,
        sort: sortState.key,
        direction: sortState.direction,
      }),
    [
      searchQuery,
      bucketsForQuery,
      orientationsForQuery,
      labelsForQuery,
      selectedBatchId,
      selectedCollectionId,
      selectedProjectKey,
      sortState,
    ]
  )
  const applyQuery = useCallback(
    (q: SavedQuery) => {
      leaveIngestView()
      setPanel("library")
      setSearchText(q.text)
      searchTiming.jump(q.text)
      setSelectedBuckets(new Set(q.buckets))
      setSelectedOrientations(new Set(q.orientations))
      setSelectedLabels(new Set(q.labels))
      setSelectedBatchId(q.batchId)
      setSelectedCollectionId(q.collectionId)
      setSelectedProjectKey(q.projectKey)
      // A saved search is over the whole library.
      setReviewing(false)
      setSortState({ key: q.sort, direction: q.direction })
    },
    [leaveIngestView, setSortState, searchTiming.jump]
  )

  // To review starts with every waiting image on screen, so the row's count and
  // the grid agree; search and filters narrow from there.
  const onSelectReview = useCallback(() => {
    leaveIngestView()
    setPanel("library")
    setReviewing(true)
    setSearchText("")
    searchTiming.jump("")
    setSelectedBuckets(new Set())
    setSelectedOrientations(new Set())
    setSelectedLabels(new Set())
    setSelectedBatchId(null)
    setSelectedCollectionId(null)
    setSelectedProjectKey(null)
    if (selection.kind === "batch") clear()
  }, [leaveIngestView, searchTiming.jump, selection.kind, clear])

  const collectionChanged = useCallback(() => {
    void refreshCounts()
    setReloadToken((t) => t + 1)
  }, [refreshCounts])
  const coll = useCollections(collectionChanged)
  // A deleted collection can't stay the filter.
  useEffect(() => {
    if (
      selectedCollectionId &&
      !coll.collections.some((c) => c.id === selectedCollectionId)
    ) {
      // follows the list
      setSelectedCollectionId(null)
    }
  }, [coll.collections, selectedCollectionId])
  const proj = useProjects(collectionChanged)
  // A project archived elsewhere stays selectable; one whose folder is gone can't stay the filter.
  useEffect(() => {
    if (
      selectedProjectKey &&
      proj.projects.length > 0 &&
      !proj.projects.some((p) => p.key === selectedProjectKey)
    ) {
      // follows the list
      setSelectedProjectKey(null)
    }
  }, [proj.projects, selectedProjectKey])
  const saved = useSavedSearches(
    currentQuery,
    applyQuery,
    proj.projects.find((p) => p.key === selectedProjectKey)?.name
  )
  const groupMenus = useCallback(
    (imageIds: string[]): GroupMenu[] => [
      {
        title: "Collection",
        items: coll.collections,
        onAdd: (id) => void coll.add(id, imageIds),
        onNew: () => coll.startNaming(imageIds),
        onRemove: selectedCollectionId
          ? () => void coll.removeImages(selectedCollectionId, imageIds)
          : undefined,
      },
      {
        title: "Project",
        items: proj.projects
          .filter((p) => !p.archived)
          .map((p) => ({ id: p.key, name: p.name })),
        onAdd: (key) => void proj.add(key, imageIds),
        onNew: proj.startCreating,
        onRemove: selectedProjectKey
          ? () => void proj.removeImages(selectedProjectKey, imageIds)
          : undefined,
      },
    ],
    [coll, proj, selectedCollectionId, selectedProjectKey]
  )

  // The documents on screen: all of them in their own view, and a project's
  // beside its pictures.
  const docs = useDocuments()
  const projectFolder = proj.projects.find(
    (p) => p.key === selectedProjectKey
  )?.folder
  const pictureFilters =
    selectedBuckets.size +
    selectedOrientations.size +
    selectedLabels.size +
    (selectedBatchId ? 1 : 0) +
    (selectedCollectionId ? 1 : 0) +
    (reviewing ? 1 : 0)
  const shownDocuments = useMemo(() => {
    if (panel === "documents") {
      return sortDocuments(
        searchDocuments(docs.documents, searchText),
        documentSort.key,
        documentSort.direction
      )
    }
    if (panel !== "library") return []
    return sortDocuments(
      projectDocuments(docs.documents, projectFolder, {
        query: searchQuery,
        pictureFilters,
      }),
      "updated",
      "desc"
    )
  }, [
    panel,
    docs.documents,
    searchText,
    searchQuery,
    documentSort,
    projectFolder,
    pictureFilters,
  ])
  const chosenDocuments = useMemo(() => {
    const ids = selectedDocumentIds(selection)
    return shownDocuments.filter((d) => ids.includes(d.id))
  }, [selection, shownDocuments])
  // A document that left the screen (removed, searched away) isn't selected.
  useEffect(() => {
    const ids = selectedDocumentIds(selection)
    if (ids.length > chosenDocuments.length) {
      useSelection.getState().selectDocuments(chosenDocuments.map((d) => d.id))
    }
  }, [selection, chosenDocuments])

  // The menu's commands, by the ids `src-tauri/src/menu.rs` declares. app-kit
  // owns Undo and Redo, keeps enabled and checked state in step with the
  // menu, and sends Cmd+Z to a focused text field.
  const markers = usePaletteMarkers()
  const { startNaming } = saved
  // Image menu: acts on every selected image. Off while typing, so the bare
  // F and 0-7 keys reach the text field instead.
  const textFocus = useTextFocus()
  const allSelectedIds = useMemo(() => selectedImageIds(selection), [selection])
  const selectedImages = useMemo(
    () => (panel === "library" ? allSelectedIds : []),
    [panel, allSelectedIds]
  )
  const allFavourite = useMarks(
    (s) =>
      selectedImages.length > 0 &&
      selectedImages.every((id) => s.marks[id]?.favourite)
  )
  const anyLabel = useMarks((s) =>
    selectedImages.some((id) => s.marks[id]?.label)
  )
  const canMark = selectedImages.length > 0 && !textFocus
  // View > Quick Look on bare Space: off while typing, so Space types.
  const quickviewOpen = useQuickview((s) => s.openId !== null)
  const anchor = useSelection((s) => s.anchor)
  const canQuickLook =
    panel === "library" &&
    !textFocus &&
    (quickviewOpen || quickLookTarget(selection, anchor) !== null)
  useDescribeFeed()
  const describeProgress = useDescribe((s) => s.progress)
  const describeFlow = useDescribeFlow(selectedImages)
  const runDescribe = describeFlow.run
  const bindings = useMemo<Record<string, Binding>>(
    () => ({
      "image.favourite": {
        enabled: canMark,
        pressed: allFavourite,
        run: () => {
          void setFavourite(selectedImages, !allFavourite).then(refreshCounts)
        },
      },
      "image.describe": {
        enabled: canMark,
        run: () => void runDescribe(),
      },
      // A check toggle, checked while paused: a native item can't retitle.
      "image.describe_pause": {
        enabled: canPause(describeProgress.state),
        pressed: describeProgress.state === "paused",
        run: () => void togglePause(describeProgress),
      },
      // Chorded, so it stays on while a text field has focus. Takes
      // documents too: it is the one command both have.
      "image.copy_path": {
        enabled: selectedImages.length > 0 || chosenDocuments.length > 0,
        run: () => {
          if (chosenDocuments.length > 0) docs.copyPaths(chosenDocuments)
          else void copyPaths(selectedImages, "library")
        },
      },
      "document.open": {
        enabled: documentCommands(chosenDocuments).open,
        run: () => docs.open(chosenDocuments),
      },
      "document.reveal": {
        enabled: documentCommands(chosenDocuments).reveal,
        run: () => docs.reveal(chosenDocuments[0]),
      },
      "document.remove": {
        enabled: documentCommands(chosenDocuments).remove,
        run: () => docs.remove(chosenDocuments),
      },
      "image.copy_source_path": {
        enabled: selectedImages.length > 0,
        run: () => void copyPaths(selectedImages, "source"),
      },
      "file.new_project": { run: proj.startCreating },
      "image.new_collection": {
        enabled: !textFocus,
        run: () => coll.startNaming(selectedImages),
      },
      "image.remove_from_collection": {
        enabled: canMark && selectedCollectionId !== null,
        run: () => {
          if (selectedCollectionId)
            void coll.removeImages(selectedCollectionId, selectedImages)
        },
      },
      "image.label.none": {
        enabled: canMark && anyLabel,
        run: () => {
          void setColourLabel(selectedImages, null).then(refreshCounts)
        },
      },
      ...Object.fromEntries(
        COLOUR_LABELS.map((c) => [
          `image.label.${c}`,
          {
            enabled: canMark,
            run: () => {
              void setColourLabel(selectedImages, c).then(refreshCounts)
            },
          },
        ])
      ),
      "edit.find": {
        run: () => {
          searchRef.current?.focus()
          searchRef.current?.select()
        },
      },
      // A saved search is over pictures.
      "edit.save_search": { enabled: panel !== "documents", run: startNaming },
      "view.quick_look": {
        enabled: canQuickLook,
        run: () => toggleQuickLook(selection, anchor),
      },
      "view.palette_markers": {
        pressed: markers.on,
        run: paletteMarkers.toggle,
      },
      "view.hide_empty_properties": {
        pressed: hideEmpty,
        run: toggleHideEmpty,
      },
    }),
    [
      startNaming,
      markers.on,
      hideEmpty,
      toggleHideEmpty,
      canMark,
      selectedImages,
      allFavourite,
      anyLabel,
      refreshCounts,
      textFocus,
      canQuickLook,
      selection,
      anchor,
      coll,
      selectedCollectionId,
      proj.startCreating,
      runDescribe,
      describeProgress,
      chosenDocuments,
      docs.open,
      docs.reveal,
      docs.remove,
      docs.copyPaths,
      panel,
    ]
  )
  useCommands(bindings)

  const hasActiveQuery =
    searchQuery !== "" ||
    bucketsForQuery.length > 0 ||
    orientationsForQuery.length > 0 ||
    labelsForQuery.length > 0 ||
    selectedBatchId !== null ||
    selectedCollectionId !== null ||
    selectedProjectKey !== null ||
    reviewing

  // biome-ignore lint/correctness/useExhaustiveDependencies: reloadToken re-runs the count when membership changes
  useEffect(() => {
    if (!hasActiveQuery) return
    let cancelled = false
    void libraryCount({
      buckets: bucketsForQuery,
      orientations: orientationsForQuery,
      labels: labelsForQuery,
      batchId: selectedBatchId,
      collectionId: selectedCollectionId,
      projectKey: selectedProjectKey,
      query: searchQuery,
      settled: searchSettled,
      inReview: reviewing,
    })
      .then((n) => {
        if (!cancelled) setQueriedCount(n)
      })
      .catch((e) => console.error("filtered count failed:", e))
    return () => {
      cancelled = true
    }
    // reloadToken: membership changed under the same filter, so the count did too.
  }, [
    hasActiveQuery,
    bucketsForQuery,
    orientationsForQuery,
    labelsForQuery,
    selectedBatchId,
    selectedCollectionId,
    selectedProjectKey,
    searchQuery,
    searchSettled,
    reviewing,
    waitingCount,
    reloadToken,
  ])

  // Derived rather than stored: gating on hasActiveQuery keeps a count left
  // over from a previous filter from showing once the filter is cleared.
  const filteredCount = hasActiveQuery ? queriedCount : null

  const handlePath = useCallback(async (path: string) => {
    setView({ kind: "scanning", path })
    try {
      const scan = await prescan(path)
      setView({ kind: "scanned", scan })
    } catch (e) {
      setView({ kind: "error", message: String(e) })
    }
  }, [])

  const handleConfirm = useCallback(
    async (scan: PrescanSummary, folders: string[]) => {
      try {
        const result = await startIngest(scan.root, folders)
        setRunningBatchId(result.batch_id)
        setView({
          kind: "running",
          batchId: result.batch_id,
          total: result.total,
        })
      } catch (e) {
        setView({ kind: "error", message: String(e) })
      }
    },
    []
  )

  const handleBack = useCallback(() => {
    setView({ kind: "idle" })
  }, [])

  // Space opens Quickview here rather than as the menu's accelerator. Through
  // the menu, the webview also took the key and scrolled the grid, sometimes
  // instead of opening, and a held Space repeated the toggle. Open Quickview
  // owns Space itself (the kit closes it), as a dialog owns its own keys.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== " " || e.metaKey || e.ctrlKey || e.altKey) return
      if (isOverlayOpen() || isTypingTarget(e.target)) return
      if (panel !== "library") return
      e.preventDefault()
      if (e.repeat) return
      toggleQuickLook(selection, anchor)
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [panel, selection, anchor])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setView((v) => (v.kind === "idle" ? v : { kind: "idle" }))
        return
      }
      if (e.key !== "[" && e.key !== "]") return
      // Quickview owns the screen while open, and a typed "[" belongs to the
      // field, not the shell.
      if (isOverlayOpen() || isTypingTarget(e.target)) return
      if (e.metaKey || e.ctrlKey || e.altKey) return
      e.preventDefault()
      if (e.key === "[") toggleLeft()
      else toggleRight()
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [toggleLeft, toggleRight])

  const handleAdd = useCallback(async () => {
    const picked = await open({ directory: true, multiple: false })
    if (typeof picked === "string") {
      void handlePath(picked)
    }
  }, [handlePath])

  const toggleBucket = useCallback(
    (b: Vga16Bucket) => {
      leaveIngestView()
      setPanel("library")
      setSelectedBuckets((prev) => {
        const next = new Set(prev)
        if (next.has(b)) next.delete(b)
        else next.add(b)
        return next
      })
    },
    [leaveIngestView]
  )

  const toggleOrientation = useCallback(
    (o: Orientation) => {
      leaveIngestView()
      setPanel("library")
      setSelectedOrientations((prev) => {
        const next = new Set(prev)
        if (next.has(o)) next.delete(o)
        else next.add(o)
        return next
      })
    },
    [leaveIngestView]
  )

  const toggleLabel = useCallback(
    (l: LabelSelector) => {
      leaveIngestView()
      setPanel("library")
      setSelectedLabels((prev) => {
        const next = new Set(prev)
        if (next.has(l)) next.delete(l)
        else next.add(l)
        return next
      })
    },
    [leaveIngestView]
  )

  const activeFilterCount =
    selectedBuckets.size +
    selectedOrientations.size +
    selectedLabels.size +
    (selectedBatchId ? 1 : 0) +
    (selectedCollectionId ? 1 : 0) +
    (selectedProjectKey ? 1 : 0)
  const addDisabled =
    view.kind === "scanning" ||
    view.kind === "scanned" ||
    runningBatchId !== null

  const content = useMemo(() => {
    if (view.kind === "scanning") {
      return (
        <p className="text-muted-foreground text-sm">
          Scanning <span className="select-text">{view.path}</span>...
        </p>
      )
    }
    if (view.kind === "error") {
      return (
        <p className="text-destructive text-sm">
          Error: <span className="select-text">{view.message}</span>
        </p>
      )
    }
    if (view.kind === "scanned") {
      return (
        <ImportConfirmation
          scan={view.scan}
          onConfirm={(folders) => handleConfirm(view.scan, folders)}
          onCancel={() => setView({ kind: "idle" })}
        />
      )
    }
    if (view.kind === "running") {
      return (
        <>
          <JobProgress batchId={view.batchId} total={view.total} />
          <ContactSheet batchId={view.batchId} cellSize={cardSize} />
        </>
      )
    }
    if (panel === "documents") {
      return (
        <DocumentsSheet
          shown={shownDocuments}
          commands={docs}
          searching={searchText.trim() !== ""}
          cellSize={cardSize}
        />
      )
    }
    if (panel === "trash") {
      return (
        <TrashSheet
          direction={trashDirection}
          cellSize={cardSize}
          onLibraryChanged={refreshCounts}
        />
      )
    }
    return (
      <LibrarySheet
        sort={sortState.key}
        direction={sortState.direction}
        buckets={bucketsForQuery}
        orientations={orientationsForQuery}
        labels={labelsForQuery}
        batchId={selectedBatchId}
        collectionId={selectedCollectionId}
        projectKey={selectedProjectKey}
        inReview={reviewing}
        reloadToken={reloadToken}
        groupMenus={groupMenus}
        query={searchQuery}
        settled={searchSettled}
        cellSize={cardSize}
        onLibraryChanged={refreshCounts}
        documents={shownDocuments}
        documentCommands={docs}
      />
    )
  }, [
    shownDocuments,
    docs,
    searchText,
    searchQuery,
    searchSettled,
    labelsForQuery,
    selectedCollectionId,
    selectedProjectKey,
    reviewing,
    reloadToken,
    groupMenus,
    view,
    panel,
    handleConfirm,
    sortState,
    trashDirection,
    bucketsForQuery,
    orientationsForQuery,
    selectedBatchId,
    cardSize,
    refreshCounts,
  ])

  return (
    <div className="flex h-svh flex-col">
      <DropZone onDropped={handlePath} />
      {proj.creating && (
        <NewProjectDialog
          root="~/preset-nz/Projects"
          onCancel={proj.cancelCreating}
          onCreate={(name, description) =>
            void proj.create(name, description).then((key) => {
              if (key) {
                leaveIngestView()
                setPanel("library")
                setSelectedProjectKey(key)
              }
            })
          }
        />
      )}
      <ThemeSync />
      <AppHeader
        documents={panel === "documents"}
        total={panel === "documents" ? docs.documents.length : totalCount}
        filtered={panel === "documents" ? shownDocuments.length : filteredCount}
        activeFilterCount={panel === "documents" ? 0 : activeFilterCount}
        onAdd={handleAdd}
        addDisabled={addDisabled}
        onBack={view.kind !== "idle" ? handleBack : undefined}
        leftCollapsed={!leftPanel.open}
        onToggleLeft={leftPanel.toggle}
        rightCollapsed={!rightPanel.open}
        onToggleRight={rightPanel.toggle}
        search={searchText}
        onSearchChange={setSearchText}
        searchRef={searchRef}
      />
      <div className="flex min-h-0 flex-1">
        <SidePanel
          side="left"
          title="Filters"
          icon={null}
          spine
          className={PANEL_LOOK}
          {...leftPanel.panelProps}
        >
          <LeftRail
            orientationCounts={orientationCounts}
            selectedOrientations={selectedOrientations}
            onToggleOrientation={toggleOrientation}
            bucketCounts={bucketCounts}
            selectedBuckets={selectedBuckets}
            onToggleBucket={toggleBucket}
            labelCounts={labelCounts}
            selectedLabels={selectedLabels}
            onToggleLabel={toggleLabel}
            sort={
              panel === "trash"
                ? "deleted"
                : panel === "documents"
                  ? documentSort.key
                  : sortState.key
            }
            onSortChange={onSortChange}
            direction={
              panel === "trash"
                ? trashDirection
                : panel === "documents"
                  ? documentSort.direction
                  : sortState.direction
            }
            onDirectionToggle={onDirectionToggle}
            sortOptions={
              panel === "trash"
                ? TRASH_SORT_KEYS
                : panel === "documents"
                  ? DOCUMENT_SORT_KEYS
                  : LIBRARY_SORT_KEYS
            }
            batches={batches}
            selectedBatchId={selectedBatchId}
            onSelectBatch={handleSelectBatch}
            trashCount={trashCount}
            onTrashDrop={onTrashDrop}
            trashActive={panel === "trash"}
            onSelectTrash={onSelectTrash}
            libraryTotal={totalCount}
            libraryActive={panel === "library" && !reviewing}
            waitingCount={waitingCount}
            reviewing={reviewing}
            onSelectReview={onSelectReview}
            onSelectLibrary={onSelectLibrary}
            documentTotal={docs.documents.length}
            documentsActive={panel === "documents"}
            onSelectDocuments={onSelectDocuments}
            filtersDisabled={panel !== "library"}
            projectCount={proj.projects.filter((p) => !p.archived).length}
            projects={
              <ProjectList
                projects={proj.projects}
                selectedKey={panel === "documents" ? null : selectedProjectKey}
                disabled={panel === "trash"}
                onSelect={(key) => {
                  leaveIngestView()
                  setPanel("library")
                  setSelectedProjectKey(key)
                }}
                onFavourite={(p, on) => void proj.setFavourite(p, on)}
                onArchive={(p, on) => void proj.setArchived(p, on)}
                onDrop={(key, images) => void proj.add(key, images)}
              />
            }
            collectionCount={coll.collections.length}
            collectionsOpen={coll.naming !== null}
            collections={
              <CollectionList
                collections={coll.collections}
                selectedId={panel === "documents" ? null : selectedCollectionId}
                disabled={panel === "trash"}
                onSelect={(id) => {
                  leaveIngestView()
                  setPanel("library")
                  setSelectedCollectionId(id)
                }}
                onRename={(id, name) => void coll.rename(id, name)}
                onDelete={(c) => void coll.remove(c)}
                onDrop={(id, images) => void coll.add(id, images)}
                naming={coll.naming !== null}
                onName={(name) => void coll.create(name)}
                onCancelNaming={coll.cancelNaming}
              />
            }
            savedSearchCount={saved.searches.length}
            savedSearchesOpen={saved.naming !== null}
            savedSearches={
              <SavedSearchList
                searches={saved.searches}
                activeId={panel === "library" ? saved.activeId : null}
                onApply={saved.applySearch}
                onDelete={(s) => void saved.remove(s)}
                naming={saved.naming}
                onName={(name) => void saved.save(name)}
                onCancelNaming={saved.cancelNaming}
              />
            }
          />
        </SidePanel>
        <main className="flex min-w-0 flex-1 flex-col gap-3 p-4">
          {content}
        </main>
        <SidePanel
          side="right"
          title="Properties"
          icon={null}
          spine
          className={PANEL_LOOK}
          {...rightPanel.panelProps}
        >
          <PropertiesPane
            documents={chosenDocuments}
            documentProject={
              chosenDocuments.length === 1
                ? projectNameOf(chosenDocuments[0].path, proj.projects)
                : null
            }
            hideEmpty={hideEmpty}
            canPreview={panel === "library" && view.kind === "idle"}
          />
        </SidePanel>
      </div>
      <LibraryStatusBar cardSize={cardSize} onCardSizeChange={setCardSize}>
        <DescribeCell />
      </LibraryStatusBar>
      {describeFlow.dialogs}
    </div>
  )
}

export default function App() {
  return (
    <SnackbarProvider>
      <AppShell />
    </SnackbarProvider>
  )
}
