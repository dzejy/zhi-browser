import { diagnosticCode } from '../../shared/diagnostics'
import { ipcMain } from '../ipc-transport'
import { app, Notification, clipboard } from 'electron'
import {
  getAllScripts,
  getScript,
  installScript,
  removeScript,
  toggleScript,
  getScriptStorage,
  setScriptStorage,
  deleteScriptStorage,
  listScriptStorageKeys,
  cacheExternalAssets,
  fetchScriptAsset
} from './store'
import { parseMetadata, type UserScript } from './metadata-parser'
import { registerUIHandler } from '../trusted-renderer'
import { authorizeGM, prepareScripts, revokeScriptContexts } from './injector'
import { cookieScope, httpUrl } from './grants'

type GMCallArgs = Record<string, unknown>

let autoUpdateTimer: ReturnType<typeof setInterval> | null = null

export function registerUserScriptIPC(
  openInTab: (url: string, active: boolean, source: Electron.WebContents) => void
): void {
  startUserScriptAutoUpdate()

  registerUIHandler('userscript:get-all', () => {
    try {
      const scripts = getAllScripts()
      return scripts.map((script) => ({
        id: script.id,
        meta: script.meta,
        enabled: script.enabled,
        installTime: script.installTime,
        updateTime: script.updateTime
      }))
    } catch {
      return []
    }
  })

  registerUIHandler('userscript:get-code', (id: string) => {
    try {
      const script = getScript(id)
      return script?.code || ''
    } catch {
      return ''
    }
  })

  registerUIHandler('userscript:install', async (code: string) => {
    try {
      const script = installScript(code)
      revokeScriptContexts(script.id)
      await cacheExternalAssets(script).catch((error) => {
        console.warn('[UserScript] Cache external assets failed:', diagnosticCode(error))
      })
      return { id: script.id, meta: script.meta, enabled: script.enabled }
    } catch (error) {
      return { error: String(error) }
    }
  })

  registerUIHandler('userscript:install-from-url', async (url: string) => {
    try {
      const code = (await fetchScriptAsset(url)).toString('utf8')
      const meta = parseMetadata(code)
      if (!meta.name || meta.name === 'Unnamed Script') {
        return { success: false, error: '无效的用户脚本文件' }
      }
      const script = installScript(code)
      revokeScriptContexts(script.id)
      await cacheExternalAssets(script).catch((error) => {
        console.warn('[UserScript] Cache external assets failed:', diagnosticCode(error))
      })
      return { success: true, id: script.id, meta: script.meta }
    } catch (error) {
      return { success: false, error: String(error) }
    }
  })

  registerUIHandler('userscript:remove', (id: string) => {
    try {
      removeScript(id)
      revokeScriptContexts(id)
      return true
    } catch {
      return false
    }
  })

  registerUIHandler('userscript:toggle', (id: string, enabled: boolean) => {
    try {
      toggleScript(id, enabled)
      if (!enabled) revokeScriptContexts(id)
      return true
    } catch {
      return false
    }
  })

  registerUIHandler('userscript:update', async (id: string) => {
    const script = getScript(id)
    if (!script || (!script.meta.updateURL && !script.meta.downloadURL)) {
      return { success: false, error: '没有更新地址' }
    }
    const url = script.meta.downloadURL || script.meta.updateURL
    try {
      return await updateInstalledScript(script, url)
    } catch (error) {
      return { success: false, error: String(error) }
    }
  })

  // The initial bootstrap must finish before the parser runs inline page scripts.
  ipcMain.on('userscript:prepare', (event) => {
    try {
      event.returnValue = prepareScripts(event)
    } catch (error) {
      console.warn('[UserScript] 无法准备页面脚本', diagnosticCode(error))
      event.returnValue = []
    }
  })
  ipcMain.handle(
    'userscript:gm-call',
    async (event, token: string, method: string, args: GMCallArgs) => {
      const context = authorizeGM(event, token, method)
      const scriptId = context.script.id
      const pageUrl = event.senderFrame!.url
      if (!args || typeof args !== 'object' || Array.isArray(args))
        throw new Error('用户脚本参数无效')
      try {
        switch (method) {
          case 'getValue': {
            const storage = getScriptStorage(scriptId)
            const key = String(args.key)
            return Object.hasOwn(storage, key) ? storage[key] : args.defaultValue
          }
          case 'setValue': {
            setScriptStorage(scriptId, String(args.key), args.value)
            return true
          }
          case 'deleteValue': {
            deleteScriptStorage(scriptId, String(args.key))
            return true
          }
          case 'listValues': {
            return listScriptStorageKeys(scriptId)
          }
          case 'xmlhttpRequest': {
            const requestMethod = typeof args.method === 'string' ? args.method : 'GET'
            const requestHeaders =
              args.headers && typeof args.headers === 'object'
                ? (args.headers as Record<string, string>)
                : {}
            const fetchOptions: {
              method: string
              headers: Record<string, string>
              body?: string | ArrayBuffer
            } = {
              method: requestMethod,
              headers: requestHeaders
            }
            if (
              (typeof args.data === 'string' || args.data instanceof ArrayBuffer) &&
              requestMethod !== 'GET'
            ) {
              fetchOptions.body = args.data
            }
            const id = args.requestId
            if (typeof id !== 'string' || !id || context.requests.has(id))
              throw new Error('请求编号无效')
            const controller = new AbortController()
            const timeout =
              typeof args.timeout === 'number' && Number.isFinite(args.timeout) && args.timeout > 0
                ? Math.min(args.timeout, 2_147_483_647)
                : 30_000
            const timer = setTimeout(() => controller.abort(), timeout)
            context.requests.set(id, controller)
            try {
              const response = await event.sender.session.fetch(httpUrl(args.url, pageUrl).href, {
                ...fetchOptions,
                signal: controller.signal
              })
              return {
                status: response.status,
                statusText: response.statusText,
                responseText: await response.text(),
                responseHeaders: Object.fromEntries(response.headers.entries()),
                finalUrl: response.url
              }
            } finally {
              clearTimeout(timer)
              context.requests.delete(id)
            }
          }
          case 'download': {
            event.sender.downloadURL(httpUrl(args.url, pageUrl).href)
            return true
          }
          case 'cookie': {
            const action = typeof args.action === 'string' ? args.action : 'list'
            const details =
              args.details && typeof args.details === 'object'
                ? (args.details as Record<string, unknown>)
                : {}
            const url = cookieScope(pageUrl, details)
            const cookies = event.sender.session.cookies
            if (action === 'list' || action === 'get') {
              return cookies.get({
                url,
                name: typeof details.name === 'string' ? details.name : undefined
              })
            }
            if (action === 'set' && typeof details.name === 'string') {
              await cookies.set({
                url,
                name: details.name,
                value: typeof details.value === 'string' ? details.value : '',
                path: typeof details.path === 'string' ? details.path : undefined
              })
              return true
            }
            if (action === 'delete' && typeof details.name === 'string') {
              await cookies.remove(url, details.name)
              return true
            }
            return null
          }
          case 'abortRequest': {
            if (typeof args.requestId === 'string') context.requests.get(args.requestId)?.abort()
            return true
          }
          case 'notification': {
            const notification = new Notification({
              title: typeof args.title === 'string' ? args.title : 'Zhi Browser',
              body:
                typeof args.text === 'string'
                  ? args.text
                  : typeof args.body === 'string'
                    ? args.body
                    : ''
            })
            notification.show()
            return true
          }
          case 'setClipboard': {
            await clipboard.writeText(typeof args.text === 'string' ? args.text : '')
            return true
          }
          case 'openInTab': {
            openInTab(httpUrl(args.url, pageUrl).href, args.active !== false, event.sender)
            return true
          }
          case 'registerMenuCommand': {
            return true
          }
          default:
            console.warn('[UserScript] Unknown GM method')
            return null
        }
      } catch (error) {
        throw new Error(`GM API failed: ${String(error)}`)
      }
    }
  )
}

function startUserScriptAutoUpdate(): void {
  if (autoUpdateTimer) return
  autoUpdateTimer = setInterval(
    () => {
      runUserScriptAutoUpdate().catch((error) => {
        console.warn('[UserScript] Auto update failed:', diagnosticCode(error))
      })
    },
    12 * 60 * 60 * 1000
  )
  autoUpdateTimer.unref()
  app.once('will-quit', () => {
    if (autoUpdateTimer) clearInterval(autoUpdateTimer)
    autoUpdateTimer = null
  })
}

async function updateInstalledScript(
  script: UserScript,
  url: string
): Promise<{ success: boolean; newVersion?: string; error?: string }> {
  const code = (await fetchScriptAsset(url)).toString('utf8')
  const meta = parseMetadata(code)
  if (meta.name !== script.meta.name || meta.namespace !== script.meta.namespace) {
    throw new Error('更新文件与已安装脚本的身份不匹配')
  }
  if (meta.version === script.meta.version) return { success: false, error: '已是最新版本' }
  const scopeExpanded =
    meta.grant.some((x) => x !== 'none' && !script.meta.grant.includes(x)) ||
    meta.match.some((x) => !script.meta.match.includes(x)) ||
    meta.include.some((x) => !script.meta.include.includes(x)) ||
    script.meta.exclude.some((x) => !meta.exclude.includes(x))
  if (scopeExpanded) throw new Error('更新更改了权限或匹配范围，请审阅脚本后重新安装')
  if (getScript(script.id)?.code !== script.code) throw new Error('用户脚本已更改，请重新检查')
  const updated = installScript(code)
  revokeScriptContexts(updated.id)
  await cacheExternalAssets(updated).catch((error) =>
    console.warn('[UserScript] Cache external assets failed:', diagnosticCode(error))
  )
  return { success: true, newVersion: meta.version }
}

async function runUserScriptAutoUpdate(): Promise<void> {
  for (const script of getAllScripts()) {
    const url = script.meta.downloadURL || script.meta.updateURL
    if (!url || !/^https?:\/\//i.test(url)) continue
    try {
      await updateInstalledScript(script, url)
    } catch {
      /* leave the installed version in place if an update cannot be applied */
    }
  }
}
