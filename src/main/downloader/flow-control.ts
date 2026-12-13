import { setTimeout as wait } from 'node:timers/promises'
import { performance } from 'node:perf_hooks'

// A single clock is shared by all streams of a task. Reservations are made
// before yielding, so parallel chunks cannot each consume the entire budget.
export type Throttle = (bytes: number, signal: AbortSignal) => Promise<void>
export function rateLimit(kib: number): Throttle | undefined {
  if (!Number.isFinite(kib) || kib <= 0) return undefined
  let available = performance.now()
  const perByte = 1000 / (1024 * kib)
  return async (bytes, signal) => {
    signal.throwIfAborted()
    const now = performance.now()
    available = Math.max(available, now - 30) + bytes * perByte
    if (available > now) await wait(Math.ceil(available - now), undefined, { signal })
  }
}
function transient(error: unknown): boolean {
  const message = String(error)
  if (/HTTP \d{3}/.test(message)) return /HTTP (408|425|429|5\d\d)\b/.test(message)
  return /net::ERR_|TimeoutError|fetch failed|network error|socket hang up|ECONNRESET|ETIMEDOUT|EHOSTUNREACH|下载长时间无响应|下载不完整/i.test(
    message
  )
}
export async function retryNetwork<T>(
  retries: number,
  signal: AbortSignal,
  transfer: () => Promise<T>,
  onRetry?: () => void
): Promise<T> {
  for (let attempt = 0; ; attempt++) {
    signal.throwIfAborted()
    try {
      return await transfer()
    } catch (error) {
      if (signal.aborted || attempt >= retries || !transient(error)) throw error
      onRetry?.()
      await wait(Math.min(5000, 250 * 2 ** attempt), undefined, { signal })
    }
  }
}
