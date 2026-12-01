import tailwindcss from "@tailwindcss/vite"
import react from "@vitejs/plugin-react"
import path from "path"
import { defineConfig, searchForWorkspaceRoot } from "vite"

const host = process.env.TAURI_DEV_HOST

// https://vite.dev/config/
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": path.resolve(import.meta.dirname, "./src"),
    },
    // The @preset.nz packages ship unbuilt TypeScript. Pin the shared runtime
    // to this app's copy; facets is in the list because two copies would mean
    // two registries.
    dedupe: [
      "react",
      "react-dom",
      "@tauri-apps/api",
      "@preset.nz/facets",
      "@preset.nz/app-kit",
      "@preset.nz/ux-kit",
    ],
  },
  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  clearScreen: false,
  // The launch splash is its own page beside the app's.
  build: {
    rollupOptions: {
      input: { main: "index.html", splash: "splash.html" },
    },
  },
  server: {
    // The path-linked packages sit outside this project's root. Goes with the link.
    fs: {
      allow: [
        searchForWorkspaceRoot(process.cwd()),
        path.resolve(import.meta.dirname, "../../packages/main"),
      ],
    },
    port: 1450,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1451,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
})
