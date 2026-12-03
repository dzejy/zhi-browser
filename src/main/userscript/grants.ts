// Both the injected API and the main-process dispatcher use these canonical method names.
export const gmNames: Record<string, [string, string]> = {
  getValue: ['GM_getValue', 'getValue'],
  setValue: ['GM_setValue', 'setValue'],
  deleteValue: ['GM_deleteValue', 'deleteValue'],
  listValues: ['GM_listValues', 'listValues'],
  xmlhttpRequest: ['GM_xmlhttpRequest', 'xmlHttpRequest'],
  download: ['GM_download', 'download'],
  cookie: ['GM_cookie', 'cookie'],
  notification: ['GM_notification', 'notification'],
  setClipboard: ['GM_setClipboard', 'setClipboard'],
  openInTab: ['GM_openInTab', 'openInTab'],
  registerMenuCommand: ['GM_registerMenuCommand', 'registerMenuCommand'],
  addStyle: ['GM_addStyle', 'addStyle'],
  addElement: ['GM_addElement', 'addElement'],
  getResourceText: ['GM_getResourceText', 'getResourceText'],
  getResourceURL: ['GM_getResourceURL', 'getResourceUrl'],
  log: ['GM_log', 'log']
}

export function hasGrant(grants: string[], method: string): boolean {
  const key = method === 'abortRequest' ? 'xmlhttpRequest' : method
  if (grants.includes('none') || !Object.hasOwn(gmNames, key)) return false
  const [legacy, modern] = gmNames[key]
  return grants.includes(legacy) || grants.includes('GM.' + modern)
}

export function httpUrl(value: unknown, base?: string): URL {
  if (typeof value !== 'string' || !value) throw new Error('缺少有效网址')
  const url = new URL(value, base)
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) {
    throw new Error('仅支持 HTTP 或 HTTPS 网址')
  }
  return url
}

export function cookieScope(pageUrl: string, details: Record<string, unknown>): string {
  const current = httpUrl(pageUrl)
  const target = details.url === undefined ? current : httpUrl(details.url, current.href)
  if (current.origin !== target.origin) throw new Error('Cookie 仅限当前页面来源')
  if (details.domain !== undefined && details.domain !== current.hostname) {
    throw new Error('Cookie 域名必须与当前页面一致')
  }
  return target.href
}
