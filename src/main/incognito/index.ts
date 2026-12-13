import { session, Session } from 'electron'
import { registerUIHandler } from '../trusted-renderer'

let incognitoSession: Session | null = null
let incognitoTabCount = 0
let sessionNumber = 0
let currentProxyRules: string | null = null
let bypassRules = ''
let sessionReady: Promise<void> = Promise.resolve()

export async function getIncognitoSession(): Promise<Session> {
  if (!incognitoSession) {
    incognitoSession = session.fromPartition(`incognito-${++sessionNumber}`, { cache: false })
    sessionReady = currentProxyRules
      ? incognitoSession.setProxy({ proxyRules: currentProxyRules, proxyBypassRules: bypassRules })
      : Promise.resolve()
  }
  const target = incognitoSession
  await sessionReady
  if (target !== incognitoSession) throw new Error('无痕会话已结束')
  return target
}

export function noteIncognitoTabCreated(): void {
  incognitoTabCount += 1
}

export function noteIncognitoTabClosed(): void {
  incognitoTabCount = Math.max(0, incognitoTabCount - 1)
  if (incognitoTabCount === 0 && incognitoSession) {
    const closedSession = incognitoSession
    incognitoSession = null
    // Detach first: a new private tab can open before Chromium finishes clearing the old one.
    void clearSessionData(closedSession).catch(() => console.warn('[incognito] 旧会话清理失败'))
  }
}

async function clearSessionData(target: Session): Promise<void> {
  const results = await Promise.allSettled([
    target.clearStorageData(),
    target.clearCache(),
    target.clearAuthCache()
  ])
  if (results.some((result) => result.status === 'rejected')) throw new Error('无痕数据清理失败')
}

export async function setIncognitoProxy(
  proxyRules: string | null,
  proxyBypassRules = ''
): Promise<void> {
  bypassRules = proxyBypassRules
  currentProxyRules = proxyRules
  if (!incognitoSession) return
  const options = proxyRules ? { proxyRules, proxyBypassRules } : { mode: 'direct' as const }
  sessionReady = incognitoSession.setProxy(options)
  await sessionReady
}

export function registerIncognitoHandlers(callbacks: {
  createTab: (url: string, options: { session: Session; incognito: boolean }) => void
  getActiveTabWebContents: () => Electron.WebContents | null
}): void {
  registerUIHandler('incognito:newTab', async (url?: string) => {
    try {
      if (
        url &&
        (typeof url !== 'string' || !/^(?:https?:\/\/|zhi:\/\/newtab|about:blank)/i.test(url))
      )
        return { success: false }
      const ses = await getIncognitoSession()
      callbacks.createTab(url || 'about:blank', { session: ses, incognito: true })
      return { success: true }
    } catch {
      return { success: false }
    }
  })

  registerUIHandler('incognito:isActive', () => {
    try {
      const active = callbacks.getActiveTabWebContents()
      return !!active && !active.isDestroyed() && active.session === incognitoSession
    } catch {
      return false
    }
  })

  registerUIHandler('incognito:clearData', async () => {
    try {
      if (incognitoSession) await clearSessionData(incognitoSession)
      return { success: true }
    } catch {
      return { success: false }
    }
  })
}
