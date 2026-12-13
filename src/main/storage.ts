// src/main/storage.ts
import { app } from 'electron'
import { join } from 'path'
import { readFileSync, mkdirSync, existsSync } from 'fs'
import { writeJsonFileAtomic } from './atomic'
export { writeJsonFileAtomic }

let storageDir = ''

function getStorageDir(): string {
  if (!storageDir) {
    const userDataPath = app.getPath('userData')
    storageDir = join(userDataPath, 'browser-data')
  }
  if (!existsSync(storageDir)) mkdirSync(storageDir, { recursive: true })
  return storageDir
}

export function readJSON<T>(filename: string, fallback: T): T {
  try {
    const filepath = join(getStorageDir(), filename)
    if (!existsSync(filepath)) return fallback
    const raw = readFileSync(filepath, 'utf-8')
    const parsed = JSON.parse(raw)
    return parsed as T
  } catch {
    return fallback
  }
}

/** A missing document is different from an existing document that cannot be read. */
export function readJsonFile(filepath: string): unknown {
  try {
    return JSON.parse(readFileSync(filepath, 'utf8'))
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined
    throw error
  }
}

export function writeJSON(filename: string, data: unknown, recoveryPath?: string): boolean {
  try {
    writeJsonFileAtomic(join(getStorageDir(), filename), data, recoveryPath)
    return true
  } catch {
    console.warn(`[storage] 无法保存 ${filename}，原文件保持不变`)
    return false
  }
}
