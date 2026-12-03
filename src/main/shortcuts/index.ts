import { isTrustedUIEvent, registerAppRenderer, rendererArguments } from '../trusted-renderer'
import { BrowserWindow, ipcMain } from 'electron'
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
  loadShortcuts(items => {
    notify(items)
    if (shortcutWindow && !shortcutWindow.isDestroyed()) shortcutWindow.webContents.send('shortcuts:changed', items)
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
      additionalArguments: rendererArguments,
      sandbox: false,
      contextIsolation: true
    }
  })
  registerAppRenderer(shortcutWindow.webContents)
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
    if (isTrustedUIEvent(event) && typeof recording === 'boolean') {
      setShortcutRecording(event.sender, recording)
    }
  })
  ipcMain.handle('shortcuts:getAll', () => getShortcuts())
  ipcMain.handle('shortcuts:update', (_e, id: string, newKey: string) =>
    updateShortcut(id, newKey)
  )
  ipcMain.handle('shortcuts:toggle', (_e, id: string, enabled: boolean) =>
    toggleShortcut(id, enabled)
  )
  ipcMain.handle('shortcuts:reset', (_e, id: string) => resetShortcut(id))
  ipcMain.handle('shortcuts:reset-all', () => resetAllShortcuts())
  ipcMain.handle('shortcuts:open-settings', () => {
    openShortcutSettingsWindow()
    return { success: true }
  })
  ipcMain.handle('shortcuts:close-settings', (event) => {
    const win = BrowserWindow.fromWebContents(event.sender)
    if (win && !win.isDestroyed()) win.close()
    return { success: true }
  })
}

export { registerAction, dispatchAppShortcut, getShortcuts }
