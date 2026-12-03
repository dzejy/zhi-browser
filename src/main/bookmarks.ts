import { BookmarkItem } from '../shared/types'
import { app } from 'electron'
import { join } from 'path'
import { randomUUID } from 'crypto'
import { readJsonFile, writeJSON } from './storage'

const BOOKMARKS_FILE = 'bookmarks.json'

let cache: BookmarkItem[] | null = null
let recoveryPath: string | undefined

function persistBookmarks(bookmarks: BookmarkItem[]): void {
  if (!writeJSON(BOOKMARKS_FILE, bookmarks, recoveryPath)) throw new Error('书签保存失败，请检查磁盘空间和目录权限')
  recoveryPath = undefined
  cache = bookmarks
}

function makeBookmarkId(url: string): string {
  return url
}

function normalizeBookmark(value: unknown): BookmarkItem | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const item = value as Partial<BookmarkItem>
  if (typeof item.url !== 'string' || !item.url.trim()) return null
  const url = item.url.trim()
  const title = typeof item.title === 'string' && item.title.trim() ? item.title.trim() : url

  return {
    id: typeof item.id === 'string' && item.id.trim() ? item.id : makeBookmarkId(url),
    url,
    title,
    favicon: typeof item.favicon === 'string' ? item.favicon : '',
    createdAt: typeof item.createdAt === 'number' ? item.createdAt : Date.now(),
    folder: typeof item.folder === 'string' && item.folder.trim() ? item.folder.trim() : '未分类'
  }
}

export function getBookmarks(): BookmarkItem[] {
  if (cache === null) {
    const file = join(app.getPath('userData'), 'browser-data', BOOKMARKS_FILE)
    let stored: unknown
    let damaged = false
    try {
      stored = readJsonFile(file)
      damaged = stored !== undefined && !Array.isArray(stored)
    } catch {
      damaged = true
    }
    const items = (Array.isArray(stored) ? stored : []).map(normalizeBookmark)
    const reserved = new Set(items.flatMap(item => item ? [item.id, item.url] : []))
    const seen = new Set<string>()
    cache = []
    for (const [i, item] of items.entries()) {
      if (!item) { damaged = true; continue }
      const id = item.id || item.url
      if (seen.has(id)) {
        // Older edits could leave two different titles with the same URL and ID.
        let recovered = `bookmark:recovered:${i}`
        while (reserved.has(recovered)) recovered += '-'
        item.id = recovered
        reserved.add(recovered)
        damaged = true
      }
      seen.add(item.id || item.url)
      cache.push(item)
    }
    if (damaged) recoveryPath = `${file}.recovery-${randomUUID()}`
  }
  return cache
}

export function addBookmark(item: Omit<BookmarkItem, 'createdAt'>): BookmarkItem {
  const bookmarks = getBookmarks()
  const url = item.url.trim()
  if (!url) throw new Error('请填写书签地址')
  const existing = bookmarks.find((b) => b.url === url)
  if (existing) return existing

  const newItem: BookmarkItem = {
    ...item,
    url,
    id: bookmarks.some(b => b.id === url) ? randomUUID() : makeBookmarkId(url),
    createdAt: Date.now(),
    folder: item.folder || '未分类'
  }
  persistBookmarks([newItem, ...bookmarks])
  return newItem
}

function findBookmark(bookmarks: BookmarkItem[], id: string): BookmarkItem | undefined {
  return bookmarks.find(item => item.id === id) || bookmarks.find(item => item.url === id)
}

export function removeBookmark(id: string): void {
  removeBookmarks([id])
}

export function updateBookmark(
  id: string,
  updates: { title?: string; url?: string; folder?: string; favicon?: string }
): BookmarkItem[] {
  const bookmarks = getBookmarks()
  const current = findBookmark(bookmarks, id)
  if (!current) throw new Error('书签已不存在，请刷新列表')
  const nextUrl = updates.url?.trim() || current.url
  if (nextUrl !== current.url && bookmarks.some(b => b !== current && b.url === nextUrl)) {
    throw new Error('此地址已存在于书签中，请使用其他地址')
  }
  const nextTitle = updates.title?.trim() || current.title || nextUrl
  const nextFolder = updates.folder?.trim() || current.folder || '未分类'

  const updated = [...bookmarks]
  updated[bookmarks.indexOf(current)] = {
    ...current,
    id: nextUrl === current.url || bookmarks.some(b => b !== current && b.id === nextUrl)
      ? current.id : makeBookmarkId(nextUrl),
    title: nextTitle,
    url: nextUrl,
    folder: nextFolder,
    favicon: updates.favicon ?? current.favicon
  }
  persistBookmarks(updated)
  return updated
}

export function clearBookmarks(): void {
  persistBookmarks([])
}

export function isBookmarked(url: string): boolean {
  return getBookmarks().some((b) => b.url === url)
}

export function addManagedBookmark(entry: {
  url: string
  title: string
  folder?: string
  favicon?: string
}): BookmarkItem {
  return addBookmark({
    id: makeBookmarkId(entry.url),
    url: entry.url,
    title: entry.title,
    favicon: entry.favicon || '',
    folder: entry.folder || '未分类'
  })
}

export function removeBookmarks(ids: string[]): void {
  const bookmarks = getBookmarks()
  const byId = new Map(bookmarks.map(item => [item.id, item]))
  const byUrl = new Map<string, BookmarkItem>()
  for (const item of bookmarks) if (!byUrl.has(item.url)) byUrl.set(item.url, item)
  const selected = new Set(ids.map(id => byId.get(id) || byUrl.get(id)).filter(item => !!item))
  if (selected.size) persistBookmarks(bookmarks.filter(item => !selected.has(item)))
}

export function getBookmarkFolders(): string[] {
  return [...new Set(getBookmarks().map((bookmark) => bookmark.folder || '未分类'))]
}

export function getManagedBookmarks(options?: {
  folder?: string
  search?: string
}): BookmarkItem[] {
  let results = [...getBookmarks()]
  if (options?.folder) {
    results = results.filter((bookmark) => (bookmark.folder || '未分类') === options.folder)
  }
  if (options?.search) {
    const keyword = options.search.toLowerCase()
    results = results.filter(
      (bookmark) =>
        bookmark.title.toLowerCase().includes(keyword) ||
        bookmark.url.toLowerCase().includes(keyword)
    )
  }
  return results
}

export function searchBookmarks(keyword: string): BookmarkItem[] {
  return getManagedBookmarks({ search: keyword }).slice(0, 50)
}

export function getBookmarksForAI(
  query: string
): Array<{ title: string; url: string; folder: string }> {
  const lower = query.toLowerCase()
  return getBookmarks()
    .filter(
      (bookmark) =>
        bookmark.title.toLowerCase().includes(lower) || bookmark.url.toLowerCase().includes(lower)
    )
    .slice(0, 20)
    .map((bookmark) => ({
      title: bookmark.title,
      url: bookmark.url,
      folder: bookmark.folder || '未分类'
    }))
}
