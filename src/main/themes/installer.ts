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

  async installFromWebStore(urlOrId: string): Promise<ThemeSpec> {
    const extensionId = this.extensionInstaller.parseWebStoreUrl(urlOrId)
    if (!extensionId) throw new Error('无效的 Chrome Web Store 主题 ID')
    const crxPath = await this.extensionInstaller.downloadCrx(extensionId)
    const tempPath = await this.extensionInstaller.unpackCrx(crxPath, `theme-${extensionId}`)
    return this.importUnpackedTheme(extensionId, tempPath, 'cws', true)
  }

  importUnpackedTheme(
    themeId: string,
    unpackedPath: string,
    source: ThemeSpec['source'],
    removeSource = false
  ): ThemeSpec {
    const targetPath = path.join(this.themesDir, themeId)
    if (fs.existsSync(targetPath)) fs.rmSync(targetPath, { recursive: true, force: true })
    fs.mkdirSync(targetPath, { recursive: true })
    fs.cpSync(unpackedPath, targetPath, { recursive: true })
    if (removeSource) fs.rmSync(unpackedPath, { recursive: true, force: true })
    return parseChromeTheme(themeId, targetPath, source, this.getLocale())
  }
}
