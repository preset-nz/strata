import {
  type ExtraGroup,
  SettingsWindow,
  usePreferencesBootstrap,
} from "@preset.nz/preferences"
import { listen } from "@tauri-apps/api/event"
import { getCurrentWindow } from "@tauri-apps/api/window"
import { useEffect } from "react"
import { ThemeSync } from "./components/theme-sync"
import {
  DESCRIBE_ANCHOR,
  registerDescribeRenderers,
} from "./features/describe/renderers"

registerDescribeRenderers()

// The Description page: server, key, models and language, drawn by the custom
// fields in features/describe. The crate's own plain inputs for the same ids
// sit behind Advanced (src-tauri/src/preferences.rs).
const extraGroups: ExtraGroup[] = [
  {
    group: {
      id: "describe",
      title: "Description",
      rows: [
        { kind: "describe-server", id: "describe-server", label: "Server" },
        { kind: "describe-key", id: "describe-key", label: "API key" },
        { kind: "describe-model", id: "describe-model", label: "Model" },
        {
          kind: "describe-search-model",
          id: "describe-search-model",
          label: "Search model",
        },
        {
          kind: "describe-rerank-model",
          id: "describe-rerank-model",
          label: "Rerank model",
        },
        {
          kind: "describe-language",
          id: "describe-language",
          label: "Language",
        },
      ],
    },
  },
]

// Sections `settings://goto` (or `?section=`) can scroll to. Settings has no
// pages, so a section is the finest address.
const SECTION_ANCHORS: Record<string, string> = { describe: DESCRIBE_ANCHOR }

function scrollToSection(section: string) {
  const anchor = SECTION_ANCHORS[section]
  if (!anchor) return
  // The group renders after the preferences load; try until it is there.
  let tries = 0
  const timer = window.setInterval(() => {
    const el = document.getElementById(anchor)
    if (el) {
      el.scrollIntoView({ block: "start" })
      window.clearInterval(timer)
    } else if (++tries > 20) {
      window.clearInterval(timer)
    }
  }, 100)
}

// The Settings window's content. Rust opens it from the Settings… menu item
// (src-tauri/src/menu.rs) at `index.html?window=settings`; main.tsx picks
// this over the app. Escape closes it; the window's own close button works
// as for any window.
export function SettingsApp() {
  usePreferencesBootstrap()
  useEffect(() => {
    const first = new URLSearchParams(window.location.search).get("section")
    if (first) scrollToSection(first)
    const unlisten = listen<string>("settings://goto", (e) =>
      scrollToSection(e.payload)
    )
    return () => void unlisten.then((f) => f())
  }, [])
  return (
    <>
      <ThemeSync />
      {/* `data-settings` scopes the wider label column in index.css. */}
      <div data-settings className="contents">
        <SettingsWindow
          onClose={() => void getCurrentWindow().close()}
          persistKey="strata.settings"
          extraGroups={extraGroups}
        />
      </div>
    </>
  )
}
