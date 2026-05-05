import fs from 'fs'
import path from 'path'

const MESSAGES_MAX_BYTES = 1024 * 1024

export function resolveManifestMessage(
  extensionPath: string,
  value: string,
  preferredLocale: string,
  defaultLocale?: string
): string {
  const match = value.match(/^__MSG_([A-Za-z0-9_@]+)__$/)
  if (!match) return value
  const key = match[1]
  const localeCandidates = buildLocaleCandidates(preferredLocale, defaultLocale)
  for (const locale of localeCandidates) {
    const messages = readMessages(extensionPath, locale)
    const message = messages[key]
    if (message) return message
  }
  return value
}

function buildLocaleCandidates(preferredLocale: string, defaultLocale?: string): string[] {
  const normalized = normalizeLocale(preferredLocale)
  const base = normalized.split('_')[0]
  const defaults = [normalizeLocale(defaultLocale || ''), 'en'].filter(Boolean)
  return [...new Set([normalized, base, ...defaults])]
}

function readMessages(extensionPath: string, locale: string): Record<string, string> {
  if (!locale) return {}
  const messagesPath = path.join(extensionPath, '_locales', locale, 'messages.json')
  try {
    const stat = fs.statSync(messagesPath)
    if (!stat.isFile() || stat.size > MESSAGES_MAX_BYTES) return {}
    const parsed = JSON.parse(fs.readFileSync(messagesPath, 'utf-8')) as unknown
    if (!isRecord(parsed)) return {}
    const messages: Record<string, string> = {}
    for (const [key, value] of Object.entries(parsed)) {
      if (!isRecord(value) || typeof value.message !== 'string') continue
      messages[key] = value.message
    }
    return messages
  } catch {
    return {}
  }
}

function normalizeLocale(locale: string): string {
  return locale.trim().replace('-', '_')
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}
