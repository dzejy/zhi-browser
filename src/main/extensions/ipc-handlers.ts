import { dialog, ipcMain } from 'electron'
import type { ExtensionInfo } from './types'
import type { PermissionDetails } from './crx-validator'
import type { ExtensionUpdateCandidate } from './updater'

interface ChromeApiCallPayload {
  method: string
  extensionId: string
  args: unknown[]
}

export interface ExtensionIpcController {
  getAllInfo(): ExtensionInfo[]
  installFromLocal(dirPath: string): Promise<ExtensionInfo>
  installFromWebStore(urlOrId: string): Promise<ExtensionInfo>
  installFromCrxFile(filePath: string): Promise<ExtensionInfo>
  installFromCrxUrl(url: string): Promise<ExtensionInfo>
  getPermissionsDetail(extensionId: string): PermissionDetails | null
  checkUpdates(): Promise<ExtensionUpdateCandidate[]>
  applyUpdate(extensionId: string): Promise<ExtensionInfo>
  handleChromeApiCall(payload: ChromeApiCallPayload, sender: Electron.WebContents): Promise<unknown>
  uninstall(extensionId: string): void
  enable(extensionId: string): Promise<void>
  disable(extensionId: string): void
  reload(extensionId: string): Promise<void>
}

export function registerExtensionIpcHandlers(system: ExtensionIpcController): void {
  ipcMain.handle('ext:getAll', () => system.getAllInfo())

  ipcMain.handle('ext:installLocal', async () => {
    const result = await dialog.showOpenDialog({
      properties: ['openDirectory'],
      title: '选择扩展目录（包含 manifest.json）'
    })
    if (result.canceled || !result.filePaths[0]) return null
    return system.installFromLocal(result.filePaths[0])
  })

  ipcMain.handle('ext:installCrxFile', async () => {
    const result = await dialog.showOpenDialog({
      properties: ['openFile'],
      title: '选择 CRX 文件',
      filters: [{ name: 'Chrome 扩展包', extensions: ['crx'] }]
    })
    if (result.canceled || !result.filePaths[0]) return null
    return system.installFromCrxFile(result.filePaths[0])
  })

  ipcMain.handle('ext:installWebStore', async (_event, urlOrId: string) => {
    return system.installFromWebStore(urlOrId)
  })

  ipcMain.handle('ext:installCrxUrl', async (_event, url: string) => {
    return system.installFromCrxUrl(url)
  })

  ipcMain.handle('ext:getPermissionsDetail', (_event, id: string) => {
    return system.getPermissionsDetail(id)
  })

  ipcMain.handle('ext:checkUpdates', () => {
    return system.checkUpdates()
  })

  ipcMain.handle('ext:applyUpdate', async (_event, id: string) => {
    return system.applyUpdate(id)
  })

  ipcMain.handle('ext:chromeApiCall', async (event, payload: ChromeApiCallPayload) => {
    return system.handleChromeApiCall(normalizeChromeApiPayload(payload), event.sender)
  })

  ipcMain.handle('ext:uninstall', (_event, id: string) => {
    system.uninstall(id)
    return { success: true }
  })

  ipcMain.handle('ext:enable', async (_event, id: string) => {
    await system.enable(id)
    return { success: true }
  })

  ipcMain.handle('ext:disable', (_event, id: string) => {
    system.disable(id)
    return { success: true }
  })

  ipcMain.handle('ext:reload', async (_event, id: string) => {
    await system.reload(id)
    return { success: true }
  })
}

function normalizeChromeApiPayload(payload: unknown): ChromeApiCallPayload {
  if (!payload || typeof payload !== 'object' || Array.isArray(payload)) {
    return { method: '', extensionId: '', args: [] }
  }
  const record = payload as Record<string, unknown>
  return {
    method: typeof record.method === 'string' ? record.method : '',
    extensionId: typeof record.extensionId === 'string' ? record.extensionId : '',
    args: Array.isArray(record.args) ? record.args : []
  }
}
