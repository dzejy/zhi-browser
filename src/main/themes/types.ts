export type ThemeSource = 'builtin' | 'cws' | 'local' | 'user'

export interface ChromeThemeColors {
  frame?: string
  toolbar?: string
  tabText?: string
  tabBackgroundText?: string
  bookmarkText?: string
  ntpBackground?: string
  ntpText?: string
  ntpLink?: string
  buttonBackground?: string
}

export interface ChromeThemeImages {
  themeFrame?: string
  themeToolbar?: string
  ntpBackground?: string
  ntpAttribution?: string
}

export interface ChromeThemeProperties {
  ntpBackgroundAlignment?: string
  ntpBackgroundRepeat?: string
}

export interface ThemeSpec {
  id: string
  name: string
  version: string
  description: string
  source: ThemeSource
  installedAt: number
  path: string
  colors: ChromeThemeColors
  images: ChromeThemeImages
  properties: ChromeThemeProperties
}

export interface ThemeSnapshot {
  id: string
  name: string
  source: ThemeSource
  tokens: Record<string, string>
  colors: ChromeThemeColors
  images: ChromeThemeImages
}

export interface ThemeRegistryState {
  activeThemeId: string
  themes: ThemeSpec[]
}

export interface ThemeSummary {
  id: string
  name: string
  version: string
  source: ThemeSource
  installedAt: number
  preview: {
    frame: string
    toolbar: string
    accent: string
    image?: string
  }
  active: boolean
}
