import type { ThemeSnapshot, ThemeSpec } from './types'
import { CHROME_THEME_TOKEN_MAP, DEFAULT_THEME_COLORS } from './token-mapper.config'

interface Rgb {
  r: number
  g: number
  b: number
}

export function mapThemeToSnapshot(theme: ThemeSpec): ThemeSnapshot {
  const colors = {
    frame: theme.colors.frame || DEFAULT_THEME_COLORS.frame,
    toolbar: theme.colors.toolbar || theme.colors.frame || DEFAULT_THEME_COLORS.toolbar,
    tabText: theme.colors.tabText || readableText(theme.colors.frame || DEFAULT_THEME_COLORS.frame),
    tabBackgroundText:
      theme.colors.tabBackgroundText || readableMuted(theme.colors.frame || DEFAULT_THEME_COLORS.frame),
    bookmarkText:
      theme.colors.bookmarkText || readableText(theme.colors.toolbar || DEFAULT_THEME_COLORS.toolbar),
    ntpBackground: theme.colors.ntpBackground || theme.colors.frame || DEFAULT_THEME_COLORS.ntpBackground,
    ntpText:
      theme.colors.ntpText || readableText(theme.colors.ntpBackground || DEFAULT_THEME_COLORS.ntpBackground),
    ntpLink: theme.colors.ntpLink || DEFAULT_THEME_COLORS.ntpLink,
    buttonBackground: theme.colors.buttonBackground || DEFAULT_THEME_COLORS.buttonBackground
  }

  const tokens: Record<string, string> = {
    '--theme-active-id': theme.id,
    '--theme-bg-panel': mix(colors.toolbar, '#ffffff', 0.05),
    '--bg-panel': mix(colors.toolbar, '#ffffff', 0.05),
    '--theme-bg-input': mix(colors.toolbar, '#000000', 0.1),
    '--bg-input': mix(colors.toolbar, '#000000', 0.1),
    '--theme-bg-hover': mix(colors.frame, '#ffffff', 0.08),
    '--bg-hover': mix(colors.frame, '#ffffff', 0.08),
    '--theme-border-soft': rgba(mix(colors.frame, '#ffffff', 0.14), 0.42),
    '--border-subtle': rgba(mix(colors.frame, '#ffffff', 0.14), 0.42),
    '--text-primary': colors.tabText,
    '--text-secondary': colors.tabBackgroundText,
    '--text-muted': rgba(colors.tabBackgroundText, 0.72),
    '--theme-lumen-cool': colors.ntpLink,
    '--lumen-cool': colors.ntpLink,
    '--theme-lumen-warm': rotateHue(colors.ntpLink, 60),
    '--lumen-warm': rotateHue(colors.ntpLink, 60),
    '--theme-ntp-background-repeat': theme.properties.ntpBackgroundRepeat || 'no-repeat',
    '--theme-ntp-background-position': normalizeAlignment(theme.properties.ntpBackgroundAlignment)
  }

  for (const [slot, tokenNames] of Object.entries(CHROME_THEME_TOKEN_MAP)) {
    const value = colors[slot as keyof typeof colors]
    for (const tokenName of tokenNames) {
      tokens[tokenName] = value
    }
  }

  const hsl = rgbToHsl(parseColor(colors.ntpLink))
  tokens['--theme-hue'] = `${Math.round(hsl.h)}`
  tokens['--theme-sat'] = `${Math.round(hsl.s)}%`
  tokens['--theme-lit'] = `${Math.round(hsl.l)}%`

  if (theme.images.ntpBackground) {
    const resourcePath = theme.images.ntpBackground.split('/').map(encodeURIComponent).join('/')
    tokens['--theme-ntp-background-image'] = `url("zhi-theme://${theme.id}/${resourcePath}")`
  } else {
    tokens['--theme-ntp-background-image'] = 'none'
  }

  return {
    id: theme.id,
    name: theme.name,
    source: theme.source,
    tokens,
    colors: theme.colors,
    images: theme.images
  }
}

function parseColor(color: string): Rgb {
  const rgbMatch = color.match(/rgba?\((\d+),\s*(\d+),\s*(\d+)/i)
  if (rgbMatch) {
    return { r: Number(rgbMatch[1]), g: Number(rgbMatch[2]), b: Number(rgbMatch[3]) }
  }
  const hex = color.replace('#', '').trim()
  if (/^[0-9a-f]{6}$/i.test(hex)) {
    return {
      r: parseInt(hex.slice(0, 2), 16),
      g: parseInt(hex.slice(2, 4), 16),
      b: parseInt(hex.slice(4, 6), 16)
    }
  }
  return { r: 31, g: 33, b: 39 }
}

function toCssRgb(rgb: Rgb): string {
  return `rgb(${rgb.r}, ${rgb.g}, ${rgb.b})`
}

function mix(base: string, target: string, amount: number): string {
  const a = parseColor(base)
  const b = parseColor(target)
  return toCssRgb({
    r: Math.round(a.r + (b.r - a.r) * amount),
    g: Math.round(a.g + (b.g - a.g) * amount),
    b: Math.round(a.b + (b.b - a.b) * amount)
  })
}

function rgba(color: string, alpha: number): string {
  const rgb = parseColor(color)
  return `rgba(${rgb.r}, ${rgb.g}, ${rgb.b}, ${alpha})`
}

function luminance(color: string): number {
  const rgb = parseColor(color)
  const channel = (value: number): number => {
    const v = value / 255
    return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)
  }
  return 0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
}

function readableText(background: string): string {
  return luminance(background) > 0.48 ? '#20242c' : '#f3f6ff'
}

function readableMuted(background: string): string {
  return luminance(background) > 0.48 ? '#4f5865' : '#aab1c0'
}

function rgbToHsl(rgb: Rgb): { h: number; s: number; l: number } {
  const r = rgb.r / 255
  const g = rgb.g / 255
  const b = rgb.b / 255
  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  let h = 0
  let s = 0
  const l = (max + min) / 2

  if (max !== min) {
    const d = max - min
    s = l > 0.5 ? d / (2 - max - min) : d / (max + min)
    switch (max) {
      case r:
        h = (g - b) / d + (g < b ? 6 : 0)
        break
      case g:
        h = (b - r) / d + 2
        break
      default:
        h = (r - g) / d + 4
    }
    h /= 6
  }

  return { h: h * 360, s: s * 100, l: l * 100 }
}

function rotateHue(color: string, degrees: number): string {
  const hsl = rgbToHsl(parseColor(color))
  return `hsl(${Math.round((hsl.h + degrees) % 360)}, ${Math.round(hsl.s)}%, ${Math.round(hsl.l)}%)`
}

function normalizeAlignment(value: string | undefined): string {
  if (!value) return 'center center'
  return value.replace(/_/g, ' ')
}
