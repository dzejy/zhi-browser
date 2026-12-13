import type { HistoryItem } from '../../shared/types'

function makeHistoryId(url: string, visitedAt: number): string {
  return `${visitedAt}:${url}`
}

function normalizeHistoryItem(value: unknown): HistoryItem | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const item = value as Partial<HistoryItem>
  if (typeof item.url !== 'string' || !item.url.trim()) return null
  const url = item.url.trim()
  const visitedAt =
    typeof item.visitedAt === 'number' && Number.isFinite(new Date(item.visitedAt).getTime())
      ? item.visitedAt
      : 0
  const title = typeof item.title === 'string' && item.title.trim() ? item.title.trim() : url

  return {
    id: typeof item.id === 'string' && item.id.trim() ? item.id : makeHistoryId(url, visitedAt),
    url,
    title,
    visitedAt,
    favicon: typeof item.favicon === 'string' ? item.favicon : ''
  }
}

export function normalizeHistory(stored: unknown): HistoryItem[] {
  const cache = (Array.isArray(stored) ? stored : [])
    .map(normalizeHistoryItem)
    .filter((item): item is HistoryItem => item !== null)
  // Keep older, duplicated IDs independently addressable until the next successful write.
  const reserved = new Set(cache.flatMap((item) => [item.id, item.url]))
  const seen = new Set<string>()
  for (const [index, item] of cache.entries()) {
    let id = item.id || makeHistoryId(item.url, item.visitedAt)
    if (seen.has(id)) {
      id = `history:recovered:${index}`
      while (reserved.has(id)) id += '-'
      reserved.add(id)
      item.id = id
    }
    seen.add(id)
  }
  return cache
}
