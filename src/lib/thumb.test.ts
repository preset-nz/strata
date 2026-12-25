import { afterEach, expect, it, vi } from "vitest"

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string, scheme: string) =>
    `${scheme}://localhost/${path}`,
}))

afterEach(() => vi.useRealTimers())

async function launchedAt(time: string) {
  vi.useFakeTimers({ now: new Date(time) })
  vi.resetModules()
  return import("./thumb")
}

it("asks for a remade thumbnail under a new URL, now and after a relaunch", async () => {
  const seen = new Set<string>()
  const ask = (thumb: typeof import("./thumb")) =>
    seen.add(thumb.thumbUrl("abc", 256, thumb.thumbRevision()))

  const first = await launchedAt("2026-12-26T10:00:00Z")
  ask(first)
  first.thumbnailsRemade()
  ask(first)
  ask(await launchedAt("2026-12-26T11:00:00Z"))

  expect(seen.size).toBe(3)
})
