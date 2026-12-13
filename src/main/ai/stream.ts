import { AsyncLocalStorage } from 'node:async_hooks'
import type { AIResponse } from '../../shared/aiTypes'

export const streaming = new AsyncLocalStorage<(text: string) => void>()
export async function readEventStream(
  response: Response,
  signal: AbortSignal,
  apiKey: string,
  show?: (text: string) => void
): Promise<AIResponse> {
  const reader = response.body?.getReader()
  if (!reader) return { success: false, error: 'AI 服务没有返回数据' }
  const decoder = new TextDecoder()
  let buffer = ''
  let size = 0
  let text = ''
  let done = false
  let last = 0
  const cancel = (): void => {
    void reader.cancel().catch(() => {})
  }
  signal.addEventListener('abort', cancel, { once: true })
  function frame(line: string): void {
    if (!line.startsWith('data:')) return
    const value = line.slice(5).trim()
    if (!value) return
    if (value === '[DONE]') {
      done = true
      return
    }
    const part = JSON.parse(value)
    if (part.error) throw new Error('流式响应失败')
    const content = part.choices?.[0]?.delta?.content
    if (typeof content === 'string') {
      text += content
      if (text.length > 1_000_000) throw new Error('AI 回答过长')
      if (Date.now() - last >= 75) {
        // Hold back the suffix that could be a partial copy of the secret.
        const safe = apiKey ? text.replaceAll(apiKey, '***') : text
        // A replacement can shorten the text. Compute the cutoff after
        // replacing complete copies so a later partial key is never exposed.
        show?.(apiKey ? safe.slice(0, Math.max(0, safe.length - apiKey.length)) : safe)
        last = Date.now()
      }
    }
    if (part.choices?.[0]?.finish_reason) done = true
  }
  try {
    while (!done) {
      signal.throwIfAborted()
      const chunk = await reader.read()
      signal.throwIfAborted()
      if (chunk.done) {
        frame(buffer + decoder.decode())
        break
      }
      size += chunk.value.byteLength
      if (size > 16 * 1024 * 1024) throw new Error('AI 响应超过大小限制')
      buffer += decoder.decode(chunk.value, { stream: true })
      const lines = buffer.split(/\r?\n/)
      buffer = lines.pop() ?? ''
      for (const line of lines) {
        frame(line)
        if (done) break
      }
    }
    if (!done || !text.trim()) return { success: false, error: '流式响应中断，未收到完整回答' }
    return { success: true, text: apiKey ? text.replaceAll(apiKey, '***') : text }
  } finally {
    signal.removeEventListener('abort', cancel)
    await reader.cancel().catch(() => {})
    reader.releaseLock()
  }
}
