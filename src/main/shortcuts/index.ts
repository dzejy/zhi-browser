import {
  canCall,
  rendererRole,
  registerScopedHandler,
  registerAppRenderer,
  rendererArgsFor
} from '../trusted-renderer'
import { ipcMain } from '../ipc-transport'
import { BrowserWindow } from 'electron'
import { join } from 'path'
import { is } from '@electron-toolkit/utils'
import type { ShortcutItem } from './types'
import {
  loadShortcuts,
  registerAllShortcuts,
  registerAction,
  updateShortcut,
  toggleShortcut,
  resetShortcut,
  resetAllShortcuts,
  setShortcutRecording,
  getShortcuts,
  dispatchAppShortcut
} from './registry'

let shortcutWindow: BrowserWindow | null = null

export function initShortcuts(notify: (items: ShortcutItem[]) => void): void {
  loadShortcuts((items) => {
    notify(items)
    if (shortcutWindow && !shortcutWindow.isDestroyed())
      shortcutWindow.webContents.send('shortcuts:changed', items)
  })
}

export function startShortcuts(): void {
  registerAllShortcuts()
}

export function openShortcutSettingsWindow(): void {
  if (shortcutWindow && !shortcutWindow.isDestroyed()) {
    shortcutWindow.focus()
    return
  }

  shortcutWindow = new BrowserWindow({
    width: 720,
    height: 600,
    minWidth: 560,
    minHeight: 460,
    title: '快捷键设置',
    backgroundColor: '#15161d',
    autoHideMenuBar: true,
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      additionalArguments: rendererArgsFor('shortcuts'),
      sandbox: true,
      contextIsolation: true
    }
  })
  registerAppRenderer(shortcutWindow.webContents, 'shortcuts')
  shortcutWindow.on('closed', () => {
    shortcutWindow = null
  })

  if (is.dev && process.env['ELECTRON_RENDERER_URL']) {
    shortcutWindow.loadURL(`${process.env['ELECTRON_RENDERER_URL']}/#/shortcuts`)
  } else {
    shortcutWindow.loadFile(join(__dirname, '../renderer/index.html'), { hash: 'shortcuts' })
  }
}

export function registerShortcutHandlers(): void {
  ipcMain.on('shortcuts:recording', (event, recording: boolean) => {
    if (canCall(event, 'shortcuts:recording') && typeof recording === 'boolean') {
      setShortcutRecording(event.sender, recording)
    }
  })
  registerScopedHandler('shortcuts:getAll', () => getShortcuts())
  registerScopedHandler('shortcuts:update', (_e, id: string, newKey: string) =>
    updateShortcut(id, newKey)
  )
  registerScopedHandler('shortcuts:toggle', (_e, id: string, enabled: boolean) =>
    toggleShortcut(id, enabled)
  )
  registerScopedHandler('shortcuts:reset', (_e, id: string) => resetShortcut(id))
  registerScopedHandler('shortcuts:reset-all', () => resetAllShortcuts())
  registerScopedHandler('shortcuts:open-settings', () => {
    openShortcutSettingsWindow()
    return { success: true }
  })
  registerScopedHandler('shortcuts:close-settings', (event) => {
    if (rendererRole(event) !== 'shortcuts') return { success: false }
    const win = BrowserWindow.fromWebContents(event.sender)
    if (win && !win.isDestroyed()) win.close()
    return { success: true }
  })
}

export { registerAction, dispatchAppShortcut, getShortcuts }
