import { ipcMain } from 'electron'
import { app } from 'electron'
import { getPreferences } from '../settings'
import { getUiLanguage } from '../../shared/i18n'
import { registerThemeAssetProtocol } from './asset-server'
import { createCustomTheme, type CustomThemeInput } from './custom-theme'
import { ThemeInstaller } from './installer'
import { ThemeRegistry } from './registry'
import type { ThemeSnapshot, ThemeSummary } from './types'

interface ThemeSystemOptions {
  sendToRenderers: (channel: string, payload: unknown) => void
}

export class ThemeSystem {
  private readonly registry = new ThemeRegistry()
  private readonly installer = new ThemeInstaller(this.registry.getThemesDir(), () => this.getLocale())
  private initialized = false
  private sendToRenderers: ThemeSystemOptions['sendToRenderers'] = () => undefined

  initialize(options: ThemeSystemOptions): void {
    this.sendToRenderers = options.sendToRenderers
    if (this.initialized) return
    this.initialized = true
    registerThemeAssetProtocol(this.registry)
    this.registerIpc()
  }

  listThemes(): ThemeSummary[] {
    this.registry.refreshLocale(this.getLocale())
    return this.registry.getSummaries()
  }

  getActiveSnapshot(): ThemeSnapshot {
    this.registry.refreshLocale(this.getLocale())
    return this.registry.getActiveSnapshot()
  }

  activate(themeId: string): ThemeSnapshot {
    const snapshot = this.registry.activate(themeId)
    this.broadcast(snapshot)
    return snapshot
  }

  async installFromWebStore(urlOrId: string): Promise<ThemeSnapshot> {
    const theme = await this.installer.installFromWebStore(urlOrId)
    this.registry.add(theme)
    return this.activate(theme.id)
  }

  createFromInput(input: unknown): ThemeSnapshot {
    if (!isCustomThemeInput(input)) throw new Error('自创主题输入无效')
    const theme = createCustomTheme(this.registry.getThemesDir(), input, this.getLocale())
    this.registry.add(theme)
    return this.activate(theme.id)
  }

  remove(themeId: string): ThemeSnapshot {
    this.registry.remove(themeId)
    const snapshot = this.registry.getActiveSnapshot()
    this.broadcast(snapshot)
    return snapshot
  }

  private broadcast(snapshot: ThemeSnapshot): void {
    this.sendToRenderers('theme:changed', snapshot)
  }

  private registerIpc(): void {
    ipcMain.handle('themes:list', () => this.listThemes())
    ipcMain.handle('themes:get-active', () => this.getActiveSnapshot())
    ipcMain.handle('themes:activate', (_event, themeId: string) => this.activate(themeId))
    ipcMain.handle('themes:install-from-cws', (_event, urlOrId: string) =>
      this.installFromWebStore(urlOrId)
    )
    ipcMain.handle('themes:create-custom', (_event, input: unknown) => this.createFromInput(input))
    ipcMain.handle('themes:remove', (_event, themeId: string) => this.remove(themeId))
  }

  private getLocale(): string {
    return getUiLanguage(getPreferences().displayLanguage, app.getLocale())
  }
}

let instance: ThemeSystem | null = null

export function getThemeSystem(): ThemeSystem {
  if (!instance) instance = new ThemeSystem()
  return instance
}

function isCustomThemeInput(value: unknown): value is CustomThemeInput {
  if (!isRecord(value) || typeof value.name !== 'string' || !isRecord(value.colors)) return false
  if (value.name.length > 120) return false
  if (
    value.backgroundDataUrl !== undefined &&
    (typeof value.backgroundDataUrl !== 'string' || value.backgroundDataUrl.length > 8_000_000)
  ) {
    return false
  }
  return Object.values(value.colors).every((item) => typeof item === 'string' && item.length <= 16)
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}
