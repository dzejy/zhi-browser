import * as fs from 'fs'
import * as path from 'path'
import * as crypto from 'crypto'
import { app, net } from 'electron'
import { UserScript, parseMetadata, generateScriptId } from './metadata-parser'

const SCRIPTS_DIR = path.join(app.getPath('userData'), 'userscripts')
const SCRIPTS_CONFIG = path.join(SCRIPTS_DIR, 'scripts.json')
const LIBS_DIR = path.join(SCRIPTS_DIR, '_libs')
const RESOURCES_DIR = path.join(SCRIPTS_DIR, '_resources')
const ASSET_MAX_BYTES = 5 * 1024 * 1024

function ensureDir(): void {
  if (!fs.existsSync(SCRIPTS_DIR)) {
    fs.mkdirSync(SCRIPTS_DIR, { recursive: true })
  }
  if (!fs.existsSync(LIBS_DIR)) fs.mkdirSync(LIBS_DIR, { recursive: true })
  if (!fs.existsSync(RESOURCES_DIR)) fs.mkdirSync(RESOURCES_DIR, { recursive: true })
}

function loadConfig(): Record<string, { enabled: boolean; installTime: number; updateTime: number }> {
  ensureDir()
  if (!fs.existsSync(SCRIPTS_CONFIG)) return {}
  try {
    return JSON.parse(fs.readFileSync(SCRIPTS_CONFIG, 'utf-8'))
  } catch {
    return {}
  }
}

function saveConfig(
  config: Record<string, { enabled: boolean; installTime: number; updateTime: number }>
): void {
  ensureDir()
  fs.writeFileSync(SCRIPTS_CONFIG, JSON.stringify(config, null, 2), 'utf-8')
}

export function getAllScripts(): UserScript[] {
  ensureDir()
  const config = loadConfig()
  const scripts: UserScript[] = []

  const files = fs.readdirSync(SCRIPTS_DIR).filter((file) => file.endsWith('.user.js'))
  for (const file of files) {
    try {
      const code = fs.readFileSync(path.join(SCRIPTS_DIR, file), 'utf-8')
      const meta = parseMetadata(code)
      const id = file.replace('.user.js', '')
      const cfg = config[id] || { enabled: true, installTime: Date.now(), updateTime: Date.now() }
      scripts.push({
        id,
        meta,
        code,
        enabled: cfg.enabled,
        installTime: cfg.installTime,
        updateTime: cfg.updateTime
      })
    } catch {
      /* skip broken scripts */
    }
  }

  return scripts
}

export function getScript(id: string): UserScript | null {
  const filePath = path.join(SCRIPTS_DIR, `${id}.user.js`)
  if (!fs.existsSync(filePath)) return null
  const code = fs.readFileSync(filePath, 'utf-8')
  const meta = parseMetadata(code)
  const config = loadConfig()
  const cfg = config[id] || { enabled: true, installTime: Date.now(), updateTime: Date.now() }
  return {
    id,
    meta,
    code,
    enabled: cfg.enabled,
    installTime: cfg.installTime,
    updateTime: cfg.updateTime
  }
}

export function installScript(code: string): UserScript {
  ensureDir()
  const meta = parseMetadata(code)
  const id = generateScriptId(meta)
  const filePath = path.join(SCRIPTS_DIR, `${id}.user.js`)

  fs.writeFileSync(filePath, code, 'utf-8')

  const config = loadConfig()
  const now = Date.now()
  config[id] = { enabled: true, installTime: config[id]?.installTime || now, updateTime: now }
  saveConfig(config)

  return { id, meta, code, enabled: true, installTime: config[id].installTime, updateTime: now }
}

export async function cacheExternalAssets(script: UserScript): Promise<void> {
  ensureDir()
  await Promise.all([
    ...script.meta.require.map((url) => cacheUrl(url, LIBS_DIR, '.js')),
    ...Object.values(script.meta.resource).map((url) => cacheUrl(url, RESOURCES_DIR, '.bin'))
  ])
}

export function getCachedRequireCode(script: UserScript): string[] {
  ensureDir()
  return script.meta.require.flatMap((url) => {
    const filePath = path.join(LIBS_DIR, `${hashUrl(url)}.js`)
    try {
      return fs.existsSync(filePath) ? [fs.readFileSync(filePath, 'utf-8')] : []
    } catch {
      return []
    }
  })
}

export function getCachedResources(script: UserScript): Record<string, { text: string; dataUrl: string }> {
  ensureDir()
  const resources: Record<string, { text: string; dataUrl: string }> = {}
  for (const [name, url] of Object.entries(script.meta.resource)) {
    const filePath = path.join(RESOURCES_DIR, `${hashUrl(url)}.bin`)
    try {
      if (!fs.existsSync(filePath)) continue
      const buffer = fs.readFileSync(filePath)
      resources[name] = {
        text: buffer.toString('utf-8'),
        dataUrl: `data:application/octet-stream;base64,${buffer.toString('base64')}`
      }
    } catch {
      /* skip broken cache entries */
    }
  }
  return resources
}

export function removeScript(id: string): void {
  const filePath = path.join(SCRIPTS_DIR, `${id}.user.js`)
  if (fs.existsSync(filePath)) fs.unlinkSync(filePath)
  const config = loadConfig()
  delete config[id]
  saveConfig(config)
}

export function toggleScript(id: string, enabled: boolean): void {
  const config = loadConfig()
  if (config[id]) {
    config[id].enabled = enabled
  } else {
    config[id] = { enabled, installTime: Date.now(), updateTime: Date.now() }
  }
  saveConfig(config)
}

export function getScriptStorage(scriptId: string): Record<string, unknown> {
  ensureDir()
  const storagePath = path.join(SCRIPTS_DIR, `${scriptId}.storage.json`)
  if (!fs.existsSync(storagePath)) return {}
  try {
    return JSON.parse(fs.readFileSync(storagePath, 'utf-8'))
  } catch {
    return {}
  }
}

export function setScriptStorage(scriptId: string, key: string, value: unknown): void {
  ensureDir()
  const storagePath = path.join(SCRIPTS_DIR, `${scriptId}.storage.json`)
  const storage = getScriptStorage(scriptId)
  storage[key] = value
  fs.writeFileSync(storagePath, JSON.stringify(storage, null, 2), 'utf-8')
}

export function deleteScriptStorage(scriptId: string, key: string): void {
  ensureDir()
  const storagePath = path.join(SCRIPTS_DIR, `${scriptId}.storage.json`)
  const storage = getScriptStorage(scriptId)
  delete storage[key]
  fs.writeFileSync(storagePath, JSON.stringify(storage, null, 2), 'utf-8')
}

export function listScriptStorageKeys(scriptId: string): string[] {
  return Object.keys(getScriptStorage(scriptId))
}

async function cacheUrl(url: string, targetDir: string, extension: string): Promise<void> {
  if (!/^https?:\/\//i.test(url)) return
  const targetPath = path.join(targetDir, `${hashUrl(url)}${extension}`)
  if (fs.existsSync(targetPath)) return
  const response = await net.fetch(url)
  if (!response.ok) throw new Error(`资源下载失败：${response.status}`)
  const buffer = Buffer.from(await response.arrayBuffer())
  if (buffer.length > ASSET_MAX_BYTES) throw new Error('用户脚本外部资源超过大小限制')
  fs.writeFileSync(targetPath, buffer)
}

function hashUrl(url: string): string {
  return crypto.createHash('sha256').update(url).digest('hex')
}
