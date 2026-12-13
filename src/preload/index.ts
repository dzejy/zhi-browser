import { diagnosticCode } from '../shared/diagnostics'
import type { PreloadAPI } from '../shared/preload-api'
import type {
  RequestKey,
  RequestArgs,
  RequestResult,
  HistoryOptions,
  BookmarkPatch
} from '../shared/ipc'
import { bridgeFor, ROLE_ARGUMENT } from '../shared/tool-capabilities'
import { applyChanges, type BrowserDelta } from '../shared/browser-delta'
import type { BrowserState } from '../shared/types'
/* eslint-disable @typescript-eslint/explicit-function-return-type */
import { contextBridge, ipcRenderer as electronIPC, webFrame } from 'electron'
import type { BrowserLayout, SidePanelType } from '../shared/types'
import type { AIStart } from '../shared/aiTypes'
import { storePageExtensionId } from '../shared/web-store-page'

import { matchesRendererEntry, RENDERER_ENTRY_ARGUMENT } from '../shared/renderer-entry'
import type {
  InvokeResult,
  InvokeChannel,
  SendChannel,
  ChannelArguments
} from '../shared/ipc-validation'

// Restrict outgoing wire names and parameter kinds at compile time. The main
// process checks the same contracts at runtime even for non-shell senders.
const ipcRenderer = {
  invoke<C extends InvokeChannel>(
    channel: C,
    ...args: ChannelArguments<C>
  ): Promise<InvokeResult<C>> {
    return electronIPC.invoke(channel, ...args)
  },
  send<C extends SendChannel>(channel: C, ...args: ChannelArguments<C>): void {
    electronIPC.send(channel, ...args)
  },
  sendSync<C extends SendChannel>(channel: C, ...args: ChannelArguments<C>): unknown {
    return electronIPC.sendSync(channel, ...args)
  },
  on: electronIPC.on.bind(electronIPC),
  once: electronIPC.once.bind(electronIPC),
  removeListener: electronIPC.removeListener.bind(electronIPC)
}

const rendererEntry = process.argv
  .find((arg) => arg.startsWith(RENDERER_ENTRY_ARGUMENT))
  ?.slice(RENDERER_ENTRY_ARGUMENT.length)
const isRendererApp =
  process.isMainFrame && !!rendererEntry && matchesRendererEntry(location.href, rendererEntry)
let requestedInitialPanelType = false

interface UserScriptSummary {
  id: string
  meta: {
    name: string
    version: string
    description: string
    author: string
    match: string[]
    [key: string]: unknown
  }
  enabled: boolean
  installTime: number
  updateTime: number
}

interface UserScriptInstallResult {
  id?: string
  meta?: Record<string, unknown>
  enabled?: boolean
  success?: boolean
  error?: string
}

function request<K extends RequestKey>(
  channel: K,
  ...args: RequestArgs<K>
): Promise<RequestResult<K>> {
  return electronIPC.invoke(channel, ...args)
}
function subscribe<T>(channel: string, callback: (value: T) => void): () => void {
  const handler = (_event: Electron.IpcRendererEvent, value: T): void => callback(value)
  ipcRenderer.on(channel, handler)
  return () => {
    ipcRenderer.removeListener(channel, handler)
  }
}
const api = {
  readMetrics: () => request('metrics:read'),
  clearMetrics: () => request('metrics:clear'),
  countInterfaceClick: () => request('metrics:click'),
  // ===== Tab commands =====
  createTab: (url?: string, foreground?: boolean) =>
    ipcRenderer.send('tab:create', { url, foreground }),
  closeTab: (tabId: string) => ipcRenderer.send('tab:close', { tabId }),
  switchTab: (tabId: string) => ipcRenderer.send('tab:switch', { tabId }),
  loadUrl: (tabId: string, url: string) => ipcRenderer.send('tab:load-url', { tabId, url }),
  goBack: (tabId: string) => ipcRenderer.send('tab:back', { tabId }),
  goForward: (tabId: string) => ipcRenderer.send('tab:forward', { tabId }),
  reload: (tabId: string) => ipcRenderer.send('tab:reload', { tabId }),
  stop: (tabId: string) => ipcRenderer.send('tab:stop', { tabId }),
  retryLoad: (tabId: string) => ipcRenderer.send('tab:retry', { tabId }),
  zoomIn: (tabId: string) => ipcRenderer.send('tab:zoom', { tabId, action: 'in' }),
  zoomOut: (tabId: string) => ipcRenderer.send('tab:zoom', { tabId, action: 'out' }),
  zoomReset: (tabId: string) => ipcRenderer.send('tab:zoom', { tabId, action: 'reset' }),
  togglePin: (tabId: string) => ipcRenderer.send('tab:toggle-pin', { tabId }),
  restoreClosed: (id?: string) => ipcRenderer.send('tab:restore-closed', id),
  moveTab: (tabId: string, toIndex: number) => ipcRenderer.send('tab:move', { tabId, toIndex }),
  openUrl: (url: string, newTab?: boolean) => ipcRenderer.send('tab:open-url', { url, newTab }),
  setAllMenuSectionTitle: (label: string) =>
    ipcRenderer.send('tab:set-all-menu-section-title', { label }),
  tabContextMenu: (tabId: string) => ipcRenderer.invoke('tab:context-menu', tabId),
  duplicateTab: (tabId: string) => ipcRenderer.invoke('tab:duplicate', tabId),
  closeOtherTabs: (tabId: string) => ipcRenderer.invoke('tab:close-others', tabId),
  closeTabsToRight: (tabId: string) => ipcRenderer.invoke('tab:close-right', tabId),
  toggleMuteTab: (tabId: string) => ipcRenderer.invoke('tab:toggle-mute', tabId),
  toggleDevTools: (tabId?: string) => ipcRenderer.invoke('tab:toggle-devtools', tabId),

  // ===== Layout =====
  setUiHeight: (height: number) => ipcRenderer.send('ui:set-height', height),
  setLayout: (layout: BrowserLayout) => ipcRenderer.send('ui:set-layout', layout),
  showPanel: (type: SidePanelType) => ipcRenderer.send('panel:show', { type }),
  hidePanel: () => ipcRenderer.send('panel:hide'),
  popupMenu: () => ipcRenderer.invoke('menu:popup'),
  toggleFullscreen: () => ipcRenderer.invoke('window:toggle-fullscreen'),
  isFullscreen: () => ipcRenderer.invoke('window:is-fullscreen'),
  overlayShow: () => ipcRenderer.send('ui-overlay-show'),
  overlayHide: () => ipcRenderer.send('ui-overlay-hide'),
  onFullscreenChanged: (callback: (fullscreen: boolean) => void): (() => void) => {
    const handler = (_event: unknown, fullscreen: boolean) => callback(fullscreen)
    ipcRenderer.on('window:fullscreen-changed', handler)
    return () => ipcRenderer.removeListener('window:fullscreen-changed', handler)
  },

  // ===== Find =====
  findStart: (tabId: string, text: string, options?: { forward?: boolean; matchCase?: boolean }) =>
    ipcRenderer.send('find:start', { tabId, text, options }),
  findNext: (tabId: string, forward: boolean) => ipcRenderer.send('find:next', { tabId, forward }),
  findStop: (tabId: string, action: 'clearSelection' | 'keepSelection') =>
    ipcRenderer.send('find:stop', { tabId, action }),

  // ===== Bookmarks =====
  addBookmark: (url: string, title: string, favicon: string) =>
    ipcRenderer.invoke('bookmark:add-current', { url, title, favicon }),
  removeBookmark: (url: string) => ipcRenderer.invoke('bookmark:remove', { url }),
  getBookmarks: () => ipcRenderer.invoke('bookmark:list'),
  // Compatibility adapter. The main-process mutation always returns SaveResult.
  updateBookmark: async (id: string, title: string, url: string) => {
    await request('bookmarks:update', id, { title, url })
    return ipcRenderer.invoke('bookmark:list')
  },
  clearBookmarks: () => ipcRenderer.invoke('bookmarks:clear'),
  toggleBookmarkBar: () => ipcRenderer.invoke('bookmarkBar:toggle'),
  getBookmarkBarVisible: () => ipcRenderer.invoke('bookmarkBar:get-visible'),

  // ===== History =====
  getHistory: (limit?: number, query?: string) =>
    ipcRenderer.invoke('history:list', { limit, query }),
  clearHistory: () => ipcRenderer.invoke('history:clear'),
  removeHistoryEntry: (id: string) => ipcRenderer.invoke('history:remove', id),
  historyGetAll: (options?: HistoryOptions) => request('history:getAll', options),
  historyDelete: (ids: string[]) => ipcRenderer.invoke('history:delete', ids),
  historyClear: () => ipcRenderer.invoke('history:clear'),
  historySearch: (keyword: string) => ipcRenderer.invoke('history:search', keyword),
  historyGetForAI: (query: string) => ipcRenderer.invoke('history:getForAI', query),

  // ===== Bookmark manager =====
  bookmarksGetAll: (options?: { folder?: string; search?: string }) =>
    ipcRenderer.invoke('bookmarks:getAll', options),
  bookmarksAdd: (entry: { url: string; title: string; folder?: string; favicon?: string }) =>
    ipcRenderer.invoke('bookmarks:add', entry),
  bookmarksDelete: (ids: string[]) => ipcRenderer.invoke('bookmarks:delete', ids),
  bookmarksUpdate: (id: string, updates: BookmarkPatch) => request('bookmarks:update', id, updates),
  bookmarksGetFolders: () => ipcRenderer.invoke('bookmarks:getFolders'),
  bookmarksSearch: (keyword: string) => ipcRenderer.invoke('bookmarks:search', keyword),
  bookmarksGetForAI: (query: string) => ipcRenderer.invoke('bookmarks:getForAI', query),

  // ===== Downloads =====
  getDownloads: () => ipcRenderer.invoke('downloads:list'),
  controlDownload: (id: string, action: 'pause' | 'resume' | 'cancel') =>
    ipcRenderer.invoke('downloads:control', id, action),
  openDownloadFile: (downloadId: string) => ipcRenderer.invoke('downloads:open-file', downloadId),
  showInFolder: (downloadId: string) => ipcRenderer.invoke('downloads:show-in-folder', downloadId),
  showDownloadInFolder: (downloadId: string) =>
    ipcRenderer.invoke('downloads:show-in-folder', downloadId),
  removeDownload: (downloadId: string) => ipcRenderer.invoke('downloads:remove', downloadId),
  clearDownloads: (ids?: string[]) => ipcRenderer.invoke('downloads:clear', ids),

  // ===== Settings =====
  rulesList: () => ipcRenderer.invoke('rules:list'),
  rulesSave: (book: import('../shared/rules').RuleBook) => ipcRenderer.invoke('rules:save', book),
  rulesImport: () => ipcRenderer.invoke('rules:import'),
  rulesExport: () => ipcRenderer.invoke('rules:export'),
  rulesClearLog: () => ipcRenderer.invoke('rules:clear-log'),
  getSettings: () => ipcRenderer.invoke('settings:get'),
  updateSettings: (settings: Record<string, unknown>) =>
    ipcRenderer.invoke('settings:update', settings),
  resetSettings: () => ipcRenderer.invoke('settings:reset'),
  resetPreferenceGroup: (group: string) => ipcRenderer.invoke('settings:reset-group', group),
  exportSettings: () => ipcRenderer.invoke('settings:export'),
  importSettings: () => ipcRenderer.invoke('settings:import'),
  selectDownloadPath: () => ipcRenderer.invoke('settings:select-download-path'),
  openUserDataFolder: () => ipcRenderer.invoke('settings:open-user-data'),
  setDefaultBrowser: (): Promise<void> => ipcRenderer.invoke('default-browser:set'),
  isDefaultBrowser: (): Promise<boolean> => ipcRenderer.invoke('default-browser:is-default'),
  toggleDarkMode: (): Promise<boolean> => ipcRenderer.invoke('darkMode:toggle'),
  getDarkMode: (): Promise<boolean> => ipcRenderer.invoke('darkMode:get'),

  // ===== AdBlock Zhi =====
  getAdBlockState: () => ipcRenderer.invoke('adblock:get-state'),
  toggleAdBlock: () => ipcRenderer.invoke('adblock:toggle'),
  setAdBlockEnabled: (enabled: boolean) => ipcRenderer.invoke('adblock:set-enabled', enabled),
  addAdBlockWhitelist: (hostname: string) => ipcRenderer.invoke('adblock:add-whitelist', hostname),
  removeAdBlockWhitelist: (hostname: string) =>
    ipcRenderer.invoke('adblock:remove-whitelist', hostname),
  clearAdBlockCount: () => ipcRenderer.invoke('adblock:clear-count'),
  getAdBlockBlockHistory: () => ipcRenderer.invoke('adblock:get-block-history'),
  clearAdBlockBlockHistory: () => ipcRenderer.invoke('adblock:clear-block-history'),
  getCurrentSiteForAdBlock: () => ipcRenderer.invoke('adblock:get-current-site'),
  toggleCurrentSiteAdBlockWhitelist: () =>
    ipcRenderer.invoke('adblock:toggle-current-site-whitelist'),

  // ===== AI =====
  getAIStatus: () => ipcRenderer.invoke('ai:get-status'),
  testAIConnection: () => ipcRenderer.invoke('ai:test-connection'),
  extractCurrentPage: () => ipcRenderer.invoke('ai:extract-current-page'),
  extractSelection: () => ipcRenderer.invoke('ai:extract-selection'),
  summarizeCurrentPage: () => ipcRenderer.invoke('ai:summarize-page'),
  verifyCurrentPage: () => ipcRenderer.invoke('ai:verify-page'),
  searchCurrentPage: () => ipcRenderer.invoke('ai:search-page'),
  debateCurrentPage: () => ipcRenderer.invoke('ai:debate-page'),
  youAskCurrentPage: () => ipcRenderer.invoke('ai:you-ask-page'),
  explainCurrentPage: () => ipcRenderer.invoke('ai:explain-page'),
  askCurrentPage: (question: string) => ipcRenderer.invoke('ai:ask-page', question),
  chatWithAI: (message: string, history?: Array<{ role: 'user' | 'assistant'; content: string }>) =>
    ipcRenderer.invoke('ai:chat', message, history),
  aiProfiles: () => ipcRenderer.invoke('ai:profiles'),
  aiSaveProfile: (name: string) => ipcRenderer.invoke('ai:save-profile', name),
  aiUseProfile: (id: string) => ipcRenderer.invoke('ai:use-profile', id),
  aiDeleteProfile: (id: string) => ipcRenderer.invoke('ai:delete-profile', id),
  aiResearch: (input: import('../shared/aiTypes').ResearchInput) =>
    ipcRenderer.invoke('ai:research', input),
  aiPreviewImage: (ref: import('../shared/aiTypes').PageReference) =>
    ipcRenderer.invoke('ai:preview-image', ref),
  aiDiscardImage: (id: string) => ipcRenderer.invoke('ai:discard-image', id),
  aiNoteList: () => ipcRenderer.invoke('ai:note-list'),
  aiPrepareCompare: (ids: string[]) => ipcRenderer.invoke('ai:prepare-compare', ids),
  onAIPartial: (callback: (text: string) => void) => {
    const handler = (_event: unknown, text: string): void => callback(text)
    ipcRenderer.on('ai:partial', handler)
    return () => {
      ipcRenderer.removeListener('ai:partial', handler)
    }
  },
  cancelAIRequest: () => ipcRenderer.invoke('ai:cancel'),
  aiSearchLibrary: (query: string) => ipcRenderer.invoke('ai:search-library', query),
  translateSelection: () => ipcRenderer.invoke('ai:translate-selection'),
  explainSelection: () => ipcRenderer.invoke('ai:explain-selection'),
  summarizeSelection: () => ipcRenderer.invoke('ai:summarize-selection'),
  translatePage: (enable: boolean): Promise<void> => ipcRenderer.invoke('translate:page', enable),

  // ===== Proxy =====
  proxyDiagnose: (host: string) => ipcRenderer.invoke('proxy:diagnose', host),
  proxyUpdateSubscription: (url: string) => ipcRenderer.invoke('proxy:updateSubscription', url),
  proxyGetGroups: () => ipcRenderer.invoke('proxy:getGroups'),
  proxyGetNodes: (group: string) => ipcRenderer.invoke('proxy:getNodes', group),
  proxySwitch: (group: string, node: string) => ipcRenderer.invoke('proxy:switch', group, node),
  proxyTestAllDelay: (group: string) => ipcRenderer.invoke('proxy:testAllDelay', group),
  proxyTestNodeDelay: (node: string) => ipcRenderer.invoke('proxy:testNodeDelay', node),
  proxyGetLogs: () => ipcRenderer.invoke('proxy:getLogs'),
  proxyGetSubscriptionInfo: () => ipcRenderer.invoke('proxy:getSubscriptionInfo'),

  // ===== Passwords =====
  passwordsGetAll: () => ipcRenderer.invoke('passwords:getAll'),
  passwordsGetPassword: (id: string) => ipcRenderer.invoke('passwords:getPassword', id),
  passwordsAdd: (data: { url: string; username: string; password: string; title: string }) =>
    ipcRenderer.invoke('passwords:add', data),
  passwordsUpdate: (id: string, data: Record<string, unknown>) =>
    ipcRenderer.invoke('passwords:update', id, data),
  passwordsDelete: (id: string) => ipcRenderer.invoke('passwords:delete', id),
  passwordsSearch: (keyword: string) => ipcRenderer.invoke('passwords:search', keyword),

  // ===== Incognito =====
  incognitoNewTab: (url?: string) => ipcRenderer.invoke('incognito:newTab', url),
  incognitoIsActive: () => ipcRenderer.invoke('incognito:isActive'),
  incognitoClearData: () => ipcRenderer.invoke('incognito:clearData'),

  // ===== User scripts =====
  userscriptGetAll: (): Promise<UserScriptSummary[]> => ipcRenderer.invoke('userscript:get-all'),
  userscriptGetCode: (id: string): Promise<string> => ipcRenderer.invoke('userscript:get-code', id),
  userscriptInstall: (code: string): Promise<UserScriptInstallResult> =>
    ipcRenderer.invoke('userscript:install', code),
  userscriptInstallFromUrl: (url: string): Promise<UserScriptInstallResult> =>
    ipcRenderer.invoke('userscript:install-from-url', url),
  userscriptRemove: (id: string): Promise<boolean> => ipcRenderer.invoke('userscript:remove', id),
  userscriptToggle: (id: string, enabled: boolean): Promise<boolean> =>
    ipcRenderer.invoke('userscript:toggle', id, enabled),
  userscriptUpdate: (
    id: string
  ): Promise<{ success: boolean; newVersion?: string; error?: string }> =>
    ipcRenderer.invoke('userscript:update', id),

  // ===== Extensions =====
  extensionsGetAll: () => ipcRenderer.invoke('ext:getAll'),
  extensionsInstallLocal: () => ipcRenderer.invoke('ext:installLocal'),
  extensionsInstallCrxFile: () => ipcRenderer.invoke('ext:installCrxFile'),
  extensionsInstallWebStore: (urlOrId: string) =>
    ipcRenderer.invoke('ext:installWebStore', urlOrId),
  extensionsInstallCrxUrl: (url: string) => ipcRenderer.invoke('ext:installCrxUrl', url),
  extensionsGetPermissionsDetail: (id: string) =>
    ipcRenderer.invoke('ext:getPermissionsDetail', id),
  extensionsCheckUpdates: () => ipcRenderer.invoke('ext:checkUpdates'),
  extensionsApplyUpdate: (id: string) => ipcRenderer.invoke('ext:applyUpdate', id),
  extensionsChromeApiCall: (payload: { method: string; extensionId?: string; args?: unknown[] }) =>
    ipcRenderer.invoke('ext:chromeApiCall', payload),
  extensionsUninstall: (id: string) => ipcRenderer.invoke('ext:uninstall', id),
  extensionsEnable: (id: string) => ipcRenderer.invoke('ext:enable', id),
  extensionsDisable: (id: string) => ipcRenderer.invoke('ext:disable', id),
  extensionsReload: (id: string) => ipcRenderer.invoke('ext:reload', id),

  // ===== Reader mode =====
  readerEnter: () => ipcRenderer.invoke('reader:enter'),
  readerExit: () => ipcRenderer.invoke('reader:exit'),
  readerState: (): Promise<{ reader: boolean; translating: boolean; available: boolean }> =>
    ipcRenderer.invoke('reader:state'),
  onReadingModesChanged: (callback: () => void): (() => void) => {
    const handler = (): void => callback()
    ipcRenderer.on('reader:modes-changed', handler)
    return () => {
      ipcRenderer.removeListener('reader:modes-changed', handler)
    }
  },
  onPageAction: (callback: (action: 'reader' | 'translate') => void): (() => void) => {
    const handler = (_event: unknown, action: 'reader' | 'translate'): void => callback(action)
    ipcRenderer.on('browser:page-action', handler)
    return () => {
      ipcRenderer.removeListener('browser:page-action', handler)
    }
  },
  readerCanExtract: () => ipcRenderer.invoke('reader:canExtract'),

  // ===== Resource sniffer =====
  snifferGetResources: () => ipcRenderer.invoke('sniffer:getResources'),
  snifferGetResourcesForTab: (tabId: number) =>
    ipcRenderer.invoke('sniffer:getResourcesForTab', tabId),
  snifferClearTab: (tabId: number) => ipcRenderer.invoke('sniffer:clearTab', tabId),

  // ===== External downloader =====
  downloaderSend: (task: { url: string; filename?: string; referer?: string }) =>
    ipcRenderer.invoke('downloader:send', task),
  downloaderDetect: () => ipcRenderer.invoke('downloader:detect'),
  downloaderGetConfig: () => ipcRenderer.invoke('downloader:getConfig'),

  // ===== Builtin downloader =====
  builtinDownloadStart: (options: import('../main/downloader/types').DownloadOptions) =>
    ipcRenderer.invoke('builtin-download:start', options),
  builtinDownloadPause: (id: string) => ipcRenderer.invoke('builtin-download:pause', id),
  builtinDownloadResume: (id: string) => ipcRenderer.invoke('builtin-download:resume', id),
  builtinDownloadCancel: (id: string) => ipcRenderer.invoke('builtin-download:cancel', id),
  builtinDownloadRemove: (id: string) => ipcRenderer.invoke('builtin-download:remove', id),
  builtinDownloadGetList: () => ipcRenderer.invoke('builtin-download:getList'),
  builtinDownloadGetTask: (id: string) => ipcRenderer.invoke('builtin-download:getTask', id),
  builtinDownloadClearCompleted: () => ipcRenderer.invoke('builtin-download:clearCompleted'),
  builtinDownloadOpenFile: (id: string) => ipcRenderer.invoke('builtin-download:openFile', id),
  builtinDownloadOpenFolder: (id: string) => ipcRenderer.invoke('builtin-download:openFolder', id),
  onDownloadProgress: (callback) => subscribe('download:progress', callback),

  // ===== Tab preview =====
  tabPreviewCapture: (tabId: number): Promise<string | null> =>
    ipcRenderer.invoke('tabPreview:capture', tabId),
  tabPreviewClear: (tabId: number): Promise<void> => ipcRenderer.invoke('tabPreview:clear', tabId),
  tabPreviewShow: (options: {
    x: number
    y: number
    image?: string
    kind?: 'image' | 'newtab'
  }): Promise<void> => ipcRenderer.invoke('tabPreview:show', options),
  tabPreviewHide: (): Promise<void> => ipcRenderer.invoke('tabPreview:hide'),
  // Web panel
  onWebPanelsChanged: (callback: () => void): (() => void) => {
    const handler = (): void => callback()
    ipcRenderer.on('webpanel:changed', handler)
    return () => {
      ipcRenderer.removeListener('webpanel:changed', handler)
    }
  },
  webPanelGetAll: () => ipcRenderer.invoke('webpanel:getAll'),
  webPanelAdd: (item: { name: string; url: string; icon: string }) =>
    ipcRenderer.invoke('webpanel:add', item),
  webPanelRemove: (id: string) => ipcRenderer.invoke('webpanel:remove', id),
  webPanelUpdate: (id: string, updates: { name?: string; url?: string; icon?: string }) =>
    ipcRenderer.invoke('webpanel:update', id, updates),
  webPanelToggle: (id: string) => ipcRenderer.invoke('webpanel:toggle', id),
  webPanelHide: () => ipcRenderer.invoke('webpanel:hide'),
  webPanelIsVisible: () => ipcRenderer.invoke('webpanel:isVisible'),
  webPanelGetActive: () => ipcRenderer.invoke('webpanel:getActive'),
  webPanelSetWidth: (width: number) => ipcRenderer.invoke('webpanel:setWidth', width),
  webPanelReorder: (ids: string[]) => ipcRenderer.invoke('webpanel:reorder', ids),
  webPanelRelayout: () => ipcRenderer.invoke('webpanel:relayout'),

  // Quick Search
  quickSearchGetEngine: () => ipcRenderer.invoke('quickSearch:getEngine'),
  quickSearchSetEngine: (engine: string) => ipcRenderer.invoke('quickSearch:setEngine', engine),
  quickSearchMenuOpen: (payload: {
    x: number
    y: number
    selectedId: string
    engines: Array<{ id: string; name: string; urlTemplate: string; icon: string }>
    appTheme?: string
  }) => ipcRenderer.invoke('quickSearch:menu-open', payload),
  themeMenuOpen: (payload: {
    x: number
    y: number
    selectedId: string
    themes: Array<{ id: string; name: string; color: string }>
    appTheme?: string
  }) => ipcRenderer.invoke('theme:menu-open', payload),
  themesList: () => ipcRenderer.invoke('themes:list'),
  themesGetActive: () => ipcRenderer.invoke('themes:get-active'),
  themesActivate: (themeId: string) => ipcRenderer.invoke('themes:activate', themeId),
  themesInstallFromCws: (urlOrId: string) => ipcRenderer.invoke('themes:install-from-cws', urlOrId),
  themesCreateCustom: (input: {
    name: string
    colors: Record<string, string>
    backgroundDataUrl?: string
  }) => ipcRenderer.invoke('themes:create-custom', input),
  themesRemove: (themeId: string) => ipcRenderer.invoke('themes:remove', themeId),
  onThemeChanged: (callback) => subscribe('theme:changed', callback),

  // Proxy
  proxyToggle: (enable: boolean) => ipcRenderer.invoke('proxy:toggle', enable),
  proxyStatus: () => ipcRenderer.invoke('proxy:status'),
  // ===== Mouse gestures =====
  gestureExecute: (action: string, webContentsId: number): Promise<boolean> =>
    ipcRenderer.invoke('gesture:execute', action, webContentsId),
  gestureGetConfig: async (): Promise<Array<{ pattern: string; action: string; label: string }>> =>
    (await ipcRenderer.invoke('gesture:getConfig'))?.patterns ?? [],

  // ===== Split view =====
  onSplitState: (callback: (state: { active: boolean; rightUrl: string | null }) => void) => {
    const handler = (
      _event: Electron.IpcRendererEvent,
      state: { active: boolean; rightUrl: string | null }
    ): void => callback(state)
    ipcRenderer.on('splitView:state', handler)
    return () => {
      ipcRenderer.removeListener('splitView:state', handler)
    }
  },
  splitViewOpen: (url: string): Promise<{ success: boolean }> =>
    ipcRenderer.invoke('splitView:open', url),
  splitViewClose: (): Promise<boolean> => ipcRenderer.invoke('splitView:close'),
  splitViewGetState: (): Promise<{ active: boolean; rightUrl: string | null }> =>
    ipcRenderer.invoke('splitView:getState'),
  splitViewNavigate: (url: string): Promise<boolean> =>
    ipcRenderer.invoke('splitView:navigate', url),
  splitViewGoBack: (): Promise<boolean> => ipcRenderer.invoke('splitView:goBack'),
  splitViewGoForward: (): Promise<boolean> => ipcRenderer.invoke('splitView:goForward'),
  splitViewReload: (): Promise<boolean> => ipcRenderer.invoke('splitView:reload'),
  splitViewSwap: (): Promise<string | false> => ipcRenderer.invoke('splitView:swap'),

  // ===== Browser state =====
  getBrowserState: () => ipcRenderer.invoke('browser:get-state'),
  getAboutInfo: () => ipcRenderer.invoke('browser:get-about-info'),
  pasteAndGo: (tabId: string) => ipcRenderer.invoke('address:paste', tabId),
  copyToClipboard: (text: string) => ipcRenderer.invoke('util:copy-to-clipboard', text),

  // ===== Listeners (Main → Renderer) =====
  onBrowserDelta: (callback: (delta: BrowserDelta) => void) => {
    const incoming = (_event: unknown, delta: BrowserDelta): void => callback(delta)
    ipcRenderer.on('browser:delta', incoming)
    return () => {
      ipcRenderer.removeListener('browser:delta', incoming)
    }
  },
  // Compatibility for clients still consuming a full snapshot.
  onBrowserState: (callback: (state: BrowserState) => void): (() => void) => {
    let current: BrowserState | undefined
    let closed = false
    const snapshot = async (emit: boolean): Promise<void> => {
      const state = (await ipcRenderer.invoke('browser:get-state')) as BrowserState
      if (closed || (current && (state.revision ?? 0) < (current.revision ?? 0))) return
      current = state
      if (emit) callback(state)
    }
    const handler = (_event: unknown, delta: BrowserDelta): void => {
      if (!current || delta.revision !== (current.revision ?? 0) + 1) {
        void snapshot(true).catch(() => {})
        return
      }
      current = applyChanges(current, delta)
      callback(current)
    }
    ipcRenderer.on('browser:delta', handler)
    void snapshot(false).catch(() => {})
    return () => {
      closed = true
      ipcRenderer.removeListener('browser:delta', handler)
    }
  },
  onFocusAddressBar: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:focus-address-bar', handler)
    return () => ipcRenderer.removeListener('browser:focus-address-bar', handler)
  },
  onSearchTabs: (callback: () => void): (() => void) => {
    const handler = (): void => callback()
    ipcRenderer.on('browser:search-tabs', handler)
    return () => ipcRenderer.removeListener('browser:search-tabs', handler)
  },
  onFocusFind: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:focus-find', handler)
    return () => ipcRenderer.removeListener('browser:focus-find', handler)
  },
  onToggleBookmark: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:toggle-bookmark', handler)
    return () => ipcRenderer.removeListener('browser:toggle-bookmark', handler)
  },
  onBookmarkBarChanged: (callback: (visible: boolean) => void): (() => void) => {
    const handler = (_event: unknown, visible: boolean): void => callback(visible)
    ipcRenderer.on('bookmarkBar:visibility-changed', handler)
    return () => ipcRenderer.removeListener('bookmarkBar:visibility-changed', handler)
  },
  onBookmarksChanged: (callback) => subscribe('bookmarks:changed', callback),
  onFindResult: (
    callback: (result: { activeMatchOrdinal: number; matches: number }) => void
  ): (() => void) => {
    const handler = (_event: unknown, result: { activeMatchOrdinal: number; matches: number }) =>
      callback(result)
    ipcRenderer.on('browser:find-result', handler)
    return () => ipcRenderer.removeListener('browser:find-result', handler)
  },
  onDownloadUpdate: (callback) => subscribe('browser:download-update', callback),
  onDownloadCompleted: (callback) => subscribe('browser:download-completed', callback),
  onHoverUrl: (callback: (url: string) => void): (() => void) => {
    const handler = (_event: unknown, url: string): void => callback(url)
    ipcRenderer.on('browser:hover-url', handler)
    return () => ipcRenderer.removeListener('browser:hover-url', handler)
  },
  onAdBlockStateChanged: (callback) => subscribe('adblock:state-changed', callback),
  onToast: (callback) => subscribe('browser:toast', callback),
  onSettings: (callback) => subscribe('browser:settings', callback),
  onOpenHistoryPanel: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:open-history-panel', handler)
    return () => ipcRenderer.removeListener('browser:open-history-panel', handler)
  },
  onOpenBookmarksPanel: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:open-bookmarks-panel', handler)
    return () => ipcRenderer.removeListener('browser:open-bookmarks-panel', handler)
  },
  onOpenDownloadsPanel: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:open-downloads-panel', handler)
    return () => ipcRenderer.removeListener('browser:open-downloads-panel', handler)
  },
  onOpenSettingsPanel: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:open-settings-panel', handler)
    return () => ipcRenderer.removeListener('browser:open-settings-panel', handler)
  },
  onOpenAIPanel: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:open-ai-panel', handler)
    return () => ipcRenderer.removeListener('browser:open-ai-panel', handler)
  },
  onOpenPanel: (callback: (type: SidePanelType) => void): (() => void) => {
    const handler = (_event: unknown, type: SidePanelType): void => callback(type)
    ipcRenderer.on('browser:open-panel', handler)
    return () => ipcRenderer.removeListener('browser:open-panel', handler)
  },
  onToggleAIPanel: (callback: () => void): (() => void) => {
    const handler = (): void => {
      callback()
    }
    ipcRenderer.on('browser:toggle-ai-panel', handler)
    return () => {
      ipcRenderer.removeListener('browser:toggle-ai-panel', handler)
    }
  },
  onAITriggerAction: (callback: (action: AIStart) => void): (() => void) => {
    const handler = (_event: unknown, action: AIStart): void => callback(action)
    ipcRenderer.on('ai:trigger-action', handler)
    return () => ipcRenderer.removeListener('ai:trigger-action', handler)
  },
  onOpenAboutPanel: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:open-about-panel', handler)
    return () => ipcRenderer.removeListener('browser:open-about-panel', handler)
  },
  onAddBookmark: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:add-bookmark', handler)
    return () => ipcRenderer.removeListener('browser:add-bookmark', handler)
  },
  onClearDataConfirm: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:clear-data-confirm', handler)
    return () => ipcRenderer.removeListener('browser:clear-data-confirm', handler)
  },
  onPanelType: (callback: (type: SidePanelType) => void): (() => void) => {
    const handler = (_event: unknown, type: SidePanelType) => callback(type)
    ipcRenderer.on('browser:panel-type', handler)
    if (!requestedInitialPanelType) {
      requestedInitialPanelType = true
      ipcRenderer.send('panel:request-current-type')
    }
    return () => ipcRenderer.removeListener('browser:panel-type', handler)
  },
  onPanelClosed: (callback: () => void): (() => void) => {
    const handler = () => callback()
    ipcRenderer.on('browser:panel-closed', handler)
    return () => ipcRenderer.removeListener('browser:panel-closed', handler)
  },
  onResourceFound: (callback: (data: { tabId: number; count: number }) => void): (() => void) => {
    const handler = (_event: unknown, data: { tabId: number; count: number }): void =>
      callback(data)
    ipcRenderer.on('sniffer:resource-found', handler)
    return () => ipcRenderer.removeListener('sniffer:resource-found', handler)
  },
  onUserScriptInstalled: (callback: (data: { name: string }) => void): (() => void) => {
    const handler = (_event: unknown, data: { name: string }): void => callback(data)
    ipcRenderer.on('userscript:installed', handler)
    return () => ipcRenderer.removeListener('userscript:installed', handler)
  },

  // ===== Workspace =====
  onWorkspaceChanged: (callback: () => void) => {
    const fn = (): void => callback()
    ipcRenderer.on('workspace:changed', fn)
    return () => {
      ipcRenderer.removeListener('workspace:changed', fn)
    }
  },
  workspaceGetState: () => ipcRenderer.invoke('workspace:getState'),
  workspaceGetAll: () => ipcRenderer.invoke('workspace:getAll'),
  workspaceGetActive: () => ipcRenderer.invoke('workspace:getActive'),
  workspaceAdd: (data: { name: string; icon: string; color: string; activate?: boolean }) =>
    ipcRenderer.invoke('workspace:add', data),
  workspaceRemove: (id: string) => ipcRenderer.invoke('workspace:remove', id),
  workspaceUpdate: (id: string, updates: Record<string, unknown>) =>
    ipcRenderer.invoke('workspace:update', id, updates),
  workspaceSwitch: (id: string) => ipcRenderer.invoke('workspace:switch', id),
  workspaceAddTab: (wsId: string, tabId: string) =>
    ipcRenderer.invoke('workspace:addTab', wsId, tabId),
  workspaceRemoveTab: (wsId: string, tabId: string) =>
    ipcRenderer.invoke('workspace:removeTab', wsId, tabId),
  workspacePinTab: (wsId: string, tabId: string) =>
    ipcRenderer.invoke('workspace:pinTab', wsId, tabId),
  workspaceUnpinTab: (wsId: string, tabId: string) =>
    ipcRenderer.invoke('workspace:unpinTab', wsId, tabId),
  workspaceSetLayout: (layout: 'horizontal' | 'vertical') =>
    ipcRenderer.invoke('workspace:setLayout', layout),
  workspaceSetSidebarWidth: (w: number) => ipcRenderer.invoke('workspace:setSidebarWidth', w),
  workspaceSetSidebarCollapsed: (v: boolean) =>
    ipcRenderer.invoke('workspace:setSidebarCollapsed', v),
  workspaceSetAutoCollapse: (v: boolean) => ipcRenderer.invoke('workspace:setAutoCollapse', v),

  // ===== Shortcuts =====
  shortcutsGetAll: () => ipcRenderer.invoke('shortcuts:getAll'),
  shortcutsSetRecording: (recording: boolean) => ipcRenderer.send('shortcuts:recording', recording),
  shortcutsUpdate: (id: string, newKey: string) =>
    ipcRenderer.invoke('shortcuts:update', id, newKey),
  shortcutsToggle: (id: string, enabled: boolean) =>
    ipcRenderer.invoke('shortcuts:toggle', id, enabled),
  shortcutsReset: (id: string) => ipcRenderer.invoke('shortcuts:reset', id),
  shortcutsResetAll: () => ipcRenderer.invoke('shortcuts:reset-all'),
  shortcutsOpenSettings: () => ipcRenderer.invoke('shortcuts:open-settings'),
  shortcutsCloseSettings: () => ipcRenderer.invoke('shortcuts:close-settings'),
  onShortcutsChanged: (callback) => subscribe('shortcuts:changed', callback),

  // ===== Screenshot =====
  screenshotOpen: () => ipcRenderer.invoke('screenshot:open'),
  screenshotGetSource: () => ipcRenderer.invoke('screenshot:get-source'),
  screenshotComplete: (payload: {
    action: 'copy' | 'save' | 'pin' | 'ask'
    dataUrl: string
    rect?: { x: number; y: number; width: number; height: number }
  }) => ipcRenderer.invoke('screenshot:complete', payload),
  screenshotCancel: () => ipcRenderer.invoke('screenshot:cancel'),
  screenshotLongCapture: () => ipcRenderer.invoke('screenshot:long-capture'),
  pinImageClose: () => ipcRenderer.invoke('pin-image:close'),
  pinImageGetData: () => ipcRenderer.invoke('pin-image:get-data'),
  onScreenshotSource: (
    cb: (data: { dataUrl: string; width: number; height: number; scaleFactor: number }) => void
  ) => {
    const handler = (
      _e: unknown,
      data: { dataUrl: string; width: number; height: number; scaleFactor: number }
    ): void => cb(data)
    ipcRenderer.on('screenshot:source', handler)
    return () => ipcRenderer.removeListener('screenshot:source', handler)
  },
  onPinImageData: (cb: (dataUrl: string) => void) => {
    const handler = (_e: unknown, dataUrl: string): void => cb(dataUrl)
    ipcRenderer.on('pin-image:data', handler)
    return () => ipcRenderer.removeListener('pin-image:data', handler)
  },

  // ===== Command Palette =====
  commandPaletteToggle: () => ipcRenderer.invoke('command-palette:toggle'),
  commandPaletteClose: () => ipcRenderer.invoke('command-palette:close'),
  commandPaletteGetCustom: () => ipcRenderer.invoke('command-palette:get-custom'),
  commandPaletteAddCustom: (cmd: {
    label: string
    type: 'open-url' | 'run-js' | 'set-pref' | 'launch-app'
    payload: string
  }) => ipcRenderer.invoke('command-palette:add-custom', cmd),
  commandPaletteRemoveCustom: (id: string) =>
    ipcRenderer.invoke('command-palette:remove-custom', id),
  commandPaletteExecuteCustom: (cmd: {
    id: string
    label: string
    type: 'open-url' | 'run-js' | 'set-pref' | 'launch-app'
    payload: string
    createdAt: number
  }) => ipcRenderer.invoke('command-palette:execute-custom', cmd),

  // ===== Hibernation =====
  hibernationGetList: () => ipcRenderer.invoke('hibernation:get-list'),
  hibernationHibernateTab: (tabId: string) =>
    ipcRenderer.invoke('hibernation:hibernate-tab', tabId),
  hibernationWakeTab: (tabId: string) => ipcRenderer.invoke('hibernation:wake-tab', tabId),
  hibernationHibernateOthers: () => ipcRenderer.invoke('hibernation:hibernate-others'),
  hibernationIsHibernated: (tabId: string) =>
    ipcRenderer.invoke('hibernation:is-hibernated', tabId),
  hibernationGetPrefs: () => ipcRenderer.invoke('hibernation:get-prefs'),
  hibernationSetPrefs: (prefs: {
    enabled?: boolean
    timeoutMinutes?: number
    whitelist?: string[]
  }) => ipcRenderer.invoke('hibernation:set-prefs', prefs),

  // ===== Quick Note =====
  quickNoteToggle: () => ipcRenderer.invoke('quick-note:toggle'),
  quickNoteGetAll: () => ipcRenderer.invoke('quick-note:get-all'),
  quickNoteFlushBeforeClose: (drafts: { id: string; title: string; content: string }[]) =>
    ipcRenderer.sendSync('quick-note:flush-before-close', drafts) === true,
  quickNoteSave: (note: { id: string; title: string; content: string }) =>
    ipcRenderer.invoke('quick-note:save', note),
  quickNoteCreate: () => ipcRenderer.invoke('quick-note:create'),
  quickNoteDelete: (id: string) => ipcRenderer.invoke('quick-note:delete', id),
  quickNoteClose: () => ipcRenderer.invoke('quick-note:close'),

  // ===== Password autofill =====
  passwordAutoCheck: (url: string) => ipcRenderer.invoke('password:auto-check', url),
  passwordAutoSave: (token: string) => ipcRenderer.invoke('password:auto-save', token),
  passwordAutoFill: (id: string, webContentsId: number) =>
    ipcRenderer.invoke('password:auto-fill', id, webContentsId),
  onPasswordSavePrompt: (
    cb: (data: { token: string; url: string; username: string; existing: boolean }) => void
  ) => {
    const handler = (
      _e: unknown,
      data: { token: string; url: string; username: string; existing: boolean }
    ): void => cb(data)
    ipcRenderer.on('password:save-prompt', handler)
    return () => ipcRenderer.removeListener('password:save-prompt', handler)
  },
  onPasswordFillPrompt: (
    cb: (data: {
      url: string
      webContentsId: number
      entries: Array<{ id: string; username: string }>
    }) => void
  ) => {
    const handler = (
      _e: unknown,
      data: {
        url: string
        webContentsId: number
        entries: Array<{ id: string; username: string }>
      }
    ): void => cb(data)
    ipcRenderer.on('password:fill-prompt', handler)
    return () => ipcRenderer.removeListener('password:fill-prompt', handler)
  }
} satisfies PreloadAPI

if (
  process.contextIsolated &&
  process.isMainFrame &&
  !isRendererApp &&
  /^https?:$/.test(location.protocol)
) {
  type PreparedScript = {
    worldId: number
    token: string
    runAt: 'document-start' | 'document-end' | 'document-idle'
    source: Electron.WebSource
  }
  const end =
    document.readyState !== 'loading'
      ? Promise.resolve()
      : new Promise<void>((resolve) =>
          document.addEventListener('DOMContentLoaded', () => resolve(), { once: true })
        )
  const idle =
    document.readyState === 'complete'
      ? Promise.resolve()
      : new Promise<void>((resolve) =>
          window.addEventListener('load', () => resolve(), { once: true })
        )
  const phases = { 'document-end': end, 'document-idle': idle }
  try {
    const prepared = ipcRenderer.sendSync('userscript:prepare')
    const scripts: PreparedScript[] = Array.isArray(prepared) ? prepared : []
    for (const script of scripts) {
      const run = () => {
        if (script.token) {
          contextBridge.exposeInIsolatedWorld(script.worldId, '__zhiGM', {
            call: (method: string, args: Record<string, unknown>) =>
              ipcRenderer.invoke('userscript:gm-call', script.token, method, args)
          })
        }
        return webFrame.executeJavaScriptInIsolatedWorld(script.worldId, [script.source])
      }
      const done = script.runAt === 'document-start' ? run() : phases[script.runAt].then(run)
      done.catch((error) => console.warn('[UserScript] 脚本执行失败', diagnosticCode(error)))
    }
  } catch (error) {
    console.warn('[UserScript] 无法读取页面脚本', diagnosticCode(error))
  }
}

window.addEventListener('message', async (event) => {
  if (event.source !== window) return
  if (event.data && event.data.type === 'zhi-cws-install-request') {
    if (!process.isMainFrame || event.origin !== location.origin) return
    const origin = location.origin
    const extensionId = storePageExtensionId(location.href)
    if (!extensionId || event.data.extensionId !== extensionId) return
    try {
      await ipcRenderer.invoke('ext:installFromStorePage', extensionId)
      window.postMessage({ type: 'zhi-cws-install-result', extensionId, success: true }, origin)
    } catch (error) {
      window.postMessage(
        {
          type: 'zhi-cws-install-result',
          extensionId,
          success: false,
          error: String(error)
        },
        origin
      )
    }
  } else if (event.data && event.data.type === 'zhi-chrome-api-call') {
    const callId = typeof event.data.callId === 'string' ? event.data.callId : ''
    const method = typeof event.data.method === 'string' ? event.data.method : ''
    const extensionId =
      typeof event.data.extensionId === 'string' && /^[a-z]{32}$/.test(event.data.extensionId)
        ? event.data.extensionId
        : ''
    if (!callId || !method) return
    try {
      const result = await ipcRenderer.invoke('ext:chromeApiCall', {
        method,
        extensionId,
        args: Array.isArray(event.data.args) ? event.data.args : []
      })
      window.postMessage({ type: 'zhi-chrome-api-result', callId, result, error: null }, '*')
    } catch (error) {
      window.postMessage(
        { type: 'zhi-chrome-api-result', callId, result: null, error: String(error) },
        '*'
      )
    }
  }
})

ipcRenderer.on('splitView:openFromMenu', (_event, url: string, sourceId: string) => {
  ipcRenderer.invoke('splitView:open', url, sourceId).catch(() => {})
})

if (!isRendererApp) {
  // Only the top document can checkpoint its vertical position. Never send a
  // URL, selection, form value or scroll event payload across this boundary.
  if (process.isMainFrame) {
    let previousY = 0
    let previous = -Infinity
    let timer: ReturnType<typeof setTimeout> | undefined
    const checkpoint = (): void => {
      if (timer !== undefined) clearTimeout(timer)
      timer = undefined
      const y = Math.max(0, Math.round(window.scrollY))
      if (y === previousY) return
      previousY = y
      previous = performance.now()
      ipcRenderer.send('page:scroll-position', y)
    }
    window.addEventListener(
      'scroll',
      () => {
        if (performance.now() - previous >= 160) checkpoint()
        else timer ??= setTimeout(checkpoint, 160)
      },
      { passive: true }
    )
    // A tab can be hidden between scrollTo() and the next animation frame.
    // Read the final top even if the browser hasn't dispatched 'scroll' yet.
    ipcRenderer.on('page:checkpoint-scroll', checkpoint)
    window.addEventListener('blur', checkpoint)
    document.addEventListener('visibilitychange', () => {
      if (document.hidden) checkpoint()
    })
  }
  // Controlled editors may update defaultValue along with value. Keep only a dirty
  // marker on the edited element so a later hibernation check can protect the draft.
  document.addEventListener(
    'input',
    (event) => {
      if (
        event.isTrusted &&
        event.target instanceof HTMLElement &&
        (event.target.matches('input, textarea, select') || event.target.isContentEditable)
      ) {
        event.target.setAttribute('data-zhi-unsaved-edit', '')
      }
    },
    true
  )
  document.addEventListener(
    'close',
    (event) => {
      if (
        event.isTrusted &&
        event.target instanceof HTMLDialogElement &&
        event.target.id === 'zhi-reader-dialog'
      ) {
        ipcRenderer.send('reader:closed')
      }
    },
    true
  )
  document.addEventListener(
    'mousedown',
    (event) => {
      if (event.isTrusted) ipcRenderer.send('page:primary-pointer')
    },
    { capture: true, passive: true }
  )

  void (function setupMouseGesture() {
    const threshold = 30
    let knownGestures = new Set<string>()
    let superDrag = false
    let changed = false
    function configure(
      config: { patterns: { pattern: string }[]; superDrag: boolean } | null
    ): void {
      if (!config) return
      knownGestures = new Set(config.patterns.map((item) => item.pattern))
      superDrag = config.superDrag
    }
    ipcRenderer.on('gesture:changed', (_event, config) => {
      changed = true
      configure(config)
    })
    void ipcRenderer
      .invoke('gesture:getConfig')
      .then((config) => {
        if (!changed) configure(config)
      })
      .catch(() => {})

    const run = (pattern: string): void => {
      void ipcRenderer.invoke('gesture:execute', pattern).catch(() => {})
    }
    document.addEventListener(
      'dblclick',
      (event) => {
        if (
          !event.isTrusted ||
          event.button !== 0 ||
          !knownGestures.has('blank') ||
          !(event.target instanceof HTMLElement) ||
          event.target.isContentEditable ||
          event.target.closest('input,textarea,button,a,select,video,[role],[contenteditable]') ||
          window.getSelection()?.toString().trim()
        )
          return
        if (
          event.target === document.body ||
          event.target === document.documentElement ||
          (!event.target.textContent?.trim() && !event.target.children.length)
        )
          run('blank')
      },
      true
    )

    let drag: { x: number; y: number; kind: string; value: string } | null = null
    const editable = (target: EventTarget | null): boolean =>
      target instanceof Element &&
      !!target.closest('input,textarea,select,[contenteditable],[draggable="true"][role="textbox"]')
    document.addEventListener(
      'dragstart',
      (event) => {
        drag = null
        // Chromium starts selected-text drags on the actual Text node.
        const target =
          event.target instanceof Element
            ? event.target
            : event.target instanceof Text
              ? event.target.parentElement
              : null
        if (!event.isTrusted || !superDrag || !target || editable(target)) return
        const image = target.closest('img')
        const selection = window.getSelection()
        const selected = selection?.containsNode(target, true) ? selection.toString().trim() : ''
        const anchor = selected ? null : target.closest('a')
        const value = image?.currentSrc || anchor?.href || selected
        if (typeof value === 'string' && value)
          drag = {
            x: event.clientX,
            y: event.clientY,
            kind: image ? 'image' : anchor ? 'link' : 'text',
            value
          }
      },
      true
    )
    document.addEventListener(
      'dragover',
      (event) => {
        if (event.isTrusted && superDrag && drag && event.altKey && !editable(event.target))
          event.preventDefault()
      },
      true
    )
    document.addEventListener(
      'drop',
      (event) => {
        const item = drag
        drag = null
        if (
          !item ||
          !event.isTrusted ||
          !event.altKey ||
          !superDrag ||
          editable(event.target) ||
          Math.hypot(event.clientX - item.x, event.clientY - item.y) < 24
        )
          return
        event.preventDefault()
        event.stopImmediatePropagation()
        void ipcRenderer.invoke('gesture:drop', item.kind, item.value).catch(() => {})
      },
      true
    )
    document.addEventListener(
      'dragend',
      () => {
        drag = null
      },
      true
    )
    window.addEventListener('blur', () => {
      drag = null
    })
    let isGesturing = false
    let startX = 0
    let startY = 0
    let lastX = 0
    let lastY = 0
    let directions: string[] = []
    let suppressContextMenu = false
    let gestureTrail: HTMLCanvasElement | null = null
    let trailCtx: CanvasRenderingContext2D | null = null

    function createTrailCanvas(): void {
      gestureTrail = document.createElement('canvas')
      gestureTrail.id = 'zhi-gesture-trail'
      gestureTrail.style.cssText =
        'position:fixed;top:0;left:0;width:100vw;height:100vh;z-index:99999;pointer-events:none;'
      gestureTrail.width = window.innerWidth
      gestureTrail.height = window.innerHeight
      const parent = document.body || document.documentElement
      parent.appendChild(gestureTrail)
      trailCtx = gestureTrail.getContext('2d')
      if (trailCtx) {
        trailCtx.strokeStyle = 'rgba(99, 102, 241, 0.6)'
        trailCtx.lineWidth = 3
        trailCtx.lineCap = 'round'
        trailCtx.lineJoin = 'round'
      }
    }

    function removeTrailCanvas(): void {
      if (gestureTrail) {
        gestureTrail.remove()
        gestureTrail = null
        trailCtx = null
      }
    }

    function getDirection(dx: number, dy: number): string | null {
      const absDx = Math.abs(dx)
      const absDy = Math.abs(dy)
      if (absDx < threshold && absDy < threshold) return null
      if (absDx > absDy) return dx > 0 ? 'R' : 'L'
      return dy > 0 ? 'D' : 'U'
    }

    function cancelGesture(): void {
      isGesturing = false
      suppressContextMenu = false
      directions = []
      removeTrailCanvas()
    }
    window.addEventListener('blur', cancelGesture)
    document.addEventListener('mousedown', (event) => {
      if (!event.isTrusted || event.button !== 2) return
      isGesturing = true
      suppressContextMenu = false
      startX = event.clientX
      startY = event.clientY
      lastX = event.clientX
      lastY = event.clientY
      directions = []
    })

    document.addEventListener('mousemove', (event) => {
      if (!isGesturing || !event.isTrusted) return
      if (!(event.buttons & 2)) {
        cancelGesture()
        return
      }

      const dx = event.clientX - lastX
      const dy = event.clientY - lastY

      if (
        !gestureTrail &&
        (Math.abs(event.clientX - startX) > 10 || Math.abs(event.clientY - startY) > 10)
      ) {
        createTrailCanvas()
        if (trailCtx) {
          trailCtx.beginPath()
          trailCtx.moveTo(startX, startY)
        }
      }
      if (trailCtx) {
        trailCtx.lineTo(event.clientX, event.clientY)
        trailCtx.stroke()
      }

      const dir = getDirection(dx, dy)
      if (dir && dir !== directions[directions.length - 1]) {
        directions.push(dir)
        lastX = event.clientX
        lastY = event.clientY
      }
    })

    document.addEventListener('mouseup', (event) => {
      if (!event.isTrusted || event.button !== 2) return
      if (!isGesturing) return
      isGesturing = false

      removeTrailCanvas()

      if (directions.length > 0) {
        const pattern = directions.join('')
        suppressContextMenu = knownGestures.has(pattern)
        if (suppressContextMenu) {
          ipcRenderer.invoke('gesture:execute', pattern).catch(() => {})
          event.preventDefault()
          event.stopPropagation()
        }
      }
    })

    document.addEventListener('contextmenu', (event) => {
      if (suppressContextMenu) {
        event.preventDefault()
        suppressContextMenu = false
      }
    })
  })()
}

const rendererRole = process.argv
  .find((arg) => arg.startsWith(ROLE_ARGUMENT))
  ?.slice(ROLE_ARGUMENT.length)
if (isRendererApp && process.contextIsolated) {
  try {
    contextBridge.exposeInMainWorld('api', bridgeFor(api, rendererRole))
  } catch (error) {
    console.error('Failed to expose API', diagnosticCode(error))
  }
} else if (process.contextIsolated) {
  try {
    contextBridge.exposeInMainWorld(
      'electronPasswordDetect',
      (data: { url: string; username: string; password: string; title: string }) =>
        ipcRenderer.send('password:detect', data)
    )
    contextBridge.exposeInMainWorld('electronPasswordCheck', (url: string) => {
      ipcRenderer.send('password:check-autofill', url)
    })
  } catch {
    /* external pages may block isolated-world bridges */
  }
}
