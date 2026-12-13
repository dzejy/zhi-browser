import { canCall } from '../trusted-renderer'
import { ipcMain } from '../ipc-transport'
import { nativeTheme } from 'electron'
import type { IpcMainInvokeEvent, WebContents, WebContentsView } from 'electron'
import type { BrowserSettings } from '../../shared/types'
import { getPreferences, getSettings, updatePreferences } from '../settings'
import { CHROME_BG_COLOR, DARK_BG_COLOR, LIGHT_BG_COLOR } from './constants'
import { DARK_MODE_FORCE_CSS } from './darkCSS'

export { CHROME_BG_COLOR, DARK_BG_COLOR, LIGHT_BG_COLOR } from './constants'

interface PageStyle {
  document: number
  assessed: number
  key?: string
  pending: Promise<void>
}
const pageStyles = new WeakMap<WebContents, PageStyle>()

// Pages whose own background luminance falls below this threshold are treated as
// already-dark and left alone (we drop our own injection to avoid double-styling).
const SITE_DARK_LUMINANCE_THRESHOLD = 0.3

interface RegisterDarkModeHandlersOptions {
  validateSender: (event: IpcMainInvokeEvent) => boolean
  onSettingsChanged: (settings: BrowserSettings) => Promise<unknown>
}

function shouldBeDark(): boolean {
  return getPreferences().webDarkMode
}

function getBackgroundColor(): string {
  return shouldBeDark() ? DARK_BG_COLOR : LIGHT_BG_COLOR
}

function syncNativeTheme(): void {
  nativeTheme.themeSource = shouldBeDark() ? 'dark' : 'system'
}

export function applyViewBackgroundColor(view: WebContentsView): void {
  view.setBackgroundColor(getBackgroundColor())
}

export function getWindowBackgroundColor(): string {
  return shouldBeDark() ? DARK_BG_COLOR : CHROME_BG_COLOR
}

export function bindDarkModeToWebContents(webContents: WebContents): void {
  if (pageStyles.has(webContents)) return
  const state: PageStyle = { document: 0, assessed: -1, pending: Promise.resolve() }
  pageStyles.set(webContents, state)
  webContents.on('did-start-navigation', (_event, _url, isInPlace, isMainFrame) => {
    if (isMainFrame && !isInPlace) state.document++
  })
}

// Returns true if the page's own background is already dark and we should leave
// it alone. Returns false on detection failure so we still inject the safety net.
async function isSiteAlreadyDark(webContents: WebContents): Promise<boolean> {
  if (webContents.isDestroyed()) return false
  try {
    const result = (await webContents.executeJavaScript(
      `(() => {
        const parse = (s) => {
          if (!s || s === 'rgba(0, 0, 0, 0)' || s === 'transparent') return null
          const m = s.match(/\\d+(?:\\.\\d+)?/g)
          if (!m || m.length < 3) return null
          const [r, g, b] = m.map(Number)
          return (0.299 * r + 0.587 * g + 0.114 * b) / 255
        }
        const bodyLum = document.body ? parse(getComputedStyle(document.body).backgroundColor) : null
        const htmlLum = parse(getComputedStyle(document.documentElement).backgroundColor)
        const lum = bodyLum !== null ? bodyLum : htmlLum
        return lum
      })()`,
      true
    )) as number | null
    return typeof result === 'number' && result < SITE_DARK_LUMINANCE_THRESHOLD
  } catch {
    return false
  }
}

export function syncPageDarkMode(webContents: WebContents): Promise<void> {
  const state = pageStyles.get(webContents)
  if (!state || webContents.isDestroyed()) return Promise.resolve()
  state.pending = state.pending
    .then(async () => {
      if (webContents.isDestroyed()) return
      const enabled = shouldBeDark()
      const document = state.document
      if (enabled && state.assessed === document) return
      if (state.key) {
        await webContents.removeInsertedCSS(state.key).catch(() => {})
        state.key = undefined
      }
      state.assessed = -1
      const url = webContents.getURL()
      if (!enabled || !url || url === 'about:blank') return
      // Measure the site's own background only after removing our previous document's CSS.
      const nativeDark = await isSiteAlreadyDark(webContents)
      if (webContents.isDestroyed() || state.document !== document || !shouldBeDark()) return
      if (!nativeDark) {
        // Electron 39 leaves user-origin styles applied after removeInsertedCSS resolves.
        state.key = await webContents.insertCSS(DARK_MODE_FORCE_CSS, { cssOrigin: 'author' })
      }
      state.assessed = document
    })
    .catch(() => {
      /* navigation or tab closure can interrupt a pending style operation */
    })
  return state.pending
}

export async function refreshAllTabsDarkMode(getAllViews: () => WebContentsView[]): Promise<void> {
  const dark = shouldBeDark()
  syncNativeTheme()

  await Promise.all(
    getAllViews().map((view) => {
      view.setBackgroundColor(dark ? DARK_BG_COLOR : LIGHT_BG_COLOR)
      return syncPageDarkMode(view.webContents)
    })
  )
}

export function registerDarkModeHandlers(
  options: RegisterDarkModeHandlersOptions
): () => Promise<boolean> {
  syncNativeTheme()

  const toggle = async (): Promise<boolean> => {
    updatePreferences({ webDarkMode: !shouldBeDark() })
    await options.onSettingsChanged(getSettings())
    return shouldBeDark()
  }
  ipcMain.handle('darkMode:toggle', (event) =>
    canCall(event, 'darkMode:toggle') ? toggle() : false
  )

  ipcMain.handle('darkMode:get', (event) => {
    if (!options.validateSender(event)) return false
    return getPreferences().webDarkMode
  })
  return toggle
}
