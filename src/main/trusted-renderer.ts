import { ipcMain, type IpcMainEvent, type IpcMainInvokeEvent, type WebContents } from 'electron'
import { is } from '@electron-toolkit/utils'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { matchesRendererEntry, RENDERER_ENTRY_ARGUMENT } from '../shared/renderer-entry'

const entry =
  (is.dev && process.env.ELECTRON_RENDERER_URL) ||
  pathToFileURL(join(__dirname, '../renderer/index.html')).href
export const rendererArguments = [RENDERER_ENTRY_ARGUMENT + entry]
const trusted = new WeakSet<WebContents>()
const browserTabs = new WeakSet<WebContents>()

export function registerBrowserTab(contents: WebContents): void {
  browserTabs.add(contents)
}

export function browserTabMainFrame(
  event: Pick<IpcMainInvokeEvent, 'sender' | 'senderFrame'>
): Electron.WebFrameMain | null {
  const sender = event.sender
  if (!browserTabs.has(sender) || sender.isDestroyed()) return null
  const frame = event.senderFrame
  return frame && frame === sender.mainFrame ? frame : null
}

export function registerAppRenderer(contents: WebContents): void {
  trusted.add(contents)
  contents.on('will-navigate', (event, url) => {
    if (!matchesRendererEntry(url, entry)) event.preventDefault()
  })
  contents.on('will-redirect', (event, url) => {
    if (!matchesRendererEntry(url, entry)) event.preventDefault()
  })
}

export function isTrustedUIEvent(event: IpcMainEvent | IpcMainInvokeEvent): boolean {
  const sender = event.sender
  if (!trusted.has(sender) || sender.isDestroyed()) return false
  const frame = event.senderFrame
  return !!frame && frame === sender.mainFrame && matchesRendererEntry(frame.url, entry)
}

/** Register a browser-management command available only to the registered app UI. */
export function registerUIHandler<T extends unknown[]>(
  channel: string,
  handle: (...args: T) => unknown
): void {
  ipcMain.handle(channel, (event, ...args: T) => {
    if (!isTrustedUIEvent(event)) throw new Error('此操作只能从浏览器管理界面发起')
    return handle(...args)
  })
}
