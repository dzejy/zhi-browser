import { normalizeUrl } from '../../../../shared/preferences'

export function webUrl(input: string): string {
  const value = input.trim()
  if (
    /^[a-z][\w+.-]*:/i.test(value) &&
    !/^https?:\/\//i.test(value) &&
    !/^[\w.-]+:\d+(?:[/?#]|$)/.test(value)
  )
    return ''
  const normalized = normalizeUrl(value)
  try {
    const parsed = new URL(normalized)
    if (!['http:', 'https:'].includes(parsed.protocol) || parsed.username || parsed.password)
      return ''
    return normalized
  } catch {
    return ''
  }
}

export function shortcutUrl(input: string): string {
  const value = input.trim()
  if (
    /^zhi:\/\/(?:all|newtab|settings|bookmarks|history|downloads|shortcuts|commands|extensions|themes)\/?$/i.test(
      value
    )
  )
    return value
  if (/^(?:file:\/\/|chrome-extension:\/\/[a-z]{32}\/)/i.test(value) && URL.canParse(value))
    return value
  return webUrl(value)
}

export function searchAddress(template: string, query: string): string {
  const encoded = encodeURIComponent(query)
  return template.includes('%s') ? template.replaceAll('%s', encoded) : template + encoded
}

export function engineTemplate(input: string): string {
  const url = webUrl(input)
  if (!url) return ''
  // A term appended to a bare host must never become part of the hostname.
  const template = /^https?:\/\/[^/?#]+$/i.test(url) ? url + '/' : url
  try {
    return new URL(searchAddress(template, 'query')).origin === new URL(url).origin ? template : ''
  } catch {
    return ''
  }
}
