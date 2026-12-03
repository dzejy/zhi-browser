export const CHROME_BRIDGE_METHODS = new Set([
  'bookmarks.getTree',
  'bookmarks.search',
  'bookmarks.create',
  'bookmarks.remove',
  'bookmarks.update',
  'history.search',
  'history.deleteUrl',
  'history.deleteAll',
  'tabs.query',
  'tabs.create',
  'tabs.remove',
  'i18n.getMessage',
  'theme.getCurrent',
  'declarativeNetRequest.getDynamicRules',
  'declarativeNetRequest.updateDynamicRules'
])

// The extension id in a postMessage is untrusted. Use Electron's sending frame.
export function validateChromeBridgeSender(extensionId: string, frameUrl: string): void {
  let source: URL
  try {
    source = new URL(frameUrl)
  } catch {
    throw new Error('无法验证扩展调用来源')
  }
  if (
    !/^[a-p]{32}$/.test(extensionId) ||
    source.protocol !== 'chrome-extension:' ||
    source.hostname !== extensionId
  ) {
    throw new Error('只有扩展自身页面可以调用扩展桥接接口')
  }
}

export function validateChromeBridgePermission(method: string, permissions: string[]): void {
  const required = method.startsWith('bookmarks.') ? ['bookmarks']
    : method.startsWith('history.') ? ['history']
      : method.startsWith('declarativeNetRequest.') ? ['declarativeNetRequest', 'declarativeNetRequestWithHostAccess']
        : method === 'tabs.query' ? ['tabs'] : []
  if (required.length && !required.some((permission) => permissions.includes(permission))) {
    throw new Error(`扩展未获准使用 ${method} 所需权限`)
  }
}
