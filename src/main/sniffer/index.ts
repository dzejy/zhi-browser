import { registerUIHandler } from '../trusted-renderer'
import { session } from 'electron'
import { resourceSniffer } from './resourceSniffer'

export function registerSnifferHandlers(
  getActiveTabId: () => number | null,
  notifyRenderer: (channel: string, payload: unknown) => void
): void {
  resourceSniffer.setup(session.defaultSession)

  resourceSniffer.onResourceFound((tabId, count) => {
    notifyRenderer('sniffer:resource-found', { tabId, count })
  })

  registerUIHandler('sniffer:getResources', async () => {
    try {
      const tabId = getActiveTabId()
      if (!tabId) return []
      return resourceSniffer.getResourcesForTab(tabId)
    } catch {
      return []
    }
  })

  registerUIHandler('sniffer:getResourcesForTab', async (tabId: number) => {
    try {
      return resourceSniffer.getResourcesForTab(tabId)
    } catch {
      return []
    }
  })

  registerUIHandler('sniffer:clearTab', async (tabId: number) => {
    resourceSniffer.clearResourcesForTab(tabId)
    return true
  })
}

export { resourceSniffer }
