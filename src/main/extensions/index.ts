import { diagnosticCode } from '../../shared/diagnostics'
import fs from 'fs'
import path from 'path'
import { randomUUID } from 'crypto'
import { app, session } from 'electron'
import {
  addManagedBookmark,
  getManagedBookmarks,
  removeBookmark,
  updateBookmark,
  searchBookmarks
} from '../bookmarks'
import { clearHistory, getHistory, removeHistoryEntry } from '../history'
import { getThemeSystem } from '../themes'
import { getPreferences } from '../settings'
import { getUiLanguage } from '../../shared/i18n'
import { ExtensionInstaller } from './installer'
import { ExtensionRegistry } from './registry'
import { registerExtensionIpcHandlers } from './ipc-handlers'
import { resolveManifestMessage } from './i18n-router'
import {
  CHROME_BRIDGE_METHODS,
  validateChromeBridgePermission
} from './polyfills/chrome-api-bridge.config'
import { getPermissionDetails, readInstallManifest, scorePermissionRisk } from './crx-validator'
import { confirmExtensionInstall } from './permission-prompt'
import {
  checkWebStoreUpdate,
  diffPermissions,
  isVersionNewer,
  type ExtensionUpdateCandidate
} from './updater'
import { DeclarativeNetRequestPolyfill } from './polyfills/declarative-net-request'
import { ServiceWorkerKeepalive } from './polyfills/sw-keepalive'
import type { ElectronExtension, ExtensionInfo, RegistryEntry } from './types'
import type { PermissionDetails } from './crx-validator'

interface ChromeApiCallPayload {
  method: string
  extensionId: string
  args: unknown[]
}

export class ExtensionSystem {
  private registry: ExtensionRegistry
  private installer: ExtensionInstaller
  private dnr: DeclarativeNetRequestPolyfill
  private swKeepalive: ServiceWorkerKeepalive
  private ses: Electron.Session
  private readonly activeOperations = new Set<string>()
  private destroyed = false
  private updateTimer: ReturnType<typeof setInterval> | null = null

  constructor() {
    this.registry = new ExtensionRegistry()
    this.installer = new ExtensionInstaller()
    this.ses = session.defaultSession
    this.dnr = new DeclarativeNetRequestPolyfill(this.ses)
    this.swKeepalive = new ServiceWorkerKeepalive()
  }

  async initialize(): Promise<void> {
    this.dnr.initialize(this.installer.getExtensionsDir())

    await this.loadRegisteredExtensions()
    registerExtensionIpcHandlers(this)
    this.startAutoUpdates()

    console.log(
      `[Extensions] System initialized. ${this.ses.extensions.getAllExtensions().length} extensions loaded.`
    )
  }

  async installFromLocal(dirPath: string): Promise<ExtensionInfo> {
    const extensionPath = this.installer.getLocalExtensionPath(dirPath)
    return this.withExtensionOperation('local:' + path.resolve(extensionPath), async () => {
      const ext = (await this.ses.extensions.loadExtension(extensionPath, {
        allowFileAccess: true
      })) as ElectronExtension
      const previous = this.registry.get(ext.id)
      try {
        return this.registerInstalled(ext, {
          id: ext.id,
          path: extensionPath,
          enabled: true,
          installedAt: previous?.installedAt || Date.now(),
          source: 'local'
        })
      } catch (error) {
        this.unload(ext.id)
        if (previous?.enabled && !this.destroyed) await this.activateRegistered(previous)
        throw error
      }
    })
  }

  async installFromWebStore(urlOrId: string): Promise<ExtensionInfo> {
    const extensionId = this.installer.parseWebStoreUrl(urlOrId)
    if (!extensionId) {
      throw new Error('无效的 Chrome Web Store URL 或扩展 ID')
    }

    return this.withExtensionOperation(extensionId, async () => {
      if (
        this.registry
          .getAll()
          .some((entry) => this.getManagedStorePaths(entry)?.storeId === extensionId)
      ) {
        throw new Error('扩展已安装，请使用扩展更新功能')
      }
      const crxPath = await this.installer.downloadCrx(extensionId)
      const directory = await this.installer.unpackCrx(crxPath, extensionId)
      return this.installPrepared(directory, 'Chrome Web Store', 'webstore')
    })
  }

  async installFromCrxFile(filePath: string): Promise<ExtensionInfo> {
    const crxPath = this.installer.getLocalCrxPath(filePath)
    const directory = await this.installer.unpackCrx(crxPath, `crx-${randomUUID()}`, false)
    return this.installPrepared(directory, 'CRX 文件', 'crx')
  }

  async installFromCrxUrl(url: string): Promise<ExtensionInfo> {
    const crxPath = await this.installer.downloadCrxFromUrl(url)
    const directory = await this.installer.unpackCrx(crxPath, `crx-${randomUUID()}`)
    return this.installPrepared(directory, 'CRX 直链', 'crx')
  }

  private async installPrepared(
    directory: string,
    label: string,
    source: 'crx' | 'webstore'
  ): Promise<ExtensionInfo> {
    const ext = await this.loadPreparedExtension(directory, label)
    try {
      return this.registerInstalled(ext, {
        id: ext.id,
        path: directory,
        enabled: true,
        installedAt: Date.now(),
        source
      })
    } catch (error) {
      this.unload(ext.id)
      this.discardManaged(directory)
      throw error
    }
  }

  private registerInstalled(ext: ElectronExtension, entry: RegistryEntry): ExtensionInfo {
    if (this.destroyed) throw new Error('扩展系统已关闭')
    this.registerRuntimePolyfills(ext)
    this.registry.add(entry)
    return this.toExtensionInfo(ext, entry)
  }

  getPermissionsDetail(extensionId: string): PermissionDetails | null {
    const entry = this.registry.get(extensionId)
    const loaded = (this.ses.extensions.getAllExtensions() as ElectronExtension[]).find(
      (extension) => extension.id === extensionId
    )
    const extensionPath = loaded?.path || entry?.path
    if (!extensionPath) return null
    return getPermissionDetails(extensionPath)
  }

  private async loadPreparedExtension(
    directory: string,
    sourceLabel: string
  ): Promise<ElectronExtension> {
    try {
      await this.confirmPreparedInstall(directory, sourceLabel)
      return (await this.ses.extensions.loadExtension(directory, {
        allowFileAccess: true
      })) as ElectronExtension
    } catch (error) {
      try {
        this.installer.discardPreparedDirectory(directory)
      } catch (cleanupError) {
        console.warn('[Extensions] Failed to clean prepared install:', diagnosticCode(cleanupError))
      }
      throw error
    }
  }

  async checkUpdates(): Promise<ExtensionUpdateCandidate[]> {
    const candidates: ExtensionUpdateCandidate[] = []
    for (const entry of this.registry.getAll()) {
      const managed = this.getManagedStorePaths(entry)
      if (this.destroyed) break
      if (!managed || fs.existsSync(managed.backup)) continue
      const version = this.getEntryVersion(entry)
      const candidate = await checkWebStoreUpdate(entry, version, managed.storeId)
      if (candidate) candidates.push(candidate)
    }
    return candidates
  }

  async applyUpdate(extensionId: string): Promise<ExtensionInfo> {
    return this.withExtensionOperation(extensionId, () => this.applyUpdateLocked(extensionId))
  }

  private async applyUpdateLocked(extensionId: string): Promise<ExtensionInfo> {
    const entry = this.registry.get(extensionId)
    if (!entry) throw new Error('扩展不在注册表中')
    const managed = this.getManagedStorePaths(entry)
    if (!managed) throw new Error('只能更新浏览器管理的商店扩展')
    if (fs.existsSync(managed.backup)) throw new Error('请先启用扩展验证上次更新，再检查更新')
    const oldManifest = readInstallManifest(entry.path)
    const crxPath = await this.installer.downloadCrx(managed.storeId)
    const staged = await this.installer.unpackCrx(crxPath, `update-${randomUUID()}`)
    let detached = false
    let backedUp = false
    let replaced = false
    try {
      const next = readInstallManifest(staged)
      if (!isVersionNewer(next.version, oldManifest.version))
        throw new Error('商店未返回较新的扩展版本')
      const added = diffPermissions(
        oldManifest.permissions,
        oldManifest.hostPermissions,
        next.permissions,
        next.hostPermissions
      )
      if (added.permissions.length || added.hostPermissions.length) {
        const accepted = await confirmExtensionInstall({
          manifest: next,
          risk: scorePermissionRisk(next),
          sourceLabel: '扩展更新权限变更'
        })
        if (!accepted) throw new Error('用户拒绝权限变更')
      }
      if (this.destroyed) throw new Error('扩展系统已关闭')
      if (this.isLoaded(extensionId)) {
        this.unload(extensionId)
        detached = true
      }
      // Chromium derives an unpacked extension's ID from its path when its manifest has no key.
      fs.renameSync(entry.path, managed.backup)
      backedUp = true
      fs.renameSync(staged, entry.path)
      replaced = true
      if (!entry.enabled) return this.toDisabledInfo(entry)
      const updated = await this.activate(entry)
      this.discardManaged(managed.backup)
      return this.toExtensionInfo(updated, entry)
    } catch (error) {
      try {
        if (replaced) fs.renameSync(entry.path, staged)
        if (backedUp) fs.renameSync(managed.backup, entry.path)
        if (detached && !this.destroyed) await this.activate(entry)
      } catch (recoveryError) {
        throw new Error(
          `更新失败，原版本文件已保留，但自动恢复失败。更新：${String(error)}。恢复：${String(recoveryError)}`
        )
      }
      throw error
    } finally {
      this.discardManaged(staged)
    }
  }

  private getManagedStorePaths(
    entry: RegistryEntry
  ): { storeId: string; backup: string } | undefined {
    if (entry.source !== 'webstore') return undefined
    const root = path.resolve(this.installer.getExtensionsDir())
    const directory = path.resolve(entry.path)
    const match = /^([a-p]{32})(?:-update-[a-z0-9]+)?$/.exec(path.basename(directory))
    if (path.dirname(directory) !== root || !match) return undefined
    return { storeId: match[1], backup: path.join(root, `.previous-${entry.id}`) }
  }

  private discardManaged(directory: string): void {
    try {
      this.installer.discardPreparedDirectory(directory)
    } catch (error) {
      console.warn('[Extensions] Could not clean managed directory:', diagnosticCode(error))
    }
  }

  private unload(id: string): void {
    if (this.isLoaded(id)) this.ses.extensions.removeExtension(id)
    this.unregisterRuntimePolyfills(id)
  }

  private async activate(entry: RegistryEntry): Promise<ElectronExtension> {
    const ext = (await this.ses.extensions.loadExtension(entry.path, {
      allowFileAccess: true
    })) as ElectronExtension
    try {
      if (entry.source === 'webstore' && ext.id !== entry.id)
        throw new Error('扩展标识与已安装版本不同')
      if (this.destroyed) throw new Error('扩展系统已关闭')
      this.registerRuntimePolyfills(ext)
      return ext
    } catch (error) {
      this.unload(ext.id)
      throw error
    }
  }

  // Disabled updates are validated on first enable, without executing extension code while disabled.
  private async activateRegistered(entry: RegistryEntry): Promise<ElectronExtension> {
    const managed = this.getManagedStorePaths(entry)
    if (!managed || !fs.existsSync(managed.backup)) return this.activate(entry)
    if (!fs.existsSync(entry.path)) {
      fs.renameSync(managed.backup, entry.path)
      return this.activate(entry)
    }
    try {
      const ext = await this.activate(entry)
      this.discardManaged(managed.backup)
      return ext
    } catch (error) {
      if (this.destroyed) throw error
      const failed = path.join(this.installer.getExtensionsDir(), `.failed-${randomUUID()}`)
      fs.renameSync(entry.path, failed)
      try {
        fs.renameSync(managed.backup, entry.path)
      } catch (recoveryError) {
        fs.renameSync(failed, entry.path)
        throw recoveryError
      }
      this.discardManaged(failed)
      console.warn(
        '[Extensions] Restoring previous version after load failure:',
        diagnosticCode(error)
      )
      return this.activate(entry)
    }
  }

  private assertOperationAvailable(extensionId: string): void {
    if (this.destroyed) throw new Error('扩展系统已关闭')
    if (this.activeOperations.has(extensionId)) throw new Error('扩展正在处理中，请稍后重试')
  }

  private async withExtensionOperation<T>(
    extensionId: string,
    action: () => Promise<T>
  ): Promise<T> {
    this.assertOperationAvailable(extensionId)
    this.activeOperations.add(extensionId)
    try {
      return await action()
    } finally {
      this.activeOperations.delete(extensionId)
    }
  }

  async handleChromeApiCall(
    payload: ChromeApiCallPayload,
    sender: Electron.WebContents
  ): Promise<unknown> {
    if (!CHROME_BRIDGE_METHODS.has(payload.method)) {
      throw new Error(`Unsupported chrome API: ${payload.method}`)
    }
    const extension = this.ses.extensions
      .getAllExtensions()
      .find((item) => item.id === payload.extensionId)
    if (!extension) throw new Error('扩展未启用或未安装')
    validateChromeBridgePermission(payload.method, getStringArray(extension.manifest.permissions))
    switch (payload.method) {
      case 'bookmarks.getTree':
        return [
          {
            id: '0',
            title: 'Zhi',
            children: getManagedBookmarks().map((bookmark) => ({
              id: bookmark.id || bookmark.url,
              title: bookmark.title,
              url: bookmark.url,
              dateAdded: bookmark.createdAt
            }))
          }
        ]
      case 'bookmarks.search':
        return searchBookmarks(readString(payload.args[0])).map((bookmark) => ({
          id: bookmark.id || bookmark.url,
          title: bookmark.title,
          url: bookmark.url,
          dateAdded: bookmark.createdAt
        }))
      case 'bookmarks.create': {
        const input = readRecord(payload.args[0])
        const url = readString(input.url)
        if (!url) throw new Error('bookmarks.create requires url')
        const bookmark = addManagedBookmark({
          url,
          title: readString(input.title) || url,
          folder: readString(input.parentId) || '扩展'
        })
        return { id: bookmark.id || bookmark.url, title: bookmark.title, url: bookmark.url }
      }
      case 'bookmarks.remove':
        removeBookmark(readString(payload.args[0]))
        return true
      case 'bookmarks.update': {
        const id = readString(payload.args[0])
        const input = readRecord(payload.args[1])
        updateBookmark(id, { title: readString(input.title), url: readString(input.url) })
        return true
      }
      case 'history.search': {
        const input = readRecord(payload.args[0])
        return (await getHistory(readNumber(input.maxResults) || 100, readString(input.text))).map(
          (item) => ({
            id: item.id || item.url,
            url: item.url,
            title: item.title,
            lastVisitTime: item.visitedAt
          })
        )
      }
      case 'history.deleteUrl': {
        const input = readRecord(payload.args[0])
        await removeHistoryEntry(readString(input.url))
        return true
      }
      case 'history.deleteAll':
        await clearHistory()
        return true
      case 'tabs.query':
        return [this.senderToTabInfo(sender)]
      case 'tabs.create':
      case 'tabs.remove':
        // Zhi tab ownership lives in TabManager; the bridge returns a no-op result here.
        return payload.method === 'tabs.create' ? this.senderToTabInfo(sender) : true
      case 'i18n.getMessage':
        return this.handleI18nGetMessage(payload)
      case 'theme.getCurrent':
        return getThemeSystem().getActiveSnapshot()
      case 'declarativeNetRequest.getDynamicRules':
        return this.dnr.getDynamicRules(payload.extensionId)
      case 'declarativeNetRequest.updateDynamicRules': {
        const entry = this.registry.get(payload.extensionId)
        if (!entry) throw new Error('扩展不在注册表中')
        return this.dnr.updateDynamicRules(
          payload.extensionId,
          entry.path,
          readRecord(payload.args[0])
        )
      }
      default:
        return null
    }
  }

  uninstall(extensionId: string): void {
    this.assertOperationAvailable(extensionId)
    const entry = this.registry.get(extensionId)
    if (!entry) return
    this.registry.remove(extensionId)
    try {
      this.unload(extensionId)
    } catch (error) {
      this.registry.add(entry)
      throw error
    }
    const managed = this.getManagedStorePaths(entry)
    if (managed) {
      this.discardManaged(entry.path)
      this.discardManaged(managed.backup)
    } else if (entry.source === 'crx') {
      const installed = path.resolve(entry.path)
      const root = path.resolve(this.installer.getExtensionsDir())
      // Both legacy timestamp names and current UUID names are generated under this root.
      if (path.dirname(installed) === root && /^crx-[a-z0-9-]+$/.test(path.basename(installed))) {
        this.discardManaged(installed)
      }
    }
  }

  async enable(extensionId: string): Promise<void> {
    return this.withExtensionOperation(extensionId, async () => {
      const entry = this.registry.get(extensionId)
      if (!entry) throw new Error('扩展不在注册表中')
      if (this.isLoaded(extensionId)) {
        this.registry.setEnabled(extensionId, true)
        return
      }
      const ext = await this.activateRegistered(entry)
      try {
        this.registry.add({ ...entry, id: ext.id, enabled: true }, entry.id)
      } catch (error) {
        this.unload(ext.id)
        throw error
      }
    })
  }

  disable(extensionId: string): void {
    this.assertOperationAvailable(extensionId)
    const entry = this.registry.get(extensionId)
    if (!entry) return
    this.registry.setEnabled(extensionId, false)
    try {
      this.unload(extensionId)
    } catch (error) {
      this.registry.setEnabled(extensionId, entry.enabled)
      throw error
    }
  }

  async reload(extensionId: string): Promise<void> {
    return this.withExtensionOperation(extensionId, async () => {
      const entry = this.registry.get(extensionId)
      if (!entry) throw new Error('扩展不在注册表中')
      this.unload(extensionId)
      if (entry.enabled) await this.activateRegistered(entry)
    })
  }

  getAllInfo(): ExtensionInfo[] {
    const loaded = this.ses.extensions.getAllExtensions() as ElectronExtension[]
    const entries = this.registry.getAll()
    const infos: ExtensionInfo[] = []

    for (const ext of loaded) {
      const entry = entries.find((item) => item.id === ext.id)
      infos.push(this.toExtensionInfo(ext, entry))
    }

    for (const entry of entries) {
      if (!infos.some((info) => info.id === entry.id)) {
        infos.push(this.toDisabledInfo(entry))
      }
    }

    return infos.sort((a, b) => b.installedAt - a.installedAt)
  }

  destroy(): void {
    this.destroyed = true
    if (this.updateTimer) clearInterval(this.updateTimer)
    this.updateTimer = null
    this.swKeepalive.destroy()
  }

  private async loadRegisteredExtensions(): Promise<void> {
    for (const entry of this.registry.getAll()) {
      try {
        // Recover an interruption between the two directory renames, even for disabled items.
        const managed = this.getManagedStorePaths(entry)
        if (managed && !fs.existsSync(entry.path) && fs.existsSync(managed.backup)) {
          fs.renameSync(managed.backup, entry.path)
        }
        if (!entry.enabled || this.destroyed) continue
        const ext = await this.activateRegistered(entry)
        if (ext.id !== entry.id) {
          try {
            this.registry.add({ ...entry, id: ext.id }, entry.id)
          } catch (error) {
            this.unload(ext.id)
            throw error
          }
        }
      } catch (error) {
        console.error('[Extensions] Failed to load extension', diagnosticCode(error))
      }
    }
  }

  private toExtensionInfo(ext: ElectronExtension, entry?: RegistryEntry): ExtensionInfo {
    const manifest = ext.manifest || {}
    const action = getRecord(manifest.action)
    const browserAction = getRecord(manifest.browser_action)
    const optionsUi = getRecord(manifest.options_ui)
    const popupPage = getString(action.default_popup) || getString(browserAction.default_popup)
    const optionsPage = getString(optionsUi.page) || getString(manifest.options_page)
    return {
      id: ext.id,
      name: ext.name || getString(manifest.name) || '未知扩展',
      version: ext.version || getString(manifest.version) || '0.0.0',
      description: getString(manifest.description),
      enabled: true,
      path: ext.path,
      url: ext.url,
      icons: getStringRecord(manifest.icons),
      hasPopup: Boolean(popupPage),
      hasOptions: Boolean(optionsPage),
      popupUrl: getExtensionPageUrl(ext.id, popupPage),
      optionsUrl: getExtensionPageUrl(ext.id, optionsPage),
      permissions: getStringArray(manifest.permissions),
      hostPermissions: getStringArray(manifest.host_permissions),
      installedAt: entry?.installedAt || Date.now(),
      source: entry?.source || 'local'
    }
  }

  private toDisabledInfo(entry: RegistryEntry): ExtensionInfo {
    let manifest: Record<string, unknown> = {}
    try {
      const raw = fs.readFileSync(path.join(entry.path, 'manifest.json'), 'utf-8')
      const parsed = JSON.parse(raw) as unknown
      manifest = isRecord(parsed) ? parsed : {}
    } catch {
      manifest = {}
    }

    const action = getRecord(manifest.action)
    const browserAction = getRecord(manifest.browser_action)
    const optionsUi = getRecord(manifest.options_ui)
    const popupPage = getString(action.default_popup) || getString(browserAction.default_popup)
    const optionsPage = getString(optionsUi.page) || getString(manifest.options_page)
    return {
      id: entry.id,
      name: getString(manifest.name) || '未知扩展',
      version: getString(manifest.version) || '0.0.0',
      description: getString(manifest.description),
      enabled: false,
      path: entry.path,
      url: `chrome-extension://${entry.id}/`,
      icons: getStringRecord(manifest.icons),
      hasPopup: Boolean(popupPage),
      hasOptions: Boolean(optionsPage),
      popupUrl: getExtensionPageUrl(entry.id, popupPage),
      optionsUrl: getExtensionPageUrl(entry.id, optionsPage),
      permissions: getStringArray(manifest.permissions),
      hostPermissions: getStringArray(manifest.host_permissions),
      installedAt: entry.installedAt,
      source: entry.source
    }
  }

  private isLoaded(extensionId: string): boolean {
    return this.ses.extensions.getAllExtensions().some((extension) => extension.id === extensionId)
  }

  private registerRuntimePolyfills(ext: ElectronExtension): void {
    this.dnr.registerExtension(ext.id, ext.path, ext.manifest)
    this.swKeepalive.registerExtension(ext.id, ext.path, ext.manifest)
  }

  private unregisterRuntimePolyfills(extensionId: string): void {
    this.dnr.unregisterExtension(extensionId)
    this.swKeepalive.unregisterExtension(extensionId)
  }

  private startAutoUpdates(): void {
    if (this.updateTimer) return
    this.updateTimer = setInterval(
      () => {
        this.runSilentUpdatePass().catch((error) => {
          console.warn('[Extensions] Auto update pass failed:', diagnosticCode(error))
        })
      },
      12 * 60 * 60 * 1000
    )
  }

  private async runSilentUpdatePass(): Promise<void> {
    const candidates = await this.checkUpdates()
    for (const candidate of candidates) {
      if (this.destroyed) break
      try {
        await this.applyUpdate(candidate.id)
      } catch (error) {
        console.warn('[Extensions] Skipped update', diagnosticCode(error))
      }
    }
  }

  private getEntryVersion(entry: RegistryEntry): string {
    const loaded = (this.ses.extensions.getAllExtensions() as ElectronExtension[]).find(
      (extension) => extension.id === entry.id
    )
    if (loaded?.version) return loaded.version
    try {
      return readInstallManifest(entry.path).version
    } catch {
      return '0.0.0'
    }
  }

  private senderToTabInfo(sender: Electron.WebContents): Record<string, unknown> {
    return {
      id: sender.id,
      active: true,
      highlighted: true,
      url: sender.getURL(),
      title: sender.getTitle(),
      windowId: 1
    }
  }

  private handleI18nGetMessage(payload: ChromeApiCallPayload): string {
    const extensionId = payload.extensionId
    const entry = extensionId ? this.registry.get(extensionId) : undefined
    if (!entry) return ''
    const key = readString(payload.args[0])
    if (!key) return ''
    const manifest = readManifestRecord(entry.path)
    return resolveManifestMessage(
      entry.path,
      `__MSG_${key}__`,
      getLocale(),
      readString(manifest.default_locale)
    )
  }

  private async confirmPreparedInstall(unpackedPath: string, sourceLabel: string): Promise<void> {
    const manifest = readInstallManifest(unpackedPath)
    const risk = scorePermissionRisk(manifest)
    const accepted = await confirmExtensionInstall({ manifest, risk, sourceLabel })
    if (!accepted) {
      throw new Error('用户取消安装')
    }
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}

function getRecord(value: unknown): Record<string, unknown> {
  return isRecord(value) ? value : {}
}

function getString(value: unknown): string {
  return typeof value === 'string' ? value : ''
}

function getStringArray(value: unknown): string[] {
  return Array.isArray(value)
    ? value.filter((item): item is string => typeof item === 'string')
    : []
}

function getStringRecord(value: unknown): Record<string, string> {
  if (!isRecord(value)) return {}
  const result: Record<string, string> = {}
  for (const [key, item] of Object.entries(value)) {
    if (typeof item === 'string') result[key] = item
  }
  return result
}

function readString(value: unknown): string {
  return typeof value === 'string' ? value : ''
}

function getExtensionPageUrl(extensionId: string, page: string): string {
  if (!page) return ''
  try {
    return new URL(page.replace(/^\/+/, ''), `chrome-extension://${extensionId}/`).toString()
  } catch {
    return `chrome-extension://${extensionId}/${page.replace(/^\/+/, '')}`
  }
}

function readNumber(value: unknown): number {
  return typeof value === 'number' && Number.isFinite(value) ? value : 0
}

function readRecord(value: unknown): Record<string, unknown> {
  return isRecord(value) ? value : {}
}

function readManifestRecord(extensionPath: string): Record<string, unknown> {
  try {
    const parsed = JSON.parse(
      fs.readFileSync(path.join(extensionPath, 'manifest.json'), 'utf-8')
    ) as unknown
    return isRecord(parsed) ? parsed : {}
  } catch {
    return {}
  }
}

function getLocale(): string {
  return getUiLanguage(getPreferences().displayLanguage, app.getLocale())
}

let instance: ExtensionSystem | null = null

export function getExtensionSystem(): ExtensionSystem {
  if (!instance) instance = new ExtensionSystem()
  return instance
}
