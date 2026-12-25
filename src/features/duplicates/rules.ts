/** The rail's To review row: there only while something waits, and open while
 * the grid shows the waiting images. With none left it closes, which puts the
 * grid back on the library. */
export function reviewRow(
  waiting: number,
  reviewing: boolean
): { shown: boolean; open: boolean } {
  const shown = waiting > 0
  return { shown, open: shown && reviewing }
}

/** The image to select once a decision has taken `selected` out of the grid:
 * the one that moves into its place, else the one before. `null` when the
 * selection stays where it is, or nothing is left. */
export function nextAfter(
  grid: string[],
  removed: string[],
  selected: string
): string | null {
  const at = grid.indexOf(selected)
  if (at < 0 || !removed.includes(selected)) return null
  const stays = (id: string) => !removed.includes(id)
  return (
    grid.slice(at + 1).find(stays) ??
    grid.slice(0, at).reverse().find(stays) ??
    null
  )
}
