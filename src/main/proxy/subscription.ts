import { app } from 'electron'
import path from 'node:path'
import fs from 'node:fs'
import YAML from 'yaml'
import { type RuleBook, type RuleState } from '../../shared/rules'
import { ruleState, updateRules, recordRule } from '../rules/store'
import { withSiteRoutes, siteRoutes } from './routes'
import { randomUUID } from 'node:crypto'
import { generateConfig } from './configTemplate'
import { isCoreRunning, validateCoreConfig } from './core'
import { reloadConfig } from './api'
import { protectString, unprotectString } from '../protected-string'
import { writeJsonFileAtomic } from '../atomic'

const PROXY_DIR = path.join(app.getPath('userData'), 'proxy')
const CONFIG_PATH = path.join(PROXY_DIR, 'config.yaml')
const MAX_SUBSCRIPTION = 4 * 1024 * 1024
type Options = { mixedPort: number; apiPort: number; secret: string }
type Vault = { version: 4; sealed: string }
let lastUpdated: number | null = null
let nodeCount = 0
export function getConfigPath(): string {
  return CONFIG_PATH
}

// Only the native core needs a plaintext file. Keep the file on disk for the
// handshake only. Clean up files left by an unclean exit on the next launch.
export function clearRuntimeConfigs(): void {
  try {
    for (const name of fs.readdirSync(PROXY_DIR)) {
      if (/^(?:update|runtime)-[a-f0-9-]{36}\.yaml$/i.test(name))
        fs.rmSync(path.join(PROXY_DIR, name), { force: true })
    }
  } catch {
    /* folder may not exist yet */
  }
}
async function usingFile<T>(
  yaml: string,
  action: (file: string) => Promise<T>,
  book = ruleState().book
): Promise<T> {
  const temp = path.join(PROXY_DIR, 'runtime-' + randomUUID() + '.yaml')
  const runtime = withSiteRoutes(yaml, book)
  try {
    fs.writeFileSync(temp, runtime, { flag: 'wx', mode: 0o600 })
    return await action(temp)
  } finally {
    await fs.promises.rm(temp, { force: true }).catch(() => {})
  }
}
async function sealConfig(yaml: string): Promise<Vault> {
  return { version: 4, sealed: await protectString(yaml) }
}
async function readConfig(): Promise<{ config: string; legacy: boolean }> {
  const value = await fs.promises.readFile(CONFIG_PATH, 'utf8')
  let encrypted: Vault | undefined
  try {
    encrypted = JSON.parse(value) as Vault
  } catch {
    /* 3.x stored YAML */
  }
  if (encrypted?.version === 4 && typeof encrypted.sealed === 'string') {
    return { config: await unprotectString(encrypted.sealed), legacy: false }
  }
  return { config: value, legacy: true }
}
export async function withCoreConfig(
  options: Options,
  start: (file: string) => Promise<void>
): Promise<void> {
  const old = await readConfig()
  const config = generateConfig({ ...options, subscriptionContent: old.config })
  const sealed = old.legacy || old.config !== config ? await sealConfig(config) : null
  await usingFile(config, start)
  // Migrate only after the existing profile opened successfully.
  if (sealed) writeJsonFileAtomic(CONFIG_PATH, sealed)
}
// Called inside the same queue as subscription updates and core lifecycle
// changes. A failed disk commit must roll the running core back as well.
export async function commitRoutes(next: RuleBook): Promise<RuleState> {
  const previous = ruleState().book
  const routes = siteRoutes(next)
  if (JSON.stringify(routes) === JSON.stringify(siteRoutes(previous))) return updateRules(next)
  const running = isCoreRunning()
  const hasConfig = fs.existsSync(CONFIG_PATH)
  if (
    !hasConfig &&
    next.items.some(
      (item) =>
        !next.paused &&
        item.kind === 'route' &&
        item.enabled &&
        item.value !== 'DIRECT' &&
        item.value !== 'REJECT'
    )
  )
    throw new Error('请先更新订阅并选择有效的代理组')
  if (!running && (!routes.length || !hasConfig)) return updateRules(next)
  const { config } = await readConfig()
  if (running) {
    if (!(await usingFile(config, reloadConfig, next))) throw new Error('代理内核未能应用网络策略')
  } else await usingFile(config, validateCoreConfig, next)
  try {
    const state = updateRules(next)
    if (!next.paused)
      for (const rule of next.items) {
        if (rule.enabled && rule.kind === 'route')
          recordRule(rule, running ? '已更新网络策略' : '代理启动后生效')
      }
    return state
  } catch (error) {
    if (running && !(await usingFile(config, reloadConfig, previous)))
      throw new Error('网络策略保存失败，请重启代理恢复原配置')
    throw error
  }
}

async function subscriptionText(url: string): Promise<string> {
  if (!URL.canParse(url) || !/^https?:\/\//i.test(url))
    throw new Error('需要 HTTP 或 HTTPS 订阅地址')
  const response = await fetch(url, {
    headers: { 'User-Agent': 'clash.meta' },
    signal: AbortSignal.timeout(15000)
  })
  if (!response.ok || !response.body) {
    await response.body?.cancel()
    throw new Error('订阅请求失败，HTTP ' + response.status)
  }
  const reader = response.body.getReader()
  const chunks: Uint8Array[] = []
  let size = 0
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      size += value.length
      if (size > MAX_SUBSCRIPTION) throw new Error('订阅超过 4 MB 上限')
      chunks.push(value)
    }
    return Buffer.concat(chunks).toString('utf8')
  } finally {
    await reader.cancel().catch(() => {})
  }
}
export async function updateSubscription(
  url: string,
  options: Options,
  commit?: () => Promise<void>
): Promise<number> {
  if (typeof url !== 'string' || !url.trim()) throw new Error('订阅链接不能为空')
  fs.mkdirSync(PROXY_DIR, { recursive: true })
  const config = generateConfig({
    ...options,
    subscriptionContent: await subscriptionText(url.trim())
  })
  const parsed = YAML.parse(config) as { proxies?: unknown }
  const vault = await sealConfig(config)
  const previous = fs.existsSync(CONFIG_PATH) ? await readConfig() : undefined
  const backup = previous && (await sealConfig(previous.config))
  let replaced = false
  let reloaded = false
  try {
    await usingFile(config, async (file) => {
      if (isCoreRunning()) {
        reloaded = await reloadConfig(file)
        if (!reloaded) throw new Error('代理内核拒绝了新订阅，已保留旧配置')
      } else await validateCoreConfig(file)
    })
    writeJsonFileAtomic(CONFIG_PATH, vault)
    replaced = true
    await commit?.()
  } catch (error) {
    if (replaced) {
      if (backup) writeJsonFileAtomic(CONFIG_PATH, backup)
      else fs.rmSync(CONFIG_PATH, { force: true })
    }
    if (reloaded && previous && !(await usingFile(previous.config, reloadConfig)))
      throw new Error('旧配置已保留，内核未能恢复')
    throw error
  }
  lastUpdated = Date.now()
  nodeCount = Array.isArray(parsed.proxies) ? parsed.proxies.length : 0
  return nodeCount
}
export function getLastSubscriptionInfo(): {
  lastUpdated: number | null
  nodeCount: number
  filePath: string
} {
  return { lastUpdated, nodeCount, filePath: CONFIG_PATH }
}
