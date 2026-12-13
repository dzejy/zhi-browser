import { safeStorage } from 'electron'

async function requireSystemEncryption(): Promise<void> {
  if (
    !(await safeStorage.isAsyncEncryptionAvailable()) ||
    (process.platform === 'linux' && safeStorage.getSelectedStorageBackend() === 'basic_text')
  ) {
    throw new Error('系统凭据保护不可用，请稍后重试')
  }
}

export async function protectString(plain: string): Promise<string> {
  await requireSystemEncryption()
  return (await safeStorage.encryptStringAsync(plain)).toString('base64')
}

export async function unprotectString(encrypted: string): Promise<string> {
  await requireSystemEncryption()
  return (await safeStorage.decryptStringAsync(Buffer.from(encrypted, 'base64'))).result
}
