import { HistoryItem } from '../shared/types'
import { readJSON, writeJSON } from './storage'
import { getSettings } from './settings'

const HISTORY_FILE = 'history.json'
const MAX_HISTORY = 10000

let cache: HistoryItem[] | null = null

function makeHistoryId(url: string, visitedAt: number): string {
  return `${visitedAt}:${url}`
}

function normalizeHistoryItem(value: unknown): HistoryItem | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const item = value as Partial<HistoryItem>
  if (typeof item.url !== 'string' || !item.url.trim()) return null
  const url = item.url.trim()
  const visitedAt = typeof item.visitedAt === 'number' ? item.visitedAt : Date.now()
  const title = typeof item.title === 'string' && item.title.trim() ? item.title.trim() : url

  return {
    id: typeof item.id === 'string' && item.id.trim() ? item.id : makeHistoryId(url, visitedAt),
    url,
    title,
    visitedAt,
    favicon: typeof item.favicon === 'string' ? item.favicon : ''
  }
}

export function getHistory(limit?: number, query?: string): HistoryItem[] {
  if (cache === null) {
    const stored = readJSON<unknown>(HISTORY_FILE, [])
    cache = (Array.isArray(stored) ? stored : [])
      .map(normalizeHistoryItem)
      .filter((item): item is HistoryItem => item !== null)
  }
  let results = cache
  if (query) {
    const q = query.toLowerCase()
    results = results.filter(
      (h) => h.url.toLowerCase().includes(q) || h.title.toLowerCase().includes(q)
    )
  }
  if (limit && limit > 0) {
    results = results.slice(0, limit)
  }
  return results
}

export function addHistory(url: string, title: string, favicon = ''): void {
  if (!getSettings().saveHistory) return
  if (!url || url === 'about:blank') return

  const history = getHistory()
  const previous = history.find(item => item.url === url)
  const visitedAt = Date.now()
  const betterTitle = title && title !== 'New Tab' && title !== '新标签页' && title !== url
    ? title : previous?.title || title || url
  const latest = {
    id: makeHistoryId(url, visitedAt), url, title: betterTitle, visitedAt,
    favicon: favicon || previous?.favicon || ''
  }
  // Navigation is fire-and-forget. Keep the previous list if storage is unavailable.
  const next = [latest, ...history.filter(item => item.url !== url)].slice(0, MAX_HISTORY)
  if (writeJSON(HISTORY_FILE, next)) cache = next
}

function saveDeletion(next: HistoryItem[]): void {
  if (!writeJSON(HISTORY_FILE, next)) throw new Error('无法保存历史记录，请检查本地存储后重试')
  cache = next
}

export function clearHistory(): void {
  saveDeletion([])
}

export function removeHistoryEntry(id: string): void {
  saveDeletion(getHistory().filter(item => item.id !== id && item.url !== id))
}

export function getHistoryPage(options?: { limit?: number; offset?: number; search?: string }): {
  items: HistoryItem[]
  total: number
} {
  const results = getHistory(undefined, options?.search)
  const offset = Math.max(0, options?.offset || 0)
  const limit = Math.max(1, options?.limit || 100)

  return {
    items: results.slice(offset, offset + limit),
    total: results.length
  }
}

export function removeHistoryEntries(ids: string[]): boolean {
  const idSet = new Set(ids)
  const history = getHistory()
  saveDeletion(history.filter((item) => !idSet.has(item.id || '') && !idSet.has(item.url)))
  return true
}

export function searchHistory(keyword: string): HistoryItem[] {
  return getHistory(50, keyword)
}

export function getHistoryForAI(
  query: string
): Array<{ title: string; url: string; time: string }> {
  const lower = query.toLowerCase()
  const results = getHistory()
    .filter(
      (item) => item.title.toLowerCase().includes(lower) || item.url.toLowerCase().includes(lower)
    )
    .slice(0, 20)

  return results.map((item) => ({
    title: item.title,
    url: item.url,
    time: new Date(item.visitedAt).toLocaleString('zh-CN')
  }))
}
