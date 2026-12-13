import { aliasUrl } from '../shared/personalization'
import { getPreferences, getSearchUrl } from './settings'
import { normalizeUrl } from '../shared/preferences'
import { isAbsolute } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parse as parseDomain } from 'tldts'

export interface ClassifiedUrl {
  type: 'url' | 'search' | 'newtab'
  value: string
}

export function classifyInput(input: string): ClassifiedUrl {
  const trimmed = input.trim()

  if (!trimmed || trimmed === 'about:blank') {
    return { type: 'newtab', value: 'zhi://newtab' }
  }

  // Tolerate slash variants users commonly type: zhi:\\all, zhi:/all, zhi:\all, zhi:all, etc.
  const zhiMatch = trimmed.match(/^zhi:[\\/]*([a-z]+)[\\/]*$/i)
  if (zhiMatch) {
    const page = zhiMatch[1].toLowerCase()
    if (page === 'newtab') {
      return { type: 'newtab', value: 'zhi://newtab' }
    }
    if (
      page === 'all' ||
      page === 'settings' ||
      page === 'bookmarks' ||
      page === 'history' ||
      page === 'downloads' ||
      page === 'shortcuts' ||
      page === 'commands' ||
      page === 'extensions' ||
      page === 'themes'
    ) {
      return { type: 'url', value: `zhi://${page}` }
    }
  }

  if (/^[-a-z0-9_]{1,20}\s+/i.test(trimmed)) {
    const alias = aliasUrl(trimmed, getPreferences().personal.aliases)
    if (alias) return { type: 'url', value: alias }
  }
  const localFileUrl = toLocalFileUrl(trimmed)
  if (localFileUrl) {
    return { type: 'url', value: localFileUrl }
  }

  const normalized = normalizeUrl(trimmed)
  if (normalized) return { type: 'url', value: normalized }

  return { type: 'search', value: getSearchUrl(trimmed) }
}

// Pasting from another application is an explicit shortcut for web navigation.
// Quoted drive paths and network shares must not become a local navigation
// or be disclosed to a search provider. Manual file navigation is unchanged.
export function pasteDestination(input: string): string | undefined {
  const trimmed = input.trim()
  if (!trimmed || trimmed.length > 8192 || /[\0\r\n]/.test(trimmed)) return
  const bare = trimmed.replace(/^['"]\s*/, '')
  if (/^(?:[a-z]:[\\/]|[\\/]|(?:javascript|data|file|blob|chrome-extension|vbscript):)/i.test(bare))
    return
  try {
    const { value } = classifyInput(trimmed)
    const url = new URL(value)
    if (['http:', 'https:', 'zhi:'].includes(url.protocol) && !url.username && !url.password)
      return value
  } catch {
    /* Reject malformed URLs without changing the active tab. */
  }
  return
}

function toLocalFileUrl(input: string): string {
  if (!input) return ''
  const unquoted =
    (input.startsWith('"') && input.endsWith('"')) || (input.startsWith("'") && input.endsWith("'"))
      ? input.slice(1, -1).trim()
      : input
  if (!unquoted) return ''
  if (unquoted.startsWith('file://')) return unquoted
  if (/^[a-zA-Z]:[\\/]/.test(unquoted) || unquoted.startsWith('\\\\') || isAbsolute(unquoted)) {
    return pathToFileURL(unquoted).toString()
  }
  return ''
}

export function getWwwFallbackUrl(failedUrl: string, errorCode: number): string | null {
  // Chromium ERR_NAME_NOT_RESOLVED. Other failures belong to the requested origin.
  if (errorCode !== -105) return null
  try {
    const url = new URL(failedUrl)
    if (url.protocol !== 'https:' || url.port || url.href !== url.origin + '/') return null
    const host = url.hostname
    if (host.startsWith('www.') || host.endsWith('.onion') || host.endsWith('.arpa')) return null
    const parsed = parseDomain(host, { allowPrivateDomains: true })
    if (
      !parsed.isIcann ||
      parsed.isPrivate ||
      parsed.domain !== host ||
      !/^[a-z0-9.-]+$/.test(host)
    )
      return null
    return 'https://www.' + host + '/'
  } catch {
    return null
  }
}
