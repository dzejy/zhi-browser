import { app } from 'electron'
import path from 'path'
import { randomUUID } from 'crypto'
import { isDeepStrictEqual } from 'util'
import { readJsonFile, writeJsonFileAtomic } from '../storage'
import type { Workspace, WorkspaceState } from './types'

const file = path.join(app.getPath('userData'), 'workspaces.json')
const DEFAULT_STATE: WorkspaceState = {
  workspaces: [
    {
      id: 'default',
      name: '默认',
      icon: '🏠',
      color: '#6366f1',
      tabIds: [],
      pinnedTabIds: [],
      createdAt: Date.now(),
      isDefault: true
    }
  ],
  activeWorkspaceId: 'default',
  tabLayout: 'horizontal',
  sidebarWidth: 240,
  sidebarCollapsed: false,
  autoCollapse: true
}

let state = structuredClone(DEFAULT_STATE)
let recoveryPath: string | undefined

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === 'object' && !Array.isArray(value)
}

function tabIds(value: unknown): string[] {
  return Array.isArray(value)
    ? [...new Set(value.filter((id): id is string => typeof id === 'string' && id.length > 0))]
    : []
}

function normalizeWorkspace(raw: unknown): Workspace | null {
  if (!isRecord(raw) || typeof raw.id !== 'string' || !raw.id) return null
  const defaults = DEFAULT_STATE.workspaces[0]
  return {
    id: raw.id,
    name: typeof raw.name === 'string' && raw.name ? raw.name : '工作区',
    icon: typeof raw.icon === 'string' ? raw.icon : '📁',
    color: typeof raw.color === 'string' ? raw.color : defaults.color,
    tabIds: tabIds(raw.tabIds),
    pinnedTabIds: tabIds(raw.pinnedTabIds),
    createdAt:
      typeof raw.createdAt === 'number' && Number.isFinite(raw.createdAt) ? raw.createdAt : 0,
    isDefault: raw.id === defaults.id
  }
}

export function loadWorkspaceState(): WorkspaceState {
  const next = structuredClone(DEFAULT_STATE)
  recoveryPath = undefined
  try {
    const raw = readJsonFile(file)
    if (isRecord(raw)) {
      const workspaces = new Map<string, Workspace>()
      if (Array.isArray(raw.workspaces)) {
        for (const value of raw.workspaces) {
          const ws = normalizeWorkspace(value)
          if (ws && !workspaces.has(ws.id)) workspaces.set(ws.id, ws)
        }
      }
      if (!workspaces.has('default')) workspaces.set('default', next.workspaces[0])
      next.workspaces = [...workspaces.values()]
      if (typeof raw.activeWorkspaceId === 'string' && workspaces.has(raw.activeWorkspaceId)) {
        next.activeWorkspaceId = raw.activeWorkspaceId
      }
      if (raw.tabLayout === 'vertical') next.tabLayout = 'vertical'
      if (typeof raw.sidebarWidth === 'number' && Number.isFinite(raw.sidebarWidth)) {
        next.sidebarWidth = Math.min(420, Math.max(160, raw.sidebarWidth))
      }
      if (typeof raw.sidebarCollapsed === 'boolean') next.sidebarCollapsed = raw.sidebarCollapsed
      if (typeof raw.autoCollapse === 'boolean') next.autoCollapse = raw.autoCollapse
    }
    if (raw !== undefined && !isDeepStrictEqual(raw, next))
      recoveryPath = `${file}.recovery-${randomUUID()}`
  } catch {
    recoveryPath = `${file}.recovery-${randomUUID()}`
  }
  state = next
  return getState()
}

function commit(next: WorkspaceState): void {
  writeJsonFileAtomic(file, next, recoveryPath)
  state = next
  recoveryPath = undefined
}

export function getState(): WorkspaceState {
  return structuredClone(state)
}

export function setState(
  patch: Partial<Pick<WorkspaceState, 'sidebarWidth' | 'sidebarCollapsed' | 'autoCollapse'>>
): void {
  commit({ ...state, ...patch })
}

export function addWorkspace(workspace: Workspace, activate = false): void {
  const next = normalizeWorkspace(workspace)
  if (!next || state.workspaces.some((item) => item.id === next.id))
    throw new Error('工作区标识无效')
  commit({
    ...state,
    activeWorkspaceId: activate ? next.id : state.activeWorkspaceId,
    workspaces: [...state.workspaces, next]
  })
}

export function removeWorkspace(id: string): boolean {
  if (id === 'default' || !state.workspaces.some((ws) => ws.id === id)) return false
  commit({
    ...state,
    workspaces: state.workspaces.filter((ws) => ws.id !== id),
    activeWorkspaceId: state.activeWorkspaceId === id ? 'default' : state.activeWorkspaceId
  })
  return true
}

export function updateWorkspace(id: string, updates: Partial<Workspace>): boolean {
  const current = state.workspaces.find((ws) => ws.id === id)
  if (!current || !isRecord(updates)) return false
  const next = normalizeWorkspace({ ...current, ...updates, id, createdAt: current.createdAt })
  if (!next) return false
  if (!isDeepStrictEqual(next, current)) {
    commit({ ...state, workspaces: state.workspaces.map((ws) => (ws.id === id ? next : ws)) })
  }
  return true
}

export function getActiveWorkspace(): Workspace {
  return structuredClone(
    state.workspaces.find((ws) => ws.id === state.activeWorkspaceId) || state.workspaces[0]
  )
}

export function switchWorkspace(id: string): boolean {
  if (!state.workspaces.some((ws) => ws.id === id)) return false
  if (state.activeWorkspaceId !== id) commit({ ...state, activeWorkspaceId: id })
  return true
}

export function addTabToWorkspace(workspaceId: string, tabId: string): boolean {
  const ws = state.workspaces.find((item) => item.id === workspaceId)
  if (!ws || typeof tabId !== 'string' || !tabId) return false
  return (
    ws.tabIds.includes(tabId) || updateWorkspace(workspaceId, { tabIds: [...ws.tabIds, tabId] })
  )
}

export function removeTabFromWorkspace(workspaceId: string, tabId: string): boolean {
  const ws = state.workspaces.find((item) => item.id === workspaceId)
  if (!ws) return false
  return updateWorkspace(workspaceId, {
    tabIds: ws.tabIds.filter((id) => id !== tabId),
    pinnedTabIds: ws.pinnedTabIds.filter((id) => id !== tabId)
  })
}

export function pinTab(workspaceId: string, tabId: string): boolean {
  const ws = state.workspaces.find((item) => item.id === workspaceId)
  if (!ws || !ws.tabIds.includes(tabId)) return false
  return (
    ws.pinnedTabIds.includes(tabId) ||
    updateWorkspace(workspaceId, { pinnedTabIds: [...ws.pinnedTabIds, tabId] })
  )
}

export function unpinTab(workspaceId: string, tabId: string): boolean {
  const ws = state.workspaces.find((item) => item.id === workspaceId)
  return (
    !!ws &&
    updateWorkspace(workspaceId, { pinnedTabIds: ws.pinnedTabIds.filter((id) => id !== tabId) })
  )
}

export function setTabLayout(layout: WorkspaceState['tabLayout']): void {
  if (state.tabLayout !== layout) commit({ ...state, tabLayout: layout })
}

export function getEffectiveSidebarWidth(): number {
  if (state.tabLayout !== 'vertical') return 0
  return state.sidebarCollapsed ? 48 : state.sidebarWidth
}
