import type { BrowserState, DownloadItem, TabState } from './types'

export type ChangeSet<T> = { order?: string[]; changed: T[] }
export type BrowserDelta = {
  revision: number
  activeTabId?: string
  tabs?: ChangeSet<TabState>
  downloads?: ChangeSet<DownloadItem>
  recentlyClosed?: BrowserState['recentlyClosed']
  findState?: BrowserState['findState']
}
export const emptyState: BrowserState = {
  revision: 0,
  tabs: [],
  activeTabId: '',
  findState: null,
  downloads: [],
  recentlyClosed: []
}
function same<T extends object>(before: T, after: T): boolean {
  if (before === after) return true
  const keys = Object.keys(after) as (keyof T)[]
  return (
    Object.keys(before).length === keys.length &&
    keys.every((k) => Object.hasOwn(before, k) && Object.is(before[k], after[k]))
  )
}
function diff<T extends { id: string }>(before: T[], after: T[]): ChangeSet<T> | undefined {
  const index = new Map(before.map((item) => [item.id, item]))
  let reordered = after.length !== before.length
  const changed = after.filter((item, i) => {
    if (item.id !== before[i]?.id) reordered = true
    const old = index.get(item.id)
    return !old || !same(old, item)
  })
  if (reordered) return { order: after.map((item) => item.id), changed }
  return changed.length ? { changed } : undefined
}
export function changes(before: BrowserState, after: BrowserState): BrowserDelta | null {
  const delta: BrowserDelta = { revision: (before.revision || 0) + 1 }
  if (after.activeTabId !== before.activeTabId) delta.activeTabId = after.activeTabId
  if (
    after.recentlyClosed.length !== before.recentlyClosed.length ||
    after.recentlyClosed.some((item, i) => !same(before.recentlyClosed[i], item))
  )
    delta.recentlyClosed = after.recentlyClosed
  if (
    before.findState && after.findState
      ? !same(before.findState, after.findState)
      : before.findState !== after.findState
  )
    delta.findState = after.findState
  const tabs = diff(before.tabs, after.tabs)
  const downloads = diff(before.downloads, after.downloads)
  if (tabs) delta.tabs = tabs
  if (downloads) delta.downloads = downloads
  return Object.keys(delta).length === 1 ? null : delta
}
function merge<T extends { id: string }>(before: T[], delta?: ChangeSet<T>): T[] {
  if (!delta) return before
  const items = new Map((delta.order ? before : []).map((item) => [item.id, item]))
  for (const item of delta.changed) items.set(item.id, item)
  return delta.order
    ? delta.order.flatMap((id) => items.get(id) ?? [])
    : before.map((item) => items.get(item.id) ?? item)
}
export function applyChanges(before: BrowserState, delta: BrowserDelta): BrowserState {
  return {
    ...before,
    ...delta,
    tabs: merge(before.tabs, delta.tabs),
    downloads: merge(before.downloads, delta.downloads)
  }
}
