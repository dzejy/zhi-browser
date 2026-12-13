import { app } from 'electron'
import {
  protectString as encryptPassword,
  unprotectString as decryptPassword
} from '../protected-string'
export { encryptPassword, decryptPassword }
import { join } from 'path'
import { randomUUID } from 'crypto'
import { readJsonFile, writeJSON } from '../storage'
import type { PasswordEntry } from './types'

const PASSWORDS_FILE = 'passwords.json'

let entries: PasswordEntry[] = []
let loaded = false
let recoveryPath: string | undefined

type PublicPasswordEntry = Omit<PasswordEntry, 'encryptedPassword'>

function load(): void {
  if (loaded) return
  const file = join(app.getPath('userData'), 'browser-data', PASSWORDS_FILE)
  let raw: unknown
  try {
    raw = readJsonFile(file)
  } catch (error) {
    if (!(error instanceof SyntaxError)) throw error
    raw = null
  }
  entries = Array.isArray(raw) ? raw.filter(isPasswordEntry) : []
  if (raw !== undefined && (!Array.isArray(raw) || entries.length !== raw.length)) {
    recoveryPath = `${file}.recovery-${randomUUID()}`
  }
  loaded = true
}

function isPasswordEntry(value: unknown): value is PasswordEntry {
  if (!value || typeof value !== 'object') return false
  const entry = value as Record<string, unknown>
  return (
    typeof entry.id === 'string' &&
    typeof entry.url === 'string' &&
    typeof entry.encryptedPassword === 'string' &&
    typeof entry.username === 'string' &&
    typeof entry.title === 'string' &&
    typeof entry.createdAt === 'number' &&
    typeof entry.updatedAt === 'number'
  )
}

function save(next: PasswordEntry[]): void {
  if (!writeJSON(PASSWORDS_FILE, next, recoveryPath))
    throw new Error('密码文件写入失败，请稍后重试')
  entries = next
  recoveryPath = undefined
}

function getHostname(url: string): string {
  try {
    return new URL(url).hostname
  } catch {
    return url
  }
}

function toPublicEntry(entry: PasswordEntry): PublicPasswordEntry {
  return {
    id: entry.id,
    url: entry.url,
    username: entry.username,
    title: entry.title,
    createdAt: entry.createdAt,
    updatedAt: entry.updatedAt
  }
}

export function getAllPasswords(): PublicPasswordEntry[] {
  load()
  return entries.map(toPublicEntry)
}

export async function getPassword(id: string): Promise<string | null> {
  load()
  const entry = entries.find((item) => item.id === id)
  if (!entry) return null
  return decryptPassword(entry.encryptedPassword)
}

export async function addPassword(data: {
  url: string
  username: string
  password: string
  title: string
}): Promise<string> {
  load()
  const id = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
  const url = data.url.trim()
  const entry: PasswordEntry = {
    id,
    url,
    username: data.username.trim(),
    encryptedPassword: await encryptPassword(data.password),
    title: data.title.trim() || getHostname(url),
    createdAt: Date.now(),
    updatedAt: Date.now()
  }
  save([entry, ...entries])
  return id
}

export async function updatePassword(
  id: string,
  data: Partial<{ url: string; username: string; password: string; title: string }>
): Promise<boolean> {
  load()
  const index = entries.findIndex((item) => item.id === id)
  if (index === -1) return false

  const changed = { ...entries[index] }
  if (typeof data.url === 'string' && data.url.trim()) changed.url = data.url.trim()
  if (typeof data.username === 'string') changed.username = data.username.trim()
  if (typeof data.title === 'string') changed.title = data.title.trim()
  if (typeof data.password === 'string' && data.password) {
    const before = entries[index]
    changed.encryptedPassword = await encryptPassword(data.password)
    if (entries[index] !== before) throw new Error('密码已变更，请刷新后重试')
  }
  changed.updatedAt = Date.now()

  save(entries.map((entry, i) => (i === index ? changed : entry)))
  return true
}

export function deletePassword(id: string): boolean {
  load()
  const next = entries.filter((item) => item.id !== id)
  if (next.length !== entries.length) {
    save(next)
    return true
  }
  return false
}

export function searchPasswords(keyword: string): PublicPasswordEntry[] {
  load()
  const lower = keyword.toLowerCase()
  return entries
    .filter(
      (item) =>
        item.url.toLowerCase().includes(lower) ||
        item.username.toLowerCase().includes(lower) ||
        item.title.toLowerCase().includes(lower)
    )
    .map(toPublicEntry)
}
