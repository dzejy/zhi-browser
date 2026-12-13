import { reportUIError } from '../reportError'
import { useEffect } from 'react'
import type { BrowserSettings } from '../../../shared/types'
import { DENSITY_VALUES } from '../../../shared/uiScale'
interface ThemeSnapshot {
  id: string
  name: string
  source: 'builtin' | 'cws' | 'local' | 'user'
  tokens: Record<string, string>
}
export const THEMES = [
  { id: 'void', name: '深空黑', color: '#0c0d11' },
  { id: 'ocean', name: '深海蓝', color: '#0a1628' },
  { id: 'nebula', name: '星云紫', color: '#12091f' },
  { id: 'forest', name: '墨绿森林', color: '#0b1510' },
  { id: 'charcoal', name: '炭烧灰', color: '#141210' },
  { id: 'light', name: '素白', color: '#f5f5f7' },
  { id: 'apple', name: '苹果', color: '#1c1c1e' }
] as const

export type ThemeId = (typeof THEMES)[number]['id']

export type UiVisualMode = 'elegant' | 'lumen'

export const UI_VISUAL_MODE_STORAGE_KEY = 'zhi.ui.visualMode'

export function readUiVisualMode(): UiVisualMode {
  const saved = window.localStorage.getItem(UI_VISUAL_MODE_STORAGE_KEY)
  return saved === 'elegant' || saved === 'lumen' ? saved : 'lumen'
}

function applyAppearance(settings: BrowserSettings | null): (() => void) | undefined {
  if (!settings) return undefined
  const root = document.documentElement
  const values = DENSITY_VALUES[settings.appearance.density]
  const layout = settings.personal.layout
  const tabHeight = layout.tabHeight || values.tabbar
  root.dataset.density = settings.appearance.density
  root.dataset.tabShape = layout.tabShape
  root.dataset.bookmarkLabels = layout.bookmarkLabels
  root.dataset.sidebarSide = layout.sidebarSide
  root.style.setProperty('--ui-scale', '1.3')
  root.style.setProperty('--sl-tab-width', layout.tabWidth + 'px')
  root.style.setProperty(
    '--sl-url-width',
    layout.addressWidth ? layout.addressWidth + 'px' : 'none'
  )
  root.style.setProperty('--sl-bookmarks', layout.bookmarkSize + 'px')
  root.style.setProperty('--sl-bookmark-gap', layout.bookmarkGap + 'px')
  for (const [i, key] of layout.titleOrder.entries()) {
    root.style.setProperty('--title-' + key, String(i + 1))
    root.style.setProperty(
      '--show-' + key,
      layout.titleHidden.includes(key) ? 'none' : 'inline-flex'
    )
  }
  root.style.setProperty('--chrome-height', `${tabHeight + values.toolbar}px`)
  root.style.setProperty('--tabbar-height', `${tabHeight}px`)
  root.style.setProperty('--toolbar-height', `${values.toolbar}px`)
  root.style.setProperty('--tab-height', `${layout.tabHeight ? tabHeight - 8 : values.tab}px`)
  root.style.setProperty('--address-bar-height', `${values.address}px`)
  const custom = settings.appearance.accentColor
  root.style.setProperty(
    '--sl-choice',
    /^#[a-f0-9]{6}$/i.test(custom) && !['#91cefa', '#dc2626'].includes(custom.toLowerCase())
      ? custom
      : 'var(--sl-hue, var(--sl-ice))'
  )
  root.setAttribute('data-theme-color', settings.themeColor)
  root.setAttribute('data-ui-font', settings.uiFont)

  const setTheme = (mode: 'dark' | 'light'): void => {
    root.setAttribute('data-theme', mode)
  }

  if (settings.appearance.themeMode === 'system') {
    const mq = window.matchMedia('(prefers-color-scheme: dark)')
    setTheme(mq.matches ? 'dark' : 'light')
    const listener = (event: MediaQueryListEvent): void =>
      setTheme(event.matches ? 'dark' : 'light')
    mq.addEventListener('change', listener)
    return () => mq.removeEventListener('change', listener)
  }

  setTheme(settings.appearance.themeMode)
  return undefined
}

const appliedThemeTokens = new Set<string>()

function applyThemeSnapshot(snapshot: ThemeSnapshot | null): void {
  if (!snapshot) return
  const root = document.documentElement
  root.setAttribute('data-active-zhi-theme', snapshot.id)
  root.dataset.themeSource = snapshot.source
  for (const token of appliedThemeTokens) root.style.removeProperty(token)
  appliedThemeTokens.clear()
  if (snapshot.source === 'builtin') return
  for (const [token, value] of Object.entries(snapshot.tokens)) {
    if (
      !token.startsWith('--theme-') &&
      !token.startsWith('--bg-') &&
      !token.startsWith('--fg-') &&
      !token.startsWith('--text-') &&
      !token.startsWith('--color-') &&
      !token.startsWith('--border-') &&
      !token.startsWith('--lumen-') &&
      token !== '--accent'
    ) {
      continue
    }
    appliedThemeTokens.add(token)
    root.style.setProperty(token, value)
  }
}

export function useAppearance(settings: BrowserSettings | null): void {
  useEffect(() => applyAppearance(settings), [settings])
  const enabled = Boolean(settings)
  const fallback = settings?.personal.layout.name === '经典 3.4' ? 'void' : 'ocean'
  useEffect(() => {
    if (!enabled) return
    let initial = true
    const unsubscribe = window.api.onThemeChanged((snapshot) => {
      initial = false
      applyThemeSnapshot(snapshot)
    })
    window.api
      .themesGetActive()
      .then((snapshot) => {
        if (initial) applyThemeSnapshot(snapshot)
      })
      .catch(reportUIError)

    // The side panel uses another WebContents and must follow appearance changes live.
    const sync = (): void => {
      const theme = window.localStorage.getItem('zhi.theme.current')
      document.documentElement.dataset.appTheme =
        THEMES.find((item) => item.id === theme)?.id ?? fallback
      document.documentElement.dataset.uiVariant = readUiVisualMode()
    }
    sync()
    window.addEventListener('storage', sync)
    return () => {
      initial = false
      unsubscribe()
      window.removeEventListener('storage', sync)
    }
  }, [enabled, fallback])
}
