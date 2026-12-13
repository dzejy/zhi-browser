import type { Throttle } from './flow-control'
import { net } from 'electron'
import fs from 'fs'
import path from 'path'
import { Readable } from 'stream'
import { pipeline } from 'stream/promises'
import type { ChunkInfo } from './types'

const INACTIVITY_MS = 30_000

function lengthOf(response: Response): number | null {
  const length = response.headers.get('content-length')
  if (!length || !/^\d+$/.test(length)) return null
  const bytes = Number(length)
  return Number.isSafeInteger(bytes) ? bytes : null
}

function unencoded(response: Response): boolean {
  const encoding = response.headers.get('content-encoding')
  return !encoding || encoding.toLowerCase() === 'identity'
}

export async function probeFile(
  url: string,
  headers: Record<string, string>
): Promise<{
  totalSize: number
  supportsRange: boolean
  validator: string
  filename: string
}> {
  const response = await net.fetch(url, {
    method: 'HEAD',
    headers,
    signal: AbortSignal.timeout(INACTIVITY_MS)
  })
  const disposition = response.headers.get('content-disposition') || ''
  const match = /filename\*?=(?:UTF-8''|"?)([^";]+)/i.exec(disposition)
  let filename = match?.[1] || new URL(url).pathname.split('/').pop() || 'download'
  try {
    filename = decodeURIComponent(filename)
  } catch {
    /* use the literal name */
  }
  const size = response.ok && unencoded(response) ? lengthOf(response) || 0 : 0
  const etag = response.headers.get('etag')
  return {
    totalSize: size,
    // A successful HEAD and a length alone do not imply Range support.
    supportsRange: size > 0 && response.headers.get('accept-ranges')?.toLowerCase() === 'bytes',
    validator:
      (etag && !etag.startsWith('W/') ? etag : response.headers.get('last-modified')) || '',
    filename: path.basename(filename.replace(/\\/g, '/')) || 'download'
  }
}

export function createChunks(totalSize: number, threads: number, tempDir: string): ChunkInfo[] {
  const count = Math.min(threads, Math.max(1, totalSize))
  const size = Math.ceil(totalSize / count)
  const chunks: ChunkInfo[] = []
  for (let index = 0; index < count && (index === 0 || index * size < totalSize); index++) {
    chunks.push({
      index,
      start: index * size,
      end: Math.min((index + 1) * size, totalSize) - 1,
      downloaded: 0,
      status: 'pending',
      tempPath: path.join(tempDir, `chunk_${index}.tmp`)
    })
  }
  return chunks
}

export class RangeIgnored extends Error {}

interface ByteRange {
  start: number
  end: number
  total: number
  validator: string
}

// This also covers time spent waiting for headers or for the next body chunk.
// pipeline handles write backpressure, errors, and closing the file before publication.
export async function downloadPart(
  url: string,
  headers: Record<string, string>,
  destination: string,
  signal: AbortSignal,
  onBytes: (count: number, total: number | null) => void,
  range?: ByteRange,
  append = false,
  throttle?: Throttle
): Promise<number> {
  const timeout = new AbortController()
  const startTimer = (): NodeJS.Timeout =>
    setTimeout(() => timeout.abort(new Error('下载长时间无响应')), INACTIVITY_MS)
  let timer = startTimer()
  const attempt = AbortSignal.any([signal, timeout.signal])
  let response: Response | undefined
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined
  try {
    const requestHeaders = { ...headers }
    if (range) {
      requestHeaders.Range = `bytes=${range.start}-${range.end}`
      if (range.validator) requestHeaders['If-Range'] = range.validator
    }
    response = await net.fetch(url, { headers: requestHeaders, signal: attempt })
    if (range && response.status === 200) throw new RangeIgnored()
    const expectedStatus = range ? 206 : 200
    if (response.status !== expectedStatus) throw new Error(`下载失败：HTTP ${response.status}`)
    if (
      range &&
      (!unencoded(response) ||
        response.headers.get('content-range') !==
          `bytes ${range.start}-${range.end}/${range.total}`)
    ) {
      throw new Error('服务器返回的分片范围不匹配')
    }
    const expected = range
      ? range.end - range.start + 1
      : unencoded(response)
        ? lengthOf(response)
        : null
    let received = 0
    reader = response.body?.getReader()
    if (!reader) throw new Error('服务器响应没有数据流')
    const bodyReader = reader
    const cancelBody = (): void => {
      void bodyReader.cancel().catch(() => {})
    }
    attempt.addEventListener('abort', cancelBody, { once: true })
    try {
      attempt.throwIfAborted()
      const body = async function* (): AsyncGenerator<Uint8Array> {
        while (true) {
          const { done, value } = await bodyReader.read()
          attempt.throwIfAborted()
          if (done) break
          if (throttle) {
            clearTimeout(timer)
            await throttle(value.byteLength, attempt)
            timer = startTimer()
          } else timer.refresh()
          received += value.byteLength
          if (expected !== null && received > expected) throw new Error('下载的数据超出预期大小')
          onBytes(value.byteLength, expected)
          yield value
        }
        if (expected !== null && received !== expected) throw new Error('下载不完整')
      }
      await pipeline(
        Readable.from(body()),
        fs.createWriteStream(destination, { flags: append ? 'a' : 'w' }),
        { signal: attempt }
      )
      return received
    } finally {
      attempt.removeEventListener('abort', cancelBody)
    }
  } catch (error) {
    if (timeout.signal.aborted) throw timeout.signal.reason
    throw error
  } finally {
    clearTimeout(timer)
    if (reader) {
      await reader.cancel().catch(() => {})
      reader.releaseLock()
    } else if (response?.body) {
      await response.body.cancel().catch(() => {})
    }
  }
}

export async function mergeChunks(
  chunks: ChunkInfo[],
  destination: string,
  signal: AbortSignal
): Promise<void> {
  const data = async function* (): AsyncGenerator<Buffer> {
    for (const chunk of chunks) {
      signal.throwIfAborted()
      if (fs.statSync(chunk.tempPath).size !== chunk.end - chunk.start + 1)
        throw new Error('分片大小不匹配')
      yield* fs.createReadStream(chunk.tempPath)
    }
  }
  await pipeline(Readable.from(data()), fs.createWriteStream(destination, { flags: 'w' }), {
    signal
  })
}
