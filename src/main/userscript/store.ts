import * as fs from 'fs'
import * as path from 'path'
import * as crypto from 'crypto'
import { app, net } from 'electron'
import { readJsonFile, writeJsonFileAtomic } from '../storage'
import { httpUrl } from './grants'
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

interface ScriptSettings {
  enabled: boolean
  installTime: number
  updateTime: number
}

function readRecord(filename: string): Record<string, unknown> {
  const value = readJsonFile(filename)
  if (value !== undefined && (!value || typeof value !== 'object' || Array.isArray(value))) {
    throw new Error('用户脚本数据格式无效')
  }
  return Object.assign(Object.create(null), value)
}

function loadConfig(): Record<string, ScriptSettings> {
  ensureDir()
  const raw = readRecord(SCRIPTS_CONFIG)
  const config: Record<string, ScriptSettings> = Object.create(null)
  for (const [id, row] of Object.entries(raw)) {
    if (row && typeof row === 'object' && 'enabled' in row && typeof row.enabled === 'boolean') {
      const info = row as ScriptSettings
      config[id] = { enabled: info.enabled, installTime: Number(info.installTime) || 0, updateTime: Number(info.updateTime) || 0 }
    }
  }
  return config
}

function settingsForRead(): Record<string, ScriptSettings> {
  try { return loadConfig() } catch { return Object.create(null) }
}

function scriptPath(id: string): string {
  if (typeof id !== 'string' || !/^[a-z0-9_-]+$/i.test(id)) throw new Error('无效的用户脚本编号')
  return path.join(SCRIPTS_DIR, id + '.user.js')
}

export function getAllScripts(): UserScript[] {
  ensureDir()
  const config = settingsForRead()
  const scripts: UserScript[] = []

  const files = fs.readdirSync(SCRIPTS_DIR).filter((file) => file.endsWith('.user.js'))
  for (const file of files) {
    try {
      const code = fs.readFileSync(path.join(SCRIPTS_DIR, file), 'utf-8')
      const meta = parseMetadata(code)
      const id = file.slice(0, -'.user.js'.length)
      if (!/^[a-z0-9_-]+$/i.test(id)) continue
      const cfg = config[id] || { enabled: false, installTime: 0, updateTime: 0 }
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
  const filePath = scriptPath(id)
  if (!fs.existsSync(filePath)) return null
  const code = fs.readFileSync(filePath, 'utf-8')
  const meta = parseMetadata(code)
  const config = settingsForRead()
  const cfg = config[id] || { enabled: false, installTime: 0, updateTime: 0 }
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
  if (!meta.name || meta.name === 'Unnamed Script') throw new Error('缺少用户脚本名称或元数据头')
  let id = generateScriptId(meta)
  const alternate = id + '_' + hashUrl(JSON.stringify([meta.namespace, meta.name])).slice(0, 16)
  const legacy = getScript(id)
  if (fs.existsSync(scriptPath(alternate)) ||
      (legacy && (legacy.meta.name !== meta.name || legacy.meta.namespace !== meta.namespace))) {
    id = alternate
  }
  const filePath = scriptPath(id)
  const config = loadConfig()
  const previous = config[id]
  const now = Date.now()
  const settings = { enabled: previous?.enabled ?? !fs.existsSync(filePath), installTime: previous?.installTime || now, updateTime: now }
  const tmp = filePath + '.' + crypto.randomUUID() + '.tmp'
  try {
    fs.writeFileSync(tmp, code, {flag: 'wx', mode: 0o600})
    writeJsonFileAtomic(SCRIPTS_CONFIG, { ...config, [id]: settings })
    try {
      fs.renameSync(tmp, filePath)
    } catch (error) {
      writeJsonFileAtomic(SCRIPTS_CONFIG, config)
      throw error
    }
  } finally {
    fs.rmSync(tmp, {force: true})
  }
  return { id, meta, code, ...settings }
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
  const filePath = scriptPath(id)
  const config = loadConfig()
  const next = { ...config }
  delete next[id]
  writeJsonFileAtomic(SCRIPTS_CONFIG, next)
  try {
    if (fs.existsSync(filePath)) fs.unlinkSync(filePath)
  } catch (error) {
    writeJsonFileAtomic(SCRIPTS_CONFIG, config)
    throw error
  }
}

export function toggleScript(id: string, enabled: boolean): void {
  if (typeof enabled !== 'boolean' || !fs.existsSync(scriptPath(id))) throw new Error('用户脚本不存在')
  const config = loadConfig()
  if (config[id]) {
    config[id].enabled = enabled
  } else {
    config[id] = { enabled, installTime: Date.now(), updateTime: Date.now() }
  }
  writeJsonFileAtomic(SCRIPTS_CONFIG, config)
}

export function getScriptStorage(scriptId: string): Record<string, unknown> {
  scriptPath(scriptId)
  return readRecord(path.join(SCRIPTS_DIR, scriptId + '.storage.json'))
}

export function setScriptStorage(scriptId: string, key: string, value: unknown): void {
  ensureDir()
  const storagePath = path.join(SCRIPTS_DIR, `${scriptId}.storage.json`)
  const storage = getScriptStorage(scriptId)
  storage[key] = value
  writeJsonFileAtomic(storagePath, storage)
}

export function deleteScriptStorage(scriptId: string, key: string): void {
  ensureDir()
  const storagePath = path.join(SCRIPTS_DIR, `${scriptId}.storage.json`)
  const storage = getScriptStorage(scriptId)
  delete storage[key]
  writeJsonFileAtomic(storagePath, storage)
}

export function listScriptStorageKeys(scriptId: string): string[] {
  return Object.keys(getScriptStorage(scriptId))
}

export async function fetchScriptAsset(url: string): Promise<Buffer> {
  const response = await net.fetch(httpUrl(url).href, { signal: AbortSignal.timeout(30_000) })
  if (!response.ok || !response.body) {
    await response.body?.cancel()
    throw new Error('资源下载失败（HTTP ' + response.status + '）')
  }
  const reader = response.body.getReader()
  const chunks: Uint8Array[] = []
  let size = 0
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      size += value.byteLength
      if (size > ASSET_MAX_BYTES) {
        await reader.cancel()
        throw new Error('用户脚本或外部资源超过大小限制')
      }
      chunks.push(value)
    }
  } finally {
    reader.releaseLock()
  }
  return Buffer.concat(chunks, size)
}

async function cacheUrl(url: string, targetDir: string, extension: string): Promise<void> {
  if (!/^https?:\/\//i.test(url)) return
  const targetPath = path.join(targetDir, hashUrl(url) + extension)
  if (fs.existsSync(targetPath)) return
  const buffer = await fetchScriptAsset(url)
  const tmp = targetPath + '.' + crypto.randomUUID() + '.tmp'
  try {
    fs.writeFileSync(tmp, buffer, { flag: 'wx', mode: 0o600 })
    fs.renameSync(tmp, targetPath)
  } finally {
    fs.rmSync(tmp, { force: true })
  }
}

function hashUrl(url: string): string {
  return crypto.createHash('sha256').update(url).digest('hex')
}
