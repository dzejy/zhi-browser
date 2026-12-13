import { diagnosticCode } from '../../../shared/diagnostics'
import fs from 'fs'
import path from 'path'
import { BrowserWindow, session } from 'electron'
import { createChromeApiBridgeScript } from './chrome-api-bridge'

interface ExtensionManifest {
  background?: {
    service_worker?: unknown
    type?: unknown
  }
}

interface KeepaliveEntry {
  window: BrowserWindow
  timer: ReturnType<typeof setInterval>
  generatedPagePath: string
}

const GENERATED_BACKGROUND_PAGE = '_zhi_generated_background_page.html'
const KEEPALIVE_INTERVAL_MS = 25_000

export class ServiceWorkerKeepalive {
  private entries = new Map<string, KeepaliveEntry>()

  registerExtension(extensionId: string, extensionPath: string, manifest: ExtensionManifest): void {
    this.unregisterExtension(extensionId)

    const serviceWorker = readSafeRelativePath(manifest.background?.service_worker)
    if (!serviceWorker) return

    try {
      const generatedPagePath = path.join(extensionPath, GENERATED_BACKGROUND_PAGE)
      fs.writeFileSync(
        generatedPagePath,
        createGeneratedBackgroundPage(serviceWorker, manifest.background?.type === 'module'),
        'utf-8'
      )

      const win = new BrowserWindow({
        show: false,
        width: 1,
        height: 1,
        skipTaskbar: true,
        webPreferences: {
          contextIsolation: true,
          nodeIntegration: false,
          sandbox: true,
          backgroundThrottling: false,
          preload: path.join(__dirname, '../../../preload/index.js'),
          session: session.defaultSession
        }
      })

      win.setMenuBarVisibility(false)
      win
        .loadURL(`chrome-extension://${extensionId}/${GENERATED_BACKGROUND_PAGE}`)
        .catch((error) =>
          console.warn('[Extensions:SW] keepalive load failed', diagnosticCode(error))
        )
      win.webContents.once('dom-ready', () => {
        win.webContents.executeJavaScript(createChromeApiBridgeScript(), true).catch(() => {})
      })

      const timer = setInterval(() => {
        if (win.isDestroyed()) return
        win.webContents
          .executeJavaScript(
            "(() => { try { const result = chrome?.runtime?.sendMessage?.({ type: 'zhi-sw-keepalive' }); if (result && typeof result.catch === 'function') result.catch(() => {}); } catch (_) {} })()",
            true
          )
          .catch(() => {})
      }, KEEPALIVE_INTERVAL_MS)

      this.entries.set(extensionId, { window: win, timer, generatedPagePath })
    } catch (error) {
      console.warn('[Extensions:SW] keepalive setup failed', diagnosticCode(error))
    }
  }

  unregisterExtension(extensionId: string): void {
    const entry = this.entries.get(extensionId)
    if (!entry) return
    clearInterval(entry.timer)
    if (!entry.window.isDestroyed()) {
      entry.window.close()
    }
    try {
      fs.rmSync(entry.generatedPagePath, { force: true })
    } catch {
      /* generated page is disposable */
    }
    this.entries.delete(extensionId)
  }

  destroy(): void {
    for (const extensionId of [...this.entries.keys()]) {
      this.unregisterExtension(extensionId)
    }
  }
}

function readSafeRelativePath(value: unknown): string {
  if (typeof value !== 'string' || !value.trim()) return ''
  const normalized = value.replace(/\\/g, '/').replace(/^\/+/, '')
  if (normalized.includes('..') || /^[a-zA-Z][a-zA-Z\d+.-]*:/.test(normalized)) return ''
  return normalized
}

function createGeneratedBackgroundPage(serviceWorker: string, isModule: boolean): string {
  const type = isModule ? ' type="module"' : ''
  const scriptPath = escapeHtml(serviceWorker)
  return `<!doctype html>
<meta charset="utf-8">
<!-- Electron exposes MV3 service workers, but wakeups can be flaky; this hidden page keeps the extension runtime warm. -->
<script${type} src="${scriptPath}"></script>`
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}
