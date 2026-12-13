import { app } from 'electron'
import { join as joinPath } from 'node:path'
import { existsSync, readFileSync, rmSync } from 'node:fs'
import { randomUUID } from 'node:crypto'
import { actions, type LocalMetrics, type MetricAction } from '../shared/local-metrics'
import { writeJsonFileAtomic } from './atomic'
import { registerManagement } from './trusted-renderer'

const blank = (): LocalMetrics => ({
  clicks: 0,
  use: {},
  starts: 0,
  startupMs: 0,
  loads: 0,
  loadTotalMs: 0,
  loadMaxMs: 0,
  failures: 0,
  crashes: 0,
  peakMemoryMiB: 0,
  lastMemoryMiB: 0
})
const toCount = (n: unknown): number =>
  typeof n === 'number' && Number.isSafeInteger(n) && n >= 0 ? n : 0
let stats = blank()
let active = false
let privateMode = (): boolean => true
let timer: ReturnType<typeof setInterval> | undefined
let file = ''
let recovery: string | undefined

function recordable(): boolean {
  return active && !privateMode()
}
function read(): void {
  stats = blank()
  recovery = undefined
  if (!existsSync(file)) return
  try {
    const data = JSON.parse(readFileSync(file, 'utf8')) as LocalMetrics
    for (const key of Object.keys(stats) as Array<keyof LocalMetrics>) {
      if (key !== 'use') stats[key] = toCount(data[key])
    }
    for (const action of Object.keys(actions) as MetricAction[]) {
      const count = toCount(data.use?.[action])
      if (count) stats.use[action] = count
    }
  } catch {
    recovery = file + '.recovery-' + randomUUID()
  }
}
function memorySample(): void {
  if (!recordable()) return
  const sum = app
    .getAppMetrics()
    .reduce((n, entry) => n + (entry.memory.privateBytes ?? entry.memory.workingSetSize), 0)
  stats.lastMemoryMiB = Math.round(sum / 1024)
  stats.peakMemoryMiB = Math.max(stats.lastMemoryMiB, stats.peakMemoryMiB)
}
export function flushMetrics(): void {
  if (!active) return
  try {
    writeJsonFileAtomic(file, stats, recovery)
    recovery = undefined
  } catch {
    console.warn('[metrics] 本地统计未写入')
  }
}
export function setMetricsEnabled(enabled: boolean): void {
  if (enabled === active || !file) return
  if (timer) clearInterval(timer)
  if (active) flushMetrics()
  active = enabled
  if (enabled) {
    read()
    timer = setInterval(() => {
      if (recordable()) {
        memorySample()
        flushMetrics()
      }
    }, 60_000)
    timer.unref()
  } else stats = blank()
}
export function countFeature(action: MetricAction): void {
  if (!recordable() || !Object.hasOwn(actions, action)) return
  stats.use[action] = (stats.use[action] ?? 0) + 1
}
export function countFailure(crash = false): void {
  if (recordable()) stats[crash ? 'crashes' : 'failures']++
}
export function startLoadMeasurement(): number | undefined {
  return recordable() ? performance.now() : undefined
}
export function finishLoadMeasurement(start: number | undefined): void {
  if (start === undefined || !recordable()) return
  const elapsed = Math.round(performance.now() - start)
  if (elapsed < 0 || elapsed > 3_600_000) return
  stats.loads++
  stats.loadTotalMs += elapsed
  stats.loadMaxMs = Math.max(stats.loadMaxMs, elapsed)
}
export function recordStartup(): void {
  if (!recordable()) return
  stats.starts++
  stats.startupMs = Math.round(process.uptime() * 1000)
  memorySample()
}
export function setupMetrics(root: string, enabled: boolean, isPrivate: () => boolean): void {
  file = joinPath(root, 'local-metrics.json')
  privateMode = isPrivate
  setMetricsEnabled(enabled)
  registerManagement('metrics:click', () => {
    if (recordable()) stats.clicks++
  })
  registerManagement('metrics:read', () => {
    if (!recordable()) return null
    memorySample()
    return stats
  })
  registerManagement('metrics:clear', () => {
    try {
      rmSync(file, { force: true })
      stats = blank()
      return true
    } catch {
      return false
    }
  })
}
