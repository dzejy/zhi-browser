import { app } from 'electron'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { CustomCommand } from './types'
import { readJsonFile, writeJsonFileAtomic } from '../storage'

const file = join(app.getPath('userData'), 'custom-commands.json')
const types = new Set(['open-url', 'run-js', 'set-pref', 'launch-app'])
let cache: CustomCommand[] | undefined
let needsRecoveryCopy = false

function isCommand(value: unknown): value is CustomCommand {
  if (!value || typeof value !== 'object') return false
  const item = value as Partial<CustomCommand>
  return typeof item.id === 'string' && typeof item.label === 'string' && !!item.label.trim() &&
    typeof item.payload === 'string' && !!item.payload.trim() && types.has(item.type || '')
}

export function getCustomCommands(): CustomCommand[] {
  if (cache) return cache
  try {
    const raw = readJsonFile(file)
    if (raw !== undefined && !Array.isArray(raw)) throw new Error('invalid command list')
    cache = (raw ?? []).filter(isCommand)
    needsRecoveryCopy = Array.isArray(raw) && raw.length !== cache!.length
  } catch {
    cache = []
    needsRecoveryCopy = true
  }
  return cache!
}

function save(next: CustomCommand[]): void {
  writeJsonFileAtomic(file, next, needsRecoveryCopy ? file + '.recovery' : undefined)
  needsRecoveryCopy = false
  cache = next
}

export function addCustomCommand(draft: Omit<CustomCommand, 'id' | 'createdAt'>): CustomCommand {
  const item = { ...draft, id: 'cmd_' + randomUUID(), createdAt: Date.now() }
  if (!isCommand(item)) throw new Error('命令名称、类型或内容无效')
  save([...getCustomCommands(), item])
  return item
}

export function removeCustomCommand(id: string): boolean {
  const current = getCustomCommands()
  const next = current.filter(item => item.id !== id)
  if (next.length === current.length) return false
  save(next)
  return true
}
