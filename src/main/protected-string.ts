import { safeStorage } from 'electron'

function requireSystemEncryption(): void {
  if (
    !safeStorage.isEncryptionAvailable() ||
    (process.platform === 'linux' && safeStorage.getSelectedStorageBackend() === 'basic_text')
  ) {
    throw new Error('系统凭据保护不可用，请稍后重试')
  }
}

export function protectString(plain: string): string {
  requireSystemEncryption()
  const encrypted = safeStorage.encryptString(plain)
  return encrypted.toString('base64')
}

export function unprotectString(encrypted: string): string {
  requireSystemEncryption()
  const buffer = Buffer.from(encrypted, 'base64')
  return safeStorage.decryptString(buffer)
}
