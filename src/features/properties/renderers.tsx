// Renderers + the registration entry point are colocated by design.

import type { FieldRenderer } from "@preset.nz/facets"
import {
  FieldShell,
  ReadOnlyText,
  registerFieldRenderer,
} from "@preset.nz/facets"
import {
  COLOUR_SWATCH,
  type ColourLabel,
} from "@/components/image-card/colour-label"
import { formatBytes } from "@/lib/format-bytes"
import { DATE_FORMAT } from "@/lib/format-date"
import { VGA16_HEX, VGA16_LABEL, type Vga16Bucket } from "@/lib/vga16"
import {
  DescribeKindRenderer,
  DescribeSourceRenderer,
  DescribeStatusRenderer,
  DescribeTagsRenderer,
  DescribeTextRenderer,
} from "./DescribeRenderers"
import { PaletteExtract } from "./PaletteExtract"

const Vga16BucketRenderer: FieldRenderer = ({ field, value, view }) => {
  const bucket = value as Vga16Bucket | null | undefined
  const hex = bucket ? VGA16_HEX[bucket] : null
  const label = bucket ? VGA16_LABEL[bucket] : null
  return (
    <FieldShell label={field.label ?? field.id} view={view}>
      <ReadOnlyText>
        <div className="flex items-center gap-2">
          {hex ? (
            <span
              aria-hidden
              className="border-border inline-block size-4 shrink-0 border"
              style={{ backgroundColor: hex }}
            />
          ) : (
            <span className="border-border inline-block size-4 shrink-0 border border-dashed" />
          )}
          <span className="text-foreground text-xs">
            {label ?? <span className="text-muted-foreground">—</span>}
          </span>
        </div>
      </ReadOnlyText>
    </FieldShell>
  )
}

const ColourLabelRenderer: FieldRenderer = ({ field, value, view }) => {
  const colour = value as ColourLabel | null | undefined
  const swatch = colour ? COLOUR_SWATCH[colour] : null
  return (
    <FieldShell label={field.label ?? field.id} view={view}>
      <ReadOnlyText>
        <div className="flex items-center gap-2">
          {swatch ? (
            <span
              aria-hidden
              className="border-border inline-block size-4 shrink-0 border"
              style={{ backgroundColor: swatch }}
            />
          ) : (
            <span className="border-border inline-block size-4 shrink-0 border border-dashed" />
          )}
          <span className="text-foreground text-xs capitalize">
            {colour ?? <span className="text-muted-foreground">—</span>}
          </span>
        </div>
      </ReadOnlyText>
    </FieldShell>
  )
}

const StatusRenderer: FieldRenderer = ({ field, value, view }) => {
  const status = String(value ?? "")
  const tone = (() => {
    if (status === "ready") return "text-foreground"
    if (status === "missing" || status === "failed") return "text-destructive"
    return "text-muted-foreground"
  })()
  return (
    <FieldShell label={field.label ?? field.id} view={view}>
      <ReadOnlyText>
        <span className={`capitalize ${tone}`}>
          {status || <span className="text-muted-foreground">—</span>}
        </span>
      </ReadOnlyText>
    </FieldShell>
  )
}

// One click selects the whole path, ready for Cmd+C.
const PathRenderer: FieldRenderer = ({ field, value, view }) => {
  const path = value as string | null | undefined
  return (
    <FieldShell label={field.label ?? field.id} view={view} top>
      <ReadOnlyText>
        {path ? (
          <span className="select-all">{path}</span>
        ) : (
          <span className="text-muted-foreground">—</span>
        )}
      </ReadOnlyText>
    </FieldShell>
  )
}

// A sentence or more of text: the label goes above it, so the text has the
// pane's whole width.
const LongTextRenderer: FieldRenderer = ({ field, value, view }) => {
  const text = value as string | null | undefined
  return (
    <FieldShell label={field.label ?? field.id} view={view} above>
      <ReadOnlyText>
        {text ? (
          <span className="whitespace-pre-wrap">{text}</span>
        ) : (
          <span className="text-muted-foreground">—</span>
        )}
      </ReadOnlyText>
    </FieldShell>
  )
}

const DATE_FMT = new Intl.DateTimeFormat(undefined, DATE_FORMAT)

const DateRenderer: FieldRenderer = ({ field, value, view }) => {
  const iso = value as string | null | undefined
  const formatted = iso ? DATE_FMT.format(new Date(iso)) : null
  return (
    <FieldShell label={field.label ?? field.id} view={view}>
      <ReadOnlyText>
        {formatted ?? <span className="text-muted-foreground">—</span>}
      </ReadOnlyText>
    </FieldShell>
  )
}

const FileSizeRenderer: FieldRenderer = ({ field, value, view }) => {
  const bytes = value as number | null | undefined
  return (
    <FieldShell label={field.label ?? field.id} view={view}>
      <ReadOnlyText>
        {bytes != null ? (
          formatBytes(bytes)
        ) : (
          <span className="text-muted-foreground">—</span>
        )}
      </ReadOnlyText>
    </FieldShell>
  )
}

const KeywordsRenderer: FieldRenderer = ({ field, value, view }) => {
  const list = Array.isArray(value) ? (value as string[]) : []
  return (
    <FieldShell label={field.label ?? field.id} view={view} top>
      {list.length === 0 ? (
        <ReadOnlyText>
          <span className="text-muted-foreground">—</span>
        </ReadOnlyText>
      ) : (
        <div className="flex flex-wrap gap-1 py-1.5">
          {list.map((kw) => (
            <span
              key={kw}
              className="border-border bg-muted/40 text-foreground inline-flex items-center border px-1.5 py-0.5 text-[11px]"
            >
              {kw}
            </span>
          ))}
        </div>
      )}
    </FieldShell>
  )
}

const PaletteExtractRenderer: FieldRenderer = ({ value }) => {
  const id = value as string | null | undefined
  if (!id) return null
  return <PaletteExtract key={id} imageId={id} />
}

export function registerStrataRenderers(): void {
  registerFieldRenderer("vga16-bucket", Vga16BucketRenderer)
  registerFieldRenderer("colour-label", ColourLabelRenderer)
  registerFieldRenderer("status-pill", StatusRenderer)
  registerFieldRenderer("date", DateRenderer)
  registerFieldRenderer("path", PathRenderer)
  registerFieldRenderer("long-text", LongTextRenderer)
  registerFieldRenderer("file-size", FileSizeRenderer)
  registerFieldRenderer("keyword-chips", KeywordsRenderer)
  registerFieldRenderer("describe-source", DescribeSourceRenderer)
  registerFieldRenderer("describe-status", DescribeStatusRenderer)
  registerFieldRenderer("describe-kind", DescribeKindRenderer)
  registerFieldRenderer("describe-text", DescribeTextRenderer)
  registerFieldRenderer("describe-tags", DescribeTagsRenderer)
  registerFieldRenderer("palette-extract", PaletteExtractRenderer)
}
