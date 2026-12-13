import type { LocalMetrics } from './local-metrics'
import type { BookmarkItem, HistoryItem } from './types'

export type BookmarkPatch = Partial<Pick<BookmarkItem, 'title' | 'url' | 'folder' | 'favicon'>>
export type SaveResult = { success: true; error?: never } | { success: false; error: string }
export interface HistoryOptions {
  limit?: number
  offset?: number
  search?: string
  since?: number
  before?: number
}
export interface HistoryPage {
  items: HistoryItem[]
  total: number
  recovery?: 'legacy' | 'sqlite'
}
export interface ManagementRequests {
  'history:getAll': (options?: HistoryOptions) => HistoryPage
  'bookmarks:update': (id: string, updates: BookmarkPatch) => SaveResult
  'metrics:read': () => LocalMetrics | null
  'metrics:clear': () => boolean
  'metrics:click': () => void
}
export type RequestKey = keyof ManagementRequests
export type RequestArgs<K extends RequestKey> = Parameters<ManagementRequests[K]>
export type RequestResult<K extends RequestKey> = ReturnType<ManagementRequests[K]>
