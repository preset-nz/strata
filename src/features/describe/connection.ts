import type { KnownServer, ModelEntry } from "@preset.nz/agent-kit"
import { invoke } from "@tauri-apps/api/core"
import { create } from "zustand"

// What the Description fields share: the servers, and the model lists at the
// saved address. Each field renders on its own, so the state lives here.
interface Connection {
  servers: KnownServer[]
  /** Other… picked: the address input shows even while the saved URL is a known one. */
  other: boolean
  models: ModelEntry[] | null
  embeddingModels: ModelEntry[] | null
  rerankModels: ModelEntry[] | null
  /** The crate's sentence when nothing answers, or null. */
  error: string | null
  setOther: (other: boolean) => void
  loadServers: () => void
  /** Lists the models at this address. Does nothing when it already has. */
  refresh: (baseUrl: string, apiKey: string) => void
}

let listedFor = ""
let latest = 0

export const useConnection = create<Connection>((set, get) => ({
  servers: [],
  other: false,
  models: null,
  embeddingModels: null,
  rerankModels: null,
  error: null,
  setOther: (other) => set({ other }),
  loadServers: () => {
    if (get().servers.length > 0) return
    invoke<KnownServer[]>("describe_servers").then(
      (servers) => set({ servers }),
      (e) => set({ error: String(e) })
    )
  },
  refresh: (baseUrl, apiKey) => {
    const key = `${baseUrl}\n${apiKey}`
    if (key === listedFor) return
    listedFor = key
    const run = ++latest
    set({
      models: null,
      embeddingModels: null,
      rerankModels: null,
      error: null,
    })
    const settle = (apply: Partial<Connection>) => {
      if (run === latest) set(apply)
    }
    invoke<ModelEntry[]>("describe_models", { baseUrl, apiKey }).then(
      (models) => settle({ models, error: null }),
      (e) => settle({ models: [], error: String(e) })
    )
    invoke<ModelEntry[]>("describe_embedding_models", { baseUrl, apiKey }).then(
      (embeddingModels) => settle({ embeddingModels }),
      () => settle({ embeddingModels: [] })
    )
    invoke<ModelEntry[]>("describe_rerank_models", { baseUrl, apiKey }).then(
      (rerankModels) => settle({ rerankModels }),
      () => settle({ rerankModels: [] })
    )
  },
}))
