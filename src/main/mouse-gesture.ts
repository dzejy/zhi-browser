import { ipcMain } from './ipc-transport'
import { type WebContents } from 'electron'
import { browserTabMainFrame, isTrustedUIEvent } from './trusted-renderer'
import {
  defaultPersonalization,
  menuActions,
  type ActionId,
  type Personalization
} from '../shared/personalization'

export function gestureConfig({ gestures, superDrag }: Personalization): {
  patterns: { pattern: string; action: ActionId; label: string }[]
  superDrag: boolean
} {
  const patterns = Object.entries(gestures)
    .filter(([, action]) => action !== 'none')
    .map(([pattern, action]) => ({ pattern, action, label: menuActions[action] }))
  return { patterns, superDrag }
}

export function registerMouseGestureHandlers(
  executeAction: (action: ActionId) => void,
  getVisiblePage: () => WebContents | null,
  settings: () => Personalization = () => defaultPersonalization,
  open: (value: string, search: boolean) => void = () => {}
): void {
  ipcMain.handle('gesture:execute', (event, pattern: string, sourceId?: number) => {
    const page = getVisiblePage()
    if (
      !page ||
      page.isDestroyed() ||
      !event.senderFrame ||
      event.senderFrame !== event.sender.mainFrame
    )
      return false
    if (event.sender !== page && !isTrustedUIEvent(event)) return false
    if (sourceId && sourceId !== page.id) return false
    const { gestures } = settings()
    if (typeof pattern !== 'string' || !Object.hasOwn(gestures, pattern)) return false
    const action = gestures[pattern]
    if (!Object.hasOwn(menuActions, action) || action === 'none') return false
    executeAction(action)
    return true
  })
  ipcMain.handle('gesture:getConfig', (event) => {
    if (!browserTabMainFrame(event) && !isTrustedUIEvent(event)) return null
    return gestureConfig(settings())
  })
  ipcMain.handle('gesture:drop', (event, kind: unknown, value: unknown) => {
    if (!browserTabMainFrame(event) || event.sender !== getVisiblePage() || !settings().superDrag)
      return false
    if (typeof value !== 'string' || !value.trim() || value.length > 8192) return false
    if (kind === 'text') open(value.trim().slice(0, 2048), true)
    else {
      if (!URL.canParse(value)) return false
      const url = new URL(value)
      if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) return false
      if (kind === 'image') event.sender.downloadURL(url.href)
      else if (kind === 'link') open(url.href, false)
      else return false
    }
    return true
  })
}
