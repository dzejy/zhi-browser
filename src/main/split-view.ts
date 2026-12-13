import { ipcMain } from './ipc-transport'
import { WebContentsView, BaseWindow, IpcMainInvokeEvent } from 'electron'
import { join } from 'path'
import { classifyInput } from './navigation'
import { setupScriptInjection } from './userscript/injector'
import { setupInstallInterceptor } from './userscript/install-interceptor'
import { setupCwsInterceptor } from './extensions/cws-interceptor'
import { getExtensionSystem } from './extensions'
import { setupChromeApiBridge } from './extensions/polyfills/chrome-api-bridge'

let splitMode = false
let rightView: WebContentsView | null = null
let openRequest = 0
let isolated = false
let priorMute = false
let announce = (): void => {}

export function setSplitPrivacy(isPrivate: boolean): void {
  if (isolated === isPrivate) return
  isolated = isPrivate
  if (rightView && !rightView.webContents.isDestroyed()) {
    const contents = rightView.webContents
    if (isolated) priorMute = contents.isAudioMuted()
    contents.setAudioMuted(isolated || priorMute)
    rightView.setVisible(!isolated && splitMode)
  }
  announce()
}

export interface SplitViewState {
  active: boolean
  rightUrl: string | null
}

export function registerSplitViewHandlers(
  getMainWindow: () => BaseWindow | null,
  getContentBounds: () => { x: number; y: number; width: number; height: number },
  onLayoutChange: () => void,
  openInTab: (url: string, options?: { loadURLOptions?: Electron.LoadURLOptions }) => void,
  validateSender: (event: IpcMainInvokeEvent) => boolean,
  canOpen: (sourceId?: string) => boolean,
  notify: (state: SplitViewState) => void = () => {}
): void {
  const isAllowed = (event: IpcMainInvokeEvent): boolean =>
    validateSender(event) && !isolated && canOpen()
  const normalizeTarget = (url: string): string | null => {
    const value = typeof url === 'string' ? url.trim() : ''
    if (!value) return null
    // Internal pages live in the browser renderer. They have no network protocol in a split view.
    const target = classifyInput(value)
    if (target.type === 'newtab') return 'about:blank'
    return target.value.startsWith('zhi:') ? null : target.value
  }

  const publish = (): void =>
    notify({
      active: isSplitViewActive(),
      rightUrl:
        isSplitViewActive() && rightView && !rightView.webContents.isDestroyed()
          ? rightView.webContents.getURL()
          : null
    })
  announce = publish
  ipcMain.handle('splitView:open', async (event, url: string, sourceId?: string) => {
    if (!isAllowed(event) || !canOpen(sourceId)) return { success: false }
    const mainWindow = getMainWindow()
    if (!mainWindow) return { success: false }
    const targetUrl = normalizeTarget(url)
    if (!targetUrl) return { success: false }

    const request = ++openRequest
    try {
      if (!rightView) {
        rightView = new WebContentsView({
          webPreferences: {
            preload: join(__dirname, '../preload/index.js'),
            contextIsolation: true,
            nodeIntegration: false,
            sandbox: true
          }
        })
        rightView.setVisible(false)
        rightView.webContents.on('did-navigate', publish)
        rightView.webContents.on('did-navigate-in-page', publish)
        setupScriptInjection(rightView.webContents)
        setupCwsInterceptor(rightView.webContents)
        setupChromeApiBridge(rightView.webContents)
        setupInstallInterceptor(
          rightView.webContents,
          getMainWindow,
          (url, options) => {
            if (!isolated && canOpen()) openInTab(url, options)
          },
          undefined,
          async (targetUrl) => {
            const extension = await getExtensionSystem().installFromCrxUrl(targetUrl)
            return { name: extension.name }
          }
        )
        mainWindow.contentView.addChildView(rightView)
      }

      await rightView.webContents.loadURL(targetUrl)
      if (request !== openRequest || !rightView || rightView.webContents.isDestroyed())
        return { success: false }
      if (!canOpen(sourceId) || isolated) {
        if (!splitMode) closeSplitView(getMainWindow)
        return { success: false }
      }
      splitMode = true
      rightView.setVisible(true)
      publish()
      layoutSplitView(getContentBounds)
      onLayoutChange()

      return { success: true }
    } catch (error) {
      if (request === openRequest && !splitMode) closeSplitView(getMainWindow)
      return { success: false, error: String(error) }
    }
  })

  ipcMain.handle('splitView:close', async (event) => {
    if (!isAllowed(event)) return false
    closeSplitView(getMainWindow)
    publish()
    onLayoutChange()
    return true
  })

  ipcMain.handle('splitView:getState', async (event): Promise<SplitViewState> => {
    if (!isAllowed(event)) return { active: false, rightUrl: null }
    return {
      active: splitMode,
      rightUrl:
        rightView && !rightView.webContents.isDestroyed() ? rightView.webContents.getURL() : null
    }
  })

  ipcMain.handle('splitView:navigate', async (event, url: string) => {
    if (!isAllowed(event)) return false
    const targetUrl = normalizeTarget(url)
    if (!targetUrl) return false
    if (splitMode && rightView && !rightView.webContents.isDestroyed()) {
      const view = rightView
      try {
        await view.webContents.loadURL(targetUrl)
        return rightView === view && splitMode
      } catch {
        return false
      }
    }
    return false
  })

  ipcMain.handle('splitView:goBack', async (event) => {
    if (!isAllowed(event)) return false
    if (rightView?.webContents.navigationHistory.canGoBack()) {
      rightView.webContents.navigationHistory.goBack()
      return true
    }
    return false
  })

  ipcMain.handle('splitView:goForward', async (event) => {
    if (!isAllowed(event)) return false
    if (rightView?.webContents.navigationHistory.canGoForward()) {
      rightView.webContents.navigationHistory.goForward()
      return true
    }
    return false
  })

  ipcMain.handle('splitView:reload', async (event) => {
    if (!isAllowed(event)) return false
    if (rightView && !rightView.webContents.isDestroyed()) {
      rightView.webContents.reload()
    }
    return true
  })

  ipcMain.handle('splitView:swap', async (event, leftUrl?: string) => {
    if (!isAllowed(event)) return false
    if (!rightView || !splitMode || rightView.webContents.isDestroyed()) return false
    const rightUrl = rightView.webContents.getURL()
    if (leftUrl && !canOpen()) return false
    if (leftUrl) {
      const targetUrl = normalizeTarget(leftUrl)
      if (targetUrl) rightView.webContents.loadURL(targetUrl)
    }
    return rightUrl
  })

  ipcMain.handle('splitView:onSwap', (event) => {
    if (!isAllowed(event)) return false
    return true
  })
}

function layoutSplitView(
  getContentBounds: () => { x: number; y: number; width: number; height: number }
): void {
  if (!rightView || !splitMode || rightView.webContents.isDestroyed()) return

  const bounds = getContentBounds()
  const halfWidth = Math.floor(bounds.width / 2)
  const gap = 2

  rightView.setBounds({
    x: bounds.x + halfWidth + gap,
    y: bounds.y,
    width: Math.max(0, bounds.width - halfWidth - gap),
    height: bounds.height
  })
}

export function relayoutSplitView(
  getContentBounds: () => { x: number; y: number; width: number; height: number }
): void {
  layoutSplitView(getContentBounds)
}

export function closeSplitView(getMainWindow: () => BaseWindow | null): void {
  openRequest++
  const mainWindow = getMainWindow()
  if (rightView) {
    try {
      mainWindow?.contentView.removeChildView(rightView)
    } catch {
      /* may not be attached */
    }
    if (!rightView.webContents.isDestroyed()) {
      rightView.webContents.close()
    }
    rightView = null
  }
  splitMode = false
}

export function isSplitViewActive(): boolean {
  return splitMode && !isolated
}

export function getLeftViewWidth(totalWidth: number): number {
  if (!isSplitViewActive()) return totalWidth
  return Math.max(0, Math.floor(totalWidth / 2) - 1)
}

export function getRightView(): WebContentsView | null {
  return rightView
}
