// src/main/storage.ts
import { app } from 'electron'
import { join } from 'path'
import { readFileSync, writeFileSync, mkdirSync, existsSync, openSync, closeSync, fsyncSync, renameSync, rmSync, copyFileSync, constants } from 'fs'
import { randomUUID } from 'crypto'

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

export function writeJsonFileAtomic(filepath: string, data: unknown, recoveryPath?: string): void {
  const serialized = JSON.stringify(data, null, 2)
  if (serialized === undefined) throw new Error('数据不能序列化为 JSON')
  const temporaryPath = `${filepath}.${randomUUID()}.tmp`
  const fd = openSync(temporaryPath, 'wx', 0o600)
  try {
    try {
      writeFileSync(fd, serialized, 'utf-8')
      fsyncSync(fd)
    } finally {
      closeSync(fd)
    }
    // A damaged document is copied only when a replacement is actually ready.
    if (recoveryPath && !existsSync(recoveryPath) && existsSync(filepath)) {
      copyFileSync(filepath, recoveryPath, constants.COPYFILE_EXCL)
    }
    renameSync(temporaryPath, filepath)
  } finally {
    try { rmSync(temporaryPath, { force: true }) } catch { /* best-effort cleanup */ }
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
