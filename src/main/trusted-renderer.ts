import type { InvokeChannel } from '../shared/ipc-validation'
import type { RequestKey, RequestArgs, RequestResult } from '../shared/ipc'
import { ROLE_ARGUMENT, TOOL_CAPABILITIES, type AppRole } from '../shared/tool-capabilities'
import { ipcMain } from './ipc-transport'
import { type IpcMainEvent, type IpcMainInvokeEvent, type WebContents } from 'electron'
import { is } from '@electron-toolkit/utils'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { matchesRendererEntry, RENDERER_ENTRY_ARGUMENT } from '../shared/renderer-entry'

const entry =
  (is.dev && process.env.ELECTRON_RENDERER_URL) ||
  pathToFileURL(join(__dirname, '../renderer/index.html')).href
export const rendererArgsFor = (role: AppRole): string[] => [
  RENDERER_ENTRY_ARGUMENT + entry,
  ROLE_ARGUMENT + role
]
export const rendererArguments = rendererArgsFor('shell')
const trusted = new WeakMap<WebContents, AppRole>()
type SenderEvent = IpcMainEvent | IpcMainInvokeEvent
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

export function registerAppRenderer(contents: WebContents, role: AppRole = 'shell'): void {
  trusted.set(contents, role)
  contents.on('will-navigate', (event, url) => {
    if (!matchesRendererEntry(url, entry)) event.preventDefault()
  })
  contents.on('will-redirect', (event, url) => {
    if (!matchesRendererEntry(url, entry)) event.preventDefault()
  })
}

export function rendererRole(event: SenderEvent): AppRole | undefined {
  const sender = event.sender
  const role = trusted.get(sender)
  if (!role || sender.isDestroyed()) return
  const frame = event.senderFrame
  return frame && frame === sender.mainFrame && matchesRendererEntry(frame.url, entry)
    ? role
    : undefined
}

export function isTrustedUIEvent(event: SenderEvent): boolean {
  const role = rendererRole(event)
  return role === 'shell' || role === 'panel'
}

export function canCall(event: SenderEvent, channel: string): boolean {
  const role = rendererRole(event)
  if (role === 'shell' || role === 'panel') return true
  return !!role && Object.values<string>(TOOL_CAPABILITIES[role]).includes(channel)
}

export function registerScopedHandler<T extends unknown[]>(
  channel: InvokeChannel,
  handle: (event: IpcMainInvokeEvent, ...args: T) => unknown
): void {
  ipcMain.handle(channel, handle, canCall)
}

/** Register a browser-management command available only to the registered app UI. */
export function registerUIHandler<T extends unknown[]>(
  channel: InvokeChannel,
  handle: (...args: T) => unknown
): void {
  registerScopedHandler(channel, (_event, ...args: T) => handle(...args))
}

export function registerManagement<K extends RequestKey>(
  channel: K,
  handle: (...args: RequestArgs<K>) => RequestResult<K> | Promise<RequestResult<K>>
): void {
  registerUIHandler(channel, handle)
}
