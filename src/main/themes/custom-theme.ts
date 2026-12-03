import fs from 'fs'
import { randomUUID } from 'crypto'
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
  const id = `custom-${randomUUID()}`
  const themeDir = path.join(themesDir, '_user', id)

  const colors: Record<string, number[]> = {}
  for (const [slot, value] of Object.entries(input.colors)) {
    if (!COLOR_SLOTS.has(slot)) continue
    const rgb = parseHexColor(value)
    if (rgb) colors[slot] = rgb
  }

  const image = input.backgroundDataUrl ? decodeDataUrl(input.backgroundDataUrl) : null
  if (input.backgroundDataUrl && !image) throw new Error('背景图片无效，请选择 5 MB 以内的 PNG、JPEG 或 WebP')
  const images: Record<string, string> = {}
  if (image) images.theme_ntp_background = 'background.' + image.extension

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

  fs.mkdirSync(path.dirname(themeDir), {recursive: true})
  fs.mkdirSync(themeDir)
  try {
    if (image) fs.writeFileSync(path.join(themeDir, images.theme_ntp_background), image.buffer)
    fs.writeFileSync(path.join(themeDir, 'manifest.json'), JSON.stringify(manifest, null, 2), 'utf-8')
    return parseChromeTheme(id, themeDir, 'user', preferredLocale)
  } catch (error) {
    discardNewCustomTheme(themesDir, id)
    throw error
  }
}

export function discardNewCustomTheme(themesDir: string, id: string): void {
  if (!/^custom-[a-f0-9-]{36}$/.test(id)) return
  const root = path.resolve(themesDir, '_user')
  const target = path.resolve(root, id)
  if (path.dirname(target) === root) fs.rmSync(target, {recursive: true, force: true})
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
  const valid = extension === 'png' ? buffer.length >= 24 && buffer.subarray(0,8).equals(Buffer.from('89504e470d0a1a0a','hex'))
    : extension === 'jpg' ? buffer.length >= 4 && buffer[0] === 0xff && buffer[1] === 0xd8 && buffer[2] === 0xff
    : buffer.length >= 16 && buffer.toString('ascii',0,4) === 'RIFF' && buffer.toString('ascii',8,12) === 'WEBP'
  return valid ? { buffer, extension } : null
}
