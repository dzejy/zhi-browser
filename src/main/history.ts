import type { HistoryOptions } from '../shared/ipc'
import { Worker } from 'node:worker_threads'
import { randomUUID } from 'node:crypto'
import { join } from 'node:path'
import type { HistoryItem } from '../shared/types'
import { getPreferences, getUserDataPath } from './settings'
import type { HistoryQuery, HistoryReply, HistoryPage } from './history/protocol'

let worker: Worker | null = null
let sequence = 0
const pending = new Map<number, (reply: HistoryReply) => void>()

function start(): Worker {
  if (worker) return worker
  const service = new Worker(join(__dirname, 'history-worker.js'), {
    workerData: { directory: getUserDataPath() }
  })
  worker = service
  service.on('message', (reply: HistoryReply) => pending.get(reply.seq)?.(reply))
  const stop = (): void => {
    if (worker !== service) return
    worker = null
    for (const [seq, finish] of pending) finish({ seq, failed: true })
  }
  service.once('error', stop)
  service.once('exit', stop)
  return service
}

function request<T extends number | HistoryPage>(query: HistoryQuery): Promise<T> {
  return new Promise((resolve, reject) => {
    const service = start()
    const seq = ++sequence
    const fail = (): void => pending.get(seq)?.({ seq, failed: true })
    const timeout = setTimeout(() => {
      fail()
      void service.terminate().catch(warn)
    }, 30000)
    pending.set(seq, (reply) => {
      clearTimeout(timeout)
      pending.delete(seq)
      if (reply.failed)
        reject(new Error('无法读写历史记录，原有资料已保留。请检查本地存储后重试。'))
      else resolve(reply.result as T)
    })
    try {
      service.postMessage({ seq, query })
    } catch {
      // Synchronous transfer failures must not leave a timer that later kills
      // a healthy worker with unrelated writes in flight.
      fail()
    }
  })
}

export async function closeHistory(): Promise<void> {
  const service = worker
  if (!service) return
  try {
    await request({ action: 'close' })
  } finally {
    await service.terminate()
  }
}

export async function getHistory(limit?: number, search?: string): Promise<HistoryItem[]> {
  return (await request<HistoryPage>({ action: 'page', limit, search })).items
}

function warn(): void {
  console.warn('[history] 无法保存浏览记录，请检查本地存储')
}

export function addHistory(url: string, title: string, favicon = ''): string | undefined {
  if (!getPreferences().advanced.saveHistory || !/^(https?:|file:)/i.test(url)) return
  const id = randomUUID()
  const item = {
    id,
    url,
    title: title === url || title === '新标签页' ? '' : title,
    visitedAt: Date.now(),
    favicon
  }
  void request({ action: 'visit', item }).catch(warn)
  return id
}

// A metadata event cannot create a visit, move it, or affect a later visit to the same URL.
export function updateHistory(id: string | undefined, title?: string, favicon?: string): void {
  if (!id || !getPreferences().advanced.saveHistory) return
  void request({ action: 'update', id, title, favicon }).catch(warn)
}

export function clearHistory(): Promise<number> {
  return request({ action: 'clear' })
}
export function removeHistoryEntry(id: string): Promise<number> {
  return removeHistoryEntries([id])
}
export function removeHistoryEntries(ids: string[]): Promise<number> {
  if (!Array.isArray(ids) || ids.length > 100000 || ids.some((id) => typeof id !== 'string' || !id))
    return Promise.resolve(0)
  return request({ action: 'delete', ids })
}

export function getHistoryPage(options?: HistoryOptions): Promise<HistoryPage> {
  return request({
    action: 'page',
    limit: options?.limit ?? 100,
    offset: options?.offset,
    search: options?.search,
    since: options?.since,
    before: options?.before
  })
}

export function searchHistory(keyword: string): Promise<HistoryItem[]> {
  return getHistory(50, keyword)
}

export async function getHistoryForAI(
  query: string
): Promise<Array<{ title: string; url: string; time: string }>> {
  return (await getHistory(20, query)).map((item) => ({
    title: item.title,
    url: item.url,
    time: new Date(item.visitedAt).toLocaleString('zh-CN')
  }))
}
