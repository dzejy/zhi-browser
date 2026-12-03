import { app } from 'electron'
import { join } from 'path'
import { randomUUID } from 'crypto'
import { readJsonFile, writeJsonFileAtomic } from '../storage'

export interface QuickNote {
  id: string
  title: string
  content: string
  updatedAt: number
}

const file = join(app.getPath('userData'), 'quick-notes.json')
let cache: QuickNote[] | undefined
let recoveryPath: string | undefined

function emptyNote(): QuickNote {
  return { id: 'default', title: '笔记', content: '', updatedAt: Date.now() }
}

function isNoteInput(value: unknown): value is Omit<QuickNote, 'updatedAt'> {
  if (!value || typeof value !== 'object') return false
  const note = value as Record<string, unknown>
  return (
    typeof note.id === 'string' &&
    !!note.id &&
    typeof note.title === 'string' &&
    typeof note.content === 'string'
  )
}

function loadNotes(): QuickNote[] {
  if (cache) return cache
  const notes: QuickNote[] = []
  let damaged = false
  try {
    const stored = readJsonFile(file)
    if (Array.isArray(stored)) {
      const ids = new Set<string>()
      for (const item of stored) {
        if (!isNoteInput(item) || ids.has(item.id)) {
          damaged = true
          continue
        }
        ids.add(item.id)
        const updatedAt =
          'updatedAt' in item &&
          typeof item.updatedAt === 'number' &&
          Number.isFinite(item.updatedAt)
            ? item.updatedAt
            : 0
        notes.push({ id: item.id, title: item.title, content: item.content, updatedAt })
      }
    } else {
      damaged = stored !== undefined
    }
  } catch {
    damaged = true
  }
  if (damaged) recoveryPath = `${file}.recovery-${randomUUID()}`
  cache = notes.length ? notes : [emptyNote()]
  return cache
}

function commit(notes: QuickNote[]): void {
  writeJsonFileAtomic(file, notes, recoveryPath)
  recoveryPath = undefined
  cache = notes
}

export function getAllNotes(): QuickNote[] {
  return loadNotes().map((note) => ({ ...note }))
}

export function saveNoteDrafts(drafts: Omit<QuickNote, 'updatedAt'>[]): QuickNote[] {
  if (!Array.isArray(drafts) || !drafts.every(isNoteInput)) throw new Error('笔记内容无效')
  if (!drafts.length) return []
  const next = new Map(loadNotes().map((note) => [note.id, note]))
  const saved = drafts.map(({ id, title, content }) => ({
    id,
    title,
    content,
    updatedAt: Date.now()
  }))
  for (const note of saved) next.set(note.id, note)
  commit([...next.values()])
  return saved
}

export function upsertNote(note: Omit<QuickNote, 'updatedAt'>): QuickNote {
  return saveNoteDrafts([note])[0]
}

export function createNote(): QuickNote {
  return upsertNote({ id: `n_${randomUUID()}`, title: '新笔记', content: '' })
}

export function deleteNote(id: string): boolean {
  const notes = loadNotes()
  const remaining = notes.filter((note) => note.id !== id)
  if (remaining.length === notes.length) return false
  commit(remaining.length ? remaining : [emptyNote()])
  return true
}
