import { diagnosticCode } from '../../shared/diagnostics'
import { app, globalShortcut, type Input, type WebContents } from 'electron'
import { randomUUID } from 'node:crypto'
import * as path from 'path'
import { ShortcutItem, ShortcutConfig } from './types'
import { DEFAULT_SHORTCUTS } from './defaults'
import { matchInputToAccelerator, parseAccelerator } from './matcher'
import { readJsonFile, writeJsonFileAtomic } from '../storage'

const CONFIG_FILE = path.join(app.getPath('userData'), 'shortcuts.json')
let currentShortcuts: ShortcutItem[] = []
let recoveryPath: string | undefined
let onChange: (list: ShortcutItem[]) => void = () => {}
const actionHandlers: Map<string, () => void> = new Map()
const recordingEditors = new WeakMap<WebContents, () => void>()
const registeredGlobals = new Map<string, string>()

export function setShortcutRecording(contents: WebContents, recording: boolean): void {
  if (!recording) {
    recordingEditors.get(contents)?.()
    return
  }
  if (recordingEditors.has(contents)) return
  const stop = (): void => {
    recordingEditors.delete(contents)
    contents.removeListener('did-navigate', stop)
    contents.removeListener('render-process-gone', stop)
    if (!contents.isDestroyed()) contents.setIgnoreMenuShortcuts(false)
  }
  recordingEditors.set(contents, stop)
  contents.once('did-navigate', stop)
  contents.once('render-process-gone', stop)
  contents.setIgnoreMenuShortcuts(true)
}

export function loadShortcuts(notify: (list: ShortcutItem[]) => void): ShortcutItem[] {
  onChange = notify
  let saved: ShortcutConfig['shortcuts'] = []
  try {
    const data = readJsonFile(CONFIG_FILE)
    if (data !== undefined) {
      if (
        !data ||
        typeof data !== 'object' ||
        !('shortcuts' in data) ||
        !Array.isArray(data.shortcuts)
      ) {
        throw new Error('快捷键配置格式错误')
      }
      saved = data.shortcuts.filter((item) => item && typeof item.id === 'string')
      if (saved.length !== data.shortcuts.length)
        recoveryPath = `${CONFIG_FILE}.recovery-${randomUUID()}`
    }
  } catch {
    recoveryPath = `${CONFIG_FILE}.recovery-${randomUUID()}`
  }
  currentShortcuts = DEFAULT_SHORTCUTS.map((def) => {
    const entry = saved.find((item) => item.id === def.id)
    return {
      ...def,
      currentKey: typeof entry?.currentKey === 'string' ? entry.currentKey : def.currentKey,
      enabled: typeof entry?.enabled === 'boolean' ? entry.enabled : def.enabled
    }
  })
  return getShortcuts()
}

function globalKey(item: ShortcutItem): string {
  return item.scope === 'global' && item.enabled && item.currentKey
    ? JSON.stringify(parseAccelerator(item.currentKey))
    : ''
}

function registrationError(item: ShortcutItem): string {
  return `系统未能注册「${item.currentKey}」，请更换组合键或稍后重试`
}

function reserveGlobal(item: ShortcutItem, key: string): boolean {
  if (registeredGlobals.has(key)) return true
  try {
    const reserved = globalShortcut.register(item.currentKey, () => {
      // A reset can transfer an already reserved combination to a different action.
      const owner = currentShortcuts.find((candidate) => globalKey(candidate) === key)
      if (owner) actionHandlers.get(owner.id)?.()
    })
    if (reserved) registeredGlobals.set(key, item.currentKey)
    return reserved
  } catch {
    return false
  }
}

function releaseGlobal(key: string): void {
  const accelerator = registeredGlobals.get(key)
  if (accelerator) globalShortcut.unregister(accelerator)
  registeredGlobals.delete(key)
}

function commitShortcuts(next: ShortcutItem[]): UpdateResult {
  const added: string[] = []
  for (const [index, item] of next.entries()) {
    if (item === currentShortcuts[index]) continue
    const key = globalKey(item)
    if (!key || registeredGlobals.has(key)) continue
    if (!reserveGlobal(item, key)) {
      added.forEach(releaseGlobal)
      return { success: false, error: registrationError(item) }
    }
    added.push(key)
  }
  try {
    const config: ShortcutConfig = {
      shortcuts: next.map((s) => ({
        id: s.id,
        currentKey: s.currentKey,
        enabled: s.enabled
      }))
    }
    writeJsonFileAtomic(CONFIG_FILE, config, recoveryPath)
  } catch {
    added.forEach(releaseGlobal)
    return { success: false, error: '快捷键未保存，请检查本地存储后重试' }
  }
  recoveryPath = undefined
  currentShortcuts = next
  const desired = new Set(next.map(globalKey))
  for (const key of registeredGlobals.keys()) {
    if (!desired.has(key)) releaseGlobal(key)
  }
  onChange(getShortcuts())
  return { success: true }
}

export function registerAction(id: string, handler: () => void): void {
  actionHandlers.set(id, handler)
}

export function registerAllShortcuts(): void {
  for (const item of currentShortcuts) {
    const key = globalKey(item)
    if (key) reserveGlobal(item, key)
  }
  onChange(getShortcuts())
}

interface UpdateResult {
  success: boolean
  conflict?: { id: string; label: string }
  error?: string
  item?: ShortcutItem
}

function changeShortcut(
  id: string,
  patch: Partial<Pick<ShortcutItem, 'currentKey' | 'enabled'>>
): UpdateResult {
  const item = currentShortcuts.find((s) => s.id === id)
  if (!item) return { success: false }
  const next = { ...item, ...patch }
  const key = parseAccelerator(next.currentKey)
  if (next.currentKey && !key) return { success: false, error: '请输入有效的组合键' }
  if (key && next.enabled) {
    const conflict = currentShortcuts.find((other) => {
      if (other.id === id || !other.enabled) return false
      const candidate = parseAccelerator(other.currentKey)
      if (!candidate) return false
      const sameKey =
        candidate.key === key.key ||
        (next.scope === 'app' &&
          other.scope === 'app' &&
          ['+', '='].includes(key.key) &&
          ['+', '='].includes(candidate.key))
      return (
        sameKey &&
        candidate.ctrl === key.ctrl &&
        candidate.alt === key.alt &&
        candidate.shift === key.shift &&
        candidate.meta === key.meta
      )
    })
    if (conflict)
      return {
        success: false,
        error: `与「${conflict.label}」冲突`,
        conflict: { id: conflict.id, label: conflict.label }
      }
  }
  const result = commitShortcuts(
    currentShortcuts.map((previous) => (previous === item ? next : previous))
  )
  return result.success ? { ...result, item: { ...next } } : result
}

export function updateShortcut(id: string, newKey: string): UpdateResult {
  return typeof newKey === 'string'
    ? changeShortcut(id, { currentKey: newKey.trim() })
    : { success: false }
}

export function toggleShortcut(id: string, enabled: boolean): UpdateResult {
  return typeof enabled === 'boolean' ? changeShortcut(id, { enabled }) : { success: false }
}

export function resetShortcut(id: string): UpdateResult {
  const def = DEFAULT_SHORTCUTS.find((s) => s.id === id)
  return def
    ? changeShortcut(id, { currentKey: def.defaultKey, enabled: def.enabled })
    : { success: false }
}

export function resetAllShortcuts(): UpdateResult {
  return commitShortcuts(DEFAULT_SHORTCUTS.map((s) => ({ ...s })))
}

export function getShortcuts(): ShortcutItem[] {
  return currentShortcuts.map((item) => {
    const key = globalKey(item)
    return key && !registeredGlobals.has(key)
      ? { ...item, registrationError: registrationError(item) }
      : { ...item }
  })
}

export function dispatchAppShortcut(
  input: Input,
  contents: WebContents,
  inBrowserChrome = false
): boolean {
  if (input.type !== 'keyDown' || recordingEditors.has(contents)) return false
  for (const item of currentShortcuts) {
    if (item.scope !== 'app' || !item.enabled || !item.currentKey) continue
    if (!matchInputToAccelerator(input, item.currentKey)) continue
    const handler = actionHandlers.get(item.id)
    if (!handler) continue
    try {
      handler()
    } catch (err) {
      console.error('[shortcuts] handler error', diagnosticCode(err))
    }
    // The same Escape that stops navigation must also reach the focused find or address field.
    return !(inBrowserChrome && item.id === 'nav:stop' && input.key.toLowerCase() === 'escape')
  }
  return false
}
