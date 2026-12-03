import fs from 'fs'
import path from 'path'
import { randomUUID } from 'crypto'
import { app, net } from 'electron'
import AdmZip from 'adm-zip'
import { readInstallManifest } from './crx-validator'

const EXTENSIONS_DIR = path.join(app.getPath('userData'), 'extensions')
const CRX_MAX_BYTES = 200 * 1024 * 1024
const TRUSTED_CRX_HOSTS = new Set([
  'clients2.google.com',
  'chrome.google.com',
  'chromewebstore.google.com'
])

export class ExtensionInstaller {
  constructor() {
    if (!fs.existsSync(EXTENSIONS_DIR)) {
      fs.mkdirSync(EXTENSIONS_DIR, { recursive: true })
    }
  }

  getExtensionsDir(): string {
    return EXTENSIONS_DIR
  }

  parseWebStoreUrl(url: string): string | null {
    const trimmed = url.trim()
    const match1 = trimmed.match(/chromewebstore\.google\.com\/detail\/[^/]+\/([a-z]{32})/)
    if (match1) return match1[1]

    const match2 = trimmed.match(/chrome\.google\.com\/webstore\/detail\/[^/]+\/([a-z]{32})/)
    if (match2) return match2[1]

    if (/^[a-z]{32}$/.test(trimmed)) return trimmed
    return null
  }

  async downloadCrx(extensionId: string): Promise<string> {
    const prodVersion = process.versions.chrome || '120.0'
    const crxUrl = `https://clients2.google.com/service/update2/crx?response=redirect&prodversion=${prodVersion}&acceptformat=crx2,crx3&x=id%3D${extensionId}%26uc`
    return this.downloadPackage(crxUrl)
  }

  async downloadCrxFromUrl(url: string): Promise<string> {
    const parsed = new URL(url)
    if (parsed.protocol !== 'https:' || parsed.username || parsed.password || !TRUSTED_CRX_HOSTS.has(parsed.hostname)) {
      throw new Error('CRX 直链来源不在 Zhi 信任列表中')
    }
    if (!parsed.pathname.toLowerCase().endsWith('.crx')) {
      throw new Error('链接不是 CRX 文件')
    }
    return this.downloadPackage(url)
  }

  async unpackCrx(crxPath: string, extensionId: string, removeSource = true): Promise<string> {
    try {
      return this.extract(crxPath, extensionId)
    } finally {
      const target = path.resolve(crxPath)
      if (removeSource && path.dirname(target) === path.resolve(EXTENSIONS_DIR) && /^download-[a-f0-9-]+\.crx$/.test(path.basename(target))) {
        try { fs.rmSync(target, { force: true }) } catch { /* best-effort download cleanup */ }
      }
    }
  }

  private extract(crxPath: string, extensionId: string): string {
    if (!/^[a-zA-Z0-9][a-zA-Z0-9-]{0,100}$/.test(extensionId)) {
      throw new Error('无效的扩展目录标识')
    }
    const outputDir = path.join(EXTENSIONS_DIR, extensionId)
    if (fs.existsSync(outputDir)) {
      throw new Error('扩展目录已存在，请使用扩展更新功能，避免覆盖已有数据')
    }
    if (fs.statSync(crxPath).size > CRX_MAX_BYTES) throw new Error('CRX 文件超过大小限制')
    const buffer = fs.readFileSync(crxPath)
    const magic = buffer.toString('utf-8', 0, 4)
    if (buffer.length < 12 || magic !== 'Cr24') {
      throw new Error('不是有效的 CRX 文件')
    }

    const version = buffer.readUInt32LE(4)
    let zipStart = 0
    if (version === 2) {
      if (buffer.length < 16) throw new Error('CRX 文件头不完整')
      const publicKeyLength = buffer.readUInt32LE(8)
      const signatureLength = buffer.readUInt32LE(12)
      zipStart = 16 + publicKeyLength + signatureLength
    } else if (version === 3) {
      const headerLength = buffer.readUInt32LE(8)
      zipStart = 12 + headerLength
    } else {
      throw new Error(`不支持的 CRX 版本：${version}`)
    }

    if (zipStart >= buffer.length) throw new Error('CRX 文件头长度无效')
    const zip = new AdmZip(buffer.subarray(zipStart))
    const entries = zip.getEntries()
    let expandedBytes = 0
    if (entries.length > 10000) throw new Error('扩展包文件数量超过限制')
    for (const entry of entries) {
      const name = entry.entryName.replace(/\\/g, '/')
      if (name.startsWith('/') || name.includes(':') || name.split('/').includes('..')) {
        throw new Error('扩展包包含不安全的文件路径')
      }
      expandedBytes += entry.header.size
      if (expandedBytes > CRX_MAX_BYTES * 2) throw new Error('扩展解压后超过大小限制')
    }
    const stagingDir = fs.mkdtempSync(path.join(EXTENSIONS_DIR, '.unpack-'))
    try {
      zip.extractAllTo(stagingDir, true)
      readInstallManifest(stagingDir)
      // Never replace an installed directory. A failed/cancelled preparation
      // must leave the previous installation and its data intact.
      if (fs.existsSync(outputDir)) throw new Error('扩展目录已存在，请稍后重试')
      fs.renameSync(stagingDir, outputDir)
      return outputDir
    } finally {
      // stagingDir is generated directly inside EXTENSIONS_DIR by mkdtemp.
      if (fs.existsSync(stagingDir)) fs.rmSync(stagingDir, { recursive: true, force: true })
    }
  }

  getLocalExtensionPath(sourcePath: string): string {
    return sourcePath
  }

  discardPreparedDirectory(directory: string): void {
    const target = path.resolve(directory)
    if (path.dirname(target) !== path.resolve(EXTENSIONS_DIR)) {
      throw new Error('拒绝清理扩展目录之外的路径')
    }
    fs.rmSync(target, { recursive: true, force: true })
  }

  getLocalCrxPath(sourcePath: string): string {
    const ext = path.extname(sourcePath).toLowerCase()
    if (ext !== '.crx') throw new Error('请选择 .crx 文件')
    return sourcePath
  }

  private async downloadPackage(url: string): Promise<string> {
    const response = await net.fetch(url, { signal: AbortSignal.timeout(60_000), credentials: 'omit' })
    if (!response.ok || !response.body) {
      await response.body?.cancel()
      throw new Error(`下载失败：HTTP ${response.status}`)
    }
    const reader = response.body.getReader()
    const chunks: Uint8Array[] = []
    let received = 0
    try {
      while (true) {
        const { value, done } = await reader.read()
        if (done) break
        received += value.length
        if (received > CRX_MAX_BYTES) {
          await reader.cancel()
          throw new Error('CRX 文件超过大小限制')
        }
        chunks.push(value)
      }
    } finally {
      reader.releaseLock()
    }
    const destination = path.join(EXTENSIONS_DIR, `download-${randomUUID()}.crx`)
    try {
      fs.writeFileSync(destination, Buffer.concat(chunks), { flag: 'wx' })
      return destination
    } catch (error) {
      try { fs.rmSync(destination, { force: true }) } catch { /* best-effort download cleanup */ }
      throw error
    }
  }
}
