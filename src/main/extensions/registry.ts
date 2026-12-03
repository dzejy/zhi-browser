import fs from 'fs'
import path from 'path'
import { app } from 'electron'
import { randomUUID } from 'crypto'
import type { RegistryEntry } from './types'

const REGISTRY_PATH = path.join(app.getPath('userData'), 'extension-registry.json')

export class ExtensionRegistry {
  private entries: RegistryEntry[] = []

  constructor() {
    this.load()
  }

  private load(): void {
    try {
      if (fs.existsSync(REGISTRY_PATH)) {
        const parsed: unknown = JSON.parse(fs.readFileSync(REGISTRY_PATH, 'utf-8'))
        this.entries = Array.isArray(parsed) ? parsed.filter(isRegistryEntry) : []
      }
    } catch {
      this.entries = []
    }
  }

  private save(entries: RegistryEntry[]): void {
    const temporaryPath = `${REGISTRY_PATH}.${randomUUID()}.tmp`
    try {
      const fd = fs.openSync(temporaryPath, 'wx', 0o600)
      try {
        fs.writeFileSync(fd, JSON.stringify(entries, null, 2), 'utf-8')
        fs.fsyncSync(fd)
      } finally {
        fs.closeSync(fd)
      }
      fs.renameSync(temporaryPath, REGISTRY_PATH)
      this.entries = entries
    } finally {
      try { fs.rmSync(temporaryPath, { force: true }) } catch { /* best-effort cleanup */ }
    }
  }

  getAll(): RegistryEntry[] {
    return this.entries.map((entry) => ({ ...entry }))
  }

  getEnabled(): RegistryEntry[] {
    return this.getAll().filter((entry) => entry.enabled)
  }

  add(entry: RegistryEntry, previousId = entry.id): void {
    const entries = this.entries.filter((item) => item.id !== previousId || item.id === entry.id)
    const index = entries.findIndex((item) => item.id === entry.id)
    if (index >= 0) {
      entries[index] = { ...entry }
    } else {
      entries.push({ ...entry })
    }
    this.save(entries)
  }

  remove(id: string): void {
    this.save(this.entries.filter((entry) => entry.id !== id))
  }

  setEnabled(id: string, enabled: boolean): void {
    const entry = this.get(id)
    if (!entry || entry.enabled === enabled) return
    this.add({ ...entry, enabled })
  }

  has(id: string): boolean {
    return this.entries.some((entry) => entry.id === id)
  }

  get(id: string): RegistryEntry | undefined {
    const entry = this.entries.find((entry) => entry.id === id)
    return entry ? { ...entry } : undefined
  }
}

function isRegistryEntry(value: unknown): value is RegistryEntry {
  if (!value || typeof value !== 'object') return false
  const entry = value as Record<string, unknown>
  return (
    typeof entry.id === 'string' && /^[a-p]{32}$/.test(entry.id) &&
    typeof entry.path === 'string' && path.isAbsolute(entry.path) &&
    typeof entry.enabled === 'boolean' &&
    typeof entry.installedAt === 'number' && Number.isFinite(entry.installedAt) &&
    (entry.source === 'local' || entry.source === 'crx' || entry.source === 'webstore')
  )
}
