import fs from 'fs'
import path from 'path'
import type {
  ChromeThemeColors,
  ChromeThemeImages,
  ChromeThemeProperties,
  ThemeSource,
  ThemeSpec
} from './types'
import { resolveManifestMessage } from '../extensions/i18n-router'

const MANIFEST_MAX_BYTES = 2 * 1024 * 1024

export function parseChromeTheme(
  id: string,
  themePath: string,
  source: ThemeSource,
  preferredLocale = '',
  installedAt = Date.now()
): ThemeSpec {
  const manifestPath = path.join(themePath, 'manifest.json')
  const stat = fs.statSync(manifestPath)
  if (!stat.isFile() || stat.size > MANIFEST_MAX_BYTES) {
    throw new Error('主题 manifest 过大或不可读')
  }

  const parsed = JSON.parse(fs.readFileSync(manifestPath, 'utf-8')) as unknown
  if (!isRecord(parsed)) throw new Error('主题 manifest 格式无效')
  const theme = isRecord(parsed.theme) ? parsed.theme : null
  if (!theme) throw new Error('不是 Chrome 主题扩展')

  return {
    id,
    name:
      resolveManifestMessage(
        themePath,
        readString(parsed.name) || '未命名主题',
        preferredLocale,
        readString(parsed.default_locale)
      ) || '未命名主题',
    version: readString(parsed.version) || '0.0.0',
    description: resolveManifestMessage(
      themePath,
      readString(parsed.description),
      preferredLocale,
      readString(parsed.default_locale)
    ),
    source,
    installedAt,
    path: themePath,
    colors: parseColors(theme.colors),
    images: parseImages(theme.images),
    properties: parseProperties(theme.properties)
  }
}

export function createBuiltinTheme(): ThemeSpec {
  return {
    id: 'lumen-native',
    name: 'Lumen 原生',
    version: '1.0.0',
    description: 'Zhi 默认主题',
    source: 'builtin',
    installedAt: 0,
    path: '',
    colors: {},
    images: {},
    properties: {}
  }
}

function parseColors(value: unknown): ChromeThemeColors {
  if (!isRecord(value)) return {}
  return {
    frame: readColor(value.frame),
    toolbar: readColor(value.toolbar),
    tabText: readColor(value.tab_text),
    tabBackgroundText: readColor(value.tab_background_text),
    bookmarkText: readColor(value.bookmark_text),
    ntpBackground: readColor(value.ntp_background),
    ntpText: readColor(value.ntp_text),
    ntpLink: readColor(value.ntp_link),
    buttonBackground: readColor(value.button_background)
  }
}

function parseImages(value: unknown): ChromeThemeImages {
  if (!isRecord(value)) return {}
  return {
    themeFrame: readSafeAssetPath(value.theme_frame),
    themeToolbar: readSafeAssetPath(value.theme_toolbar),
    ntpBackground: readSafeAssetPath(value.theme_ntp_background),
    ntpAttribution: readSafeAssetPath(value.theme_ntp_attribution)
  }
}

function parseProperties(value: unknown): ChromeThemeProperties {
  if (!isRecord(value)) return {}
  return {
    ntpBackgroundAlignment: readString(value.ntp_background_alignment),
    ntpBackgroundRepeat: readString(value.ntp_background_repeat)
  }
}

function readColor(value: unknown): string | undefined {
  if (!Array.isArray(value) || value.length < 3) return undefined
  const rgb = value.slice(0, 3).map((item) => {
    if (typeof item !== 'number' || item < 0 || item > 255) return null
    return Math.round(item)
  })
  if (rgb.some((item) => item === null)) return undefined
  return `rgb(${rgb.join(', ')})`
}

function readSafeAssetPath(value: unknown): string | undefined {
  if (typeof value !== 'string' || !value.trim() || value.length > 4096) return undefined
  const normalized = value.replace(/\\/g, '/').replace(/^\/+/, '')
  if (normalized.split('/').includes('..') || /^[a-zA-Z][a-zA-Z\d+.-]*:/.test(normalized)) return undefined
  return normalized
}

function readString(value: unknown): string {
  return typeof value === 'string' && value.length <= 4096 ? value : ''
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}
