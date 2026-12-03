import { app, dialog, shell } from 'electron'
import { join } from 'path'
import { randomUUID } from 'crypto'
import type { BrowserSettings, BrowserSettingsPatch } from '../shared/types'
import {
  DEFAULT_PREFERENCES,
  DeepPartial,
  PREFERENCES_SCHEMA_VERSION,
  Preferences,
  SearchEngineId,
  cloneDefaultPreferences,
  getSearchUrl as buildSearchUrl,
  migratePreferences,
  normalizeUrl,
  validateImport
} from '../shared/preferences'
import { protectString, unprotectString } from './protected-string'
import { readJSON, readJsonFile, writeJSON } from './storage'

const PREFERENCES_FILE = 'preferences.json'
const LEGACY_SETTINGS_FILE = 'settings.json'

let cache: Preferences | null = null
let recoveryPath: string | undefined
let hasLegacyHibernation = false
let encryptedAiKey: string | undefined
let aiKeyLocked = false

export function getPreferences(): Preferences {
  if (cache === null) {
    let migrateKey = false
    let initializeFile = false
    const file = join(getUserDataPath(), PREFERENCES_FILE)
    try {
      const savedPrefs = readJsonFile(file)
      if (savedPrefs === undefined) {
        const legacy = readJSON<unknown>(LEGACY_SETTINGS_FILE, null)
        cache = withRuntimeDefaults(migratePreferences(legacyToPreferences(legacy)))
        initializeFile = true
      } else {
        if (!savedPrefs || typeof savedPrefs !== 'object' || Array.isArray(savedPrefs)) {
          throw new Error('偏好设置格式无效')
        }
        if ('_schemaVersion' in savedPrefs && typeof savedPrefs._schemaVersion === 'number' &&
            savedPrefs._schemaVersion > PREFERENCES_SCHEMA_VERSION) {
          recoveryPath = `${file}.recovery-${randomUUID()}`
        }
        const { _legacyHibernationMigrated, _encryptedAiKey, ...values } = savedPrefs as Record<string, unknown>
        hasLegacyHibernation = _legacyHibernationMigrated === true
        cache = withRuntimeDefaults(migratePreferences(values))
        if (typeof _encryptedAiKey === 'string' && _encryptedAiKey) {
          encryptedAiKey = _encryptedAiKey
          try { cache.ai.apiKey = unprotectString(_encryptedAiKey) } catch {
            cache.ai.apiKey = ''
            aiKeyLocked = true
          }
        } else {
          migrateKey = !!cache.ai.apiKey
        }
      }
    } catch {
      recoveryPath = `${file}.recovery-${randomUUID()}`
      cache = withRuntimeDefaults(cloneDefaultPreferences())
    }
    // Older builds read this separate file even when preferences.json contained defaults.
    // Keep the original intact. A marker in the next successful write makes imports and
    // resets permanent without requiring permission to rename the old file.
    if (!hasLegacyHibernation) {
      try {
        const old = readJsonFile(join(app.getPath('userData'), 'hibernation.json'))
        if (isRecord(old)) {
          cache.hibernation = migratePreferences({ hibernation: old }).hibernation
          hasLegacyHibernation = true
        }
      } catch { /* A damaged legacy file remains available for recovery. */ }
    }
    // Keep an older profile readable if the user's keychain is locked during migration.
    if (initializeFile || (migrateKey && !recoveryPath)) {
      try { commitPreferences(cache) } catch { /* Retry on the next settings save. */ }
    }
  }
  return clonePreferences(cache)
}

function commitPreferences(next: Preferences, discardLockedKey = false): void {
  let protectedKey: string | undefined
  if (next.ai.apiKey) {
    protectedKey = encryptedAiKey && next.ai.apiKey === cache?.ai.apiKey
      ? encryptedAiKey : protectString(next.ai.apiKey)
  } else if (aiKeyLocked && !discardLockedKey) {
    if (next.ai.baseUrl !== cache?.ai.baseUrl) throw new Error('系统凭据暂不可读，请先解锁或重新输入 API Key')
    protectedKey = encryptedAiKey
  }
  const disk = {
    ...next, ai: { ...next.ai, apiKey: '' },
    ...(protectedKey ? { _encryptedAiKey: protectedKey } : {}),
    ...(hasLegacyHibernation ? { _legacyHibernationMigrated: true } : {})
  }
  if (!writeJSON(PREFERENCES_FILE, disk, recoveryPath)) {
    throw new Error('设置未保存，请检查本地存储后重试。')
  }
  recoveryPath = undefined
  encryptedAiKey = protectedKey
  aiKeyLocked = !!protectedKey && !next.ai.apiKey
  cache = next
}

export function updatePreferences(partial: DeepPartial<Preferences>): Preferences {
  const current = getPreferences()
  const next = withRuntimeDefaults(
    migratePreferences(
      deepMerge(current as unknown as Record<string, unknown>, partialToRecord(partial))
    )
  )
  if (next.ai.baseUrl && next.ai.baseUrl !== current.ai.baseUrl) {
    let endpoint: URL
    try { endpoint = new URL(next.ai.baseUrl) } catch { throw new Error('AI 服务地址格式无效') }
    if (!['https:', 'http:'].includes(endpoint.protocol) || endpoint.username || endpoint.password) {
      throw new Error('AI 服务地址必须使用 HTTP 或 HTTPS，且不含登录信息')
    }
  }
  if (next.ai.baseUrl !== current.ai.baseUrl && next.ai.apiKey && next.ai.apiKey === current.ai.apiKey) {
    let sameOrigin = false
    try { sameOrigin = new URL(next.ai.baseUrl).origin === new URL(current.ai.baseUrl).origin } catch { /* cleared endpoint */ }
    if (!sameOrigin) next.ai.apiKey = ''
  }
  commitPreferences(next)
  return clonePreferences(next)
}

export function resetPreferences(): BrowserSettings {
  getPreferences()
  commitPreferences(withRuntimeDefaults(cloneDefaultPreferences()), true)
  return getSettings()
}

export const resetSettings = resetPreferences

export function resetPreferenceGroup(group: string): BrowserSettings {
  const validGroups: Array<keyof Preferences> = [
    'startup',
    'search',
    'appearance',
    'toolbar',
    'tabs',
    'downloads',
    'downloader',
    'hibernation',
    'proxy',
    'webPanels',
    'advanced',
    'adblock',
    'displayLanguage',
    'themeColor',
    'uiFont',
    'ai'
  ]
  if (!validGroups.includes(group as keyof Preferences)) return getSettings()

  const current = getPreferences()
  const defaults = withRuntimeDefaults(cloneDefaultPreferences())
  const key = group as keyof Preferences
  const next = { ...current, [key]: defaults[key], _schemaVersion: PREFERENCES_SCHEMA_VERSION }
  commitPreferences(withRuntimeDefaults(migratePreferences(next)), group === 'ai')
  return getSettings()
}

export function getSettings(): BrowserSettings {
  return toBrowserSettings(getPreferences())
}

export function updateSettings(partial: BrowserSettingsPatch): BrowserSettings {
  const patch = toPreferencePatch(partial)
  updatePreferences(patch)
  return getSettings()
}

export async function selectDownloadPath(): Promise<string | null> {
  const result = await dialog.showOpenDialog({
    title: '选择下载目录',
    defaultPath: getPreferences().downloads.defaultDirectory || app.getPath('downloads'),
    properties: ['openDirectory', 'createDirectory']
  })

  if (result.canceled || result.filePaths.length === 0) return null
  return result.filePaths[0]
}

export function exportPreferences(): { data: string } {
  const prefs = getPreferences()
  const ai: Partial<Preferences['ai']> = prefs.ai
  const proxy: Partial<Preferences['proxy']> = prefs.proxy
  const adblock: Partial<Preferences['adblock']> = prefs.adblock
  delete ai.apiKey
  delete proxy.secret
  delete proxy.subscriptionUrl
  delete adblock.blockHistory
  return { data: JSON.stringify({ ...prefs, ai, proxy, adblock }, null, 2) }
}

export async function exportPreferencesToFile(): Promise<{ success: boolean; error?: string }> {
  const { data } = exportPreferences()
  const result = await dialog.showSaveDialog({
    title: '导出偏好设置',
    defaultPath: 'zhi-preferences.json',
    filters: [{ name: 'JSON', extensions: ['json'] }]
  })
  if (result.canceled || !result.filePath) return { success: false }
  try {
    const { writeFileSync } = await import('fs')
    writeFileSync(result.filePath, data, 'utf-8')
    return { success: true }
  } catch {
    return { success: false, error: '写入文件失败' }
  }
}

export function importPreferences(jsonStr: string): {
  success: boolean
  error?: string
  prefs?: BrowserSettings
} {
  let parsed: unknown
  try {
    parsed = JSON.parse(jsonStr)
  } catch {
    return { success: false, error: 'JSON 解析失败' }
  }

  const validation = validateImport(parsed)
  if (!validation.valid) {
    return { success: false, error: validation.error }
  }

  try {
    const current = getPreferences()
    const next = withRuntimeDefaults(migratePreferences(parsed))
    // Missing private fields in a portable export can reuse credentials only at
    // their existing endpoint. An explicit field in an older backup is honored.
    if (isRecord(parsed)) {
      if (isRecord(parsed.ai) && !('apiKey' in parsed.ai) &&
        next.ai.baseUrl === current.ai.baseUrl && next.ai.baseUrl) {
        next.ai.apiKey = current.ai.apiKey
      }
      if (isRecord(parsed.proxy)) {
        const sameController = next.proxy.apiPort === current.proxy.apiPort
        if (!('secret' in parsed.proxy)) next.proxy.secret = sameController ? current.proxy.secret : ''
        if (!('subscriptionUrl' in parsed.proxy) && sameController) next.proxy.subscriptionUrl = current.proxy.subscriptionUrl
      }
      if (isRecord(parsed.adblock) && !('blockHistory' in parsed.adblock)) {
        next.adblock.blockHistory = current.adblock.blockHistory
      }
    }
    commitPreferences(next)
    return { success: true, prefs: getSettings() }
  } catch {
    return { success: false, error: '设置未导入，请检查本地存储后重试。' }
  }
}

export async function importPreferencesFromFile(): Promise<{
  success: boolean
  error?: string
  prefs?: BrowserSettings
}> {
  const result = await dialog.showOpenDialog({
    title: '导入偏好设置',
    filters: [{ name: 'JSON', extensions: ['json'] }],
    properties: ['openFile']
  })
  if (result.canceled || result.filePaths.length === 0) return { success: false }
  try {
    const { readFileSync } = await import('fs')
    return importPreferences(readFileSync(result.filePaths[0], 'utf-8'))
  } catch {
    return { success: false, error: '读取文件失败' }
  }
}

export function getUserDataPath(): string {
  return join(app.getPath('userData'), 'browser-data')
}

export function openUserDataFolder(): void {
  shell.openPath(getUserDataPath()).catch(() => {
    /* ignore */
  })
}

export function getSearchUrl(query: string): string {
  return buildSearchUrl(getPreferences(), query)
}

function toBrowserSettings(prefs: Preferences): BrowserSettings {
  const newTabBehavior: BrowserSettings['newTabBehavior'] = prefs.startup.newTabUrl
    ? 'homepage'
    : 'blank'

  return {
    ...clonePreferences(prefs),
    searchEngine: prefs.search.defaultEngine,
    homepage: prefs.startup.homepageUrl,
    newTabBehavior,
    restoreSession: prefs.startup.behavior === 'restoreSession',
    downloadPath: prefs.downloads.defaultDirectory,
    askWhereToSaveBeforeDownloading: prefs.downloads.askBeforeDownload,
    saveHistory: prefs.advanced.saveHistory,
    saveDownloadsHistory: prefs.advanced.saveDownloadsHistory,
    devToolsEnabled: prefs.advanced.devToolsEnabled
  }
}

function toPreferencePatch(partial: BrowserSettingsPatch): DeepPartial<Preferences> {
  const record = partialToRecord(partial)
  const patch: DeepPartial<Preferences> = {}
  const preferenceKeys: Array<keyof Preferences> = [
    '_schemaVersion',
    'showBookmarkBar',
    'displayLanguage',
    'webDarkMode',
    'startup',
    'search',
    'appearance',
    'toolbar',
    'tabs',
    'downloads',
    'downloader',
    'hibernation',
    'proxy',
    'webPanels',
    'advanced',
    'adblock',
    'themeColor',
    'uiFont',
    'ai'
  ]

  for (const key of preferenceKeys) {
    if (record[key] !== undefined) {
      ;(patch as Record<string, unknown>)[key] = record[key]
    }
  }

  if (typeof record.searchEngine === 'string') {
    patch.search = {
      ...(patch.search || {}),
      defaultEngine: record.searchEngine as SearchEngineId
    }
  }
  if (typeof record.homepage === 'string') {
    patch.startup = {
      ...(patch.startup || {}),
      homepageUrl: record.homepage
    }
  }
  if (record.newTabBehavior === 'homepage') {
    const homepage =
      typeof record.homepage === 'string' ? record.homepage : getPreferences().startup.homepageUrl
    patch.startup = {
      ...(patch.startup || {}),
      newTabUrl: homepage
    }
  } else if (record.newTabBehavior === 'blank') {
    patch.startup = {
      ...(patch.startup || {}),
      newTabUrl: ''
    }
  }
  if (typeof record.restoreSession === 'boolean') {
    patch.startup = {
      ...(patch.startup || {}),
      behavior: record.restoreSession ? 'restoreSession' : 'newtab'
    }
  }
  if (typeof record.downloadPath === 'string') {
    patch.downloads = {
      ...(patch.downloads || {}),
      defaultDirectory: record.downloadPath
    }
  }
  if (typeof record.askWhereToSaveBeforeDownloading === 'boolean') {
    patch.downloads = {
      ...(patch.downloads || {}),
      askBeforeDownload: record.askWhereToSaveBeforeDownloading
    }
  }
  if (typeof record.saveHistory === 'boolean') {
    patch.advanced = {
      ...(patch.advanced || {}),
      saveHistory: record.saveHistory
    }
  }
  if (typeof record.saveDownloadsHistory === 'boolean') {
    patch.advanced = {
      ...(patch.advanced || {}),
      saveDownloadsHistory: record.saveDownloadsHistory
    }
  }
  if (typeof record.devToolsEnabled === 'boolean') {
    patch.advanced = {
      ...(patch.advanced || {}),
      devToolsEnabled: record.devToolsEnabled
    }
  }

  return patch
}

function legacyToPreferences(data: unknown): DeepPartial<Preferences> {
  if (!isRecord(data)) return {}
  const patch: DeepPartial<Preferences> = {}

  if (typeof data.searchEngine === 'string') {
    patch.search = { defaultEngine: data.searchEngine as SearchEngineId }
  }
  if (typeof data.homepage === 'string') {
    patch.startup = {
      ...(patch.startup || {}),
      homepageUrl: data.homepage,
      newTabUrl: data.newTabBehavior === 'homepage' ? data.homepage : ''
    }
  }
  if (typeof data.restoreSession === 'boolean') {
    patch.startup = {
      ...(patch.startup || {}),
      behavior: data.restoreSession ? 'restoreSession' : 'newtab'
    }
  }
  if (typeof data.downloadPath === 'string') {
    patch.downloads = {
      defaultDirectory: data.downloadPath,
      askBeforeDownload:
        typeof data.askWhereToSaveBeforeDownloading === 'boolean'
          ? data.askWhereToSaveBeforeDownloading
          : DEFAULT_PREFERENCES.downloads.askBeforeDownload
    }
  }
  patch.advanced = {
    saveHistory:
      typeof data.saveHistory === 'boolean'
        ? data.saveHistory
        : DEFAULT_PREFERENCES.advanced.saveHistory,
    saveDownloadsHistory:
      typeof data.saveDownloadsHistory === 'boolean'
        ? data.saveDownloadsHistory
        : DEFAULT_PREFERENCES.advanced.saveDownloadsHistory,
    devToolsEnabled:
      typeof data.devToolsEnabled === 'boolean'
        ? data.devToolsEnabled
        : DEFAULT_PREFERENCES.advanced.devToolsEnabled
  }

  return patch
}

function withRuntimeDefaults(prefs: Preferences): Preferences {
  if (!prefs.downloads.defaultDirectory) {
    prefs.downloads.defaultDirectory = app.getPath('downloads')
  }
  prefs.startup.homepageUrl = prefs.startup.homepageUrl.trim()
  prefs.startup.newTabUrl = prefs.startup.newTabUrl.trim()

  if (isLegacyDefaultStartupUrl(prefs.startup.homepageUrl, ['jianavi.com', 'www.jianavi.com', 'baidu.com', 'www.baidu.com'])) {
    prefs.startup.homepageUrl = DEFAULT_PREFERENCES.startup.homepageUrl
  }
  if (prefs.startup.newTabUrl === 'about:blank') {
    prefs.startup.newTabUrl = DEFAULT_PREFERENCES.startup.newTabUrl
  }
  if (/^zhi:\/\/newtab\/?$/i.test(prefs.startup.newTabUrl)) {
    prefs.startup.newTabUrl = DEFAULT_PREFERENCES.startup.newTabUrl
  }
  return prefs
}

function isLegacyDefaultStartupUrl(value: string, hosts: string[]): boolean {
  const normalized = (normalizeUrl(value) || value).trim().toLowerCase().replace(/\/+$/, '')
  return hosts.some((host) => normalized === `https://${host}` || normalized === `http://${host}`)
}

function clonePreferences(prefs: Preferences): Preferences {
  return JSON.parse(JSON.stringify(prefs)) as Preferences
}

function deepMerge(
  target: Record<string, unknown>,
  source: Record<string, unknown>
): Record<string, unknown> {
  const result = { ...target }
  for (const key of Object.keys(source)) {
    const sourceValue = source[key]
    const targetValue = target[key]
    if (isRecord(sourceValue) && isRecord(targetValue)) {
      result[key] = deepMerge(targetValue, sourceValue)
    } else if (sourceValue !== undefined) {
      result[key] = sourceValue
    }
  }
  return result
}

function partialToRecord(value: unknown): Record<string, unknown> {
  return isRecord(value) ? value : {}
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === 'object' && !Array.isArray(value)
}
