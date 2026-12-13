import { ipcMain } from '../ipc-transport'
import { IpcMainInvokeEvent } from 'electron'
import {
  loadWorkspaceState,
  getState,
  setState,
  addWorkspace,
  removeWorkspace,
  updateWorkspace,
  getActiveWorkspace,
  switchWorkspace,
  addTabToWorkspace,
  removeTabFromWorkspace,
  pinTab,
  unpinTab,
  setTabLayout
} from './store'
import { Workspace } from './types'

interface WorkspaceHandlerOptions {
  onLayoutChanged?: () => void
  onEnter?: (id: string) => void
  moveTab?: (workspaceId: string, tabId: string) => boolean
  validateSender: (event: IpcMainInvokeEvent) => boolean
}

export function registerWorkspaceHandlers(options: WorkspaceHandlerOptions): void {
  loadWorkspaceState()
  const isAllowed = options.validateSender

  const notifyLayoutChanged = (): void => {
    options.onLayoutChanged?.()
  }

  ipcMain.handle('workspace:getState', (event) => (isAllowed(event) ? getState() : null))
  ipcMain.handle('workspace:getAll', (event) => (isAllowed(event) ? getState().workspaces : []))
  ipcMain.handle('workspace:getActive', (event) => (isAllowed(event) ? getActiveWorkspace() : null))

  ipcMain.handle(
    'workspace:add',
    (event, data: { name: string; icon: string; color: string; activate?: boolean }) => {
      if (!isAllowed(event) || typeof data?.name !== 'string' || !data.name.trim())
        return { success: false }
      const workspace: Workspace = {
        id: `ws_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`,
        name: data.name,
        icon: data.icon,
        color: data.color,
        tabIds: [],
        pinnedTabIds: [],
        createdAt: Date.now(),
        isDefault: false
      }
      addWorkspace(workspace, data.activate === true)
      if (data.activate) options.onEnter?.(workspace.id)
      notifyLayoutChanged()
      return { success: true, id: workspace.id, workspace }
    }
  )

  ipcMain.handle('workspace:remove', (event, id: string) => {
    const wasActive = getState().activeWorkspaceId === id
    const success = isAllowed(event) && removeWorkspace(id)
    if (success) {
      notifyLayoutChanged()
      if (wasActive) options.onEnter?.(getState().activeWorkspaceId)
    }
    return { success }
  })
  ipcMain.handle('workspace:update', (event, id: string, updates: Partial<Workspace>) => ({
    success:
      isAllowed(event) &&
      !!updates &&
      Object.keys(updates).every((k) => ['name', 'icon', 'color'].includes(k))
        ? updateWorkspace(id, updates)
        : false
  }))
  ipcMain.handle('workspace:switch', (event, id: string) => {
    const changed = getState().activeWorkspaceId !== id
    const success = isAllowed(event) && switchWorkspace(id)
    if (success && changed) {
      options.onEnter?.(id)
      notifyLayoutChanged()
    }
    return { success }
  })
  ipcMain.handle('workspace:addTab', (event, wsId: string, tabId: string) => {
    if (!isAllowed(event)) return { success: false }
    return {
      success: options.moveTab ? options.moveTab(wsId, tabId) : addTabToWorkspace(wsId, tabId)
    }
  })
  ipcMain.handle('workspace:removeTab', (event, wsId: string, tabId: string) => {
    if (!isAllowed(event)) return { success: false }
    return { success: removeTabFromWorkspace(wsId, tabId) }
  })
  ipcMain.handle('workspace:pinTab', (event, wsId: string, tabId: string) => {
    if (!isAllowed(event)) return { success: false }
    return { success: pinTab(wsId, tabId) }
  })
  ipcMain.handle('workspace:unpinTab', (event, wsId: string, tabId: string) => {
    if (!isAllowed(event)) return { success: false }
    return { success: unpinTab(wsId, tabId) }
  })
  ipcMain.handle('workspace:setLayout', (event, layout: 'horizontal' | 'vertical') => {
    if (!isAllowed(event) || (layout !== 'horizontal' && layout !== 'vertical'))
      return { success: false }
    setTabLayout(layout)
    notifyLayoutChanged()
    return { success: true }
  })
  ipcMain.handle('workspace:setSidebarWidth', (event, w: number) => {
    if (!isAllowed(event) || !Number.isFinite(w)) return { success: false }
    const width = Math.max(160, Math.min(420, w))
    if (getState().sidebarWidth === width) return { success: true }
    setState({ sidebarWidth: width })
    notifyLayoutChanged()
    return { success: true }
  })
  ipcMain.handle('workspace:setSidebarCollapsed', (event, v: boolean) => {
    if (!isAllowed(event) || typeof v !== 'boolean') return { success: false }
    if (getState().sidebarCollapsed === v) return { success: true }
    setState({ sidebarCollapsed: v })
    notifyLayoutChanged()
    return { success: true }
  })
  ipcMain.handle('workspace:setAutoCollapse', (event, v: boolean) => {
    if (!isAllowed(event) || typeof v !== 'boolean') return { success: false }
    if (getState().autoCollapse === v) return { success: true }
    setState({ autoCollapse: v })
    notifyLayoutChanged()
    return { success: true }
  })
}
