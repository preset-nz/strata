// What the statusbar cell says, kept free of React so vitest covers it.

/** The payload of `describe://progress` (src-tauri/src/describe/pass.rs). */
export type DescribeState =
  | "idle"
  | "running"
  | "paused"
  | "waiting"
  | "offline"

export type DescribeProgress = {
  done: number
  total: number
  failed: number
  state: DescribeState
  seconds_left?: number
  loading: boolean
  still_loaded: boolean
  error?: string
}

export const IDLE: DescribeProgress = {
  done: 0,
  total: 0,
  failed: 0,
  state: "idle",
  loading: false,
  still_loaded: false,
}

const count = (n: number): string => n.toLocaleString("en-NZ")

/**
 * The time left, rounded to what is worth knowing: whole hours above two
 * hours, the nearest quarter hour up to two, "a few minutes" under ten.
 */
export function timeLeftText(seconds: number): string {
  const minutes = seconds / 60
  if (minutes < 10) return "a few minutes"
  if (minutes > 120) return `about ${Math.round(minutes / 60)} h`
  const quarters = Math.round(minutes / 15) * 15
  const h = Math.floor(quarters / 60)
  const m = quarters % 60
  if (h === 0) return `about ${m} min`
  return m === 0 ? `about ${h} h` : `about ${h} h ${m} min`
}

/** What the cell shows, or `null` when it should not be drawn. */
export type CellView =
  | {
      kind: "text"
      text: string
      button: "pause" | "resume" | null
      /** The share done, 0 to 1, drawn as a bar beside the text. */
      bar: number
    }
  | { kind: "failures"; text: string }

/**
 * @param server the name of the server the model sits in, for "still loaded".
 */
export function cellView(
  p: DescribeProgress,
  server = "the model server"
): CellView | null {
  const of = `${count(p.done)} of ${count(p.total)}`
  const bar = p.total > 0 ? Math.min(p.done / p.total, 1) : 0
  switch (p.state) {
    case "running": {
      // The count is of the image in hand, so it reads "1 of N" at the start.
      const at = `${count(Math.min(p.done + 1, p.total))} of ${count(p.total)}`
      let tail: string
      if (p.loading) tail = "loading the model"
      else if (p.seconds_left === undefined) tail = "timing the first images"
      else tail = `${timeLeftText(p.seconds_left)} left`
      return {
        kind: "text",
        text: `Describing ${at} · ${tail}`,
        button: "pause",
        bar,
      }
    }
    case "paused":
      return {
        kind: "text",
        text: p.still_loaded
          ? `Describing paused · the model is still loaded in ${server}`
          : `Describing paused · ${of}`,
        button: "resume",
        bar,
      }
    case "waiting":
      return {
        kind: "text",
        text: p.still_loaded
          ? `Describing waits for segmentation · the model is still loaded in ${server}`
          : "Describing waits for segmentation",
        button: "pause",
        bar,
      }
    case "offline":
      return {
        kind: "text",
        text: "Describing paused · the model server isn't answering",
        button: "pause",
        bar,
      }
    case "idle":
      if (p.failed === 0) return null
      return {
        kind: "failures",
        text: `${count(p.failed)} ${p.failed === 1 ? "image" : "images"} couldn't be described`,
      }
  }
}

/** Whether Image ▸ Pause Describing is enabled: a pass exists, running or held. */
export const canPause = (s: DescribeState): boolean => s !== "idle"

/** The first-run question's text. `seconds` is present when the model has a kept rate. */
export function firstRunText(pending: number, seconds?: number): string {
  const n = `${count(pending)} ${pending === 1 ? "image" : "images"}`
  return seconds === undefined
    ? `Describe ${n}? It runs in the background, and the statusbar shows how long it needs once it has started.`
    : `Describe ${n}? It runs in the background and needs ${timeLeftText(seconds)}.`
}

/** The describe-again question's text. */
export function againText(described: number): string {
  return described === 1
    ? "1 of these is already described. Describe it again?"
    : `${count(described)} of these are already described. Describe them again?`
}

/**
 * The re-embed question's text, after the Search model changed. `keeps` is
 * the model whose vectors search uses until the new one has embedded every
 * description; without one, search knows only what is embedded so far.
 */
export function embedText(
  pending: number,
  model: string,
  keeps?: string | null
): string {
  const n = `${count(pending)} ${pending === 1 ? "description" : "descriptions"}`
  const until = keeps
    ? `Until then, search keeps using ${keeps}.`
    : "Until then, search by meaning finds only what is already embedded."
  return `Embed ${n} with ${model}? ${until}`
}

/**
 * The language question's text: how many described images lack German, and
 * the hours when the model has a kept rate (seconds already counts the calls
 * of each image).
 */
export function languageText(missing: number, seconds?: number): string {
  const n = `${count(missing)} ${missing === 1 ? "image" : "images"}`
  const question = `Describe ${n} in Deutsch too?`
  if (seconds === undefined) return question
  const time = timeLeftText(seconds)
  return `${question} ${time.charAt(0).toUpperCase()}${time.slice(1)}.`
}
