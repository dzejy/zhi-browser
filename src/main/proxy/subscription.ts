import { app } from 'electron'
import path from 'path'
import fs from 'fs'
import YAML from 'yaml'
import { randomUUID } from 'crypto'
import { generateConfig } from './configTemplate'
import { isCoreRunning, validateCoreConfig } from './core'
import { reloadConfig } from './api'

const PROXY_DIR = path.join(app.getPath('userData'), 'proxy')
const CONFIG_PATH = path.join(PROXY_DIR, 'config.yaml')

let lastUpdated: number | null = null
let nodeCount = 0

export function getConfigPath(): string {
  return CONFIG_PATH
}

export async function updateSubscription(
  url: string,
  options: {
    mixedPort: number
    apiPort: number
    secret: string
  }
): Promise<number> {
  if (!url || typeof url !== 'string' || !url.trim()) {
    throw new Error('订阅链接不能为空')
  }

  if (!fs.existsSync(PROXY_DIR)) {
    fs.mkdirSync(PROXY_DIR, { recursive: true })
  }

  const controller = new AbortController()
  const timeout = setTimeout(() => controller.abort(), 15000)

  try {
    const response = await fetch(url.trim(), {
      headers: { 'User-Agent': 'clash.meta' },
      signal: controller.signal
    })

    if (!response.ok) {
      throw new Error(`HTTP ${response.status}`)
    }

    const content = await response.text()
    const config = generateConfig({
      mixedPort: options.mixedPort,
      apiPort: options.apiPort,
      secret: options.secret,
      subscriptionContent: content
    })

    const parsed = YAML.parse(config) as { proxies?: unknown }
    const staged = path.join(PROXY_DIR, `update-${randomUUID()}.yaml`)
    let reloaded = false
    try {
      fs.writeFileSync(staged, config, { flag: 'wx', mode: 0o600 })
      if (isCoreRunning()) {
        reloaded = await reloadConfig(staged)
        if (!reloaded) throw new Error('代理内核拒绝了新订阅，旧配置已保留')
      } else await validateCoreConfig(staged)
      fs.renameSync(staged, CONFIG_PATH)
    } catch (error) {
      if (reloaded && !await reloadConfig(CONFIG_PATH)) {
        throw new Error('旧订阅已保留在磁盘，但内核恢复失败。请重新启用代理')
      }
      throw error
    } finally {
      try { fs.rmSync(staged, { force: true }) } catch { /* best effort */ }
    }
    nodeCount = Array.isArray(parsed.proxies) ? parsed.proxies.length : 0
    lastUpdated = Date.now()

    return nodeCount
  } finally {
    clearTimeout(timeout)
  }
}

export function getLastSubscriptionInfo(): {
  lastUpdated: number | null
  nodeCount: number
  filePath: string
} {
  return {
    lastUpdated,
    nodeCount,
    filePath: CONFIG_PATH
  }
}
