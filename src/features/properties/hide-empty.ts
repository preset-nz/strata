// View > Hide Empty Properties. facets has no hide-by-value, so the pane
// registers a second scope whose schema holds only the rows with something
// to show, and facets draws that.

import { getScope, type PropertySchema, registerScope } from "@preset.nz/facets"
import { usePersistedState } from "@preset.nz/preferences"

export const HIDE_EMPTY_KEY = "strata.properties.hideEmpty"

/** Whether the setting is on, and its toggle. Off until the user ticks it. */
export function useHideEmpty(): [boolean, () => void] {
  const [hide, setHide] = usePersistedState<boolean>(HIDE_EMPTY_KEY, false)
  return [hide, () => setHide((prev) => !prev)]
}

/**
 * Nothing recorded: null, missing, "", or a list holding nothing else (an
 * unknown width and height arrive as `[null, null]`). 0 and false are values.
 */
export function isEmptyValue(value: unknown): boolean {
  if (value == null || value === "") return true
  return Array.isArray(value) && value.every(isEmptyValue)
}

/**
 * The schema without its empty rows, and without the groups that leaves with
 * none. A field marked `editable` stays when empty, so it can be filled in.
 */
export function filledSchema(
  schema: PropertySchema,
  values: Record<string, unknown>
): PropertySchema {
  const groups = schema.groups.flatMap((group) => {
    const rows = group.rows.flatMap((row) => {
      const fields = (Array.isArray(row) ? row : [row]).filter(
        (field) =>
          !("path" in field) ||
          field.path === undefined ||
          ("editable" in field && field.editable === true) ||
          !isEmptyValue(values[field.path])
      )
      return fields.length > 0 ? [fields] : []
    })
    return rows.length > 0 ? [{ ...group, rows }] : []
  })
  return { ...schema, groups }
}

/**
 * The label column of the whole schema, by facets' own rule. Without it the
 * column would be fitted to the rows left and shift from image to image.
 */
export function fullLabelWidth(schema: PropertySchema): string {
  const longest = schema.groups
    .flatMap((g) => g.rows)
    .flat()
    .reduce((n, f) => Math.max(n, (f.label ?? f.id).length), 0)
  return `${Math.min(16, Math.max(8, longest))}ch`
}

/**
 * Registers `key`'s scope again with only the rows these values fill, and
 * returns what `PropertyPanel` needs to draw it.
 */
export function filledScope(
  key: string,
  selection: unknown,
  ctx: unknown
): { scopeKey: string; labelWidth: string } | null {
  const scope = getScope(key)
  if (!scope) return null
  const scopeKey = `${key}:filled`
  const values = scope.read(selection, ctx) as Record<string, unknown>
  registerScope(scopeKey, {
    ...scope,
    schema: filledSchema(scope.schema, values),
  })
  return { scopeKey, labelWidth: fullLabelWidth(scope.schema) }
}
