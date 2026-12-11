import type {
  AgentApi,
  AgentSettings,
  KnownServer,
  ModelEntry,
} from "@preset.nz/agent-kit"
import {
  currentPreferences,
  type usePreferenceActions,
} from "@preset.nz/preferences"
import { invoke } from "@tauri-apps/api/core"
import { API_KEY, BASE_URL, MODEL } from "./prefs"

const text = (id: string): string => {
  const v = currentPreferences()?.values[id]
  return typeof v === "string" ? v : ""
}

type Set = ReturnType<typeof usePreferenceActions>["set"]

/**
 * The agent kit's `AgentApi` over Strata's commands. Lists come from Rust;
 * settings are the preferences, read from the snapshot and written through
 * `usePreferenceActions().set` (passed in, since that is a hook's result).
 */
export function describeApi(set: Set): AgentApi & {
  embeddingModels(baseUrl: string, apiKey: string): Promise<ModelEntry[]>
} {
  return {
    servers: () => invoke<KnownServer[]>("describe_servers"),
    models: (baseUrl, apiKey) =>
      invoke<ModelEntry[]>("describe_models", { baseUrl, apiKey }),
    embeddingModels: (baseUrl, apiKey) =>
      invoke<ModelEntry[]>("describe_embedding_models", { baseUrl, apiKey }),
    settings: async (): Promise<AgentSettings> => ({
      baseUrl: text(BASE_URL),
      model: text(MODEL),
      apiKey: text(API_KEY),
    }),
    setSettings: async (next) => {
      await set(BASE_URL, next.baseUrl)
      await set(MODEL, next.model)
      await set(API_KEY, next.apiKey)
      return next
    },
  }
}
