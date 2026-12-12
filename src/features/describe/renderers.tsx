import { ModelSelect, ServerSelect } from "@preset.nz/agent-kit"
import {
  type FieldRenderer,
  FieldShell,
  registerFieldRenderer,
} from "@preset.nz/facets"
import { usePreference, usePreferenceActions } from "@preset.nz/preferences"
import {
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@preset.nz/ux-kit"
import { type KeyboardEvent, useEffect, useId, useState } from "react"
import { useConnection } from "./connection"
import {
  API_KEY,
  BASE_URL,
  EMBEDDING_MODEL,
  LANGUAGE,
  MODEL,
  RERANK_MODEL,
} from "./prefs"
import {
  RECOMMENDED_MODEL,
  RECOMMENDED_MODEL_SIZE,
  RECOMMENDED_RERANK_MODEL,
  RECOMMENDED_RERANK_MODEL_SIZE,
  RECOMMENDED_SEARCH_MODEL,
  RECOMMENDED_SEARCH_MODEL_SIZE,
} from "./recommended"

// The Description page's fields. They carry no `path` (the crate's fields are
// plain inputs behind Advanced), so each reads and writes its preference itself.

/** Anchor `settings://goto` scrolls to; set on the first field of the page. */
export const DESCRIBE_ANCHOR = "settings-describe"

/** Keeps the model lists in step with the saved address and key. */
function useModelLists() {
  const baseUrl = usePreference(BASE_URL, "")
  const apiKey = usePreference(API_KEY, "")
  const refresh = useConnection((s) => s.refresh)
  const loadServers = useConnection((s) => s.loadServers)
  useEffect(() => {
    loadServers()
    refresh(baseUrl, apiKey)
  }, [baseUrl, apiKey, refresh, loadServers])
}

const Note = ({ children }: { children: React.ReactNode }) => (
  <p className="text-muted-foreground mt-1 text-[11px]">{children}</p>
)

const ServerRenderer: FieldRenderer = ({ field, view }) => {
  useModelLists()
  const { set } = usePreferenceActions()
  const baseUrl = usePreference(BASE_URL, "")
  const servers = useConnection((s) => s.servers)
  const other = useConnection((s) => s.other)
  const setOther = useConnection((s) => s.setOther)
  const [draft, setDraft] = useState<string | null>(null)
  const id = useId()
  const known = servers.some((k) => k.baseUrl === baseUrl.trim())
  const showUrl = other || (servers.length > 0 && !known)
  const commit = () => {
    if (draft !== null && draft.trim() !== baseUrl)
      void set(BASE_URL, draft.trim())
    setDraft(null)
  }
  return (
    <div id={DESCRIBE_ANCHOR}>
      <FieldShell label={field.label ?? "Server"} view={view} htmlFor={id} top>
        <ServerSelect
          id={id}
          servers={servers}
          baseUrl={baseUrl}
          other={other}
          onPick={(pick) => {
            if ("other" in pick) {
              setOther(true)
              return
            }
            setOther(false)
            void set(BASE_URL, pick.save)
          }}
        />
        {showUrl && (
          <Input
            aria-label="Server address"
            className="mt-1"
            value={draft ?? baseUrl}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={commit}
            onKeyDown={(e: KeyboardEvent) => e.key === "Enter" && commit()}
            spellCheck={false}
          />
        )}
      </FieldShell>
    </div>
  )
}

const KeyRenderer: FieldRenderer = ({ field, view }) => {
  const { set } = usePreferenceActions()
  const apiKey = usePreference(API_KEY, "")
  const [draft, setDraft] = useState<string | null>(null)
  const id = useId()
  const commit = () => {
    if (draft !== null && draft.trim() !== apiKey)
      void set(API_KEY, draft.trim())
    setDraft(null)
  }
  return (
    <FieldShell label={field.label ?? "API key"} view={view} htmlFor={id}>
      <Input
        id={id}
        type="password"
        value={draft ?? apiKey}
        placeholder="Only if the server asks for one"
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e: KeyboardEvent) => e.key === "Enter" && commit()}
        autoComplete="off"
        spellCheck={false}
      />
    </FieldShell>
  )
}

/** A model dropdown from `models`, or a typed name when the server lists none. */
function ModelField({
  label,
  view,
  prefId,
  models,
  recommended,
  error,
  note,
}: {
  label: string
  view: Parameters<FieldRenderer>[0]["view"]
  prefId: string
  models: { id: string; loaded: boolean | null }[] | null
  recommended: string
  error?: string | null
  /** A muted line under the recommendation. */
  note?: string
}) {
  const { set } = usePreferenceActions()
  const value = usePreference(prefId, "")
  const [draft, setDraft] = useState<string | null>(null)
  const id = useId()
  const commit = () => {
    if (draft !== null && draft.trim() !== value) void set(prefId, draft.trim())
    setDraft(null)
  }
  return (
    <FieldShell label={label} view={view} htmlFor={id} top>
      {models?.length ? (
        <ModelSelect
          id={id}
          models={models}
          value={value}
          onPick={(m) => void set(prefId, m)}
        />
      ) : (
        <Input
          id={id}
          value={draft ?? value}
          placeholder="Model name"
          disabled={models === null}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commit}
          onKeyDown={(e: KeyboardEvent) => e.key === "Enter" && commit()}
          spellCheck={false}
        />
      )}
      {error && <Note>{error}</Note>}
      <Note>Recommended: {recommended}</Note>
      {note && <Note>{note}</Note>}
    </FieldShell>
  )
}

const ModelRenderer: FieldRenderer = ({ field, view }) => {
  useModelLists()
  const models = useConnection((s) => s.models)
  const error = useConnection((s) => s.error)
  return (
    <ModelField
      label={field.label ?? "Model"}
      view={view}
      prefId={MODEL}
      models={models}
      error={error}
      recommended={`${RECOMMENDED_MODEL}, ${RECOMMENDED_MODEL_SIZE}`}
    />
  )
}

const SearchModelRenderer: FieldRenderer = ({ field, view }) => {
  useModelLists()
  const models = useConnection((s) => s.embeddingModels)
  return (
    <ModelField
      label={field.label ?? "Search model"}
      view={view}
      prefId={EMBEDDING_MODEL}
      models={models}
      recommended={`${RECOMMENDED_SEARCH_MODEL}, ${RECOMMENDED_SEARCH_MODEL_SIZE}`}
    />
  )
}

// The agent kit's ModelSelect takes its list as a prop, so the rerankers need
// no kit change: the list comes from `describe_rerank_models`.
const RerankModelRenderer: FieldRenderer = ({ field, view }) => {
  useModelLists()
  const models = useConnection((s) => s.rerankModels)
  return (
    <ModelField
      label={field.label ?? "Rerank model"}
      view={view}
      prefId={RERANK_MODEL}
      models={models}
      recommended={`${RECOMMENDED_RERANK_MODEL}, ${RECOMMENDED_RERANK_MODEL_SIZE}`}
      note="Without one, a search for something you don't have still shows a few images."
    />
  )
}

const LANGUAGES: Record<string, string> = { en: "English", de: "Deutsch" }

const LanguageRenderer: FieldRenderer = ({ field, view }) => {
  const { set } = usePreferenceActions()
  const language = usePreference(LANGUAGE, "en")
  const id = useId()
  return (
    <FieldShell label={field.label ?? "Language"} view={view} htmlFor={id}>
      <Select
        items={LANGUAGES}
        value={language}
        onValueChange={(v) =>
          v != null && String(v) !== language && void set(LANGUAGE, String(v))
        }
      >
        <SelectTrigger id={id} size="sm" className="w-full text-xs">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {Object.entries(LANGUAGES).map(([v, l]) => (
            <SelectItem key={v} value={v} className="text-xs">
              {l}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </FieldShell>
  )
}

export function registerDescribeRenderers(): void {
  registerFieldRenderer("describe-server", ServerRenderer)
  registerFieldRenderer("describe-key", KeyRenderer)
  registerFieldRenderer("describe-model", ModelRenderer)
  registerFieldRenderer("describe-search-model", SearchModelRenderer)
  registerFieldRenderer("describe-rerank-model", RerankModelRenderer)
  registerFieldRenderer("describe-language", LanguageRenderer)
}
