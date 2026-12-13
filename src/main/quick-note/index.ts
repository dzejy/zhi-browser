import {
  registerScopedHandler,
  rendererRole,
  registerAppRenderer,
  rendererArgsFor
} from '../trusted-renderer'
import { ipcMain } from '../ipc-transport'
import { BrowserWindow, screen } from 'electron'
import type { BaseWindow } from 'electron'
import { join } from 'path'
import { is } from '@electron-toolkit/utils'
import { getAllNotes, saveNoteDrafts, upsertNote, createNote, deleteNote } from './storage'

let noteWindow: BrowserWindow | null = null
let getMainWindow: () => BaseWindow | null = () => null

export function initQuickNote(getMain: () => BaseWindow | null): void {
  getMainWindow = getMain
}

export function toggleQuickNote(): void {
  if (noteWindow && !noteWindow.isDestroyed()) {
    noteWindow.close()
    return
  }
  openQuickNoteWindow()
}

function openQuickNoteWindow(): void {
  const main = getMainWindow()
  const display = main ? screen.getDisplayMatching(main.getBounds()) : screen.getPrimaryDisplay()
  const { x, y, width, height } = display.workArea
  const w = 360
  const h = 320
  noteWindow = new BrowserWindow({
    x: x + width - w - 24,
    y: y + height - h - 24,
    width: w,
    height: h,
    frame: false,
    transparent: true,
    alwaysOnTop: true,
    skipTaskbar: true,
    resizable: true,
    minWidth: 280,
    minHeight: 220,
    hasShadow: false,
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      additionalArguments: rendererArgsFor('note'),
      sandbox: true,
      contextIsolation: true
    }
  })
  registerAppRenderer(noteWindow.webContents, 'note')
  noteWindow.setMenu(null)
  noteWindow.on('closed', () => {
    noteWindow = null
  })

  if (is.dev && process.env['ELECTRON_RENDERER_URL']) {
    noteWindow.loadURL(`${process.env['ELECTRON_RENDERER_URL']}/#/quick-note`)
  } else {
    noteWindow.loadFile(join(__dirname, '../renderer/index.html'), { hash: 'quick-note' })
  }
}

export function registerQuickNoteHandlers(): void {
  // Native close and application quit cannot wait for a Promise in beforeunload.
  // Only the note window's own top-level editor may use the final synchronous flush.
  ipcMain.on(
    'quick-note:flush-before-close',
    (event, drafts: Parameters<typeof saveNoteDrafts>[0]) => {
      if (
        rendererRole(event) !== 'note' ||
        !noteWindow ||
        noteWindow.isDestroyed() ||
        event.sender !== noteWindow.webContents ||
        event.senderFrame !== noteWindow.webContents.mainFrame
      ) {
        event.returnValue = false
        return
      }
      try {
        saveNoteDrafts(drafts)
        event.returnValue = true
      } catch {
        event.returnValue = false
      }
    }
  )
  registerScopedHandler('quick-note:toggle', () => {
    toggleQuickNote()
    return { success: true }
  })
  registerScopedHandler('quick-note:close', () => {
    if (noteWindow && !noteWindow.isDestroyed()) noteWindow.close()
    return { success: true }
  })
  registerScopedHandler('quick-note:get-all', () => getAllNotes())
  registerScopedHandler(
    'quick-note:save',
    (_e, note: { id: string; title: string; content: string }) => {
      upsertNote(note)
      return { success: true }
    }
  )
  registerScopedHandler('quick-note:create', () => createNote())
  registerScopedHandler('quick-note:delete', (_e, id: string) => ({
    success: deleteNote(id)
  }))
}
