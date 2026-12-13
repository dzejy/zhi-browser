import { randomUUID } from 'node:crypto'
import { join } from 'node:path'
import { statSync } from 'node:fs'
import { aiConfigured, type AIProfileSummary } from '../../shared/aiTypes'
import type { AIProviderProfile } from '../../shared/preferences'
import {
  getPreferences,
  settledSettings,
  updateSettings,
  getSettings,
  getUserDataPath
} from '../settings'
import { readJsonFile, writeJSON } from '../storage'
import { protectString, unprotectString } from '../protected-string'
import { registerUIHandler } from '../trusted-renderer'

const file = 'ai-profiles.json'
const limit = 16
interface Entry {
  id: string
  sealed: string
}
type Loaded = { entry: Entry; profile: AIProviderProfile }
const unavailable = (): Error => new Error('模型配置不可用，请检查本机凭据和存储，原文件已保留')

async function load(): Promise<Loaded[]> {
  try {
    const path = join(getUserDataPath(), file)
    if ((statSync(path, { throwIfNoEntry: false })?.size ?? 0) > 2 * 1024 * 1024)
      throw unavailable()
    const stored = readJsonFile(path) as { version: number; items: Entry[] } | undefined
    if (stored === undefined) return []
    if (stored?.version !== 1 || !Array.isArray(stored.items) || stored.items.length > limit)
      throw unavailable()
    const result: Loaded[] = []
    for (const entry of stored.items) {
      if (
        !entry ||
        typeof entry.sealed !== 'string' ||
        typeof entry.id !== 'string' ||
        result.some((r) => r.entry.id === entry.id)
      )
        throw unavailable()
      const p = JSON.parse(await unprotectString(entry.sealed)) as AIProviderProfile
      if (
        !p ||
        p.id !== entry.id ||
        !p.name ||
        typeof p.name !== 'string' ||
        p.name.length > 48 ||
        typeof p.apiKey !== 'string' ||
        typeof p.providerName !== 'string' ||
        !aiConfigured(p)
      )
        throw unavailable()
      result.push({ entry, profile: p })
    }
    return result
  } catch {
    throw unavailable()
  }
}
function write(rows: Loaded[]): void {
  if (!writeJSON(file, { version: 1, items: rows.map(({ entry }) => entry) }))
    throw new Error('模型配置未保存，请检查本地存储')
}
function summaries(rows: Loaded[]): AIProfileSummary[] {
  return rows.map(({ profile: { id, name } }) => ({ id, name }))
}
let queue = Promise.resolve()
function sequential<T>(action: () => Promise<T>): Promise<T> {
  const pending = queue.then(action)
  queue = pending.then(
    () => {},
    () => {}
  )
  return pending
}
export function registerAIProfiles(
  publish: (settings: ReturnType<typeof getSettings>) => Promise<unknown>
): void {
  registerUIHandler('ai:profiles', () => sequential(async () => summaries(await load())))
  registerUIHandler('ai:save-profile', (name: string) =>
    sequential(async () => {
      const label = name.trim()
      if (!label || label.length > 48 || /\p{Cc}/u.test(label))
        throw new Error('请填写有效的配置名称')
      await settledSettings()
      const { ai, personal } = getPreferences()
      if (!aiConfigured(ai)) throw new Error('请先填完整服务地址、模型和所需的密钥')
      if (ai.apiKey && label.includes(ai.apiKey)) throw new Error('配置名不能包含密钥')
      if (
        ai.apiKey.length > 8192 ||
        ai.baseUrl.length > 2048 ||
        ai.model.length > 512 ||
        ai.providerName.length > 128
      )
        throw new Error('服务配置内容过长')
      const rows = await load()
      if (rows.length >= limit) throw new Error('已达十六个配置上限')
      if (rows.some((r) => r.profile.name === label))
        throw new Error('该配置名已存在，请使用其他名称')
      const id = randomUUID()
      const { providerName, baseUrl, apiKey, model, temperature, maxInputChars, searchMode } = ai
      const profile: AIProviderProfile = {
        id,
        name: label,
        providerName,
        baseUrl,
        apiKey,
        model,
        temperature,
        maxInputChars,
        searchMode,
        stream: personal.aiStream,
        images: personal.aiImages
      }
      const sealed = await protectString(JSON.stringify(profile))
      rows.push({ entry: { id, sealed }, profile })
      write(rows)
      return summaries(rows)
    })
  )
  registerUIHandler('ai:use-profile', (id: string) =>
    sequential(async () => {
      const item = (await load()).find((r) => r.entry.id === id)
      if (!item) throw new Error('找不到该模型配置')
      // Never enable AI or change approved note access as a side effect of switching.
      const {
        providerName,
        baseUrl,
        apiKey,
        model,
        temperature,
        maxInputChars,
        searchMode,
        stream,
        images
      } = item.profile
      const next = await updateSettings({
        ai: {
          providerName,
          baseUrl,
          apiKey,
          model,
          temperature,
          maxInputChars,
          searchMode: searchMode ?? 'none'
        },
        personal: { aiStream: stream, aiImages: images }
      })
      await publish(next)
      return true
    })
  )
  registerUIHandler('ai:delete-profile', (id: string) =>
    sequential(async () => {
      const rows = await load()
      const next = rows.filter((r) => r.entry.id !== id)
      if (next.length === rows.length) throw new Error('找不到该模型配置')
      write(next)
      return summaries(next)
    })
  )
}
