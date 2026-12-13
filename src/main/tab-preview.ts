import { registerScopedHandler } from './trusted-renderer'
import { BrowserWindow, WebContentsView, nativeImage, screen } from 'electron'
import { existsSync, readdirSync } from 'fs'
import { join } from 'path'

const previewCache = new Map<number, string>()
const cacheTimers = new Map<number, ReturnType<typeof setTimeout>>()
const captures = new Map<number, object>()
let previewRequest = 0
const PREVIEW_WIDTH = 320
const PREVIEW_HEIGHT = 200
let previewWindow: BrowserWindow | null = null
let blurHideTimer: ReturnType<typeof setTimeout> | null = null
const trackedParentWindows = new WeakSet<BrowserWindow>()

function getPreviewWindow(): BrowserWindow {
  if (previewWindow && !previewWindow.isDestroyed()) return previewWindow

  previewWindow = new BrowserWindow({
    width: PREVIEW_WIDTH,
    height: PREVIEW_HEIGHT,
    frame: false,
    transparent: true,
    resizable: false,
    movable: false,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    skipTaskbar: true,
    alwaysOnTop: true,
    focusable: false,
    show: false,
    hasShadow: false,
    backgroundColor: '#00000000',
    webPreferences: {
      partition: 'zhi-preview',
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true
    }
  })
  previewWindow.setIgnoreMouseEvents(true)
  previewWindow.setAlwaysOnTop(true, 'screen-saver')
  previewWindow.on('closed', () => {
    previewRequest++
    previewWindow = null
  })
  return previewWindow
}

function clearBlurHideTimer(): void {
  if (!blurHideTimer) return
  clearTimeout(blurHideTimer)
  blurHideTimer = null
}

function hidePreviewWindow(): void {
  previewRequest++
  clearBlurHideTimer()
  if (previewWindow && !previewWindow.isDestroyed()) {
    previewWindow.hide()
  }
}

function attachParentFocusFallback(parent: BrowserWindow): void {
  if (trackedParentWindows.has(parent)) return
  trackedParentWindows.add(parent)

  parent.on('blur', () => {
    clearBlurHideTimer()
    blurHideTimer = setTimeout(() => {
      hidePreviewWindow()
    }, 500)
  })

  parent.on('focus', () => {
    clearBlurHideTimer()
  })

  parent.on('closed', () => {
    clearBlurHideTimer()
  })
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

function renderPreviewHtml(options: { image?: string; kind?: 'image' | 'newtab' }): string {
  const image = options.image ? escapeHtml(options.image) : ''
  const snowUrl = options.kind === 'newtab' ? getSnowImageUrl() : ''
  const body =
    options.kind === 'newtab'
      ? `<div class="newtab"><div class="bg"></div><div class="time">${new Date().toLocaleTimeString('zh-CN', { hour12: false })}</div><div class="search"></div><div class="grid">${Array.from(
          { length: 6 }
        )
          .map(() => '<span></span>')
          .join('')}</div></div>`
      : `<img class="image" src="${image}" />`

  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'"><style>
html,body{margin:0;width:100%;height:100%;overflow:hidden;background:transparent}
.image,.newtab{width:${PREVIEW_WIDTH}px;height:${PREVIEW_HEIGHT}px;border-radius:14px;border:1px solid rgba(255,255,255,.18);box-sizing:border-box;overflow:hidden;box-shadow:0 14px 42px rgba(0,0,0,.5),0 4px 14px rgba(0,0,0,.3)}
.image{display:block;object-fit:cover;background:#171a22}
.newtab{position:relative;background:#172033;font-family:system-ui,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif}
.bg{position:absolute;inset:0;background:linear-gradient(rgba(20,28,42,.2),rgba(20,28,42,.28)),url('${snowUrl}') center/cover no-repeat}
.time{position:absolute;top:34px;left:0;right:0;color:#fff;font-size:24px;font-weight:800;letter-spacing:1px;text-align:center;text-shadow:0 2px 10px rgba(0,0,0,.35)}
.search{position:absolute;top:77px;left:64px;right:64px;height:21px;border-radius:999px;background:rgba(255,255,255,.28);border:1px solid rgba(255,255,255,.24);backdrop-filter:blur(7px)}
.grid{position:absolute;left:52px;right:52px;bottom:24px;display:grid;grid-template-columns:repeat(3,1fr);gap:10px 12px}
.grid span{height:32px;border-radius:8px;background:rgba(255,255,255,.2);border:1px solid rgba(255,255,255,.14);backdrop-filter:blur(7px)}
</style></head><body>${body}</body></html>`
}

let snowThumbnail: string | undefined
function getSnowImageUrl(): string {
  if (snowThumbnail !== undefined) return snowThumbnail
  // The preview uses an isolated data: document, so it cannot refer to a
  // file: URL. Generate one small thumbnail of the built-in artwork only.
  try {
    const dir = join(__dirname, '../renderer/assets')
    const name = existsSync(dir)
      ? readdirSync(dir).find((n) => /^snow-.*\.jpg$/i.test(n))
      : undefined
    const path = name
      ? join(dir, name)
      : join(process.cwd(), 'src/renderer/src/assets/images/snow.jpg')
    const image = nativeImage.createFromPath(path)
    if (!image.isEmpty()) {
      const bytes = image.resize({ width: 480 }).toJPEG(82)
      return (snowThumbnail = 'data:image/jpeg;base64,' + bytes.toString('base64'))
    }
  } catch {
    /* Keep the solid background if the artwork is unavailable. */
  }
  return (snowThumbnail = '')
}

export function registerTabPreviewHandlers(
  getTabViewById: (tabId: number) => WebContentsView | null
): void {
  registerScopedHandler('tabPreview:capture', async (_event, tabId: number) => {
    const view = getTabViewById(tabId)
    if (!view || view.webContents.isDestroyed()) return null
    const cached = previewCache.get(tabId)
    if (cached) return cached
    const token = {}
    captures.set(tabId, token)
    try {
      const image = await view.webContents.capturePage()
      if (
        view.webContents.isDestroyed() ||
        getTabViewById(tabId) !== view ||
        captures.get(tabId) !== token ||
        image.isEmpty()
      )
        return null

      const { width, height } = image.getSize()
      const target = PREVIEW_WIDTH / PREVIEW_HEIGHT
      const w = Math.min(width, Math.round(height * target))
      const h = Math.min(height, Math.round(width / target))
      const cropped = image.crop({ x: Math.floor((width - w) / 2), y: 0, width: w, height: h })
      const resized = cropped.resize({ width: PREVIEW_WIDTH, height: PREVIEW_HEIGHT })
      const dataUrl = resized.toDataURL()

      previewCache.set(tabId, dataUrl)
      const oldTimer = cacheTimers.get(tabId)
      if (oldTimer) clearTimeout(oldTimer)
      cacheTimers.set(
        tabId,
        setTimeout(() => clearTabPreview(tabId), 5000)
      )

      return dataUrl
    } catch {
      return null
    } finally {
      if (captures.get(tabId) === token) captures.delete(tabId)
    }
  })

  registerScopedHandler('tabPreview:clear', async (_event, tabId: number) => {
    clearTabPreview(tabId)
  })

  registerScopedHandler(
    'tabPreview:show',
    async (event, options: { x: number; y: number; image?: string; kind?: 'image' | 'newtab' }) => {
      if (!Number.isFinite(options.x) || !Number.isFinite(options.y)) return
      if (
        options.kind !== 'newtab' &&
        (!options.image || !/^data:image\/(png|jpeg);base64,/.test(options.image))
      )
        return
      const parent = BrowserWindow.fromWebContents(event.sender)
      if (parent && !parent.isDestroyed()) {
        attachParentFocusFallback(parent)
      }
      clearBlurHideTimer()
      const requestId = ++previewRequest
      const win = getPreviewWindow()
      const area = screen.getDisplayNearestPoint({
        x: Math.round(options.x),
        y: Math.round(options.y)
      }).workArea
      const x = Math.max(
        area.x,
        Math.min(area.x + area.width - PREVIEW_WIDTH, Math.round(options.x - PREVIEW_WIDTH / 2))
      )
      const y = Math.max(
        area.y,
        Math.min(area.y + area.height - PREVIEW_HEIGHT, Math.round(options.y))
      )
      win.setBounds({ x, y, width: PREVIEW_WIDTH, height: PREVIEW_HEIGHT })
      try {
        await win.loadURL(
          'data:text/html;charset=utf-8,' + encodeURIComponent(renderPreviewHtml(options))
        )
        if (requestId === previewRequest && !win.isDestroyed()) {
          win.webContents.navigationHistory.clear()
          win.showInactive()
        }
      } catch {
        // Rapid hover changes may cancel the previous preview navigation.
      }
    }
  )

  registerScopedHandler('tabPreview:hide', async () => {
    hidePreviewWindow()
  })
}

export function clearTabPreview(tabId: number): void {
  previewCache.delete(tabId)
  captures.delete(tabId)
  const timer = cacheTimers.get(tabId)
  if (timer) clearTimeout(timer)
  cacheTimers.delete(tabId)
}

export function disposeTabPreview(): void {
  hidePreviewWindow()
  for (const timer of cacheTimers.values()) clearTimeout(timer)
  cacheTimers.clear()
  captures.clear()
  previewCache.clear()
  if (previewWindow && !previewWindow.isDestroyed()) previewWindow.destroy()
}
