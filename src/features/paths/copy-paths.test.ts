import { beforeEach, describe, expect, it, vi } from "vitest"
import { copyPaths, type ImagePaths, pathsToCopy } from "./copy-paths"

const invoke = vi.hoisted(() => vi.fn())
const notify = vi.hoisted(() => vi.fn())
const writeText = vi.hoisted(() => vi.fn())
vi.mock("@tauri-apps/api/core", () => ({ invoke }))
vi.mock("@preset.nz/ux-kit", () => ({ notify }))
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText }))

const row = (over: Partial<ImagePaths> = {}): ImagePaths => ({
  library: "/lib/store/ab/cd/a.png",
  source: "/Users/g/My Renders/it's a.png",
  source_missing: false,
  ...over,
})

describe("pathsToCopy", () => {
  const two = [row(), row({ library: "/lib/store/ef/01/b.png", source: "/b" })]

  it("picks the asked path, plain, one per line", () => {
    expect(pathsToCopy(two, "library").text).toBe(
      "/lib/store/ab/cd/a.png\n/lib/store/ef/01/b.png"
    )
    expect(pathsToCopy(two, "source").text).toBe(
      "/Users/g/My Renders/it's a.png\n/b"
    )
  })

  it("leaves out images with no source path and says so", () => {
    const got = pathsToCopy([row({ source: null }), row()], "source")
    expect(got.text).toBe("/Users/g/My Renders/it's a.png")
    expect(got.description).toBe("1 of 2 have no source path recorded.")
  })

  it("copies the recorded path of a moved source and says it has gone", () => {
    const got = pathsToCopy([row({ source_missing: true })], "source")
    expect(got.text).toBe("/Users/g/My Renders/it's a.png")
    expect(got.description).toBe("The source file is no longer there.")
    expect(
      pathsToCopy([row({ source_missing: true })], "library").description
    ).toBeUndefined()
  })
})

describe("copyPaths", () => {
  const two = [row(), row({ library: "/lib/store/ef/01/b.png", source: "/b" })]

  beforeEach(() => {
    vi.resetAllMocks()
  })

  it.each([
    ["library", "/lib/store/ab/cd/a.png", "Copied the path"],
    ["source", "/Users/g/My Renders/it's a.png", "Copied the source path"],
  ] as const)("writes the %s path and says so", async (kind, text, message) => {
    invoke.mockResolvedValue([row()])
    await copyPaths(["a"], kind)
    expect(invoke).toHaveBeenCalledWith("image_paths", { ids: ["a"] })
    expect(writeText.mock.calls).toEqual([[text]])
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ message }))
  })

  it("writes several images one per line", async () => {
    invoke.mockResolvedValue(two)
    await copyPaths(["a", "b"], "library")
    expect(writeText.mock.calls).toEqual([
      ["/lib/store/ab/cd/a.png\n/lib/store/ef/01/b.png"],
    ])
    expect(notify).toHaveBeenCalledWith(
      expect.objectContaining({ message: "Copied 2 paths" })
    )
  })

  it("writes nothing and says why when no source path is recorded", async () => {
    invoke.mockResolvedValue([row({ source: null })])
    await copyPaths(["a"], "source")
    expect(writeText).not.toHaveBeenCalled()
    expect(notify).toHaveBeenCalledWith(
      expect.objectContaining({ message: "No source path is recorded" })
    )
  })

  it("says so when the write fails", async () => {
    invoke.mockResolvedValue([row()])
    writeText.mockRejectedValue(new Error("clipboard unavailable"))
    await copyPaths(["a"], "library")
    expect(notify.mock.calls).toEqual([
      [expect.objectContaining({ kind: "error" })],
    ])
  })
})
