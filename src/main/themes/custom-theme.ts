import fs from 'fs'
import path from 'path'
import type { ThemeSpec } from './types'
import { parseChromeTheme } from './parser'

export interface CustomThemeInput {
  name: string
  colors: Record<string, string>
  backgroundDataUrl?: string
}

const CUSTOM_IMAGE_MAX_BYTES = 5 * 1024 * 1024
const COLOR_SLOTS = new Set([
  'frame',
  'toolbar',
  'tab_text',
  'tab_background_text',
  'bookmark_text',
  'ntp_background',
  'ntp_text',
  'ntp_link',
  'button_background'
])

export function createCustomTheme(
  themesDir: string,
  input: CustomThemeInput,
  preferredLocale: string
): ThemeSpec {
  const id = `custom-${Date.now().toString(36)}`
  const themeDir = path.join(themesDir, '_user', id)
  fs.mkdirSync(themeDir, { recursive: true })

  const colors: Record<string, number[]> = {}
  for (const [slot, value] of Object.entries(input.colors)) {
    if (!COLOR_SLOTS.has(slot)) continue
    const rgb = parseHexColor(value)
    if (rgb) colors[slot] = rgb
  }

  const images: Record<string, string> = {}
  if (input.backgroundDataUrl) {
    const image = decodeDataUrl(input.backgroundDataUrl)
    if (image) {
      const filename = `background.${image.extension}`
      fs.writeFileSync(path.join(themeDir, filename), image.buffer)
      images.theme_ntp_background = filename
    }
  }

  const manifest = {
    manifest_version: 3,
    name: sanitizeName(input.name),
    version: '1.0.0',
    theme: {
      colors,
      images,
      properties: {
        ntp_background_alignment: 'center',
        ntp_background_repeat: 'no-repeat'
      }
    }
  }

  fs.writeFileSync(path.join(themeDir, 'manifest.json'), JSON.stringify(manifest, null, 2), 'utf-8')
  return parseChromeTheme(id, themeDir, 'user', preferredLocale)
}

function sanitizeName(value: string): string {
  const trimmed = value.trim().slice(0, 80)
  return trimmed || '自创主题'
}

function parseHexColor(value: string): number[] | null {
  const match = value.trim().match(/^#([0-9a-f]{6})$/i)
  if (!match) return null
  const hex = match[1]
  return [parseInt(hex.slice(0, 2), 16), parseInt(hex.slice(2, 4), 16), parseInt(hex.slice(4, 6), 16)]
}

function decodeDataUrl(dataUrl: string): { buffer: Buffer; extension: string } | null {
  const match = dataUrl.match(/^data:(image\/(?:png|jpeg|webp));base64,([A-Za-z0-9+/=]+)$/)
  if (!match) return null
  const buffer = Buffer.from(match[2], 'base64')
  if (buffer.length > CUSTOM_IMAGE_MAX_BYTES) return null
  const extension = match[1] === 'image/jpeg' ? 'jpg' : match[1].split('/')[1]
  return { buffer, extension }
}
