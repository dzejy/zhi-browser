import type { Session, WebContents } from 'electron'
import type { SniffedResource } from './types'
import { getWebRequestRouter } from '../web-request-router'

const LIMIT = 500
const mediaKinds: [SniffedResource['resourceType'], RegExp, RegExp][] = [
  [
    'video',
    /^(?:video\/|application\/(?:vnd\.apple\.mpegurl|x-mpegurl|dash\+xml))/,
    /^(?:mp4|webm|mkv|flv|avi|mov|m3u8|mpd|m4v|ogv)$/
  ],
  ['audio', /^audio\//, /^(?:mp3|flac|ogg|wav|aac|m4a|opus|weba|oga)$/],
  ['image', /^image\/(?!x-icon|vnd.microsoft.icon)/, /^(?:png|jpe?g|gif|webp|avif|tiff?|bmp|svg)$/],
  [
    'document',
    /^(?:application\/(?:pdf|msword|rtf|epub\+zip|vnd\.(?:openxmlformats|ms-excel|ms-powerpoint|oasis\.opendocument))|text\/(?:csv|markdown))/,
    /^(?:pdf|epub|pptx?|docx?|xlsx?|odt|rtf|txt|csv|md)$/
  ],
  [
    'archive',
    /^application\/(?:zip|x-(?:zip|rar|7z|tar|bittorrent)|vnd\.rar|gzip)/,
    /^(?:zip|rar|7z|tar|gz|bz2|torrent)$/
  ]
]

function describe(
  url: URL,
  type: string,
  disposition: string
): Pick<SniffedResource, 'resourceType' | 'filename'> | null {
  if (
    type.startsWith('text/html') ||
    /^(?:www\.)?(?:google-analytics\.com|doubleclick\.net)$/i.test(url.hostname)
  )
    return null
  const suggested = /filename\*?=(?:UTF-8''|"?)([^";]+)/i.exec(disposition)
  let name = suggested?.[1] || url.pathname.split('/').pop() || ''
  try {
    name = decodeURIComponent(name)
  } catch {
    /* keep literal filename */
  }
  name = name.split(/[\\/]/).pop()?.trim().slice(0, 256) || ''
  const ext = name.includes('.') ? name.split('.').pop()?.toLowerCase() || '' : ''
  const kind =
    mediaKinds.find(([, mime]) => mime.test(type)) ??
    mediaKinds.find(([, , pattern]) => pattern.test(ext))
  if (!kind || /^(?:ico|cur)$/.test(ext)) return null
  const fallback = type.split('/').pop()?.split('+')[0]?.slice(0, 12) || 'bin'
  return { resourceType: kind[0], filename: ext ? name : (name || 'resource') + '.' + fallback }
}
type ResourceListener = (tabId: number, count: number) => void
export class ResourceSnifferService {
  private resources = new Map<number, Map<string, SniffedResource>>()
  private listeners = new Set<ResourceListener>()
  private tracked = new Set<number>()
  private pending = new Map<number, SniffedResource>()
  private timers = new Map<number, NodeJS.Timeout>()
  private installed = false

  trackTab(contents: WebContents): void {
    const id = contents.id
    if (!contents.session.isPersistent() || this.tracked.has(id)) return
    this.tracked.add(id)
    contents.on('did-navigate', (_event, url) => {
      const main = this.pending.get(id)
      this.clearResourcesForTab(id)
      if (main && url.split('#')[0] === main.url) this.add(main)
    })
    contents.once('destroyed', () => {
      this.tracked.delete(id)
      this.clearResourcesForTab(id)
    })
  }
  private add(resource: SniffedResource): void {
    const id = resource.tabId
    const rows = this.resources.get(id) ?? new Map<string, SniffedResource>()
    const existing = rows.get(resource.url)
    if (existing) {
      if (existing.size || !resource.size) return
      existing.size = resource.size
    } else {
      if (rows.size >= LIMIT) rows.delete(rows.keys().next().value!)
      rows.set(resource.url, resource)
      this.resources.set(id, rows)
    }
    if (this.timers.has(id)) return
    this.timers.set(
      id,
      setTimeout(() => {
        this.timers.delete(id)
        this.listeners.forEach((listener) => listener(id, rows.size))
      }, 100)
    )
  }
  setup(session: Session): void {
    if (this.installed) return
    this.installed = true
    getWebRequestRouter(session).addHeadersReceivedHandler((details) => {
      const tabId = details.webContentsId
      if (
        !tabId ||
        !this.tracked.has(tabId) ||
        details.statusCode < 200 ||
        details.statusCode >= 300 ||
        details.url.length > 16384 ||
        !/^https?:\/\//i.test(details.url) ||
        details.method === 'HEAD'
      )
        return
      const url = new URL(details.url)
      if (url.username || url.password) return
      url.hash = ''
      const headers = details.responseHeaders || {}
      const header = (lower: string, standard: string): string =>
        headers[lower]?.[0] || headers[standard]?.[0] || ''
      const contentType = header('content-type', 'Content-Type').split(';')[0].toLowerCase().trim()
      const meta = describe(url, contentType, header('content-disposition', 'Content-Disposition'))
      if (!meta) return
      const total = header('content-range', 'Content-Range').match(/\/(\d+)$/)?.[1]
      const size = total || header('content-length', 'Content-Length')
      const resource: SniffedResource = {
        id: 'sniff-' + Date.now().toString(36) + '-' + Math.random().toString(36).slice(2, 9),
        tabId,
        timestamp: Date.now(),
        contentType,
        url: url.href,
        ...meta,
        size: /^\d+$/.test(size) ? size : null
      }
      if (details.resourceType === 'mainFrame') this.pending.set(tabId, resource)
      else this.add(resource)
      return null
    })
  }
  getResourcesForTab(tabId: number): SniffedResource[] {
    return [...(this.resources.get(tabId)?.values() ?? [])]
  }
  clearResourcesForTab(tabId: number): void {
    this.pending.delete(tabId)
    clearTimeout(this.timers.get(tabId))
    this.timers.delete(tabId)
    if (this.resources.delete(tabId)) this.listeners.forEach((listener) => listener(tabId, 0))
  }
  onResourceFound(listener: ResourceListener): void {
    this.listeners.add(listener)
  }
  removeListener(listener: ResourceListener): void {
    this.listeners.delete(listener)
  }
}
export const resourceSniffer = new ResourceSnifferService()
