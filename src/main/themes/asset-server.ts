import fs from 'fs'
import path from 'path'
import { net, protocol } from 'electron'
import { pathToFileURL } from 'node:url'
import type { ThemeRegistry } from './registry'

const THEME_ASSET_MAX_BYTES = 5 * 1024 * 1024
const ALLOWED_EXTENSIONS = new Set(['.png', '.jpg', '.jpeg', '.webp'])

export function registerThemeAssetProtocol(registry: ThemeRegistry): void {
  if (protocol.isProtocolHandled('zhi-theme')) return

  protocol.handle('zhi-theme', async (request) => {
    try {
      const url = new URL(request.url)
      const themeId = url.hostname
      const theme = registry.get(themeId)
      if (!theme || !theme.path) return new Response(null, { status: 404 })

      const relative = decodeURIComponent(url.pathname.replace(/^\/+/, ''))
      if (!relative || relative.split(/[\\/]/).includes('..'))
        return new Response(null, { status: 403 })

      const extension = path.extname(relative).toLowerCase()
      if (!ALLOWED_EXTENSIONS.has(extension)) return new Response(null, { status: 415 })

      const root = fs.realpathSync(theme.path)
      const filePath = fs.realpathSync(path.resolve(root, relative))
      const within = path.relative(root, filePath)
      if (
        !within ||
        within === '..' ||
        within.startsWith('..' + path.sep) ||
        path.isAbsolute(within)
      ) {
        return new Response(null, { status: 403 })
      }
      const stat = fs.statSync(filePath)
      if (!stat.isFile() || stat.size > THEME_ASSET_MAX_BYTES) {
        return new Response(null, { status: 413 })
      }

      return net.fetch(pathToFileURL(filePath).toString())
    } catch {
      return new Response(null, { status: 404 })
    }
  })
}
