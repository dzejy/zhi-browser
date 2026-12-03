import fs from 'fs'
import path from 'path'
import { ExtensionInstaller } from '../extensions/installer'
import { parseChromeTheme } from './parser'
import type { ThemeSpec } from './types'

export class ThemeInstaller {
  private readonly extensionInstaller = new ExtensionInstaller()
  private readonly themesDir: string
  private readonly getLocale: () => string

  constructor(themesDir: string, getLocale: () => string) {
    this.themesDir = themesDir
    this.getLocale = getLocale
  }

  async installFromWebStore(urlOrId: string, register: (theme: ThemeSpec) => void): Promise<ThemeSpec> {
    const extensionId = this.extensionInstaller.parseWebStoreUrl(urlOrId)
    if (!extensionId) throw new Error('无效的 Chrome Web Store 主题 ID')
    const crxPath = await this.extensionInstaller.downloadCrx(extensionId)
    const tempPath = await this.extensionInstaller.unpackCrx(crxPath, `theme-${extensionId}`)
    return this.importUnpackedTheme(extensionId, tempPath, 'cws', true, register)
  }

  importUnpackedTheme(
    themeId: string,
    unpackedPath: string,
    source: ThemeSpec['source'],
    removeSource = false,
    register?: (theme: ThemeSpec) => void
  ): ThemeSpec {
    if (!/^[a-zA-Z0-9][a-zA-Z0-9-]{0,100}$/.test(themeId)) throw new Error('无效的主题标识')
    const targetPath = path.join(this.themesDir, themeId)
    const stagingPath = fs.mkdtempSync(path.join(this.themesDir, '.import-'))
    const backupPath = `${stagingPath}-previous`
    let committed = false
    try {
      fs.cpSync(unpackedPath, stagingPath, { recursive: true })
      const theme = parseChromeTheme(themeId, stagingPath, source, this.getLocale())
      if (fs.existsSync(targetPath)) fs.renameSync(targetPath, backupPath)
      const installed = { ...theme, path: targetPath }
      let moved = false
      try {
        fs.renameSync(stagingPath, targetPath)
        moved = true
        register?.(installed)
      } catch (error) {
        // Keep the previous installation until its registry replacement is durable.
        if (moved) fs.renameSync(targetPath, stagingPath)
        if (fs.existsSync(backupPath)) fs.renameSync(backupPath, targetPath)
        throw error
      }
      committed = true
      return installed
    } finally {
      // Both paths are generated directly inside themesDir. If rollback fails,
      // retain the backup so the previous installation remains recoverable.
      for (const directory of [stagingPath, ...(committed ? [backupPath] : [])]) {
        try { fs.rmSync(directory, { recursive: true, force: true }) } catch { /* best-effort cleanup */ }
      }
      if (removeSource) {
        try { this.extensionInstaller.discardPreparedDirectory(unpackedPath) } catch { /* best-effort cleanup */ }
      }
    }
  }
}
