import { diagnosticCode } from '../../shared/diagnostics'
import { retryNetwork, rateLimit, type Throttle } from './flow-control'
import { getPreferences } from '../settings'
import { afterDownload, getDestination, rememberFolder, sanitizeFilename } from './destination'
import { writeJsonFileAtomic } from '../atomic'
import { app, BaseWindow, dialog, shell } from 'electron'
import { randomUUID } from 'crypto'
import path from 'path'
import fs from 'fs'
import type { BuiltinDownloadTask, DownloadProgress, DownloadOptions } from './types'
import { probeFile, createChunks, downloadPart, mergeChunks, RangeIgnored } from './multi-thread'

const TASKS_PATH = path.join(app.getPath('userData'), 'downloads.json')
const TEMP_DIR = path.join(app.getPath('userData'), 'download_temp')
const active = new Map<string, { controller: AbortController; done: Promise<void> }>()
let tasks: BuiltinDownloadTask[] = []
let damagedTasks: string | undefined
type ProgressCallback = (progress: DownloadProgress, progressOnly: boolean) => void
let globalProgressCallback: ProgressCallback | null = null
let rememberDownloads = (): boolean => true
const privateTasks = new Set<string>()

export function setProgressCallback(cb: ProgressCallback): void {
  globalProgressCallback = cb
}

function taskDirectory(id: string): string {
  if (!/^dl_\d+_[a-z0-9-]+$/.test(id)) throw new Error('无效下载任务')
  return path.join(TEMP_DIR, id)
}

function cleanChunks(id: string): void {
  try {
    fs.rmSync(taskDirectory(id), { recursive: true, force: true })
  } catch {
    /* best effort */
  }
}

function discardPausedPrivateChunks(): void {
  // These tasks have no disk record to resume from after exit. Never sweep the whole temp folder.
  for (const task of tasks) {
    if (!privateTasks.has(task.id) || task.status !== 'paused' || active.has(task.id)) continue
    const dir = taskDirectory(task.id)
    try {
      if (!fs.lstatSync(dir, { throwIfNoEntry: false })?.isDirectory()) continue
      for (const chunk of task.chunks) {
        try {
          fs.unlinkSync(chunk.tempPath)
        } catch {
          /* missing or locked chunk */
        }
      }
      fs.rmdirSync(dir) // Only remove an empty task directory.
    } catch {
      /* Keep unrelated files and allow shutdown to continue. */
    }
  }
}

const downloadStates: BuiltinDownloadTask['status'][] = [
  'pending',
  'downloading',
  'merging',
  'paused',
  'completed',
  'error'
]
function restoreTask(value: unknown): BuiltinDownloadTask | null {
  if (!value || typeof value !== 'object') return null
  const t = value as BuiltinDownloadTask
  if (
    typeof t.id !== 'string' ||
    !/^dl_\d+_[a-z0-9-]+$/.test(t.id) ||
    typeof t.url !== 'string' ||
    typeof t.savePath !== 'string' ||
    !path.isAbsolute(t.savePath) ||
    !Number.isSafeInteger(t.totalSize) ||
    t.totalSize < 0 ||
    !downloadStates.includes(t.status)
  )
    return null
  const threads =
    t.supportsRange && Number.isInteger(t.threads) && t.threads > 1 && t.threads <= 32
      ? t.threads
      : 1
  const chunks = createChunks(t.totalSize, threads, taskDirectory(t.id))
  // Never use persisted chunk paths or progress to decide which file to append to or remove.
  const status = ['pending', 'downloading', 'merging'].includes(t.status) ? 'paused' : t.status
  return {
    ...t,
    threads,
    status,
    chunks,
    speed: 0,
    filename: path.basename(t.savePath),
    downloadedSize:
      Number.isSafeInteger(t.downloadedSize) && t.downloadedSize >= 0 ? t.downloadedSize : 0,
    createdAt: Number.isFinite(t.createdAt) ? t.createdAt : 0,
    error: typeof t.error === 'string' ? t.error : null,
    referer: typeof t.referer === 'string' ? t.referer : '',
    userAgent: typeof t.userAgent === 'string' ? t.userAgent : '',
    validator: typeof t.validator === 'string' ? t.validator : ''
  }
}

export function initDownloadManager(shouldRemember: () => boolean = () => true): void {
  rememberDownloads = shouldRemember
  fs.mkdirSync(TEMP_DIR, { recursive: true })
  app.once('will-quit', discardPausedPrivateChunks)
  try {
    const data: unknown = JSON.parse(fs.readFileSync(TASKS_PATH, 'utf8'))
    const seen = new Set<string>()
    tasks = []
    if (!Array.isArray(data)) throw new Error('下载任务文件格式错误')
    for (const entry of data) {
      const task = restoreTask(entry)
      if (!task || seen.has(task.id)) {
        damagedTasks = TASKS_PATH + '.recovery-' + Date.now()
        continue
      }
      seen.add(task.id)
      tasks.push(task)
    }
  } catch (error) {
    tasks = []
    if ((error as NodeJS.ErrnoException).code !== 'ENOENT')
      damagedTasks = TASKS_PATH + '.recovery-' + Date.now()
  }
}

function saveTasks(): void {
  writeJsonFileAtomic(
    TASKS_PATH,
    tasks.filter((t) => !privateTasks.has(t.id)),
    damagedTasks
  )
  damagedTasks = undefined
}

function progressOf(
  task: Pick<BuiltinDownloadTask, 'status' | 'totalSize' | 'downloadedSize'>
): number {
  return task.status === 'completed'
    ? 100
    : task.totalSize > 0
      ? Math.min(100, Math.round((100 * task.downloadedSize) / task.totalSize))
      : 0
}

function notify(task: BuiltinDownloadTask, progressOnly = false): void {
  globalProgressCallback?.(
    {
      filename: path.basename(task.savePath),
      cancelled: task.error === '已取消',
      id: task.id,
      downloadedSize: task.downloadedSize,
      totalSize: task.totalSize,
      speed: task.speed,
      status: task.status,
      progress: progressOf(task),
      chunks: task.chunks.map(({ index, downloaded, status }) => ({ index, downloaded, status }))
    },
    progressOnly
  )
}

function stamp(file: string): string | null {
  try {
    const s = fs.lstatSync(file, { bigint: true })
    if (!s.isFile()) throw new Error('保存位置不是普通文件')
    return [s.dev, s.ino, s.size, s.mtimeNs, s.ctimeNs].join(':')
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return null
    throw error
  }
}

function headersFor(
  task: Pick<BuiltinDownloadTask, 'userAgent' | 'referer'>
): Record<string, string> {
  const headers: Record<string, string> = {}
  if (task.referer) headers.Referer = task.referer
  if (task.userAgent) headers['User-Agent'] = task.userAgent
  return headers
}

export async function startDownload(
  options: DownloadOptions,
  owner?: BaseWindow | null
): Promise<string> {
  const prefs = getPreferences()
  const {
    url,
    threads = prefs.downloader.defaultThreads,
    referer = '',
    userAgent = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36'
  } = options
  if (!['http:', 'https:'].includes(new URL(url).protocol))
    throw new Error('内置下载器只支持 HTTP(S) 地址')
  // Re-enabling history while the probe or save dialog is pending must not expose this request.
  const rememberAtStart = rememberDownloads()
  const info = await retryNetwork(prefs.personal.retries, new AbortController().signal, () =>
    probeFile(url, headersFor({ referer, userAgent }))
  )
  const filename = sanitizeFilename(options.filename || info.filename)
  let savePath = options.savePath
  const source = /^https?:/i.test(referer) ? referer : url
  if (!savePath) {
    const defaultPath = getDestination(source, filename, reservedPaths(), rememberAtStart)
    if (prefs.downloads.askBeforeDownload || options.prompt === true) {
      const settings = { defaultPath, filters: [{ name: '所有文件', extensions: ['*'] }] }
      const window = owner || BaseWindow.getFocusedWindow()
      const result = window
        ? await dialog.showSaveDialog(window, settings)
        : await dialog.showSaveDialog(settings)
      if (result.canceled || !result.filePath) throw new Error('用户取消下载')
      savePath = result.filePath
      if (rememberAtStart && rememberDownloads()) rememberFolder(source, savePath)
    } else savePath = defaultPath
  }
  if (!path.isAbsolute(savePath)) throw new Error('请选择绝对保存路径')
  const destination = path.resolve(savePath)
  const key = (name: string): string =>
    process.platform === 'win32' ? path.resolve(name).toLowerCase() : path.resolve(name)
  if (
    tasks.some(
      (t) =>
        key(t.savePath) === key(destination) &&
        ['downloading', 'merging', 'paused', 'pending'].includes(t.status)
    )
  ) {
    throw new Error('此文件已有下载任务')
  }
  const id = `dl_${Date.now()}_${randomUUID()}`
  const count =
    info.supportsRange && info.totalSize > 1024 * 1024 && Number.isInteger(threads)
      ? Math.max(1, Math.min(threads, 32))
      : 1
  const task: BuiltinDownloadTask = {
    id,
    url,
    filename,
    savePath: destination,
    totalSize: info.totalSize,
    downloadedSize: 0,
    status: 'pending',
    speed: 0,
    threads: count,
    supportsRange: info.supportsRange,
    chunks: createChunks(info.totalSize, count, taskDirectory(id)),
    createdAt: Date.now(),
    completedAt: null,
    error: null,
    referer,
    userAgent,
    validator: info.validator,
    destinationStamp: stamp(destination)
  }
  tasks.unshift(task)
  if (rememberAtStart && rememberDownloads()) {
    try {
      saveTasks()
    } catch (error) {
      tasks.shift()
      throw error
    }
  } else {
    privateTasks.add(id)
  }
  scheduleDownloads()
  if (task.status === 'pending') notify(task)
  return id
}

async function downloadChunks(
  task: BuiltinDownloadTask,
  headers: Record<string, string>,
  signal: AbortSignal,
  throttle?: Throttle
): Promise<void> {
  fs.mkdirSync(taskDirectory(task.id), { recursive: true })
  const group = new AbortController()
  const combined = AbortSignal.any([signal, group.signal])
  task.downloadedSize = 0
  const downloads = task.chunks.map(async (chunk) => {
    let existing =
      task.validator && fs.existsSync(chunk.tempPath) ? fs.statSync(chunk.tempPath).size : 0
    if (existing > chunk.end - chunk.start + 1) existing = 0
    chunk.downloaded = existing
    task.downloadedSize += existing
    if (existing < chunk.end - chunk.start + 1) {
      chunk.status = 'downloading'
      await downloadPart(
        task.url,
        headers,
        chunk.tempPath,
        combined,
        (bytes) => {
          task.downloadedSize += bytes
          chunk.downloaded += bytes
        },
        {
          start: chunk.start + existing,
          end: chunk.end,
          total: task.totalSize,
          validator: task.validator || ''
        },
        existing > 0,
        throttle
      )
    }
    chunk.status = 'completed'
  })
  try {
    await Promise.all(downloads)
  } catch (error) {
    group.abort()
    await Promise.allSettled(downloads)
    throw error
  }
}

export function reservedPaths(): string[] {
  return tasks
    .filter((t) => t.status !== 'completed' && t.status !== 'error')
    .map((t) => t.savePath)
}
export function scheduleDownloads(): void {
  const limit = getPreferences().downloader.maxConcurrent
  for (let i = tasks.length - 1; i >= 0 && active.size < limit; i--) {
    if (tasks[i].status === 'pending' && !active.has(tasks[i].id)) launch(tasks[i])
  }
}
function launch(task: BuiltinDownloadTask): void {
  const controller = new AbortController()
  task.status = 'downloading'
  task.error = null
  const done = execute(task, controller.signal).finally(() => {
    active.delete(task.id)
    scheduleDownloads()
  })
  active.set(task.id, { controller, done })
}

async function execute(task: BuiltinDownloadTask, signal: AbortSignal): Promise<void> {
  const headers = headersFor(task)
  let staged: string | undefined
  let lastBytes = task.downloadedSize,
    lastTime = Date.now()
  const timer = setInterval(() => {
    const now = Date.now()
    task.speed = Math.max(
      0,
      Math.round(((task.downloadedSize - lastBytes) * 1000) / Math.max(1, now - lastTime))
    )
    lastBytes = task.downloadedSize
    lastTime = now
    notify(task, true)
  }, 500)
  try {
    // Reserve a unique sibling so the final rename stays on the selected volume.
    const candidate = path.join(
      path.dirname(task.savePath),
      '.zhi-download-' + randomUUID() + '.part'
    )
    const handle = await fs.promises.open(candidate, 'wx', 0o600)
    staged = candidate
    await handle.close()
    notify(task)
    const prefs = getPreferences().personal
    const throttle = rateLimit(prefs.bandwidth)
    let ranged = task.threads > 1 || !!(task.supportsRange && task.totalSize && task.validator)
    await retryNetwork(
      prefs.retries,
      signal,
      async () => {
        if (ranged) {
          try {
            await downloadChunks(task, headers, signal, throttle)
          } catch (error) {
            if (!(error instanceof RangeIgnored) || signal.aborted) throw error
            // A server may advertise ranges but return the entire file. Fetch it exactly once.
            ranged = false
            task.threads = 1
            task.supportsRange = false
            task.chunks = createChunks(task.totalSize, 1, taskDirectory(task.id))
          }
        }
        if (!ranged) {
          task.downloadedSize = 0
          const chunk = task.chunks[0]
          chunk.downloaded = 0
          chunk.status = 'downloading'
          const size = await downloadPart(
            task.url,
            headers,
            candidate,
            signal,
            (bytes, total) => {
              if (total !== null) task.totalSize = total
              task.downloadedSize += bytes
              chunk.downloaded += bytes
            },
            undefined,
            false,
            throttle
          )
          task.totalSize = size
          chunk.status = 'completed'
        }
      },
      () => {
        task.speed = 0
        notify(task, true)
      }
    )
    if (ranged) {
      task.status = 'merging'
      notify(task)
      await mergeChunks(task.chunks, staged, signal)
    }
    signal.throwIfAborted()
    if (task.destinationStamp !== undefined && stamp(task.savePath) !== task.destinationStamp) {
      throw new Error('目标文件在下载期间已更改，请重新选择保存位置')
    }
    fs.renameSync(staged, task.savePath)
    staged = undefined
    task.status = 'completed'
    task.completedAt = Date.now()
    afterDownload(task.savePath)
  } catch (error) {
    if (!signal.aborted) {
      task.status = 'error'
      task.error = String(error)
    }
  } finally {
    clearInterval(timer)
    if (staged) {
      try {
        fs.rmSync(staged, { force: true })
      } catch {
        /* leave original destination alone */
      }
    }
    if (task.status !== 'paused') cleanChunks(task.id)
    task.speed = 0
    const ephemeral = privateTasks.has(task.id)
    if (task.status !== 'paused' && (ephemeral || !rememberDownloads())) {
      tasks = tasks.filter((entry) => entry !== task)
      privateTasks.delete(task.id)
    }
    notify(task)
    if (!ephemeral) {
      try {
        saveTasks()
      } catch (error) {
        console.warn('[downloads] 无法保存任务记录', diagnosticCode(error))
      }
    }
  }
}

export async function pauseDownload(id: string): Promise<boolean> {
  const run = active.get(id),
    task = getTask(id)
  if (task?.status === 'pending') {
    task.status = 'paused'
    notify(task)
    if (!privateTasks.has(id)) saveTasks()
    return true
  }
  if (!run || !task || task.status !== 'downloading') return false
  task.status = 'paused'
  run.controller.abort()
  await run.done
  return true
}

export async function resumeDownload(id: string): Promise<boolean> {
  const task = getTask(id)
  if (!task || task.status !== 'paused') return false
  await active.get(id)?.done
  if (task.status !== 'paused' || active.has(id) || !tasks.includes(task)) return false
  // Older versions wrote incomplete downloads to this path. Never delete that file on a failed resume.
  if (task.destinationStamp === undefined) task.destinationStamp = stamp(task.savePath)
  task.status = 'pending'
  notify(task)
  scheduleDownloads()
  return true
}

export async function cancelDownload(id: string): Promise<boolean> {
  const task = getTask(id)
  if (!task || !['paused', 'pending', 'downloading', 'merging'].includes(task.status)) return false
  task.status = 'error'
  task.error = '已取消'
  const run = active.get(id)
  if (run) {
    run.controller.abort()
    await run.done
  } else {
    cleanChunks(id)
    const ephemeral = privateTasks.delete(id)
    if (ephemeral || !rememberDownloads()) tasks = tasks.filter((entry) => entry !== task)
    notify(task)
    if (!ephemeral) saveTasks()
  }
  return true
}

export async function removeTask(id: string): Promise<boolean> {
  const task = getTask(id)
  if (!task) return false
  await cancelDownload(id)
  await active.get(id)?.done
  const index = tasks.indexOf(task)
  if (index === -1) return false
  tasks.splice(index, 1)
  try {
    saveTasks()
  } catch (error) {
    tasks.splice(index, 0, task)
    throw error
  }
  cleanChunks(id)
  return true
}

export type DownloadSummary = Omit<BuiltinDownloadTask, 'chunks' | 'validator' | 'destinationStamp'>

export function getTaskList(): (DownloadSummary & { progress: number })[] {
  return tasks.map((task) => ({
    id: task.id,
    url: task.url,
    filename: task.filename,
    savePath: task.savePath,
    status: task.status,
    progress: progressOf(task),
    totalSize: task.totalSize,
    downloadedSize: task.downloadedSize,
    speed: task.speed,
    threads: task.threads,
    supportsRange: task.supportsRange,
    createdAt: task.createdAt,
    completedAt: task.completedAt,
    error: task.error,
    referer: task.referer,
    userAgent: task.userAgent
  }))
}

export function getTask(id: string): BuiltinDownloadTask | null {
  return tasks.find((t) => t.id === id) || null
}

export function clearCompleted(): void {
  clearFinishedTasks(new Set(tasks.filter((t) => t.status === 'completed').map((t) => t.id)))
}

export function clearFinishedTasks(ids?: Set<string>): void {
  const previous = tasks
  tasks = tasks.filter(
    (t) => (t.status !== 'completed' && t.status !== 'error') || (ids && !ids.has(t.id))
  )
  if (tasks.length === previous.length) return
  try {
    saveTasks()
  } catch (error) {
    tasks = previous
    throw error
  }
}

export async function openFile(id: string): Promise<boolean> {
  const task = getTask(id)
  if (!task || task.status !== 'completed' || !fs.existsSync(task.savePath)) return false
  return !(await shell.openPath(task.savePath))
}

export function openFolder(id: string): boolean {
  const task = getTask(id)
  if (!task || !fs.existsSync(task.savePath)) return false
  shell.showItemInFolder(task.savePath)
  return true
}
