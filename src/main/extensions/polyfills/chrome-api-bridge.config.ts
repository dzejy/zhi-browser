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
