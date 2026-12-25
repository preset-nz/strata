import { ContextMenu } from "@base-ui/react/context-menu"
import {
  Cube,
  type Icon,
  MapTrifold,
  Stack,
  Warning,
  Waveform,
} from "@phosphor-icons/react"

import { menuItem, popup, separator } from "@/components/image-card/menu-look"
import { cn } from "@/lib/utils"
import type { Document, DocumentKind } from "./api"
import { APP_NAME, documentCommands } from "./view"

// A plain tile per kind: the apps' own icons would mean reading them out of
// installed bundles, and there are none to read yet.
const KIND_ICON: Record<DocumentKind, Icon> = {
  shard: Waveform,
  oblique: Stack,
  fault: Cube,
  campaign: MapTrifold,
}

type Props = {
  document: Document
  selected: boolean
  onSelect: (e: React.MouseEvent) => void
  onOpen: () => void
  /** The context menu opened here; the host makes this card a target. */
  onContext: () => void
  /** What the context menu acts on. */
  targets: Document[]
  onOpenTargets: () => void
  onReveal: () => void
  onCopyPath: () => void
  onRemove: () => void
}

export function DocumentCard({
  document,
  selected,
  onSelect,
  onOpen,
  onContext,
  targets,
  onOpenTargets,
  onReveal,
  onCopyPath,
  onRemove,
}: Props) {
  const KindIcon = KIND_ICON[document.kind]
  const missing = document.missing_since !== null
  const can = documentCommands(targets)
  const date = new Date(document.modified).toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
    year: "numeric",
  })
  return (
    <ContextMenu.Root onOpenChange={(open) => open && onContext()}>
      <ContextMenu.Trigger className="contents">
        <button
          type="button"
          data-document-card={document.id}
          aria-pressed={selected}
          aria-label={`${document.name}, ${APP_NAME[document.kind]} document${missing ? ", missing" : ""}`}
          title={document.path}
          onClick={onSelect}
          onDoubleClick={onOpen}
          className={cn(
            "bg-card flex h-full w-full cursor-default flex-col rounded-sm border p-1 text-left shadow-sm",
            "focus-visible:ring-ring focus-visible:ring-1 focus-visible:outline-none",
            selected
              ? "border-foreground/60 shadow"
              : "border-border/70 hover:bg-muted"
          )}
        >
          <span
            className={cn(
              "bg-muted/40 text-muted-foreground flex min-h-0 w-full flex-1 flex-col items-center justify-center gap-1",
              missing && "opacity-40"
            )}
          >
            <KindIcon weight="light" className="size-2/5" />
            <span className="text-[10px]">{APP_NAME[document.kind]}</span>
          </span>
          <span
            className={cn(
              "mt-1 block w-full truncate px-0.5 text-[11px]",
              missing && "text-muted-foreground"
            )}
          >
            {document.name}
          </span>
          <span className="text-muted-foreground flex w-full items-center gap-1 px-0.5 text-[10px]">
            {(missing || document.problem) && (
              <Warning weight="bold" className="size-2.5 shrink-0" />
            )}
            <span className="truncate">
              {missing
                ? "Missing"
                : document.problem
                  ? "Can\u{2019}t read"
                  : date}
            </span>
          </span>
        </button>
      </ContextMenu.Trigger>
      <ContextMenu.Portal>
        <ContextMenu.Positioner className="outline-none">
          <ContextMenu.Popup className={popup}>
            <ContextMenu.Item
              disabled={!can.open}
              onClick={onOpenTargets}
              className={menuItem}
            >
              Open
            </ContextMenu.Item>
            <ContextMenu.Item
              disabled={!can.reveal}
              onClick={onReveal}
              className={menuItem}
            >
              Show in Finder
            </ContextMenu.Item>
            <ContextMenu.Item onClick={onCopyPath} className={menuItem}>
              Copy Path
            </ContextMenu.Item>
            <ContextMenu.Separator className={separator} />
            <ContextMenu.Item onClick={onRemove} className={menuItem}>
              Remove from Strata
            </ContextMenu.Item>
          </ContextMenu.Popup>
        </ContextMenu.Positioner>
      </ContextMenu.Portal>
    </ContextMenu.Root>
  )
}
