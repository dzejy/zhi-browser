import { diagnosticCode } from '../../shared/diagnostics'
import { updateSettings, getSettings } from '../settings'
import { ruleState, getRule } from '../rules/store'
import { validateRuleBook, type RuleBook, type RuleState } from '../../shared/rules'
import { randomUUID } from 'node:crypto'
import { registerUIHandler } from '../trusted-renderer'
import { session, app, net } from 'electron'
import fs from 'fs'
import type { DeepPartial, Preferences } from '../../shared/preferences'
import { startCore, stopCore, isCoreRunning, getCoreOutput, setUnexpectedExitHandler } from './core'
import {
  commitRoutes,
  updateSubscription,
  getConfigPath,
  getLastSubscriptionInfo,
  withCoreConfig,
  clearRuntimeConfigs
} from './subscription'
import {
  getProxies,
  switchProxy,
  testGroupDelay,
  testNodeDelay,
  setApiConfig,
  isCoreReady
} from './api'
import type { ProxyGroup, ProxyStatus } from './types'
import { setIncognitoProxy } from '../incognito'

type GetPreferences = () => Preferences
type UpdatePreferences = (partial: DeepPartial<Preferences>) => Preferences

function buildProxyRules(port: number): string {
  return `http=127.0.0.1:${port};https=127.0.0.1:${port};socks=127.0.0.1:${port}`
}

async function enableSessionProxy(port: number, bypass: string[]): Promise<void> {
  const proxyRules = buildProxyRules(port)
  const proxyBypassRules = bypass
    .flatMap((item) => (item.startsWith('*.') ? [item, item.slice(2)] : [item]))
    .join(',')
  await session.defaultSession.setProxy({ proxyRules, proxyBypassRules })
  await setIncognitoProxy(proxyRules, proxyBypassRules)
}

async function disableSessionProxy(): Promise<void> {
  await session.defaultSession.setProxy({ mode: 'direct' })
  await setIncognitoProxy(null)
}

function updateProxyPreferences(
  updatePreferences: UpdatePreferences,
  proxy: DeepPartial<Preferences['proxy']>
): Preferences {
  return updatePreferences({ proxy })
}

async function collectProxyGroups(): Promise<ProxyGroup[]> {
  const proxies = await getProxies()
  const groups: ProxyGroup[] = []

  for (const [name, info] of Object.entries(proxies)) {
    const node = info as { type?: string; now?: string; all?: string[] }
    if (node.type === 'Selector' || node.type === 'URLTest' || node.type === 'Fallback') {
      groups.push({
        name,
        type: node.type,
        now: node.now || '',
        all: node.all || []
      })
    }
  }

  return groups
}

let pendingChange: Promise<void> = Promise.resolve()
let shuttingDown = false
let statusChanged = (): void => {}
let lastBypass = ''
export async function refreshProxyRouting(prefs: Preferences): Promise<void> {
  const key = prefs.personal.proxyBypass.join(',')
  if (!isCoreRunning() || !prefs.proxy.enabled || key === lastBypass) return
  await serializeChange(async () => {
    if (!isCoreRunning()) return
    await enableSessionProxy(prefs.proxy.mixedPort, prefs.personal.proxyBypass)
    lastBypass = key
  })
}

function serializeChange<T>(fn: () => Promise<T>): Promise<T> {
  const result = pendingChange.then(fn)
  pendingChange = result.then(
    () => {},
    () => {}
  )
  return result
}

export function saveRuleChange(build: (current: RuleBook) => unknown): Promise<RuleState> {
  return serializeChange(async () => {
    if (shuttingDown) throw new Error('浏览器正在关闭')
    return commitRoutes(validateRuleBook(build(ruleState().book)))
  })
}

export function toggleProxy(
  getPreferences: GetPreferences,
  updatePreferences: UpdatePreferences,
  enable?: boolean
): Promise<{ success: boolean; error?: string }> {
  return serializeChange(async () => {
    if (shuttingDown) return { success: false, error: '浏览器正在关闭' }
    const prefs = getPreferences().proxy
    const wanted = enable ?? !isCoreRunning()
    try {
      if (wanted) {
        const configPath = getConfigPath()
        if (!fs.existsSync(configPath)) return { success: false, error: '请先更新订阅' }
        if (!prefs.secret) {
          if (getSettings().credentials.locked) throw new Error('无法读取系统凭据，请解锁后重试')
          prefs.secret = randomUUID()
          await updateSettings({ proxy: { secret: prefs.secret } })
        }
        if (prefs.apiPort === prefs.mixedPort) throw new Error('代理端口和控制端口必须不同')
        setApiConfig(prefs.apiPort, prefs.secret)
        await withCoreConfig(prefs, async (configPath) => {
          if (!startCore(configPath)) throw new Error('代理内核启动失败')
          const deadline = Date.now() + 5000
          while (!(await isCoreReady())) {
            if (shuttingDown || !isCoreRunning() || Date.now() >= deadline)
              throw new Error('代理内核未能就绪')
            await new Promise((resolve) => setTimeout(resolve, 80))
          }
          if (shuttingDown || !isCoreRunning()) throw new Error('代理内核已退出')
        })
        const bypass = getPreferences().personal.proxyBypass
        await enableSessionProxy(prefs.mixedPort, bypass)
        lastBypass = bypass.join(',')
      } else {
        await disableSessionProxy()
        await stopCore()
      }
      updateProxyPreferences(updatePreferences, { enabled: wanted })
      return { success: true }
    } catch (error) {
      if (wanted) {
        await disableSessionProxy().catch(() => {})
        await stopCore().catch(() => {})
        if (!shuttingDown && getPreferences().proxy.enabled)
          updateProxyPreferences(updatePreferences, { enabled: false })
      }
      return { success: false, error: String(error) }
    } finally {
      statusChanged()
    }
  })
}

export function registerProxyHandlers(
  getPreferences: GetPreferences,
  updatePreferences: UpdatePreferences,
  notify: () => void = () => {}
): void {
  statusChanged = notify
  clearRuntimeConfigs()
  setUnexpectedExitHandler(() => {
    void serializeChange(async () => {
      if (shuttingDown || isCoreRunning()) return
      await disableSessionProxy()
      if (getPreferences().proxy.enabled)
        updateProxyPreferences(updatePreferences, { enabled: false })
    })
      .finally(statusChanged)
      .catch(() => console.warn('[Proxy] 无法恢复直连'))
  })
  registerUIHandler('proxy:toggle', (enable: boolean) =>
    toggleProxy(getPreferences, updatePreferences, enable)
  )

  registerUIHandler('proxy:diagnose', async (host: string) => {
    const running = isCoreRunning()
    const result = {
      online: net.isOnline(),
      configured: fs.existsSync(getConfigPath()),
      running,
      ready: running && (await isCoreReady()),
      policy: undefined as string | undefined,
      route: 'unknown' as 'unknown' | 'direct' | 'proxy'
    }
    if (
      typeof host === 'string' &&
      /^[.a-z0-9-]{1,253}$/i.test(host) &&
      URL.canParse('https://' + host)
    ) {
      const actual = await session.defaultSession.resolveProxy('https://' + host + '/')
      result.route = actual === 'DIRECT' ? 'direct' : 'proxy'
      if (result.route === 'proxy' && result.ready)
        result.policy = getRule(
          'route',
          new URL('https://' + host).hostname.replace(/\.$/, '')
        )?.value
    }
    return result
  })

  registerUIHandler('proxy:status', async () => {
    try {
      const prefs = getPreferences().proxy
      const groups = isCoreRunning() ? await collectProxyGroups() : []
      const currentNode =
        groups.find((group) => group.name.includes('节点选择') || group.name.includes('select'))
          ?.now ||
        groups[0]?.now ||
        ''

      const status: ProxyStatus = {
        running: isCoreRunning(),
        enabled: prefs.enabled && isCoreRunning(),
        currentNode,
        groups
      }

      return status
    } catch {
      return { running: false, enabled: false, currentNode: '', groups: [] }
    }
  })

  registerUIHandler('proxy:updateSubscription', (url: string) =>
    serializeChange(async () => {
      try {
        const prefs = getPreferences().proxy
        url = url || prefs.subscriptionUrl
        if (!prefs.secret) {
          if (getSettings().credentials.locked) throw new Error('无法读取系统凭据，请解锁后重试')
          prefs.secret = randomUUID()
        }
        if (prefs.apiPort === prefs.mixedPort) throw new Error('代理端口和控制端口必须不同')
        const nodeCount = await updateSubscription(
          url,
          {
            mixedPort: prefs.mixedPort,
            apiPort: prefs.apiPort,
            secret: prefs.secret
          },
          async () => {
            await updateSettings({
              proxy: { secret: prefs.secret, subscriptionUrl: url, lastUpdated: Date.now() }
            })
          }
        )
        statusChanged()

        return { success: true, nodeCount }
      } catch (error) {
        return { success: false, error: String(error) }
      }
    })
  )

  registerUIHandler('proxy:getGroups', async () => {
    try {
      return await collectProxyGroups()
    } catch {
      return []
    }
  })

  registerUIHandler('proxy:getNodes', async (group: string) => {
    try {
      const proxies = await getProxies()
      const groupInfo = proxies[group] as { all?: string[] } | undefined
      if (!groupInfo?.all) return []

      return groupInfo.all.map((name) => {
        const nodeInfo = proxies[name] as
          | {
              type?: string
              alive?: boolean
              history?: { delay: number }[]
            }
          | undefined
        const lastDelay = nodeInfo?.history?.[nodeInfo.history.length - 1]?.delay ?? null
        return {
          name,
          type: nodeInfo?.type || '',
          alive: nodeInfo?.alive !== false,
          delay: lastDelay
        }
      })
    } catch {
      return []
    }
  })

  registerUIHandler('proxy:switch', async (group: string, node: string) => {
    try {
      const success = await switchProxy(group, node)
      return { success }
    } catch {
      return { success: false }
    }
  })

  registerUIHandler('proxy:testAllDelay', async (group: string) => {
    try {
      return await testGroupDelay(group)
    } catch {
      return {}
    }
  })

  registerUIHandler('proxy:testNodeDelay', async (node: string) => {
    try {
      const delay = await testNodeDelay(node)
      return { delay }
    } catch {
      return { delay: -1 }
    }
  })

  registerUIHandler('proxy:getLogs', () => {
    try {
      return getCoreOutput().map((line) => {
        // Raw core diagnostics can contain destinations, userinfo or query strings.
        if (line.startsWith('[INFO] 内核')) return line
        if (/timeout|timed out/i.test(line)) return '[连接] 连接超时'
        if (/refused/i.test(line)) return '[连接] 目标拒绝连接'
        if (/dns/i.test(line)) return '[解析] 域名解析提示'
        if (/error|fail|fatal/i.test(line)) return '[异常] 内核报告错误'
        return '[运行] 内核状态更新'
      })
    } catch {
      return []
    }
  })

  registerUIHandler('proxy:getSubscriptionInfo', () => {
    try {
      return getLastSubscriptionInfo()
    } catch {
      return { lastUpdated: null, nodeCount: 0, filePath: getConfigPath() }
    }
  })

  app.on('will-quit', () => {
    shuttingDown = true
    void stopCore().catch((error) => console.warn('[Proxy] 内核退出失败', diagnosticCode(error)))
  })
}

export async function proxyAutoStart(
  getPreferences: GetPreferences,
  updatePreferences: UpdatePreferences
): Promise<void> {
  if (!getPreferences().proxy.autoStart) {
    if (getPreferences().proxy.enabled && !isCoreRunning()) {
      updateProxyPreferences(updatePreferences, { enabled: false })
      statusChanged()
    }
    return
  }
  const result = await toggleProxy(getPreferences, updatePreferences, true)
  if (!result.success) console.warn('[Proxy]', diagnosticCode(result.error))
}
