import fs from 'fs'
import path from 'path'
import { app } from 'electron'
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
    this.state.themes = this.state.themes.map((theme) => {
      if (!theme.path) return theme
      try {
        const localized = parseChromeTheme(
          theme.id,
          theme.path,
          theme.source,
          preferredLocale,
          theme.installedAt
        )
        changed = changed || localized.name !== theme.name || localized.description !== theme.description
        return localized
      } catch {
        return theme
      }
    })
    if (changed) {
      this.save()
      this.writeActiveSnapshot()
    }
  }

  add(theme: ThemeSpec): void {
    if (theme.id === BUILTIN_THEME.id) return
    const index = this.state.themes.findIndex((item) => item.id === theme.id)
    if (index >= 0) this.state.themes[index] = theme
    else this.state.themes.push(theme)
    this.save()
  }

  remove(themeId: string): void {
    if (themeId === BUILTIN_THEME.id) return
    this.state.themes = this.state.themes.filter((theme) => theme.id !== themeId)
    if (this.state.activeThemeId === themeId) {
      this.state.activeThemeId = BUILTIN_THEME.id
      this.writeActiveSnapshot()
    }
    this.save()
  }

  get(themeId: string): ThemeSpec | null {
    return this.getAll().find((theme) => theme.id === themeId) || null
  }

  activate(themeId: string): ThemeSnapshot {
    const theme = this.get(themeId) || BUILTIN_THEME
    this.state.activeThemeId = theme.id
    this.save()
    return this.writeActiveSnapshot()
  }

  getActiveTheme(): ThemeSpec {
    return this.get(this.state.activeThemeId) || BUILTIN_THEME
  }

  getActiveSnapshot(): ThemeSnapshot {
    try {
      if (fs.existsSync(ACTIVE_PATH)) {
        const parsed = JSON.parse(fs.readFileSync(ACTIVE_PATH, 'utf-8')) as unknown
        if (isThemeSnapshot(parsed)) return parsed
      }
    } catch {
      /* active snapshot is a startup cache only */
    }
    return this.writeActiveSnapshot()
  }

  private writeActiveSnapshot(): ThemeSnapshot {
    const snapshot = mapThemeToSnapshot(this.getActiveTheme())
    fs.writeFileSync(ACTIVE_PATH, JSON.stringify(snapshot, null, 2), 'utf-8')
    return snapshot
  }

  private ensureDir(): void {
    if (!fs.existsSync(THEMES_DIR)) fs.mkdirSync(THEMES_DIR, { recursive: true })
  }

  private load(): void {
    try {
      if (!fs.existsSync(REGISTRY_PATH)) return
      const parsed = JSON.parse(fs.readFileSync(REGISTRY_PATH, 'utf-8')) as unknown
      if (!isRegistryState(parsed)) return
      this.state = parsed
    } catch {
      this.state = { activeThemeId: BUILTIN_THEME.id, themes: [] }
    }
  }

  private save(): void {
    this.ensureDir()
    fs.writeFileSync(REGISTRY_PATH, JSON.stringify(this.state, null, 2), 'utf-8')
  }
}

function isRegistryState(value: unknown): value is ThemeRegistryState {
  if (!isRecord(value)) return false
  return (
    typeof value.activeThemeId === 'string' &&
    Array.isArray(value.themes) &&
    value.themes.every(isThemeSpec)
  )
}

function isThemeSpec(value: unknown): value is ThemeSpec {
  return (
    isRecord(value) &&
    typeof value.id === 'string' &&
    typeof value.name === 'string' &&
    typeof value.version === 'string' &&
    typeof value.path === 'string' &&
    isRecord(value.colors) &&
    isRecord(value.images) &&
    isRecord(value.properties)
  )
}

function isThemeSnapshot(value: unknown): value is ThemeSnapshot {
  return (
    isRecord(value) &&
    typeof value.id === 'string' &&
    typeof value.name === 'string' &&
    isRecord(value.tokens) &&
    Object.values(value.tokens).every((item) => typeof item === 'string')
  )
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}
