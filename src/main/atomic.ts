import {
  writeFileSync,
  existsSync,
  openSync,
  closeSync,
  fsyncSync,
  renameSync,
  rmSync,
  copyFileSync,
  constants
} from 'node:fs'
import { randomUUID } from 'node:crypto'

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
    try {
      rmSync(temporaryPath, { force: true })
    } catch {
      /* best-effort cleanup */
    }
  }
}
