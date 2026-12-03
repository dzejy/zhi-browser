import { ipcMain } from 'electron'
import { isTrustedUIEvent } from '../trusted-renderer'
import {
  getAllPasswords,
  getPassword,
  addPassword,
  updatePassword,
  deletePassword,
  searchPasswords
} from './store'

export function registerPasswordHandlers(): void {
  ipcMain.handle('passwords:getAll', (event) => {
    if (!isTrustedUIEvent(event)) return []
    try {
      return getAllPasswords()
    } catch {
      return []
    }
  })

  ipcMain.handle('passwords:getPassword', (event, id: string) => {
    if (!isTrustedUIEvent(event)) return null
    try {
      return getPassword(id)
    } catch {
      return null
    }
  })

  ipcMain.handle(
    'passwords:add',
    (event, data: { url: string; username: string; password: string; title: string }) => {
      if (!isTrustedUIEvent(event)) return { success: false }
      try {
        const id = addPassword(data)
        return { success: true, id }
      } catch {
        return { success: false }
      }
    }
  )

  ipcMain.handle(
    'passwords:update',
    (
      event,
      id: string,
      data: Partial<{ url: string; username: string; password: string; title: string }>
    ) => {
      if (!isTrustedUIEvent(event)) return { success: false }
      try {
        const success = updatePassword(id, data)
        return { success }
      } catch {
        return { success: false }
      }
    }
  )

  ipcMain.handle('passwords:delete', (event, id: string) => {
    if (!isTrustedUIEvent(event)) return { success: false }
    try {
      const success = deletePassword(id)
      return { success }
    } catch {
      return { success: false }
    }
  })

  ipcMain.handle('passwords:search', (event, keyword: string) => {
    if (!isTrustedUIEvent(event)) return []
    try {
      return searchPasswords(keyword)
    } catch {
      return []
    }
  })
}
