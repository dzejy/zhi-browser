import fs from 'fs'
import path from 'path'
import { session } from 'electron'
import { ExtensionInstaller } from './installer'
import { ExtensionRegistry } from './registry'
import { registerExtensionIpcHandlers } from './ipc-handlers'
import { getPermissionDetails, readInstallManifest, scorePermissionRisk } from './crx-validator'
import { confirmExtensionInstall } from './permission-prompt'
import { DeclarativeNetRequestPolyfill } from './polyfills/declarative-net-request'
import { ServiceWorkerKeepalive } from './polyfills/sw-keepalive'
import type { ElectronExtension, ExtensionInfo, RegistryEntry } from './types'
import type { PermissionDetails } from './crx-validator'

export class ExtensionSystem {
  private registry: ExtensionRegistry
  private installer: ExtensionInstaller
  private dnr: DeclarativeNetRequestPolyfill
  private swKeepalive: ServiceWorkerKeepalive
  private ses: Electron.Session

  constructor() {
    this.registry = new ExtensionRegistry()
    this.installer = new ExtensionInstaller()
    this.ses = session.defaultSession
    this.dnr = new DeclarativeNetRequestPolyfill(this.ses)
    this.swKeepalive = new ServiceWorkerKeepalive()
  }

  async initialize(): Promise<void> {
    this.dnr.initialize(this.installer.getExtensionsDir())

    this.ses.extensions.on('extension-loaded', (_event, extension) => {
      console.log(`[Extensions] Loaded: ${extension.name} (${extension.id})`)
    })

    this.ses.extensions.on('extension-unloaded', (_event, extension) => {
      console.log(`[Extensions] Unloaded: ${extension.name} (${extension.id})`)
    })

    await this.loadRegisteredExtensions()
    registerExtensionIpcHandlers(this)

    console.log(
      `[Extensions] System initialized. ${this.ses.extensions.getAllExtensions().length} extensions loaded.`
    )
  }

  async installFromLocal(dirPath: string): Promise<ExtensionInfo> {
    const extensionPath = this.installer.getLocalExtensionPath(dirPath)
    const ext = (await this.ses.extensions.loadExtension(extensionPath, {
      allowFileAccess: true
    })) as ElectronExtension
    this.registerRuntimePolyfills(ext)

    this.registry.add({
      id: ext.id,
      path: extensionPath,
      enabled: true,
      installedAt: Date.now(),
      source: 'local'
    })

    return this.toExtensionInfo(ext)
  }

  async installFromWebStore(urlOrId: string): Promise<ExtensionInfo> {
    const extensionId = this.installer.parseWebStoreUrl(urlOrId)
    if (!extensionId) {
      throw new Error('无效的 Chrome Web Store URL 或扩展 ID')
    }

    const crxPath = await this.installer.downloadCrx(extensionId)
    const unpackedPath = await this.installer.unpackCrx(crxPath, extensionId)
    await this.confirmPreparedInstall(unpackedPath, 'Chrome Web Store')
    const ext = (await this.ses.extensions.loadExtension(unpackedPath, {
      allowFileAccess: true
    })) as ElectronExtension
    this.registerRuntimePolyfills(ext)

    this.registry.add({
      id: ext.id,
      path: unpackedPath,
      enabled: true,
      installedAt: Date.now(),
      source: 'webstore'
    })

    return this.toExtensionInfo(ext)
  }

  async installFromCrxFile(filePath: string): Promise<ExtensionInfo> {
    const crxPath = this.installer.getLocalCrxPath(filePath)
    const unpackedPath = await this.installer.unpackCrx(
      crxPath,
      `crx-${Date.now().toString(36)}`,
      false
    )
    await this.confirmPreparedInstall(unpackedPath, 'CRX 文件')
    const ext = (await this.ses.extensions.loadExtension(unpackedPath, {
      allowFileAccess: true
    })) as ElectronExtension
    this.registerRuntimePolyfills(ext)

    this.registry.add({
      id: ext.id,
      path: unpackedPath,
      enabled: true,
      installedAt: Date.now(),
      source: 'crx'
    })

    return this.toExtensionInfo(ext)
  }

  async installFromCrxUrl(url: string): Promise<ExtensionInfo> {
    const crxPath = await this.installer.downloadCrxFromUrl(url)
    const unpackedPath = await this.installer.unpackCrx(
      crxPath,
      `crx-${Date.now().toString(36)}`
    )
    await this.confirmPreparedInstall(unpackedPath, 'CRX 直链')
    const ext = (await this.ses.extensions.loadExtension(unpackedPath, {
      allowFileAccess: true
    })) as ElectronExtension
    this.registerRuntimePolyfills(ext)

    this.registry.add({
      id: ext.id,
      path: unpackedPath,
      enabled: true,
      installedAt: Date.now(),
      source: 'crx'
    })

    return this.toExtensionInfo(ext)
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

  uninstall(extensionId: string): void {
    this.unregisterRuntimePolyfills(extensionId)
    this.removeLoadedExtension(extensionId)
    this.registry.remove(extensionId)
  }

  async enable(extensionId: string): Promise<void> {
    const entry = this.registry.get(extensionId)
    if (!entry) throw new Error('扩展不在注册表中')

    if (!this.isLoaded(extensionId)) {
      const ext = (await this.ses.extensions.loadExtension(entry.path, {
        allowFileAccess: true
      })) as ElectronExtension
      if (ext.id !== entry.id) {
        this.unregisterRuntimePolyfills(entry.id)
        this.registerRuntimePolyfills(ext)
        this.registry.remove(entry.id)
        this.registry.add({ ...entry, id: ext.id, enabled: true })
        return
      }
      this.registerRuntimePolyfills(ext)
    }
    this.registry.setEnabled(extensionId, true)
  }

  disable(extensionId: string): void {
    this.unregisterRuntimePolyfills(extensionId)
    this.removeLoadedExtension(extensionId)
    this.registry.setEnabled(extensionId, false)
  }

  async reload(extensionId: string): Promise<void> {
    const entry = this.registry.get(extensionId)
    if (!entry) throw new Error('扩展不在注册表中')

    this.removeLoadedExtension(extensionId)
    if (entry.enabled) {
      const ext = (await this.ses.extensions.loadExtension(entry.path, {
        allowFileAccess: true
      })) as ElectronExtension
      this.registerRuntimePolyfills(ext)
    }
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
      if (!entry.enabled && !infos.some((info) => info.id === entry.id)) {
        infos.push(this.toDisabledInfo(entry))
      }
    }

    return infos.sort((a, b) => b.installedAt - a.installedAt)
  }

  destroy(): void {
    this.swKeepalive.destroy()
  }

  private async loadRegisteredExtensions(): Promise<void> {
    const entries = this.registry.getEnabled()

    for (const entry of entries) {
      try {
        if (!fs.existsSync(entry.path)) {
          console.warn(`[Extensions] Missing path: ${entry.path}`)
          continue
        }
        const ext = (await this.ses.extensions.loadExtension(entry.path, {
          allowFileAccess: true
        })) as ElectronExtension
        if (ext.id !== entry.id) {
          this.unregisterRuntimePolyfills(entry.id)
          this.registry.remove(entry.id)
          this.registry.add({ ...entry, id: ext.id })
        }
        this.registerRuntimePolyfills(ext)
      } catch (error) {
        console.error(`[Extensions] Failed to load ${entry.path}:`, error)
      }
    }
  }

  private toExtensionInfo(ext: ElectronExtension, entry?: RegistryEntry): ExtensionInfo {
    const manifest = ext.manifest || {}
    const action = getRecord(manifest.action)
    const browserAction = getRecord(manifest.browser_action)
    const optionsUi = getRecord(manifest.options_ui)
    return {
      id: ext.id,
      name: ext.name || getString(manifest.name) || '未知扩展',
      version: ext.version || getString(manifest.version) || '0.0.0',
      description: getString(manifest.description),
      enabled: true,
      path: ext.path,
      url: ext.url,
      icons: getStringRecord(manifest.icons),
      hasPopup: Boolean(getString(action.default_popup) || getString(browserAction.default_popup)),
      hasOptions: Boolean(getString(optionsUi.page) || getString(manifest.options_page)),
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
    return {
      id: entry.id,
      name: getString(manifest.name) || '未知扩展',
      version: getString(manifest.version) || '0.0.0',
      description: getString(manifest.description),
      enabled: false,
      path: entry.path,
      url: `chrome-extension://${entry.id}/`,
      icons: getStringRecord(manifest.icons),
      hasPopup: Boolean(getString(action.default_popup) || getString(browserAction.default_popup)),
      hasOptions: Boolean(getString(optionsUi.page) || getString(manifest.options_page)),
      permissions: getStringArray(manifest.permissions),
      hostPermissions: getStringArray(manifest.host_permissions),
      installedAt: entry.installedAt,
      source: entry.source
    }
  }

  private isLoaded(extensionId: string): boolean {
    return this.ses.extensions.getAllExtensions().some((extension) => extension.id === extensionId)
  }

  private removeLoadedExtension(extensionId: string): void {
    if (!this.isLoaded(extensionId)) return
    try {
      this.ses.extensions.removeExtension(extensionId)
    } catch (error) {
      console.warn(`[Extensions] Failed to remove ${extensionId}:`, error)
    }
  }

  private registerRuntimePolyfills(ext: ElectronExtension): void {
    this.dnr.registerExtension(ext.id, ext.path, ext.manifest)
    this.swKeepalive.registerExtension(ext.id, ext.path, ext.manifest)
  }

  private unregisterRuntimePolyfills(extensionId: string): void {
    this.dnr.unregisterExtension(extensionId)
    this.swKeepalive.unregisterExtension(extensionId)
  }

  private async confirmPreparedInstall(unpackedPath: string, sourceLabel: string): Promise<void> {
    const manifest = readInstallManifest(unpackedPath)
    const risk = scorePermissionRisk(manifest)
    const accepted = await confirmExtensionInstall({ manifest, risk, sourceLabel })
    if (!accepted) {
      fs.rmSync(unpackedPath, { recursive: true, force: true })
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
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : []
}

function getStringRecord(value: unknown): Record<string, string> {
  if (!isRecord(value)) return {}
  const result: Record<string, string> = {}
  for (const [key, item] of Object.entries(value)) {
    if (typeof item === 'string') result[key] = item
  }
  return result
}

let instance: ExtensionSystem | null = null

export function getExtensionSystem(): ExtensionSystem {
  if (!instance) instance = new ExtensionSystem()
  return instance
}
