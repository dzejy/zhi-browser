export const RENDERER_ENTRY_ARGUMENT = '--zhi-ui-entry='

// Query parameters and hash select internal panels. The document itself must match.
export function matchesRendererEntry(url: string, entry: string): boolean {
  try {
    const actual = new URL(url)
    const expected = new URL(entry)
    for (const value of [actual, expected]) {
      value.search = ''
      value.hash = ''
    }
    return actual.href === expected.href
  } catch {
    return false
  }
}
