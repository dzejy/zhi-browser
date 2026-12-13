import { ipcMain } from '../ipc-transport'
import { dialog } from 'electron'
import { browserTabMainFrame, registerUIHandler } from '../trusted-renderer'
import { storePageExtensionId } from '../../shared/web-store-page'
import type { ExtensionInfo } from './types'
import type { PermissionDetails } from './crx-validator'
import type { ExtensionUpdateCandidate } from './updater'
import { validateChromeBridgeSender } from './polyfills/chrome-api-bridge.config'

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
  registerUIHandler('ext:getAll', () => system.getAllInfo())

  registerUIHandler('ext:installLocal', async () => {
    const result = await dialog.showOpenDialog({
      properties: ['openDirectory'],
      title: '选择扩展目录（包含 manifest.json）'
    })
    if (result.canceled || !result.filePaths[0]) return null
    return system.installFromLocal(result.filePaths[0])
  })

  registerUIHandler('ext:installCrxFile', async () => {
    const result = await dialog.showOpenDialog({
      properties: ['openFile'],
      title: '选择 CRX 文件',
      filters: [{ name: 'Chrome 扩展包', extensions: ['crx'] }]
    })
    if (result.canceled || !result.filePaths[0]) return null
    return system.installFromCrxFile(result.filePaths[0])
  })

  registerUIHandler('ext:installWebStore', async (urlOrId: string) => {
    return system.installFromWebStore(urlOrId)
  })

  ipcMain.handle('ext:installFromStorePage', (event, requestedId: unknown) => {
    const frame = browserTabMainFrame(event)
    const id = frame ? storePageExtensionId(frame.url) : null
    if (!id || id !== requestedId) throw new Error('商店页面与请求安装的扩展不匹配')
    return system.installFromWebStore(id)
  })

  registerUIHandler('ext:installCrxUrl', async (url: string) => {
    return system.installFromCrxUrl(url)
  })

  registerUIHandler('ext:getPermissionsDetail', (id: string) => {
    return system.getPermissionsDetail(id)
  })

  registerUIHandler('ext:checkUpdates', () => {
    return system.checkUpdates()
  })

  registerUIHandler('ext:applyUpdate', async (id: string) => {
    return system.applyUpdate(id)
  })

  ipcMain.handle('ext:chromeApiCall', async (event, payload: ChromeApiCallPayload) => {
    const normalized = normalizeChromeApiPayload(payload)
    validateChromeBridgeSender(normalized.extensionId, event.senderFrame?.url || '')
    return system.handleChromeApiCall(normalized, event.sender)
  })

  registerUIHandler('ext:uninstall', (id: string) => {
    system.uninstall(id)
    return { success: true }
  })

  registerUIHandler('ext:enable', async (id: string) => {
    await system.enable(id)
    return { success: true }
  })

  registerUIHandler('ext:disable', (id: string) => {
    system.disable(id)
    return { success: true }
  })

  registerUIHandler('ext:reload', async (id: string) => {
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
