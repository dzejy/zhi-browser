import {
  canCall,
  isTrustedUIEvent,
  registerAppRenderer,
  rendererArgsFor
} from '../trusted-renderer'
import { ipcMain } from '../ipc-transport'
import { BrowserWindow, shell } from 'electron'
import type { BaseWindow, WebContents } from 'electron'
import { join } from 'path'
import { is } from '@electron-toolkit/utils'
import { updatePreferences } from '../settings'
import { addCustomCommand, getCustomCommands, removeCustomCommand } from './registry'
import { CustomCommand } from './types'

let paletteWindow: BrowserWindow | null = null
let getMainWindow: () => BaseWindow | null = () => null
let getDispatchWebContents: () => WebContents | null = () => null
let openUrlInTab: (url: string) => void = () => {}

export function initCommandPalette(
  getMain: () => BaseWindow | null,
  getDispatch?: () => WebContents | null,
  openUrl?: (url: string) => void
): void {
  getMainWindow = getMain
  if (getDispatch) getDispatchWebContents = getDispatch
  if (openUrl) openUrlInTab = openUrl
}

export function toggleCommandPalette(): void {
  if (paletteWindow && !paletteWindow.isDestroyed()) {
    paletteWindow.close()
    return
  }
  openCommandPalette()
}

function openCommandPalette(): void {
  const main = getMainWindow()
  const bounds = main?.getBounds() ?? { x: 100, y: 100, width: 800, height: 600 }
  const w = 600
  const h = 480
  paletteWindow = new BrowserWindow({
    x: Math.round(bounds.x + bounds.width / 2 - w / 2),
    y: Math.round(bounds.y + bounds.height * 0.15),
    width: w,
    height: h,
    frame: false,
    transparent: true,
    alwaysOnTop: true,
    resizable: false,
    skipTaskbar: true,
    hasShadow: false,
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      additionalArguments: rendererArgsFor('command'),
      sandbox: true,
      contextIsolation: true
    }
  })
  registerAppRenderer(paletteWindow.webContents, 'command')
  paletteWindow.setMenu(null)
  paletteWindow.on('closed', () => {
    paletteWindow = null
  })
  paletteWindow.on('blur', () => {
    if (paletteWindow && !paletteWindow.isDestroyed()) paletteWindow.close()
  })

  if (is.dev && process.env['ELECTRON_RENDERER_URL']) {
    paletteWindow.loadURL(`${process.env['ELECTRON_RENDERER_URL']}/#/command-palette`)
  } else {
    paletteWindow.loadFile(join(__dirname, '../renderer/index.html'), {
      hash: 'command-palette'
    })
  }
}

export function registerCommandPaletteHandlers(): void {
  ipcMain.handle('command-palette:toggle', (event) => {
    if (!isTrustedUIEvent(event)) return { success: false }
    toggleCommandPalette()
    return { success: true }
  })
  ipcMain.handle('command-palette:close', (event) => {
    if (!canCall(event, 'command-palette:close')) return { success: false }
    if (paletteWindow && !paletteWindow.isDestroyed()) paletteWindow.close()
    return { success: true }
  })
  ipcMain.handle('command-palette:get-custom', (event) =>
    canCall(event, 'command-palette:get-custom') ? getCustomCommands() : []
  )
  ipcMain.handle(
    'command-palette:add-custom',
    (event, cmd: Omit<CustomCommand, 'id' | 'createdAt'>) => {
      if (!isTrustedUIEvent(event)) throw new Error('无法管理命令')
      return addCustomCommand(cmd)
    }
  )
  ipcMain.handle('command-palette:remove-custom', (event, id: string) => ({
    success: isTrustedUIEvent(event) && removeCustomCommand(id)
  }))
  ipcMain.handle('command-palette:execute-custom', async (event, selected: CustomCommand) => {
    if (!canCall(event, 'command-palette:execute-custom')) return { success: false }
    const cmd = getCustomCommands().find((item) => item.id === selected?.id)
    if (!cmd) return { success: false, error: '找不到该命令' }
    try {
      if (cmd.type === 'open-url') openUrlInTab(cmd.payload)
      else if (cmd.type === 'run-js') {
        const target = getDispatchWebContents()
        if (!target || target.isDestroyed()) throw new Error('没有可执行此命令的网页')
        await target.executeJavaScript(cmd.payload, true)
      } else if (cmd.type === 'launch-app') {
        const error = await shell.openPath(cmd.payload)
        if (error) throw new Error('无法打开指定的应用')
      } else if (cmd.type === 'set-pref') {
        const patch = JSON.parse(cmd.payload)
        if (!patch || Array.isArray(patch) || typeof patch !== 'object')
          throw new Error('设置格式无效')
        updatePreferences(patch)
      }
    } catch {
      return { success: false, error: '命令执行失败，请检查命令内容和当前页面' }
    }
    if (paletteWindow && !paletteWindow.isDestroyed()) paletteWindow.close()
    return { success: true }
  })
}
