# CLAUDE.md — strata (code repo)

Tauri + Vite + React frontend, Rust orchestrator. Local-first image catalog with derived visual intelligence (embeddings, palettes, segmentation).

## Where things live

- **Design / planning docs:** [`~/rhizomatic-preset/guidance/projects/strata/`](../../../guidance/projects/strata/) — product brief, tech stack, feature roadmap, epic READMEs. Read this first to understand what we're building and why.
- **Originating notes:** the 21 design notes from the old Obsidian vault were merged into the guidance docs above on 2026-10-18; the vault no longer holds the spec. Do not look for them in `~/Documents/obsidian.md`.
- **This repo:** the running code. Comments here explain shipped code to future readers — not planning, not roadmap. Planning artefacts belong in the guidance repo.

## Architect's working principles

These shape every design call. Reference them when proposing structure, naming components, or accepting/rejecting an approach.

- **SOLID** — single responsibility per module/plugin; orchestrator open for extension (new plugins) closed for modification; storage via interfaces (adapter pattern), not concrete I/O.
- **CUPID** — composable plugins, Unix-philosophy single-purpose tools, predictable artifact contracts, idiomatic Rust/TS, domain-based naming (palette, segmentation, favourites — not `manager`, `helper`, `util`).
- **Platform thinking** — Strata is a platform for image intelligence, not a closed app. The plugin/artifact system is the platform substrate; the UI is one of many consumers. Design extension points before features.
- **IBM Design Thinking** — Hills (user outcomes, not feature lists), Sponsor Users, Playbacks, the Observe/Reflect/Make loop. Feature stories are framed as outcomes ("an architect can pull up every image with a green-mould palette in under 3 seconds"), not tasks.

## Stack at a glance

- **Shell:** Tauri 2 (desktop) — Rust backend invoked from a React/TS frontend.
- **Frontend:** Vite 8 + React 19 + TypeScript 7.
- **Rust:** orchestrator-to-be; today only the Tauri scaffold. Planned crates: `tokio`, `rayon`, `rusqlite`, `pyo3` (later), `image`.
- **ML compute:** Python sidecar(s) for CLIP, SAM, Cellpose, optional BLIP. Subprocess dispatch (MVP) → PyO3 (later).
- **Storage:** content-addressed filesystem for binaries; SQLite (`rusqlite`) for the feature store (embeddings, palettes, artifacts, runs).

See [`guidance/projects/strata/tech-stack.md`](../../../guidance/projects/strata/tech-stack.md) for the full picture.

## Conventions

Family rules are in `../../CLAUDE.md`.

- **No emojis** in code or docs.
- **Never read Draw Things' GPL source (`draw-things-community`) or its `.fbs` schemas.** Learn the formats from Georg's own files and the API server: [`drawthings-projects.md`](../../../guidance/projects/strata/features/01-asset-ingest/drawthings-projects.md) (Georg, 2026-10-05).

## Tooling

The family verbs and tooling are in `../../CLAUDE.md`. `just run` opens the app in its Tauri window; there is no browser-only mode.

## When in doubt

1. Read the relevant epic README in [`guidance/projects/strata/features/`](../../../guidance/projects/strata/features/).
2. If still ambiguous, read the originating Obsidian note (paths cited in the epic README).
3. If still ambiguous, ask. The architect (Georg) prefers a clarifying question to a wrong half-hour.
