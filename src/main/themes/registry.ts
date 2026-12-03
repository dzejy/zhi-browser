import fs from 'fs'
import path from 'path'
import { app } from 'electron'
import { writeJsonFileAtomic } from '../storage'
import type { ThemeRegistryState, ThemeSnapshot, ThemeSpec, ThemeSummary } from './types'
import { createBuiltinTheme, parseChromeTheme } from './parser'
import { mapThemeToSnapshot } from './token-mapper'
import { DEFAULT_THEME_COLORS } from './token-mapper.config'

const THEMES_DIR = path.join(app.getPath('userData'), 'themes')
const REGISTRY_PATH = path.join(THEMES_DIR, '_registry.json')
const ACTIVE_PATH = path.join(THEMES_DIR, '_active.json')
const BUILTIN_THEME = createBuiltinTheme()

export class ThemeRegistry {
  private state: ThemeRegistryState = { activeThemeId: BUILTIN_THEME.id, themes: [] }

  private needsRecoveryCopy = false

  constructor() {
    this.ensureDir()
    this.load()
  }

  getThemesDir(): string {
    this.ensureDir()
    return THEMES_DIR
  }

  getThemeDir(themeId: string): string {
    return path.join(this.getThemesDir(), themeId)
  }

  getAll(): ThemeSpec[] {
    return [BUILTIN_THEME, ...this.state.themes]
  }

  getSummaries(): ThemeSummary[] {
    const activeId = this.getActiveTheme().id
    return this.getAll().map((theme) => {
      const snapshot = mapThemeToSnapshot(theme)
      return {
        id: theme.id,
        name: theme.name,
        version: theme.version,
        source: theme.source,
        installedAt: theme.installedAt,
        preview: {
          frame: theme.colors.frame || DEFAULT_THEME_COLORS.frame,
          toolbar: theme.colors.toolbar || DEFAULT_THEME_COLORS.toolbar,
          accent: theme.colors.ntpLink || DEFAULT_THEME_COLORS.ntpLink,
          image: snapshot.tokens['--theme-ntp-background-image']
        },
        active: theme.id === activeId
      }
    })
  }

  refreshLocale(preferredLocale: string): void {
    let changed = false
    const themes = this.state.themes.map((theme) => {
      if (!theme.path) return theme
      try {
        const localized = parseChromeTheme(
          theme.id,
          theme.path,
          theme.source,
          preferredLocale,
          theme.installedAt
        )
        // A locally edited manifest can change its assets or colors without changing its name.
        changed = changed || JSON.stringify(localized) !== JSON.stringify(theme)
        return localized
      } catch {
        return theme
      }
    })
    if (changed) {
      this.save({ ...this.state, themes })
    }
  }

  addAndActivate(theme: ThemeSpec): ThemeSnapshot {
    if (theme.id === BUILTIN_THEME.id) throw new Error('不能替换内置主题')
    const themes = this.state.themes.filter(item => item.id !== theme.id)
    this.save({ activeThemeId: theme.id, themes: [...themes, theme] })
    return this.getActiveSnapshot()
  }

  remove(themeId: string): void {
    if (themeId === BUILTIN_THEME.id || !this.get(themeId)) return
    this.save({
      activeThemeId: this.state.activeThemeId === themeId ? BUILTIN_THEME.id : this.state.activeThemeId,
      themes: this.state.themes.filter(theme => theme.id !== themeId)
    })
  }

  get(themeId: string): ThemeSpec | null {
    return this.getAll().find((theme) => theme.id === themeId) || null
  }

  activate(themeId: string): ThemeSnapshot {
    const theme = this.get(themeId)
    if (!theme) throw new Error('找不到该主题，请重新选择')
    this.save({ ...this.state, activeThemeId: theme.id })
    return this.getActiveSnapshot()
  }

  getActiveTheme(): ThemeSpec {
    return this.get(this.state.activeThemeId) || BUILTIN_THEME
  }

  getActiveSnapshot(): ThemeSnapshot {
    return mapThemeToSnapshot(this.getActiveTheme())
  }

  private ensureDir(): void {
    if (!fs.existsSync(THEMES_DIR)) fs.mkdirSync(THEMES_DIR, { recursive: true })
  }

  private load(): void {
    try {
      if (!fs.existsSync(REGISTRY_PATH)) return
      const parsed = JSON.parse(fs.readFileSync(REGISTRY_PATH, 'utf-8')) as unknown
      if (!isRecord(parsed) || !Array.isArray(parsed.themes)) throw new Error('主题索引格式无效')
      const themes = parsed.themes.filter(isThemeSpec).filter(theme => theme.id !== BUILTIN_THEME.id)
      this.needsRecoveryCopy = themes.length !== parsed.themes.length
      const active = themes.find(theme => theme.id === parsed.activeThemeId)
      this.state = { themes, activeThemeId: active?.id ?? BUILTIN_THEME.id }
    } catch {
      this.needsRecoveryCopy = true
      this.state = { activeThemeId: BUILTIN_THEME.id, themes: [] }
    }
  }

  private save(next: ThemeRegistryState): void {
    this.ensureDir()
    writeJsonFileAtomic(REGISTRY_PATH, next, this.needsRecoveryCopy ? REGISTRY_PATH + '.recovery' : undefined)
    this.needsRecoveryCopy = false
    this.state = next
    // Preserve the on-disk snapshot for existing consumers. The registry is authoritative.
    try { writeJsonFileAtomic(ACTIVE_PATH, this.getActiveSnapshot()) } catch {
      console.warn('[Themes] 无法刷新主题快照缓存')
    }
  }
}

function isThemeSpec(value: unknown): value is ThemeSpec {
  return (
    isRecord(value) &&
    typeof value.id === 'string' &&
    typeof value.name === 'string' &&
    typeof value.version === 'string' &&
    typeof value.path === 'string' &&
    isStringMap(value.colors) && isStringMap(value.images) && isStringMap(value.properties)
  )
}

function isStringMap(value: unknown): boolean {
  return isRecord(value) && Object.values(value).every(item => typeof item === 'string')
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}
