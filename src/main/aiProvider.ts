import { streaming, readEventStream } from './ai/stream'
import { aiConfigured } from '../shared/aiTypes'
import { net } from 'electron'
import type { Preferences } from '../shared/preferences'
import type { AIMessage, AIResponse } from '../shared/aiTypes'

export interface AICallOptions {
  signal?: AbortSignal
  timeoutMs?: number
  extraBody?: Record<string, unknown>
  webSearchEnabled?: boolean
  image?: string
}

function normalizeBaseUrl(baseUrl: string): string {
  let url = baseUrl.trim()
  while (url.endsWith('/')) {
    url = url.slice(0, -1)
  }

  const lower = url.toLowerCase()
  if (lower.endsWith('/chat/completions')) return url
  if (lower.endsWith('/v1')) return `${url}/chat/completions`

  try {
    const parsed = new URL(url)
    if (!parsed.pathname || parsed.pathname === '/') {
      return `${url}/v1/chat/completions`
    }
  } catch {
    // Let net.fetch surface the invalid URL as a request error.
  }

  return `${url}/chat/completions`
}

function redactSecret(value: string, secret: string): string {
  if (!secret) return value
  return value.split(secret).join('***')
}

async function readBoundedResponse(response: Response, limit: number): Promise<string> {
  const reader = response.body?.getReader()
  if (!reader) return ''
  const chunks: Uint8Array[] = []
  let received = 0
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) return Buffer.concat(chunks, received).toString('utf8')
      received += value.byteLength
      if (received > limit) {
        await reader.cancel()
        throw new Error('AI 服务返回的内容过大，请缩短请求后重试')
      }
      chunks.push(value)
    }
  } finally {
    reader.releaseLock()
  }
}

export async function callAI(
  prefs: Preferences,
  messages: AIMessage[],
  options: AICallOptions = {}
): Promise<AIResponse> {
  const { baseUrl, apiKey, model, temperature } = prefs.ai

  if (!aiConfigured(prefs.ai)) {
    return { success: false, error: 'AI 配置不完整，请检查 Base URL、API Key 和模型名称' }
  }

  const endpoint = normalizeBaseUrl(baseUrl)
  const requestBody = {
    model,
    messages: options.image
      ? messages.map((message, i) =>
          i !== messages.length - 1
            ? message
            : {
                ...message,
                content: [
                  { type: 'text', text: message.content },
                  { type: 'image_url', image_url: { url: options.image } }
                ]
              }
        )
      : messages,
    temperature: temperature ?? 0.3,
    stream: Boolean(prefs.personal?.aiStream && streaming.getStore()),
    ...(options.extraBody ?? {})
  }
  const body = JSON.stringify(requestBody)
  const controller = new AbortController()
  const abort = (): void => controller.abort()
  if (options.signal?.aborted) abort()
  else options.signal?.addEventListener('abort', abort, { once: true })
  const timeout = setTimeout(() => controller.abort(), options.timeoutMs ?? 60_000)

  try {
    const response = await net.fetch(endpoint, {
      method: 'POST',
      redirect: 'error',
      credentials: 'omit',
      signal: controller.signal,
      headers: {
        'Content-Type': 'application/json',
        ...(apiKey ? { Authorization: `Bearer ${apiKey}` } : {})
      },
      body
    })

    if (!response.ok) {
      const statusText = response.statusText || '未知错误'
      let detail = ''
      try {
        const rawBody = await readBoundedResponse(response, 64 * 1024)
        let errBody: {
          error?: { message?: string }
          message?: string
        } = {}
        try {
          errBody = JSON.parse(rawBody)
        } catch {
          /* plain-text provider error */
        }
        if (typeof errBody?.error?.message === 'string') {
          detail = redactSecret(errBody.error.message, apiKey)
        } else if (typeof errBody?.message === 'string') {
          detail = redactSecret(errBody.message, apiKey)
        } else {
          detail = redactSecret(rawBody, apiKey).slice(0, 2000)
        }
      } catch {
        if (controller.signal.aborted) throw new Error('请求超时')
      }

      detail = detail.slice(0, 2000)
      const searchHint =
        options.webSearchEnabled &&
        [400, 422, 501].includes(response.status) &&
        /tool|web.?search|grounding|联网|工具/i.test(detail)
          ? '当前 Provider 不支持所选联网搜索模式，请在 AI 设置中切换搜索模式或更换 API。'
          : ''
      const errorText = redactSecret(
        `AI 请求失败 (${response.status} ${statusText})${detail ? `：${detail}` : ''}`,
        apiKey
      )
      return {
        success: false,
        error: searchHint ? `${searchHint}\n${errorText}` : errorText
      }
    }

    if (response.headers.get('content-type')?.includes('text/event-stream')) {
      return await readEventStream(response, controller.signal, apiKey, streaming.getStore())
    }
    const data = JSON.parse(await readBoundedResponse(response, 16 * 1024 * 1024)) as {
      choices?: Array<{
        message?: { content?: string; annotations?: unknown; citations?: unknown }
      }>
      citations?: unknown
      grounding_metadata?: unknown
      groundingMetadata?: unknown
    }

    const message = data?.choices?.[0]?.message
    const text = message?.content
    if (typeof text !== 'string' || !text.trim()) {
      return { success: false, error: 'AI 返回格式异常，未获取到文本内容' }
    }

    return { success: true, text: redactSecret(appendReferences(text, data), apiKey) }
  } catch (err: unknown) {
    if (options.signal?.aborted) return { success: false, error: 'AI 请求已取消' }
    if (controller.signal.aborted)
      return { success: false, error: 'AI 请求超时，请稍后重试或检查 API 服务。' }
    const msg = err instanceof Error ? err.message : '未知网络错误'
    return { success: false, error: `AI 请求异常：${redactSecret(msg, apiKey)}` }
  } finally {
    clearTimeout(timeout)
    options.signal?.removeEventListener('abort', abort)
  }
}

export async function testAIConnection(
  prefs: Preferences
): Promise<{ success: boolean; error?: string }> {
  const result = await callAI(prefs, [{ role: 'user', content: '请回复“连接成功”' }], {
    timeoutMs: 15_000
  })
  if (result.success) return { success: true }
  return { success: false, error: result.error }
}

function appendReferences(text: string, response: unknown): string {
  const urls = extractReferenceUrls(response)
  if (urls.length === 0) return text
  const existing = new Set<string>()
  const uniqueUrls = urls.filter((url) => {
    if (existing.has(url)) return false
    existing.add(url)
    return true
  })
  if (uniqueUrls.length === 0) return text
  return `${text}\n\n参考来源：\n${uniqueUrls.map((url, index) => `${index + 1}. ${url}`).join('\n')}`
}

function extractReferenceUrls(value: unknown, depth = 0): string[] {
  if (depth > 8 || value === null || value === undefined) return []
  if (typeof value === 'string') {
    return isReferenceUrl(value) ? [value] : []
  }
  if (Array.isArray(value)) {
    return value.flatMap((item) => extractReferenceUrls(item, depth + 1))
  }
  if (typeof value !== 'object') return []

  const urls: string[] = []
  for (const [key, child] of Object.entries(value as Record<string, unknown>)) {
    const lowerKey = key.toLowerCase()
    if (
      typeof child === 'string' &&
      (lowerKey === 'url' ||
        lowerKey === 'uri' ||
        lowerKey === 'link' ||
        lowerKey === 'source_url') &&
      isReferenceUrl(child)
    ) {
      urls.push(child)
      continue
    }
    urls.push(...extractReferenceUrls(child, depth + 1))
  }
  return urls
}

function isReferenceUrl(value: string): boolean {
  return /^https?:\/\/[^\s]+$/i.test(value)
}
