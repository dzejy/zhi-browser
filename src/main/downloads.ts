import {
  getDestination,
  rememberFolder,
  reserveNative,
  afterDownload,
  clearRememberedFolders
} from './downloader/destination'
import { DownloadItem as AppDownloadItem } from '../shared/types'
import { shell, session, DownloadItem } from 'electron'
import { readJSON, writeJSON } from './storage'
import { getSettings } from './settings'
import { existsSync } from 'fs'
import { basename } from 'path'
import {
  type DownloadSummary,
  cancelDownload,
  clearFinishedTasks,
  getTask,
  getTaskList,
  reservedPaths,
  pauseDownload,
  resumeDownload
} from './downloader/download-manager'

const DOWNLOADS_FILE = 'downloads.json'

const activeDownloads: Map<
  string,
  { item: DownloadItem; appItem: AppDownloadItem; hidden: boolean }
> = new Map()
let completedDownloads: AppDownloadItem[] = []
let onUpdateCallback: ((item: AppDownloadItem, started?: boolean) => void) | null = null
let onCompletedCallback: ((item: AppDownloadItem) => void) | null = null

const DOWNLOAD_STATES: AppDownloadItem['state'][] = [
  'progressing',
  'completed',
  'cancelled',
  'interrupted'
]

export function setOnDownloadUpdate(cb: (item: AppDownloadItem, started?: boolean) => void): void {
  onUpdateCallback = cb
}

export function setOnDownloadCompleted(cb: (item: AppDownloadItem) => void): void {
  onCompletedCallback = cb
}

export function getDownloads(): AppDownloadItem[] {
  const active = [...activeDownloads.values()].filter((d) => !d.hidden).map((d) => d.appItem)
  const builtin = getTaskList().map(toDownloadItem)
  return [...active, ...completedDownloads, ...builtin]
}

function toDownloadItem(task: DownloadSummary): AppDownloadItem {
  const result: AppDownloadItem = {
    id: task.id,
    filename: basename(task.savePath) || task.filename,
    url: task.url,
    totalBytes: task.totalSize,
    receivedBytes: task.downloadedSize,
    state: 'progressing',
    savePath: task.savePath,
    startedAt: task.createdAt,
    speed: task.speed
  }
  if (task.status === 'completed') result.state = 'completed'
  else if (task.status === 'error') {
    result.state = task.error === '已取消' ? 'cancelled' : 'interrupted'
    result.error = task.error || undefined
  } else result.phase = task.status
  return result
}

export function loadCompletedDownloads(): void {
  const stored = readJSON<unknown>(DOWNLOADS_FILE, [])
  completedDownloads = (Array.isArray(stored) ? stored : [])
    .map(normalizeDownload)
    .filter((item): item is AppDownloadItem => item !== null)
}

function normalizeDownload(value: unknown): AppDownloadItem | null {
  if (!value || typeof value !== 'object') return null
  const item = value as Partial<AppDownloadItem>
  if (typeof item.id !== 'string' || !item.id.trim() || item.id.startsWith('dl_')) return null
  // Chromium cannot resume a DownloadItem after a restart.
  const state =
    item.state && item.state !== 'progressing' && DOWNLOAD_STATES.includes(item.state)
      ? item.state
      : 'interrupted'

  return {
    id: item.id,
    filename:
      typeof item.filename === 'string' && item.filename.trim() ? item.filename : 'download',
    url: typeof item.url === 'string' ? item.url : '',
    totalBytes: typeof item.totalBytes === 'number' ? item.totalBytes : 0,
    receivedBytes: typeof item.receivedBytes === 'number' ? item.receivedBytes : 0,
    state,
    savePath: typeof item.savePath === 'string' ? item.savePath : '',
    startedAt: typeof item.startedAt === 'number' ? item.startedAt : Date.now()
  }
}

function saveCompletedDownloads(): void {
  if (!getSettings().saveDownloadsHistory) return
  writeJSON(DOWNLOADS_FILE, completedDownloads.slice(0, 100)) // keep last 100
}

export function setupDownloadHandler(onError?: (text: string) => void): void {
  session.defaultSession.on('will-download', (event, item, webContents) => {
    if (event.defaultPrevented) return
    const settings = getSettings()
    const autoSave = !settings.askWhereToSaveBeforeDownloading
    const source = webContents?.getURL()
    const referring = source && /^https?:/i.test(source) ? source : item.getURL()
    const id = Date.now().toString(36) + Math.random().toString(36).slice(2, 6)
    try {
      const file = getDestination(
        referring,
        item.getFilename(),
        reservedPaths(),
        settings.saveDownloadsHistory
      )
      if (autoSave) {
        item.setSavePath(file)
        reserveNative(id, file)
      } else item.setSaveDialogOptions({ title: '保存文件', defaultPath: file })
    } catch {
      event.preventDefault()
      onError?.('下载目录不可用，请检查文件夹和可用空间')
      return
    }

    const appItem: AppDownloadItem = {
      id,
      filename: item.getFilename(),
      url: item.getURL(),
      totalBytes: item.getTotalBytes(),
      receivedBytes: 0,
      state: 'progressing',
      phase: 'downloading',
      savePath: item.getSavePath() || '',
      startedAt: Date.now()
    }

    const active = { item, appItem, hidden: false }
    activeDownloads.set(id, active)

    item.on('updated', (_event, state) => {
      appItem.receivedBytes = item.getReceivedBytes()
      appItem.totalBytes = item.getTotalBytes()
      appItem.savePath = item.getSavePath()
      if (appItem.savePath) appItem.filename = basename(appItem.savePath)
      appItem.speed = item.getCurrentBytesPerSecond()
      appItem.phase = item.isPaused()
        ? 'paused'
        : state === 'interrupted'
          ? 'interrupted'
          : 'downloading'
      appItem.state = state === 'interrupted' ? 'interrupted' : 'progressing'
      if (!active.hidden) onUpdateCallback?.(appItem)
    })

    item.once('done', (_event, state) => {
      appItem.receivedBytes = item.getReceivedBytes()
      appItem.totalBytes = item.getTotalBytes()
      appItem.savePath = item.getSavePath()
      if (appItem.savePath) appItem.filename = basename(appItem.savePath)
      delete appItem.phase
      delete appItem.speed
      appItem.state =
        state === 'completed' ? 'completed' : state === 'cancelled' ? 'cancelled' : 'interrupted'

      activeDownloads.delete(id)
      reserveNative(id, '')
      if (active.hidden) return
      if (settings.saveDownloadsHistory && getSettings().saveDownloadsHistory) {
        completedDownloads.unshift(appItem)
        completedDownloads.length = Math.min(100, completedDownloads.length)
        saveCompletedDownloads()
      }
      onUpdateCallback?.(appItem)
      if (appItem.state === 'completed') {
        if (!autoSave && settings.saveDownloadsHistory && appItem.savePath)
          rememberFolder(referring, appItem.savePath)
        if (appItem.savePath) afterDownload(appItem.savePath)
        onCompletedCallback?.(appItem)
      }
    })

    onUpdateCallback?.(appItem, true)
  })
}

export async function controlDownload(
  id: string,
  action: 'pause' | 'resume' | 'cancel'
): Promise<boolean> {
  if (action !== 'pause' && action !== 'resume' && action !== 'cancel') return false
  if (getTask(id)) {
    if (action === 'pause') return pauseDownload(id)
    if (action === 'resume') return resumeDownload(id)
    return cancelDownload(id)
  }
  const active = activeDownloads.get(id)
  if (!active || active.hidden) return false
  const { item, appItem } = active
  if (action === 'cancel') {
    item.cancel()
    return true
  }
  if (action === 'pause') {
    if (appItem.phase !== 'downloading') return false
    item.pause()
  } else {
    if (!item.isPaused() && !item.canResume()) return false
    item.resume()
  }
  if (activeDownloads.has(id)) {
    appItem.phase = item.isPaused() ? 'paused' : 'downloading'
    appItem.speed = 0
    onUpdateCallback?.(appItem)
  }
  return true
}

function findDownload(downloadId: string): AppDownloadItem | undefined {
  const builtin = getTask(downloadId)
  if (builtin) return toDownloadItem(builtin)
  return (
    activeDownloads.get(downloadId)?.appItem || completedDownloads.find((d) => d.id === downloadId)
  )
}

export async function openDownloadFile(downloadId: string): Promise<void> {
  const download = findDownload(downloadId)
  if (download?.state !== 'completed' || !download.savePath || !existsSync(download.savePath)) {
    throw new Error('文件可能已移动或删除')
  }
  if (await shell.openPath(download.savePath)) throw new Error('系统无法打开此文件')
}

export function showInFolder(downloadId: string): void {
  const download = findDownload(downloadId)
  if (download?.state !== 'completed' || !download.savePath || !existsSync(download.savePath)) {
    throw new Error('文件可能已移动或删除')
  }
  shell.showItemInFolder(download.savePath)
}

export function showDownloadInFolder(downloadId: string): void {
  showInFolder(downloadId)
}

export function removeDownload(downloadId: string): void {
  const active = activeDownloads.get(downloadId)
  if (active) {
    active.hidden = true
    return
  }
  const next = completedDownloads.filter((d) => d.id !== downloadId)
  if (!writeJSON(DOWNLOADS_FILE, next)) throw new Error('下载记录未能保存')
  completedDownloads = next
}

export function clearDownloads(ids?: string[]): void {
  if (ids !== undefined && (!Array.isArray(ids) || ids.some((id) => typeof id !== 'string'))) {
    throw new Error('无效下载记录')
  }
  const selected = ids ? new Set(ids) : undefined
  const remaining = selected ? completedDownloads.filter((item) => !selected.has(item.id)) : []
  if (remaining.length !== completedDownloads.length) {
    if (!writeJSON(DOWNLOADS_FILE, remaining)) throw new Error('下载记录未能清除')
    completedDownloads = remaining
  }
  clearFinishedTasks(selected)
  if (!selected) clearRememberedFolders()
}
