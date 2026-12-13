import type { HistoryItem } from '../../shared/types'
import type { HistoryOptions, HistoryPage } from '../../shared/ipc'
export type { HistoryPage }

export type HistoryQuery =
  | ({ action: 'page' } & HistoryOptions)
  | { action: 'visit'; item: HistoryItem }
  | { action: 'update'; id: string; title?: string; favicon?: string }
  | { action: 'delete'; ids: string[] }
  | { action: 'clear' }
  | { action: 'close' }
  | { action: 'check' }

export interface HistoryMessage {
  seq: number
  query: HistoryQuery
}
export interface HistoryReply {
  seq: number
  result?: number | HistoryPage
  failed?: boolean
}
