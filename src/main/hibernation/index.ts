import { registerScopedHandler } from '../trusted-renderer'
import {
  initHibernationManager,
  recordTabActive,
  hibernateTab,
  wakeTab,
  hibernateOthers,
  isTabHibernated,
  getHibernatedTabIds,
  getHibernationPrefs,
  setHibernationPrefs,
  notifyTabClosed
} from './manager'

export function initHibernation(adapter: Parameters<typeof initHibernationManager>[0]): void {
  initHibernationManager(adapter)
}

export function registerHibernationHandlers(): void {
  registerScopedHandler('hibernation:hibernate-tab', async (_e, tabId: string) => ({
    success: await hibernateTab(tabId)
  }))
  registerScopedHandler('hibernation:wake-tab', (_e, tabId: string) => ({
    success: wakeTab(tabId)
  }))
  registerScopedHandler('hibernation:hibernate-others', async () => {
    const count = await hibernateOthers()
    return { success: true, count }
  })
  registerScopedHandler('hibernation:get-list', () => getHibernatedTabIds())
  registerScopedHandler('hibernation:is-hibernated', (_e, tabId: string) => isTabHibernated(tabId))
  registerScopedHandler('hibernation:get-prefs', () => getHibernationPrefs())
  registerScopedHandler(
    'hibernation:set-prefs',
    (_e, prefs: { enabled?: boolean; timeoutMinutes?: number; whitelist?: string[] }) => {
      setHibernationPrefs(prefs)
      return { success: true }
    }
  )
}

export { recordTabActive, hibernateOthers, notifyTabClosed }
export { disposeHibernation } from './manager'
