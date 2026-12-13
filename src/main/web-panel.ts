import { ipcMain } from './ipc-transport'
import { WebContentsView, app } from 'electron'
import { randomUUID } from 'node:crypto'
import { readJsonFile, writeJsonFileAtomic } from './storage'
import { isTrustedUIEvent } from './trusted-renderer'
import * as path from 'path'

export interface WebPanelItem {
  id: string
  name: string
  url: string
  icon: string
  order: number
}

interface WebPanelState {
  panels: WebPanelItem[]
  activeId: string | null
  visible: boolean
  width: number
}

const state: WebPanelState = {
  panels: [],
  activeId: null,
  visible: false,
  width: 360
}

const panelViews: Map<string, WebContentsView> = new Map()
let mainWindowRef: Electron.BaseWindow | null = null
let getLayoutOffsetsRef: (() => { top: number; x: number; width: number }) | null = null
let onLayoutChangedRef: (() => void) | null = null

const DATA_FILE = 'web-panels.json'

function getDataPath(): string {
  return path.join(app.getPath('userData'), DATA_FILE)
}

let needsRecoveryCopy = false

function validWebUrl(value: unknown): value is string {
  if (typeof value !== 'string') return false
  try {
    return ['https:', 'http:'].includes(new URL(value).protocol)
  } catch {
    return false
  }
}

function loadPanels(): void {
  const file = getDataPath()
  try {
    const data = readJsonFile(file) as Partial<WebPanelState> | undefined
    if (data === undefined) return
    if (!Array.isArray(data?.panels)) throw new Error('invalid panels')
    const ids = new Set<string>()
    state.panels = data.panels
      .filter((item) => {
        if (!item || typeof item.id !== 'string' || ids.has(item.id) || !validWebUrl(item.url))
          return false
        ids.add(item.id)
        return true
      })
      .map((item, order) => ({
        id: item.id,
        url: item.url,
        name: typeof item.name === 'string' ? item.name : item.url,
        icon: typeof item.icon === 'string' ? item.icon : '🌐',
        order
      }))
    needsRecoveryCopy = data.panels.length !== state.panels.length
    state.width =
      typeof data.width === 'number' && Number.isFinite(data.width)
        ? Math.max(200, Math.min(600, Math.round(data.width)))
        : 360
  } catch {
    needsRecoveryCopy = true
    state.panels = []
  }
}

function savePanels(panels: WebPanelItem[], width = state.width): void {
  const file = getDataPath()
  writeJsonFileAtomic(file, { panels, width }, needsRecoveryCopy ? file + '.recovery' : undefined)
  needsRecoveryCopy = false
  state.panels = panels
  state.width = width
}

function createPanelView(panel: WebPanelItem): WebContentsView {
  const view = new WebContentsView({
    webPreferences: {
      sandbox: true,
      contextIsolation: true
    }
  })
  void view.webContents.loadURL(panel.url).catch(() => {
    /* Chromium renders its load error. */
  })
  panelViews.set(panel.id, view)
  return view
}

export function relayoutPanel(): void {
  if (!mainWindowRef || mainWindowRef.isDestroyed() || !state.visible || !state.activeId) return
  const view = panelViews.get(state.activeId)
  if (!view) return

  const rect = getLayoutOffsetsRef?.()
  if (!rect) return
  const height = Math.max(0, mainWindowRef.getContentBounds().height - rect.top)
  view.setBounds({ x: rect.x, y: rect.top, width: rect.width, height })
}

function notifyLayoutChanged(): void {
  onLayoutChangedRef?.()
}

function showPanel(id: string): void {
  const panel = state.panels.find((item) => item.id === id)
  if (!panel || !mainWindowRef || mainWindowRef.isDestroyed()) return

  // Hide current
  if (state.activeId && state.activeId !== id) {
    const current = panelViews.get(state.activeId)
    if (current) {
      mainWindowRef.contentView.removeChildView(current)
    }
  }

  state.activeId = id
  state.visible = true

  let view = panelViews.get(id)
  if (!view) {
    view = createPanelView(panel)
  }

  mainWindowRef.contentView.addChildView(view)
  relayoutPanel()
}

function hidePanel(): void {
  if (!mainWindowRef || mainWindowRef.isDestroyed() || !state.activeId) return
  const view = panelViews.get(state.activeId)
  if (view) {
    mainWindowRef.contentView.removeChildView(view)
  }
  state.visible = false
  state.activeId = null
}

export function hideWebPanel(): void {
  hidePanel()
  notifyLayoutChanged()
}

export function getWebPanelOffset(): number {
  if (!state.visible) return 0
  return state.width
}

export function getWebPanelRailWidth(): number {
  return state.panels.length > 0 ? 48 : 0
}

export function registerWebPanelHandlers(
  mainWindow: Electron.BaseWindow,
  getLayoutOffsets: () => { top: number; x: number; width: number },
  onLayoutChanged?: () => void
): void {
  mainWindowRef = mainWindow
  getLayoutOffsetsRef = getLayoutOffsets
  onLayoutChangedRef = onLayoutChanged ?? null
  loadPanels()

  mainWindow.once('closed', () => {
    for (const view of panelViews.values()) {
      if (!view.webContents.isDestroyed()) view.webContents.close()
    }
    panelViews.clear()
    mainWindowRef = null
    getLayoutOffsetsRef = null
    onLayoutChangedRef = null
    state.visible = false
    state.activeId = null
  })

  ipcMain.handle('webpanel:getAll', (event) => (isTrustedUIEvent(event) ? state.panels : []))
  ipcMain.handle('webpanel:add', (event, item: Omit<WebPanelItem, 'id' | 'order'>) => {
    if (!isTrustedUIEvent(event) || !validWebUrl(item?.url))
      throw new Error('请输入有效的 HTTP 或 HTTPS 网址')
    const panel: WebPanelItem = {
      id: 'wp-' + randomUUID(),
      name: String(item.name || item.url).trim(),
      url: item.url.trim(),
      icon: String(item.icon || '🌐'),
      order: state.panels.length
    }
    savePanels([...state.panels, panel])
    notifyLayoutChanged()
    return panel
  })
  ipcMain.handle('webpanel:remove', (event, id: string) => {
    if (!isTrustedUIEvent(event) || !state.panels.some((p) => p.id === id)) return false
    savePanels(state.panels.filter((p) => p.id !== id))
    if (state.activeId === id) hidePanel()
    const view = panelViews.get(id)
    if (view && !view.webContents.isDestroyed()) view.webContents.close()
    panelViews.delete(id)
    notifyLayoutChanged()
    return true
  })
  ipcMain.handle('webpanel:update', (event, id: string, updates: Partial<WebPanelItem>) => {
    const current = state.panels.find((p) => p.id === id)
    if (!current || !isTrustedUIEvent(event) || !updates) return false
    if (updates.url !== undefined && !validWebUrl(updates.url)) return false
    const panel = {
      ...current,
      name: updates.name ?? current.name,
      url: updates.url ?? current.url,
      icon: updates.icon ?? current.icon
    }
    if (typeof panel.name !== 'string' || typeof panel.icon !== 'string') return false
    savePanels(state.panels.map((p) => (p.id === id ? panel : p)))
    const view = panelViews.get(id)
    if (view && !view.webContents.isDestroyed() && panel.url !== current.url) {
      void view.webContents.loadURL(panel.url).catch(() => {})
    }
    notifyLayoutChanged()
    return true
  })
  ipcMain.handle('webpanel:toggle', (event, id: string) => {
    if (isTrustedUIEvent(event) && state.panels.some((panel) => panel.id === id)) {
      if (state.activeId === id && state.visible) hidePanel()
      else showPanel(id)
      notifyLayoutChanged()
    }
    return { visible: state.visible, activeId: state.activeId }
  })
  ipcMain.handle('webpanel:hide', (event) => {
    if (!isTrustedUIEvent(event)) return false
    hideWebPanel()
    return true
  })
  ipcMain.handle('webpanel:isVisible', (event) => isTrustedUIEvent(event) && state.visible)
  ipcMain.handle('webpanel:getActive', (event) => (isTrustedUIEvent(event) ? state.activeId : null))
  ipcMain.handle('webpanel:setWidth', (event, width: number) => {
    if (isTrustedUIEvent(event) && Number.isFinite(width)) {
      savePanels(state.panels, Math.max(200, Math.min(600, Math.round(width))))
      relayoutPanel()
      notifyLayoutChanged()
    }
    return state.width
  })
  ipcMain.handle('webpanel:reorder', (event, orderedIds: string[]) => {
    if (!isTrustedUIEvent(event) || !Array.isArray(orderedIds)) return state.panels
    const byId = new Map(state.panels.map((p) => [p.id, p]))
    const ordered: WebPanelItem[] = []
    for (const id of orderedIds) {
      const panel = byId.get(id)
      if (panel) {
        ordered.push(panel)
        byId.delete(id)
      }
    }
    savePanels([...ordered, ...byId.values()].map((p, order) => ({ ...p, order })))
    notifyLayoutChanged()
    return state.panels
  })
  ipcMain.handle('webpanel:relayout', (event) => {
    if (!isTrustedUIEvent(event)) return false
    relayoutPanel()
    return true
  })
}
