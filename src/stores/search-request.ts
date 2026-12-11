import { create } from "zustand"

/**
 * A request to search for some words, from somewhere other than the search
 * field (a tag in Properties). `AppShell` owns the field, so it applies the
 * request there. `nonce` makes asking for the same words twice count twice.
 */
interface SearchRequestStore {
  text: string
  nonce: number
  request: (text: string) => void
}

export const useSearchRequest = create<SearchRequestStore>()((set) => ({
  text: "",
  nonce: 0,
  request: (text) => set((s) => ({ text, nonce: s.nonce + 1 })),
}))
