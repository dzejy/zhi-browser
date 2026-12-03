import { ipcMain, session, Session } from 'electron'

let incognitoSession: Session | null = null
let incognitoTabCount = 0
let sessionNumber = 0
let currentProxyRules: string | null = null

export function getIncognitoSession(): Session {
  if (!incognitoSession) {
    incognitoSession = session.fromPartition(`incognito-${++sessionNumber}`, { cache: false })
    if (currentProxyRules) {
      incognitoSession.setProxy({ proxyRules: currentProxyRules }).catch(() => {})
    }
  }
  return incognitoSession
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
    target.clearStorageData(), target.clearCache(), target.clearAuthCache()
  ])
  if (results.some(result => result.status === 'rejected')) throw new Error('无痕数据清理失败')
}

export function setIncognitoProxy(proxyRules: string | null): void {
  currentProxyRules = proxyRules
  if (!incognitoSession) return
  const options = proxyRules ? { proxyRules } : { mode: 'direct' as const }
  incognitoSession.setProxy(options).catch(() => {})
}

export function registerIncognitoHandlers(callbacks: {
  createTab: (url: string, options: { session: Session; incognito: boolean }) => void
  getActiveTabWebContents: () => Electron.WebContents | null
}): void {
  ipcMain.handle('incognito:newTab', (_event, url?: string) => {
    try {
      const ses = getIncognitoSession()
      callbacks.createTab(url || 'about:blank', { session: ses, incognito: true })
      return { success: true }
    } catch {
      return { success: false }
    }
  })

  ipcMain.handle('incognito:isActive', () => {
    try {
      const active = callbacks.getActiveTabWebContents()
      return !!active && !active.isDestroyed() && active.session === incognitoSession
    } catch {
      return false
    }
  })

  ipcMain.handle('incognito:clearData', async () => {
    try {
      if (incognitoSession) await clearSessionData(incognitoSession)
      return { success: true }
    } catch {
      return { success: false }
    }
  })
}
