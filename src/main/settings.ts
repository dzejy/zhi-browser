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
import {
  classicLayout,
  defaultPersonalization,
  normalizePersonalization
} from '../shared/personalization'
import { protectString, unprotectString } from './protected-string'
import { readJSON, readJsonFile, writeJSON, writeJsonFileAtomic } from './storage'

const PREFERENCES_FILE = 'preferences.json'
const LEGACY_SETTINGS_FILE = 'settings.json'

let cache: Preferences | null = null
let generatedSecret = false
let recoveryPath: string | undefined
let hasLegacyHibernation = false
type Secret = 'ai' | 'proxy' | 'subscription'
type Vault = Partial<Record<Secret, string>>
let encrypted: Vault = {}
const locked = new Set<Secret>()
const fields = ['ai', 'proxy', 'subscription'] as const
function values(p: DeepPartial<Preferences>): Vault {
  return { ai: p.ai?.apiKey, proxy: p.proxy?.secret, subscription: p.proxy?.subscriptionUrl }
}
function setValue(p: Preferences, key: Secret, plain: string): void {
  if (key === 'ai') p.ai.apiKey = plain
  else if (key === 'proxy') p.proxy.secret = plain
  else p.proxy.subscriptionUrl = plain
}
async function seal(p: DeepPartial<Preferences>): Promise<Vault> {
  const prepared: Vault = {}
  for (const key of fields) {
    const raw = values(p)[key]
    if (
      raw &&
      typeof raw === 'string' &&
      (!encrypted[key] || raw !== (cache && values(cache)[key]))
    ) {
      prepared[key] = await protectString(raw)
    }
  }
  return prepared
}

// Resolve OS-protected values once before exposing settings or starting the proxy.
export async function initializeSettings(): Promise<void> {
  getPreferences()
  const current = cache!
  for (const key of fields) {
    const cipher = encrypted[key]
    if (!cipher) continue
    try {
      setValue(current, key, await unprotectString(cipher))
      locked.delete(key)
    } catch {
      locked.add(key)
    }
  }
  try {
    const prepared = await seal(current)
    if (Object.keys(prepared).length && !recoveryPath) commitPreferences(current, prepared)
  } catch {
    // Never fall back to writing a plaintext key. A fresh profile can still save
    // unrelated settings while the OS credential store is unavailable.
    if (generatedSecret && !encrypted.proxy) current.proxy.secret = ''
  }
}

export function getPreferences(): Preferences {
  if (cache === null) {
    const file = join(getUserDataPath(), PREFERENCES_FILE)
    try {
      const savedPrefs = readJsonFile(file)
      if (savedPrefs === undefined) {
        const legacy = readJSON<unknown>(LEGACY_SETTINGS_FILE, null)
        cache = withRuntimeDefaults(migratePreferences(legacyToPreferences(legacy)))
        if (!legacy) {
          cache.proxy.secret = randomUUID()
          generatedSecret = true
        }
        if (legacy) cache.personal.layout = structuredClone(classicLayout)
        if (app.commandLine?.hasSwitch('public-profile')) {
          cache.personal.layout.quickSearch = false
          cache.personal.layout.pins = ['downloads', 'star', 'history']
          cache.personal.layout.hidden = ['proxy', 'media', 'code', 'ai', 'panel', 'command']
          cache.personal.layout.titleHidden = ['extensions', 'variant']
          cache.showBookmarkBar = false
          cache.ai.enabled = false
        }
      } else {
        if (!savedPrefs || typeof savedPrefs !== 'object' || Array.isArray(savedPrefs)) {
          throw new Error('偏好设置格式无效')
        }
        if (
          '_schemaVersion' in savedPrefs &&
          typeof savedPrefs._schemaVersion === 'number' &&
          savedPrefs._schemaVersion > PREFERENCES_SCHEMA_VERSION
        ) {
          recoveryPath = `${file}.recovery-${randomUUID()}`
        }
        const {
          _legacyHibernationMigrated,
          _encryptedAiKey,
          _encryptedProxy,
          _encryptedSubscription,
          ...rest
        } = savedPrefs as Record<string, unknown>
        hasLegacyHibernation = _legacyHibernationMigrated === true
        cache = withRuntimeDefaults(migratePreferences(rest))
        if (!rest.personal) {
          cache.personal = {
            ...structuredClone(defaultPersonalization),
            layout: structuredClone(classicLayout),
            wheel: false
          }
        }
        const stored = {
          ai: _encryptedAiKey,
          proxy: _encryptedProxy,
          subscription: _encryptedSubscription
        }
        for (const key of fields) {
          const cipher = stored[key]
          if (typeof cipher !== 'string' || !cipher) continue
          encrypted[key] = cipher
          setValue(cache, key, '')
          locked.add(key)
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
      } catch {
        /* A damaged legacy file remains available for recovery. */
      }
    }
  }
  return clonePreferences(cache)
}

function commitPreferences(next: Preferences, prepared: Vault = {}, discard: Secret[] = []): void {
  const vault: Vault = {}
  for (const key of fields) {
    const plain = values(next)[key]
    if (plain) {
      const cipher =
        prepared[key] ?? (cache && plain === values(cache)[key] ? encrypted[key] : undefined)
      if (!cipher) throw new Error('系统凭据尚未加密')
      vault[key] = cipher
    } else if (locked.has(key) && !discard.includes(key)) {
      if (
        key === 'ai'
          ? next.ai.baseUrl !== cache?.ai.baseUrl
          : next.proxy.apiPort !== cache?.proxy.apiPort
      )
        throw new Error('系统凭据暂不可读，请先解锁或重新输入')
      vault[key] = encrypted[key]
    }
  }
  const disk = {
    ...next,
    ai: { ...next.ai, apiKey: '' },
    proxy: { ...next.proxy, secret: '', subscriptionUrl: '' },
    _encryptedAiKey: vault.ai,
    _encryptedProxy: vault.proxy,
    _encryptedSubscription: vault.subscription,
    ...(hasLegacyHibernation ? { _legacyHibernationMigrated: true } : {})
  }
  if (!writeJSON(PREFERENCES_FILE, disk, recoveryPath)) {
    throw new Error('设置未保存，请检查本地存储后重试。')
  }
  recoveryPath = undefined
  encrypted = vault
  for (const key of fields) if (!vault[key] || prepared[key]) locked.delete(key)
  cache = next
}

function validEndpoint(value: string): boolean {
  try {
    const parsed = new URL(value)
    return ['https:', 'http:'].includes(parsed.protocol) && !parsed.username && !parsed.password
  } catch {
    return false
  }
}

export function updatePreferences(
  partial: DeepPartial<Preferences>,
  prepared: Vault = {}
): Preferences {
  const current = getPreferences()
  const next = withRuntimeDefaults(
    migratePreferences(
      deepMerge(current as unknown as Record<string, unknown>, partialToRecord(partial))
    )
  )
  if (partial.personal?.gestures)
    next.personal.gestures = normalizePersonalization(partial.personal).gestures
  if (next.ai.baseUrl && next.ai.baseUrl !== current.ai.baseUrl) {
    if (!validEndpoint(next.ai.baseUrl)) {
      throw new Error('AI 服务地址必须使用 HTTP 或 HTTPS，且不含登录信息')
    }
  }
  if (
    next.ai.baseUrl !== current.ai.baseUrl &&
    next.ai.apiKey &&
    next.ai.apiKey === current.ai.apiKey
  ) {
    let sameOrigin = false
    try {
      sameOrigin = new URL(next.ai.baseUrl).origin === new URL(current.ai.baseUrl).origin
    } catch {
      /* cleared endpoint */
    }
    if (!sameOrigin) next.ai.apiKey = ''
  }
  commitPreferences(
    next,
    prepared,
    fields.filter((key) => values(partial)[key] === '')
  )
  return clonePreferences(next)
}

export function resetPreferences(): BrowserSettings {
  getPreferences()
  const defaults = withRuntimeDefaults(cloneDefaultPreferences())
  defaults.proxy.secret = ''
  commitPreferences(defaults, {}, [...fields])
  return getSettings()
}

export function resetSettings(): Promise<BrowserSettings> {
  return queueSettings(resetPreferences)
}

export function resetPreferenceGroup(group: string): Promise<BrowserSettings> {
  return queueSettings(() => resetGroup(group))
}

function resetGroup(group: string): BrowserSettings {
  const validGroups: Array<keyof Preferences> = [
    'personal',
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
  if (group === 'proxy') next.proxy.secret = ''
  commitPreferences(
    withRuntimeDefaults(migratePreferences(next)),
    {},
    group === 'ai' ? ['ai'] : group === 'proxy' ? ['proxy', 'subscription'] : []
  )
  return getSettings()
}

export function getSettings(): BrowserSettings {
  return toBrowserSettings(getPreferences())
}

let settingsQueue = Promise.resolve()
export function settledSettings(): Promise<void> {
  return settingsQueue
}
// A slow credential operation cannot overwrite a later import, edit or reset.
// Keep the queue usable even if one write is rejected by the OS.
function queueSettings<T>(operation: () => T | Promise<T>): Promise<T> {
  const result = settingsQueue.then(operation)
  settingsQueue = result.then(
    () => {},
    () => {}
  )
  return result
}
export function updateSettings(partial: BrowserSettingsPatch): Promise<BrowserSettings> {
  return queueSettings(async () => {
    const patch = toPreferencePatch(partial)
    const prepared = await seal(patch)
    updatePreferences(patch, prepared)
    return getSettings()
  })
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
  prefs.personal.localStats = false
  prefs.personal.projectNote = ''
  const portable = Object.fromEntries(
    Object.entries(prefs).filter(([key]) => Object.hasOwn(DEFAULT_PREFERENCES, key))
  )
  return { data: JSON.stringify({ ...portable, ai, proxy, adblock }, null, 2) }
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
    writeJsonFileAtomic(result.filePath, JSON.parse(data))
    return { success: true }
  } catch {
    return { success: false, error: '写入文件失败' }
  }
}

type ImportResult = { success: boolean; error?: string; prefs?: BrowserSettings }
const MAX_IMPORT_BYTES = 8 * 1024 * 1024

export function importPreferences(jsonStr: string): Promise<ImportResult> {
  return queueSettings(() => applyImport(jsonStr))
}

async function applyImport(jsonStr: string): Promise<ImportResult> {
  if (Buffer.byteLength(jsonStr, 'utf8') > MAX_IMPORT_BYTES)
    return { success: false, error: '设置文件超过 8 MB' }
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
    const portable = Object.fromEntries(
      Object.entries(parsed as Record<string, unknown>).filter(([key]) =>
        Object.hasOwn(DEFAULT_PREFERENCES, key)
      )
    )
    const next = withRuntimeDefaults(migratePreferences(portable))
    // Consent and the selected local note are bound to the current profile.
    next.personal.localStats = current.personal.localStats
    next.personal.projectNote = current.personal.projectNote
    if (next.ai.baseUrl && !validEndpoint(next.ai.baseUrl))
      return { success: false, error: 'AI 服务地址格式无效' }
    if (!current.ai.enabled || current.ai.baseUrl !== next.ai.baseUrl) next.ai.enabled = false
    // Missing private fields in a portable export can reuse credentials only at
    // their existing endpoint. An explicit field in an older backup is honored.
    if (isRecord(parsed)) {
      if (
        isRecord(parsed.ai) &&
        !('apiKey' in parsed.ai) &&
        next.ai.baseUrl === current.ai.baseUrl &&
        next.ai.baseUrl
      ) {
        next.ai.apiKey = current.ai.apiKey
      }
      if (isRecord(parsed.proxy)) {
        const sameController = next.proxy.apiPort === current.proxy.apiPort
        if (!('secret' in parsed.proxy))
          next.proxy.secret = sameController ? current.proxy.secret : ''
        if (!('subscriptionUrl' in parsed.proxy) && sameController)
          next.proxy.subscriptionUrl = current.proxy.subscriptionUrl
      }
      if (isRecord(parsed.adblock) && !('blockHistory' in parsed.adblock)) {
        next.adblock.blockHistory = current.adblock.blockHistory
      }
    }
    const prepared = await seal(next)
    commitPreferences(next, prepared)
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
    const { readFile, stat } = await import('node:fs/promises')
    const file = result.filePaths[0]
    const info = await stat(file)
    if (!info.isFile() || info.size > MAX_IMPORT_BYTES)
      return { success: false, error: '请选择不超过 8 MB 的设置文件' }
    return importPreferences(await readFile(file, 'utf-8'))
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
    ai: { ...prefs.ai, apiKey: '' },
    proxy: { ...prefs.proxy, secret: '', subscriptionUrl: '' },
    publicProfile: app.commandLine?.hasSwitch('public-profile') ?? false,
    credentials: {
      ai: !!prefs.ai.apiKey,
      proxy: !!prefs.proxy.secret,
      subscription: !!prefs.proxy.subscriptionUrl,
      locked: locked.size > 0
    },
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
    'personal',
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

  if (
    isLegacyDefaultStartupUrl(prefs.startup.homepageUrl, [
      'jianavi.com',
      'www.jianavi.com',
      'baidu.com',
      'www.baidu.com'
    ])
  ) {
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
    if (['__proto__', 'prototype', 'constructor'].includes(key)) continue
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
