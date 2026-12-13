import { startLoadMeasurement, finishLoadMeasurement, countFailure } from './local-metrics'
import { applyPageRules } from './rules/page'
import { getRule, hostname, recordRule } from './rules/store'
import { cleanAddress, menuActions, type ActionId } from '../shared/personalization'
import { executeGestureAction } from './mouse-gesture-actions'
import { getSearchUrl } from './settings'
import {
  WebContentsView,
  BaseWindow,
  Menu,
  MenuItemConstructorOptions,
  clipboard,
  Session,
  session
} from 'electron'
import { join } from 'path'
import {
  TabState,
  BrowserState,
  LoadError,
  FindState,
  RecentlyClosedTab,
  BrowserLayout,
  PersistedSession
} from '../shared/types'
import type { AISelectionAction } from '../shared/aiTypes'
import { classifyInput, getWwwFallbackUrl } from './navigation'
import { addHistory, updateHistory } from './history'
import {
  activateOwner,
  attachTab,
  detachTab,
  workspaceOf,
  getActiveWorkspace,
  addTabToWorkspace,
  getState as getWorkspaceState
} from './workspace/store'
import { getDownloads } from './downloads'
import { getPreferences, getSettings } from './settings'
import { applyViewBackgroundColor, bindDarkModeToWebContents, syncPageDarkMode } from './darkMode'
import { setupScriptInjection } from './userscript/injector'
import { registerBrowserTab } from './trusted-renderer'
import { setupInstallInterceptor } from './userscript/install-interceptor'
import { setupCwsInterceptor } from './extensions/cws-interceptor'
import { getExtensionSystem } from './extensions'
import { setupChromeApiBridge } from './extensions/polyfills/chrome-api-bridge'
import { resourceSniffer } from './sniffer'
import { clearTabPreview } from './tab-preview'
import { noteIncognitoTabCreated, noteIncognitoTabClosed } from './incognito'
import {
  getHibernatedTabState,
  hibernateTab,
  parkTab,
  isTabHibernated,
  notifyTabClosed,
  recordTabActive,
  discardHibernation,
  wakeTab
} from './hibernation/manager'
import { bindPasswordDetection } from './password'
import { bindInputAssist, releaseInputAssist } from './input-assist'
import { dispatchAppShortcut } from './shortcuts'

import { DEFAULT_CHROME_HEIGHT as DEFAULT_UI_VIEW_HEIGHT } from '../shared/uiScale'
const NEW_TAB_FAVICON =
  "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 64 64'><rect width='64' height='64' rx='18' fill='%23171a22'/><path d='M20 18c8-3 19-3 25 0M21 22h23L20 47h24' fill='none' stroke='%23f3f6ff' stroke-width='6' stroke-linecap='round' stroke-linejoin='round'/><path d='M17 15c8-5 23-6 32 0' fill='none' stroke='%23dc2626' stroke-width='3' stroke-linecap='round' opacity='.85'/></svg>"

type InternalPage =
  | ''
  | 'all'
  | 'settings'
  | 'bookmarks'
  | 'history'
  | 'downloads'
  | 'shortcuts'
  | 'commands'
  | 'extensions'
  | 'themes'

const INTERNAL_PAGE_TITLES: Record<Exclude<InternalPage, ''>, string> = {
  all: '超级菜单 - Zhi Browser',
  settings: '设置 - Zhi Browser',
  bookmarks: '书签管理 - Zhi Browser',
  history: '历史记录 - Zhi Browser',
  downloads: '下载管理 - Zhi Browser',
  shortcuts: '快捷键 - Zhi Browser',
  commands: '命令 DIY - Zhi Browser',
  extensions: '扩展程序 - Zhi Browser',
  themes: '主题中心 - Zhi Browser'
}

const ALL_MENU_TITLE_BASE = '超级菜单'

function getInternalPageFromUrl(url?: string): InternalPage {
  const match = url?.match(
    /^zhi:\/\/(all|settings|bookmarks|history|downloads|shortcuts|commands|extensions|themes)\/?$/i
  )
  return (match?.[1]?.toLowerCase() as InternalPage) || ''
}

function isOverlayInternalPage(page: InternalPage): page is Exclude<InternalPage, ''> {
  return Boolean(page)
}

interface ManagedTab {
  readonly materialized: boolean
  releaseView(): void
  privateSession?: Electron.Session
  wasLoaded: boolean
  waking?: boolean
  restoreScroll?: { url: string; y: number }
  lastScrollY?: number
  id: string
  view: WebContentsView
  darkModeHiddenUntilReady: boolean
  url: string
  title: string
  favicon: string
  isLoading: boolean
  canGoBack: boolean
  canGoForward: boolean
  error: LoadError | null
  isPinned: boolean
  zoomFactor: number
  isNewTab: boolean
  isAudible: boolean
  isMuted: boolean
  isIncognito: boolean
  wwwFallback?: { target: string; original: LoadError }
  internalPage: InternalPage
}

interface CreateTabOptions {
  sourceId?: string
  workspaceId?: string
  deferred?: boolean
  restoredTitle?: string
  scrollY?: number
  restoredId?: string
  background?: boolean
  insertMode?: 'afterCurrent' | 'atEnd'
  pinned?: boolean
  session?: Session
  incognito?: boolean
  loadURLOptions?: Electron.LoadURLOptions
}

interface PageBounds {
  x: number
  y: number
  width: number
  height: number
}

function safeScrollY(y: unknown): number {
  return typeof y === 'number' && Number.isFinite(y)
    ? Math.min(100_000_000, Math.max(0, Math.round(y)))
    : 0
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

export class TabManager {
  private tabs: Map<string, ManagedTab> = new Map()
  private tabOrder: string[] = []
  private activeTabId: string = ''
  private win: BaseWindow
  private uiView: WebContentsView
  private uiViewHeight: number = DEFAULT_UI_VIEW_HEIGHT
  private uiViewWidth: number | null = null
  private pageTop: number = DEFAULT_UI_VIEW_HEIGHT
  private findState: FindState | null = null
  private findMatchCase = false
  private findRequestId = 0
  private recentlyClosed: RecentlyClosedTab[] = []
  private lastAccessedTabId: string = ''
  private onStateChange: () => void
  private onAIAction?: (action: AISelectionAction) => void
  private onUserScriptInstalled?: (payload: { name: string }) => void
  private onPageFocus?: () => void
  private pageBoundsProvider: ((bounds: PageBounds) => PageBounds) | null = null
  private modalOverlayActive: boolean = false

  constructor(
    win: BaseWindow,
    uiView: WebContentsView,
    onStateChange: () => void,
    onAIAction?: (action: AISelectionAction) => void,
    onUserScriptInstalled?: (payload: { name: string }) => void,
    onPageFocus?: () => void,
    private onVideoFullscreen?: (full: boolean) => void,
    private onWorkspaceEntered?: (id: string) => void
  ) {
    this.win = win
    this.uiView = uiView
    this.onStateChange = onStateChange
    this.onAIAction = onAIAction
    this.onUserScriptInstalled = onUserScriptInstalled
    this.onPageFocus = onPageFocus
  }

  // ===== State aggregation =====

  getBrowserState(): BrowserState {
    const tabs: TabState[] = this.tabOrder.map((id) => {
      const tab = this.tabs.get(id)!
      const hibernatedState = getHibernatedTabState(tab.id)
      return {
        id: tab.id,
        workspaceId: workspaceOf(id),
        webContentsId: tab.materialized ? tab.view.webContents.id : -1,
        url: hibernatedState?.url ?? tab.url,
        title: hibernatedState?.title ?? tab.title,
        favicon: hibernatedState?.favicon ?? tab.favicon,
        isLoading: tab.isLoading,
        canGoBack: tab.canGoBack,
        canGoForward: tab.canGoForward,
        error: tab.error,
        isPinned: tab.isPinned,
        zoomFactor: tab.zoomFactor,
        isNewTab: tab.isNewTab,
        isAudible: tab.isAudible,
        isMuted: tab.isMuted,
        isIncognito: tab.isIncognito,
        isHibernated: Boolean(hibernatedState),
        lifecycle: hibernatedState
          ? tab.wasLoaded
            ? 'sleeping'
            : 'deferred'
          : tab.error
            ? 'failed'
            : tab.waking
              ? 'waking'
              : tab.isLoading
                ? 'loading'
                : tab.id === this.activeTabId
                  ? 'active'
                  : 'background'
      }
    })
    return {
      tabs,
      activeTabId: this.activeTabId,
      findState: this.findState,
      downloads: getDownloads(),
      recentlyClosed: this.getActiveTab()?.isIncognito ? [] : this.recentlyClosed.slice(0, 10)
    }
  }

  getActiveTabId(): string {
    return this.activeTabId
  }

  getActiveTab(): ManagedTab | undefined {
    return this.tabs.get(this.activeTabId)
  }

  setAllMenuSectionTitle(sectionLabel: string): void {
    const activeTab = this.tabs.get(this.activeTabId)
    if (!activeTab || activeTab.internalPage !== 'all') return
    const normalized = sectionLabel.replace(/[/\\]/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 40)
    const nextTitle = normalized ? `${ALL_MENU_TITLE_BASE} / ${normalized}` : ALL_MENU_TITLE_BASE
    if (activeTab.title === nextTitle) return
    activeTab.title = nextTitle
    this.pushState()
  }

  getTabOrder(): string[] {
    return [...this.tabOrder]
  }

  getTab(tabId: string): ManagedTab | undefined {
    return this.tabs.get(tabId)
  }

  getActiveTabUrl(): string {
    return (
      getHibernatedTabState(this.activeTabId)?.url ?? this.tabs.get(this.activeTabId)?.url ?? ''
    )
  }

  getActiveWebContents(): Electron.WebContents | null {
    const tab = this.tabs.get(this.activeTabId)
    if (!tab?.materialized) return null
    try {
      if (tab.view.webContents.isDestroyed()) return null
      return tab.view.webContents
    } catch {
      return null
    }
  }

  getActiveTabView(): WebContentsView | null {
    const tab = this.tabs.get(this.activeTabId)
    if (!tab?.materialized) return null
    try {
      if (tab.view.webContents.isDestroyed()) return null
      return tab.view
    } catch {
      return null
    }
  }

  getAllTabViews(): WebContentsView[] {
    return [...this.tabs.values()]
      .filter((tab) => {
        try {
          return tab.materialized && !tab.view.webContents.isDestroyed()
        } catch {
          return false
        }
      })
      .map((tab) => tab.view)
  }

  getPreviewView(webContentsId: number): WebContentsView | null {
    if (this.getActiveTab()?.isIncognito || !getPreferences().personal.hoverPreview) return null
    for (const tab of this.tabs.values()) {
      try {
        if (
          !tab.isIncognito &&
          !tab.isNewTab &&
          !tab.internalPage &&
          tab.materialized &&
          !tab.view.webContents.isDestroyed() &&
          tab.view.webContents.id === webContentsId
        ) {
          return tab.view
        }
      } catch {
        /* ignore destroyed views */
      }
    }
    return null
  }

  setPageBoundsProvider(provider: ((bounds: PageBounds) => PageBounds) | null): void {
    this.pageBoundsProvider = provider
    this.updateLayout()
  }

  releaseDarkModeHiddenViews(): void {
    for (const tab of this.tabs.values()) {
      if (!tab.materialized) continue
      tab.darkModeHiddenUntilReady = false
      tab.view.setVisible(true)
      applyViewBackgroundColor(tab.view)
    }
    this.updateLayout()
  }

  // ===== Tab creation =====

  createTab(url?: string, options?: CreateTabOptions): string {
    const source = options?.sourceId ? this.tabs.get(options.sourceId) : undefined
    if (options?.sourceId && !source) return ''
    if (source?.isIncognito) {
      options = { ...options, incognito: true, session: source.privateSession }
    }
    if (options?.incognito && (!options.session || options.session.isPersistent())) return ''
    const restoredId = options?.restoredId
    const id =
      typeof restoredId === 'string' &&
      /^[a-z0-9]{1,40}$/i.test(restoredId) &&
      !this.tabs.has(restoredId)
        ? restoredId
        : Date.now().toString(36) + Math.random().toString(36).slice(2, 8)
    let targetUrl = url
    const prefs = getPreferences()

    if (!targetUrl && prefs.startup.newTabUrl.trim()) {
      targetUrl = classifyInput(prefs.startup.newTabUrl).value
    }

    const internalPage = getInternalPageFromUrl(targetUrl)
    const isNewTab =
      !targetUrl || targetUrl === 'about:blank' || /^zhi:\/\/newtab\/?$/i.test(targetUrl)
    const isIncognito = Boolean(options?.incognito && options.session)
    const deferred = options?.deferred && !isNewTab && !internalPage && !!targetUrl
    // Retain only the partition, never the POST body/referrer of the initial navigation.
    const partition = options?.session
    const materialize = (): WebContentsView => this.createView(tab, tab.url, partition)
    let native: WebContentsView | undefined
    const tab: ManagedTab = {
      id,
      get materialized() {
        return native !== undefined
      },
      wasLoaded: false,
      privateSession: isIncognito ? partition : undefined,
      releaseView() {
        const old = native
        native = undefined
        if (old && !old.webContents.isDestroyed()) old.webContents.close()
      },
      get view() {
        if (!native) native = materialize()
        return native
      },
      darkModeHiddenUntilReady: Boolean(
        !isNewTab && targetUrl && prefs.webDarkMode && !internalPage
      ),
      url: targetUrl || 'about:blank',
      title: internalPage
        ? INTERNAL_PAGE_TITLES[internalPage]
        : isNewTab
          ? '新标签页'
          : options?.restoredTitle || '',
      favicon: isNewTab || internalPage ? NEW_TAB_FAVICON : '',
      isLoading: false,
      canGoBack: false,
      canGoForward: false,
      error: null,
      isPinned: Boolean(options?.pinned),
      zoomFactor: 1.0,
      isNewTab,
      isAudible: false,
      isMuted: false,
      isIncognito,
      internalPage
    }

    this.tabs.set(id, tab)
    attachTab(
      id,
      options?.workspaceId ?? (source ? workspaceOf(source.id) : undefined),
      isIncognito
    )
    recordTabActive(id)
    if (isIncognito) {
      noteIncognitoTabCreated()
    }

    this.insertTabId(id, tab.isPinned, options?.insertMode || prefs.tabs.newTabPosition)

    if (deferred) {
      parkTab({
        tabId: id,
        url: tab.url,
        title: tab.title || tab.url,
        favicon: tab.favicon,
        scrollY: safeScrollY(options?.scrollY),
        hibernatedAt: Date.now()
      })
      return id
    }
    const view = tab.view
    const openInBackground = options?.background ?? prefs.tabs.newTabFocus === 'background'
    if (!openInBackground || !this.activeTabId) {
      this.switchTab(id)
    } else {
      this.updateLayout()
      this.pushState()
    }

    if (isOverlayInternalPage(tab.internalPage)) {
      tab.isLoading = false
      tab.darkModeHiddenUntilReady = false
      tab.view.setVisible(false)
      applyViewBackgroundColor(tab.view)
      this.updateLayout()
      this.pushState()
    } else if (!isNewTab && targetUrl) {
      const y = safeScrollY(options?.scrollY)
      if (y) tab.restoreScroll = { url: targetUrl, y }
      this.prepareDarkModeForNavigation(tab)
      view.webContents.loadURL(targetUrl, options?.loadURLOptions).catch(() => {
        /* did-fail-load renders the error page */
      })
    }
    return id
  }

  private createView(
    tab: ManagedTab,
    targetUrl: string,
    partition?: Electron.Session
  ): WebContentsView {
    const view = new WebContentsView({
      webPreferences: {
        preload: join(__dirname, '../preload/index.js'),
        contextIsolation: true,
        nodeIntegration: false,
        sandbox: true,
        webSecurity: true,
        ...(partition
          ? { session: partition }
          : targetUrl?.startsWith('file://')
            ? { session: session.fromPartition('persist:local-files') }
            : {})
      }
    })
    applyViewBackgroundColor(view)
    bindDarkModeToWebContents(view.webContents)

    tab.wasLoaded = true
    if (this.activeTabId === tab.id) this.win.contentView.addChildView(view)
    if (tab.isMuted) view.webContents.setAudioMuted(true)
    this.bindWebContentsEvents(tab, view)
    this.setupContextMenu(tab, view)
    registerBrowserTab(view.webContents)
    setupScriptInjection(view.webContents)
    resourceSniffer.trackTab(view.webContents)
    setupCwsInterceptor(view.webContents)
    setupChromeApiBridge(view.webContents)
    if (!tab.isIncognito) {
      bindPasswordDetection(
        view.webContents,
        () => tab.id === this.activeTabId && !tab.isNewTab && !tab.internalPage
      )
    }
    bindInputAssist(view.webContents)
    setupInstallInterceptor(
      view.webContents,
      () => this.win,
      (targetUrl, openOptions) =>
        this.createTab(targetUrl, {
          sourceId: tab.id,
          ...(openOptions?.loadURLOptions ? { loadURLOptions: openOptions.loadURLOptions } : {})
        }),
      (payload) => this.onUserScriptInstalled?.(payload),
      async (url) => {
        const extension = await getExtensionSystem().installFromCrxUrl(url)
        return { name: extension.name }
      }
    )

    if (tab.darkModeHiddenUntilReady) {
      view.setVisible(false)
    }
    if (tab.isNewTab) {
      clearTabPreview(view.webContents.id)
    }

    return view
  }

  openFromActive(url?: string, options?: CreateTabOptions): string {
    const active = this.getActiveTab()
    return this.createTab(url, {
      ...options,
      sourceId: active?.isIncognito ? active.id : undefined
    })
  }

  openFromContents(source: Electron.WebContents, url: string, background: boolean): void {
    const owner = [...this.tabs.values()].find(
      (tab) => tab.materialized && tab.view.webContents === source
    )
    if (owner) this.createTab(url, { sourceId: owner.id, background })
  }

  warmPinnedTabs(): void {
    const queue = this.tabOrder.filter((id) => this.tabs.get(id)?.isPinned && isTabHibernated(id))
    const next = (): void => {
      if (!this.isWindowAlive()) return
      const id = queue.shift()
      if (!id) return
      const tab = this.tabs.get(id)
      if (!tab || !isTabHibernated(id)) return next()
      tab.view.webContents.once('did-stop-loading', next)
      wakeTab(id)
    }
    setImmediate(next)
    setImmediate(next)
  }

  // ===== Tab closing =====

  closeTab(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab || (tab.isPinned && getPreferences().personal.protectPinned)) return
    const owner = workspaceOf(tabId)
    const closedWebContentsId = tab.materialized ? tab.view.webContents.id : -1
    const closedIndex = this.tabOrder.indexOf(tabId)
    const wasActive = tabId === this.activeTabId

    // Record to recently closed
    const document = getHibernatedTabState(tab.id) ?? tab
    if (
      !tab.isIncognito &&
      document.url &&
      document.url !== 'about:blank' &&
      !document.url.startsWith('data:')
    ) {
      this.recentlyClosed.unshift({
        id: tab.id,
        url: document.url,
        title: document.title,
        favicon: document.favicon,
        closedAt: Date.now()
      })
      if (this.recentlyClosed.length > 20) {
        this.recentlyClosed.length = 20
      }
    }

    try {
      if (tab.materialized) this.win.contentView.removeChildView(tab.view)
    } catch {
      // may not be attached
    }

    try {
      tab.releaseView()
    } catch {
      // already closed
    }

    resourceSniffer.clearResourcesForTab(closedWebContentsId)
    clearTabPreview(closedWebContentsId)
    notifyTabClosed(tabId)

    this.tabs.delete(tabId)
    detachTab(tabId)
    this.tabOrder = this.tabOrder.filter((id) => id !== tabId)
    if (tab.isIncognito) {
      noteIncognitoTabClosed()
    }

    if (this.tabOrder.length === 0) {
      this.createTab()
      return
    }

    if (wasActive) {
      const prefs = getPreferences()
      const candidates = this.tabOrder.filter((id) => workspaceOf(id) === owner)
      if (!candidates.length) {
        this.createTab(undefined, { workspaceId: owner, background: false })
        return
      }
      const after = candidates.findIndex((id) => this.tabOrder.indexOf(id) >= closedIndex)
      const nextId =
        prefs.tabs.closeTabActivate === 'recent' && candidates.includes(this.lastAccessedTabId)
          ? this.lastAccessedTabId
          : after === -1
            ? candidates[candidates.length - 1]
            : candidates[prefs.tabs.closeTabActivate === 'left' ? Math.max(0, after - 1) : after]
      this.switchTab(nextId)
    } else {
      this.updateLayout()
      this.pushState()
    }
  }

  duplicateTab(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab) return
    const document = getHibernatedTabState(tabId) ?? tab
    this.createTab(document.url, { sourceId: tab.id })
  }

  closeOtherTabs(tabId: string): void {
    if (!this.tabs.has(tabId)) return
    const tabsToClose = this.tabOrder.filter((id) => {
      const tab = this.tabs.get(id)
      return id !== tabId && tab && !tab.isPinned && workspaceOf(tabId) === workspaceOf(id)
    })
    for (const id of tabsToClose) {
      this.closeTab(id)
    }
    this.switchTab(tabId)
  }

  closeTabsToRight(tabId: string): void {
    const index = this.tabOrder.indexOf(tabId)
    if (index === -1) return
    const tabsToClose = this.tabOrder
      .slice(index + 1)
      .filter((id) => !this.tabs.get(id)?.isPinned && workspaceOf(id) === workspaceOf(tabId))
    for (const id of tabsToClose) {
      this.closeTab(id)
    }
  }

  moveToWorkspace(workspaceId: string, tabId: string): boolean {
    const tab = this.tabs.get(tabId)
    if (!tab || tab.isIncognito || !addTabToWorkspace(workspaceId, tabId)) return false
    if (tabId === this.activeTabId) {
      const entered = activateOwner(tabId)
      if (entered) this.onWorkspaceEntered?.(entered)
    }
    this.uiView.webContents.send('workspace:changed')
    this.pushState()
    return true
  }

  showTabContextMenu(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab) return

    const document = getHibernatedTabState(tabId) ?? tab
    const destinations = getWorkspaceState().workspaces.filter((ws) => ws.id !== workspaceOf(tabId))
    const menu = Menu.buildFromTemplate([
      { label: '刷新', click: () => this.reload(tabId) },
      {
        label: '复制网址',
        enabled: Boolean(document.url && document.url !== 'about:blank'),
        click: () => clipboard.writeText(document.url).catch(() => {})
      },
      {
        label: '复制标题和网址',
        enabled: Boolean(document.url && document.url !== 'about:blank'),
        click: () =>
          clipboard.writeText(`${document.title || document.url}\n${document.url}`).catch(() => {})
      },
      { type: 'separator' },
      {
        label: isTabHibernated(tabId) ? '唤醒标签页' : '休眠标签页',
        enabled:
          isTabHibernated(tabId) ||
          Boolean(document.url && document.url !== 'about:blank' && !tab.isAudible),
        click: () => {
          if (isTabHibernated(tabId)) {
            wakeTab(tabId)
            this.pushState()
          } else {
            hibernateTab(tabId)
              .then(() => this.pushState())
              .catch(() => {})
          }
        }
      },
      { label: '复制标签页', click: () => this.duplicateTab(tabId) },
      {
        label: '移动到工作区',
        visible: !tab.isIncognito && destinations.length > 0,
        submenu: destinations.map((ws) => ({
          label: ws.name.replaceAll('&', '&&'),
          click: () => {
            try {
              this.moveToWorkspace(ws.id, tabId)
            } catch {
              this.uiView.webContents.send('browser:toast', {
                id: 'workspace',
                text: '移动失败，标签仍在原工作区',
                duration: 2500
              })
            }
          }
        }))
      },
      {
        label: tab.isPinned ? '取消固定' : '固定标签页',
        click: () => this.togglePin(tabId)
      },
      {
        label: tab.isMuted ? '取消静音' : '静音标签页',
        enabled: true,
        click: () => this.toggleMuteTab(tabId)
      },
      { type: 'separator' },
      {
        label: '关闭标签页',
        enabled: !tab.isPinned || !getPreferences().personal.protectPinned,
        click: () => this.closeTab(tabId)
      },
      {
        label: '关闭其他标签页',
        enabled: this.tabOrder.length > 1,
        click: () => this.closeOtherTabs(tabId)
      },
      {
        label: '关闭右侧标签页',
        enabled: this.tabOrder.indexOf(tabId) < this.tabOrder.length - 1,
        click: () => this.closeTabsToRight(tabId)
      },
      { type: 'separator' },
      {
        label: '恢复关闭的标签页',
        enabled: !this.getActiveTab()?.isIncognito && this.recentlyClosed.length > 0,
        click: () => this.restoreClosed()
      }
    ])

    menu.popup()
  }

  toggleDevTools(tabId: string): void {
    if (!getSettings().devToolsEnabled) return
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized) return

    const wc = tab.view.webContents
    if (wc.isDevToolsOpened()) {
      wc.closeDevTools()
    } else {
      wc.openDevTools()
    }
  }

  // ===== Tab switching =====

  switchTab(tabId: string): void {
    if (!this.tabs.has(tabId)) return
    if (isTabHibernated(tabId)) {
      wakeTab(tabId)
    }
    if (this.activeTabId && this.activeTabId !== tabId) {
      this.lastAccessedTabId = this.activeTabId
    }

    const oldTab = this.tabs.get(this.activeTabId)
    if (oldTab?.materialized) {
      if (oldTab.id !== tabId) {
        const previous = oldTab.view.webContents
        releaseInputAssist(previous)
        // Removing a WebContentsView can stop animation frames without sending
        // visibilitychange. Flush a pending scroll before detaching that view.
        if (
          !oldTab.isIncognito &&
          !oldTab.isNewTab &&
          !oldTab.internalPage &&
          !previous.isDestroyed()
        ) {
          previous.send('page:checkpoint-scroll')
        }
      }
      try {
        this.win.contentView.removeChildView(oldTab.view)
      } catch {
        // not attached
      }
    }

    this.activeTabId = tabId
    const entered = activateOwner(tabId)
    recordTabActive(tabId)
    const newTab = this.tabs.get(tabId)!
    if (entered && !newTab.isIncognito) this.onWorkspaceEntered?.(entered)

    applyViewBackgroundColor(newTab.view)
    newTab.view.setVisible(!newTab.isNewTab && !newTab.darkModeHiddenUntilReady)
    this.win.contentView.addChildView(newTab.view)
    this.updateLayout()

    if (this.findState && this.findState.tabId !== tabId) {
      const previous = this.tabs.get(this.findState.tabId)
      if (previous?.materialized && !previous.view.webContents.isDestroyed())
        previous.view.webContents.stopFindInPage('clearSelection')
      this.findState = null
      this.findRequestId = 0
    }

    this.pushState()
  }

  // ===== Navigation =====

  loadUrl(tabId: string, input: string, restoreScrollY = 0): void {
    const tab = this.tabs.get(tabId)
    if (!tab) return

    const classified = classifyInput(input)
    tab.waking =
      !tab.materialized && classified.type !== 'newtab' && !getInternalPageFromUrl(classified.value)
    discardHibernation(tabId)
    tab.lastScrollY = 0
    const y = safeScrollY(restoreScrollY)
    tab.restoreScroll = y ? { url: classified.value, y } : undefined
    const internalPage = getInternalPageFromUrl(classified.value)

    if (isOverlayInternalPage(internalPage)) {
      clearTabPreview(tab.view.webContents.id)
      tab.isNewTab = false
      tab.internalPage = internalPage
      tab.url = `zhi://${internalPage}`
      tab.title = INTERNAL_PAGE_TITLES[internalPage]
      tab.favicon = NEW_TAB_FAVICON
      tab.error = null
      tab.isLoading = false
      tab.darkModeHiddenUntilReady = false
      tab.view.webContents.stop()
      tab.view.setVisible(false)
      applyViewBackgroundColor(tab.view)
      this.updateLayout()
      this.pushState()
      return
    }

    if (classified.type === 'newtab') {
      this.showNewTab(tab)
      return
    }

    tab.isNewTab = false
    tab.internalPage = ''
    tab.error = null
    tab.favicon = ''
    tab.url = classified.value
    clearTabPreview(tab.view.webContents.id)
    tab.wwwFallback = undefined
    this.prepareDarkModeForNavigation(tab)
    tab.view.webContents.loadURL(classified.value).catch(() => {
      /* Navigation errors are handled by the WebContents events. */
    })
    this.pushState()
  }

  private showNewTab(tab: ManagedTab): void {
    clearTabPreview(tab.view.webContents.id)
    tab.isNewTab = true
    tab.url = 'zhi://newtab'
    tab.title = '新标签页'
    tab.favicon = NEW_TAB_FAVICON
    tab.error = null
    tab.internalPage = ''
    tab.isLoading = false
    tab.darkModeHiddenUntilReady = false
    tab.view.webContents.stop()
    tab.view.setVisible(false)
    applyViewBackgroundColor(tab.view)
    this.updateLayout()
    this.pushState()
  }

  async suspendTab(tabId: string): Promise<void> {
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized) return
    const view = tab.view
    const contents = view.webContents
    clearTabPreview(contents.id)
    resourceSniffer.clearResourcesForTab(contents.id)
    releaseInputAssist(contents)
    if (this.win.contentView.children.includes(view)) this.win.contentView.removeChildView(view)
    if (this.findState?.tabId === tab.id) {
      this.findState = null
      this.findRequestId = 0
    }
    tab.isLoading = tab.isAudible = tab.darkModeHiddenUntilReady = tab.waking = false
    tab.canGoBack = tab.canGoForward = false
    tab.releaseView()
    this.updateLayout()
    this.pushState()
  }

  goBack(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (tab?.materialized && tab.view.webContents.navigationHistory.canGoBack()) {
      tab.isNewTab = false
      tab.internalPage = ''
      tab.error = null
      this.prepareDarkModeForNavigation(tab)
      tab.view.webContents.navigationHistory.goBack()
    }
  }

  goForward(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (tab?.materialized && tab.view.webContents.navigationHistory.canGoForward()) {
      tab.isNewTab = false
      tab.internalPage = ''
      tab.error = null
      this.prepareDarkModeForNavigation(tab)
      tab.view.webContents.navigationHistory.goForward()
    }
  }

  reload(tabId: string): void {
    if (isTabHibernated(tabId)) {
      wakeTab(tabId)
      return
    }
    const tab = this.tabs.get(tabId)
    if (tab) {
      if (tab.error) {
        this.retryLoad(tabId)
        return
      }
      tab.wwwFallback = undefined
      if (tab.isNewTab || isOverlayInternalPage(tab.internalPage)) {
        this.updateLayout()
        this.pushState()
        return
      }
      this.prepareDarkModeForNavigation(tab)
      tab.view.webContents.reload()
      this.pushState()
    }
  }

  stop(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (tab?.materialized) {
      tab.view.webContents.stop()
    }
  }

  retryLoad(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized || !tab.error) return
    const url = tab.error.url || tab.url
    tab.error = null
    tab.wwwFallback = undefined
    this.prepareDarkModeForNavigation(tab)
    tab.view.webContents.loadURL(url).catch(() => {
      /* Navigation errors are handled by the WebContents events. */
    })
    this.pushState()
  }

  // ===== Zoom =====

  zoomIn(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized) return
    tab.zoomFactor = Math.min(tab.zoomFactor + 0.1, 3.0)
    tab.view.webContents.setZoomFactor(tab.zoomFactor)
    this.pushState()
  }

  zoomOut(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized) return
    tab.zoomFactor = Math.max(tab.zoomFactor - 0.1, 0.3)
    tab.view.webContents.setZoomFactor(tab.zoomFactor)
    this.pushState()
  }

  zoomReset(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized) return
    tab.zoomFactor = 1.0
    tab.view.webContents.setZoomFactor(1.0)
    this.pushState()
  }

  // ===== Pin =====

  togglePin(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab) return
    if (tab.isPinned) {
      this.unpinTab(tabId)
    } else {
      this.pinTab(tabId)
    }
  }

  pinTab(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab || tab.isPinned) return
    tab.isPinned = true

    this.tabOrder = this.tabOrder.filter((id) => id !== tabId)
    const firstUnpinnedIdx = this.tabOrder.findIndex((id) => !this.tabs.get(id)?.isPinned)
    this.tabOrder.splice(
      firstUnpinnedIdx === -1 ? this.tabOrder.length : firstUnpinnedIdx,
      0,
      tabId
    )
    this.pushState()
  }

  unpinTab(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab || !tab.isPinned) return
    tab.isPinned = false
    this.tabOrder = this.tabOrder.filter((id) => id !== tabId)
    const firstUnpinnedIdx = this.tabOrder.findIndex((id) => !this.tabs.get(id)?.isPinned)
    this.tabOrder.splice(
      firstUnpinnedIdx === -1 ? this.tabOrder.length : firstUnpinnedIdx,
      0,
      tabId
    )
    this.pushState()
  }

  toggleMuteTab(tabId: string): void {
    const tab = this.tabs.get(tabId)
    if (!tab) return
    if (!tab.materialized) {
      tab.isMuted = !tab.isMuted
      this.pushState()
      return
    }
    const wc = tab.view.webContents
    const muted = !wc.isAudioMuted()
    wc.setAudioMuted(muted)
    tab.isMuted = muted
    tab.isAudible = wc.isCurrentlyAudible()
    this.pushState()
  }

  // ===== Move (drag reorder) =====

  moveTab(tabId: string, toIndex: number): void {
    const fromIndex = this.tabOrder.indexOf(tabId)
    const tab = this.tabs.get(tabId)
    if (fromIndex === -1 || !tab || !Number.isInteger(toIndex)) return
    // Reordering cannot unpin a tab or insert an ordinary tab into the pinned group.
    const pinned = this.tabOrder.filter((id) => this.tabs.get(id)?.isPinned).length
    const destination = tab.isPinned
      ? Math.max(0, Math.min(pinned - 1, toIndex))
      : Math.max(pinned, Math.min(this.tabOrder.length - 1, toIndex))
    if (destination === fromIndex) return
    this.tabOrder.splice(fromIndex, 1)
    this.tabOrder.splice(destination, 0, tabId)
    this.pushState()
  }

  // ===== Restore closed =====

  restoreClosed(id?: string): void {
    if (this.getActiveTab()?.isIncognito) return
    const index = id === undefined ? 0 : this.recentlyClosed.findIndex((tab) => tab.id === id)
    const item = this.recentlyClosed[index]
    if (!item) return
    this.recentlyClosed.splice(index, 1)
    try {
      this.createTab(item.url)
    } catch (error) {
      this.recentlyClosed.splice(index, 0, item)
      this.pushState()
      throw error
    }
  }

  // ===== Find in page =====

  findStart(
    tabId: string,
    text: string,
    options?: { forward?: boolean; matchCase?: boolean }
  ): void {
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized || tabId !== this.activeTabId || !text) return

    this.findMatchCase = options?.matchCase === true
    this.findState = {
      tabId,
      text,
      activeMatchOrdinal: 0,
      matches: 0
    }

    this.findRequestId = tab.view.webContents.findInPage(text, {
      forward: options?.forward !== false,
      matchCase: this.findMatchCase
    })
  }

  findNext(tabId: string, forward: boolean): void {
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized || this.findState?.tabId !== tabId) return

    this.findRequestId = tab.view.webContents.findInPage(this.findState.text, {
      forward,
      matchCase: this.findMatchCase,
      findNext: true
    })
  }

  findStop(tabId: string, action: 'clearSelection' | 'keepSelection'): void {
    const tab = this.tabs.get(tabId)
    if (!tab?.materialized) return

    tab.view.webContents.stopFindInPage(action)
    if (this.findState?.tabId !== tabId) return
    this.findState = null
    this.findRequestId = 0
    this.pushState()
  }

  // ===== Layout =====

  setUiHeight(height: number): void {
    this.setLayout({ uiViewHeight: height, pageTop: height })
  }

  setLayout(layout: BrowserLayout): void {
    if (!this.isWindowAlive() || !this.isViewAlive(this.uiView)) return
    const uiViewWidth = layout.uiViewWidth ?? null
    if (
      this.uiViewHeight === layout.uiViewHeight &&
      this.uiViewWidth === uiViewWidth &&
      this.pageTop === layout.pageTop
    ) {
      return
    }
    this.uiViewHeight = layout.uiViewHeight
    this.uiViewWidth = uiViewWidth
    this.pageTop = layout.pageTop
    this.updateLayout()
  }

  updateLayout(): void {
    if (!this.isWindowAlive() || !this.isViewAlive(this.uiView)) return

    let width = 0
    let height = 0
    try {
      ;({ width, height } = this.win.getContentBounds())
    } catch {
      return
    }

    const activeTab = this.tabs.get(this.activeTabId)
    const usesRendererOverlay = Boolean(
      !activeTab?.materialized ||
      activeTab.isNewTab ||
      activeTab?.url === 'zhi://newtab' ||
      isOverlayInternalPage(activeTab?.internalPage || '')
    )
    const uiHeight = usesRendererOverlay ? height : Math.max(0, Math.min(this.uiViewHeight, height))
    const uiWidth =
      this.uiViewWidth === null ? width : Math.max(0, Math.min(this.uiViewWidth, width))
    try {
      this.uiView.setBounds({ x: 0, y: 0, width: uiWidth, height: uiHeight })
    } catch {
      return
    }

    if (activeTab?.materialized && this.isViewAlive(activeTab.view)) {
      const pageHeight = Math.max(0, height - this.pageTop)
      const pageBounds = {
        x: 0,
        y: this.pageTop,
        width,
        height: pageHeight
      }
      try {
        activeTab.view.setBounds(this.pageBoundsProvider?.(pageBounds) || pageBounds)
        activeTab.view.setVisible(!usesRendererOverlay && !activeTab.darkModeHiddenUntilReady)
      } catch {
        return
      }
    }

    const container = this.win.contentView
    if (this.pageTop === 0 || this.modalOverlayActive) {
      try {
        // Reordering an attached view preserves keyboard focus and the current IME composition.
        if (container.children.at(-1) !== this.uiView) container.addChildView(this.uiView)
      } catch {
        /* window/view may have been destroyed while the overlay state changed */
      }
    } else if (container.children[0] !== this.uiView) {
      // Only the shell extends down the left edge in vertical mode. Keep live page views above it.
      container.addChildView(this.uiView, 0)
    }
  }

  setModalOverlayActive(active: boolean): void {
    if (!this.isWindowAlive() || !this.isViewAlive(this.uiView)) return
    if (active === this.modalOverlayActive) return
    this.modalOverlayActive = active
    this.updateLayout()
  }

  private isWindowAlive(): boolean {
    try {
      return Boolean(this.win) && !this.win.isDestroyed()
    } catch {
      return false
    }
  }

  private isViewAlive(view: WebContentsView | null | undefined): boolean {
    try {
      if (!view) return false
      return !view.webContents.isDestroyed()
    } catch {
      return false
    }
  }

  // ===== Cleanup =====

  destroyAll(): void {
    for (const [, tab] of this.tabs) {
      if (!tab.materialized) continue
      const wc = tab.view.webContents
      if (!wc.isDestroyed()) {
        clearTabPreview(wc.id)
        resourceSniffer.clearResourcesForTab(wc.id)
      }
      notifyTabClosed(tab.id)
      try {
        if (tab.materialized) this.win.contentView.removeChildView(tab.view)
      } catch {
        /* ignore */
      }
      try {
        tab.releaseView()
      } catch {
        /* ignore */
      }
      if (tab.isIncognito) {
        noteIncognitoTabClosed()
      }
    }
    this.tabs.clear()
    this.tabOrder = []
  }

  // ===== Session data for persistence =====

  rememberScroll(source: Electron.WebContents, y: number): boolean {
    const tab = [...this.tabs.values()].find(
      (item) => item.materialized && item.view.webContents === source
    )
    if (
      !tab ||
      tab.isIncognito ||
      tab.internalPage ||
      tab.isNewTab ||
      tab.error ||
      tab.url !== source.getURL() ||
      tab.restoreScroll ||
      getHibernatedTabState(tab.id)
    )
      return false
    const position = safeScrollY(y)
    if (position === (tab.lastScrollY ?? 0)) return false
    tab.lastScrollY = position
    const prefs = getPreferences()
    return (
      prefs.startup.behavior === 'restoreSession' || (tab.isPinned && prefs.personal.keepPinned)
    )
  }

  getSessionData(): PersistedSession {
    const prefs = getPreferences()
    const restoreAll = prefs.startup.behavior === 'restoreSession'
    const entries = this.tabOrder
      .map((id) => {
        const tab = this.tabs.get(id)
        const document = getHibernatedTabState(id) ?? tab
        if (
          !tab ||
          !document ||
          (!restoreAll && !(prefs.personal.keepPinned && tab.isPinned)) ||
          tab.isIncognito ||
          document.url === 'about:blank' ||
          document.url.startsWith('data:')
        ) {
          return null
        }
        return {
          id,
          url: document.url,
          title: document.title,
          isPinned: tab.isPinned,
          workspaceId: workspaceOf(id),
          scrollY: safeScrollY(
            getHibernatedTabState(id)?.scrollY ?? tab.restoreScroll?.y ?? tab.lastScrollY
          )
        }
      })
      .filter((entry): entry is NonNullable<typeof entry> => entry !== null)

    const activeIndex = Math.max(
      0,
      entries.findIndex((entry) => entry.id === this.activeTabId)
    )
    return {
      version: 4,
      tabs: entries,
      activeIndex,
      activeWorkspaceId: entries[activeIndex]?.workspaceId ?? getActiveWorkspace().id
    }
  }

  private insertTabId(id: string, isPinned: boolean, insertMode: 'afterCurrent' | 'atEnd'): void {
    if (isPinned) {
      const firstUnpinnedIdx = this.tabOrder.findIndex((tabId) => !this.tabs.get(tabId)?.isPinned)
      this.tabOrder.splice(firstUnpinnedIdx === -1 ? this.tabOrder.length : firstUnpinnedIdx, 0, id)
      return
    }

    const firstUnpinnedIdx = this.tabOrder.findIndex((tabId) => !this.tabs.get(tabId)?.isPinned)
    const unpinnedStart = firstUnpinnedIdx === -1 ? this.tabOrder.length : firstUnpinnedIdx
    if (insertMode === 'afterCurrent' && this.activeTabId) {
      const activeIndex = this.tabOrder.indexOf(this.activeTabId)
      if (activeIndex >= unpinnedStart) {
        this.tabOrder.splice(activeIndex + 1, 0, id)
        return
      }
    }
    this.tabOrder.push(id)
  }

  private renderErrorPage(
    url: string,
    errorCode: number,
    errorDescription: string,
    crashed = false
  ): string {
    const escapedUrl = escapeHtml(url)
    const escapedDescription = escapeHtml(errorDescription)
    const title = crashed ? '网页已停止运行' : '无法访问此页面'
    const hint = crashed ? '重新加载可恢复此网页。' : '请检查网址是否正确，或稍后重试。'
    return `<!DOCTYPE html><html><head><meta charset="utf-8"><title>${title}</title><style>
body{font-family:system-ui,-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;background:#191b20;color:#d8dae0;display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0}
.error-page{max-width:460px;padding:40px}
h1{font-size:18px;font-weight:500;margin:0 0 8px;color:#d8dae0}
p{font-size:13px;color:#9498a3;line-height:1.6;margin:8px 0}
.error-details{margin-top:16px;padding:12px 14px;background:#282b33;border:1px solid rgba(255,255,255,.06);border-radius:6px;color:#9498a3;font:12px ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;word-break:break-all}
.actions{display:flex;gap:10px;margin-top:24px}
button{height:28px;padding:0 14px;border-radius:6px;border:1px solid rgba(255,255,255,.12);background:transparent;color:#d8dae0;cursor:pointer}
button.primary{border-color:#5a7fbf;background:#5a7fbf;color:#fff}
button:hover{background:#2a2d36}
button.primary:hover{background:#4d6faa}
</style></head><body><main class="error-page">
<h1>${title}</h1>
<p>${hint}</p>
<div class="error-details">${escapedUrl}<br>错误代码：${errorCode}<br>${escapedDescription}</div>
<div class="actions"><button class="primary" data-retry-url="${escapedUrl}" onclick="location.replace(this.dataset.retryUrl)">重新加载</button><button onclick="history.back()">返回上一页</button></div>
</main></body></html>`
  }

  // ===== Private: event binding =====

  private bindWebContentsEvents(tab: ManagedTab, view: WebContentsView): void {
    const wc = view.webContents
    let loadBegan: number | undefined
    let visitId: string | undefined
    let lastErrorKey = ''
    let lastErrorAt = 0
    let showingCrashPage = false
    let requestedNavigation = ''
    // Internal pages are rendered by the UI shell. The hidden page may still
    // emit events from a cancelled request; it must not overwrite shell state.
    const staleView = (): boolean =>
      !tab.materialized || tab.view !== view || this.tabs.get(tab.id) !== tab
    const isInternalSurface = (): boolean =>
      staleView() || tab.isNewTab || isOverlayInternalPage(tab.internalPage)

    wc.on('did-start-loading', () => {
      if (isInternalSurface()) return
      if (!tab.isIncognito && !tab.error) loadBegan = startLoadMeasurement()
      this.prepareDarkModeForNavigation(tab)
      tab.isLoading = true
      if (tab.internalPage !== 'settings') {
        tab.isNewTab = false
      }
      this.uiView.webContents.send('browser:hover-url', '')
      this.updatePageHoverUrl(tab, '')
      this.pushState()
    })

    wc.on('did-stop-loading', () => {
      if (isInternalSurface()) return
      tab.isLoading = false
      tab.waking = false
      if (!tab.isIncognito && !tab.error) finishLoadMeasurement(loadBegan)
      loadBegan = undefined
      tab.canGoBack = wc.navigationHistory.canGoBack()
      tab.canGoForward = wc.navigationHistory.canGoForward()
      this.revealAfterDarkModeNavigation(tab)
      this.pushState()
    })

    let focusedVideo = false
    const exitVideo = (): void => {
      if (!focusedVideo) return
      focusedVideo = false
      this.onVideoFullscreen?.(false)
    }
    wc.on('enter-html-full-screen', () => {
      if (tab.id !== this.activeTabId || tab.isIncognito) return
      const host = hostname(wc.getURL())
      const rule = host && getRule('fullscreen', host)
      if (rule) {
        focusedVideo = true
        this.onVideoFullscreen?.(true)
        recordRule(rule)
      }
    })
    wc.on('leave-html-full-screen', exitVideo)
    wc.once('destroyed', exitVideo)
    wc.on('did-finish-load', () => {
      if (isInternalSurface()) return
      const scroll = tab.restoreScroll
      tab.restoreScroll = undefined
      if (scroll && wc.getURL() === scroll.url) {
        tab.lastScrollY = scroll.y
        wc.executeJavaScriptInIsolatedWorld(752, [
          { code: `window.scrollTo({ top: ${scroll.y}, behavior: 'instant' })` }
        ]).catch(() => {})
      }
      updateHistory(visitId, wc.getTitle(), tab.favicon)
      if (tab.isIncognito || tab.error || wc.isDestroyed()) return
      const frame = wc.mainFrame
      const url = wc.getURL()
      const runRules = (): void => {
        if (wc.isDestroyed() || wc.mainFrame !== frame || wc.getURL() !== url || tab.error) return
        void applyPageRules(wc, {
          active: () => this.activeTabId === tab.id,
          pin: () => this.pinTab(tab.id),
          zoom: (factor) => {
            wc.setZoomFactor(factor)
            tab.zoomFactor = factor
            this.pushState()
          },
          notify: () => {
            if (!this.uiView.webContents.isDestroyed())
              this.uiView.webContents.send('reader:modes-changed')
          }
        }).catch(() => {})
      }
      // Chromium 156 emits did-finish-load just before isLoadingMainFrame clears.
      if (wc.isLoadingMainFrame()) wc.once('did-stop-loading', runRules)
      else runRules()
    })

    wc.on('did-start-navigation', (_event, url, isInPlace, isMainFrame) => {
      if (!isMainFrame || isInternalSurface()) return
      clearTabPreview(wc.id)
      if (!isInPlace && !url.startsWith('data:')) {
        requestedNavigation = url
        lastErrorKey = ''
        if (tab.wwwFallback?.target !== url) tab.wwwFallback = undefined
      }
      this.prepareDarkModeForNavigation(tab, !isInPlace)
    })

    wc.on('dom-ready', () => {
      if (isInternalSurface()) return
      this.revealAfterDarkModeNavigation(tab)
    })

    wc.on('focus', () => {
      if (tab.id === this.activeTabId) {
        this.onPageFocus?.()
      }
    })

    wc.on('did-navigate', (_event, url) => {
      if (isInternalSurface()) return
      if (tab.internalPage === 'settings') {
        tab.isLoading = false
        tab.isNewTab = false
        tab.url = 'zhi://settings'
        tab.title = INTERNAL_PAGE_TITLES.settings
        this.pushState()
        return
      }
      if (!url.startsWith('data:')) {
        showingCrashPage = false
        tab.wwwFallback = undefined
      }
      if (url.startsWith('data:text/html') && tab.error) {
        tab.isLoading = false
        this.pushState()
        return
      }
      tab.lastScrollY = 0
      tab.url = url
      tab.error = null
      tab.canGoBack = wc.navigationHistory.canGoBack()
      tab.canGoForward = wc.navigationHistory.canGoForward()
      tab.isNewTab = url === 'about:blank'
      tab.view.setVisible(!tab.isNewTab && !tab.darkModeHiddenUntilReady)
      this.updateLayout()
      this.pushState()

      visitId = tab.isIncognito ? undefined : addHistory(url, wc.getTitle())
    })

    wc.on('did-navigate-in-page', (_event, url, isMainFrame) => {
      if (isInternalSurface()) return
      if (isMainFrame) {
        tab.url = url
        tab.canGoBack = wc.navigationHistory.canGoBack()
        tab.canGoForward = wc.navigationHistory.canGoForward()
        this.pushState()
      }
    })

    wc.on('page-title-updated', (_event, title) => {
      if (isInternalSurface()) return
      tab.title =
        tab.internalPage === 'settings' ? INTERNAL_PAGE_TITLES.settings : title || tab.title
      this.pushState()

      updateHistory(visitId, tab.title, tab.favicon)
    })

    wc.on('page-favicon-updated', (_event, favicons) => {
      if (isInternalSurface()) return
      if (favicons && favicons.length > 0) {
        tab.favicon = favicons[0]
        this.pushState()
        updateHistory(visitId, tab.title, tab.favicon)
      }
    })

    const showError = (
      url: string,
      errorCode: number,
      errorDescription: string,
      crashed = false
    ): void => {
      visitId = undefined
      if (!tab.isIncognito) countFailure(crashed)
      tab.error = { url, errorCode, errorDescription }
      tab.isLoading = false
      tab.url = url
      tab.isNewTab = false
      this.pushState()
      wc.loadURL(
        'data:text/html;charset=utf-8,' +
          encodeURIComponent(this.renderErrorPage(url, errorCode, errorDescription, crashed))
      ).catch(() => {})
    }

    wc.on('render-process-gone', (_event, details) => {
      if (details.reason === 'clean-exit' || isInternalSurface() || showingCrashPage) return
      const url = tab.error?.url || tab.url
      if (!url || url === 'about:blank' || url.startsWith('data:')) return
      // A tab closing normally is removed before this task. Avoid opening another
      // renderer if the target has since disappeared or the user already navigated.
      setImmediate(() => {
        if (
          this.tabs.get(tab.id) !== tab ||
          wc.isDestroyed() ||
          !wc.isCrashed() ||
          isInternalSurface() ||
          tab.url !== url
        )
          return
        showingCrashPage = true
        showError(url, details.exitCode, `网页进程已退出（${details.reason}）`, true)
      })
    })

    const handleLoadError = (
      _event: Electron.Event,
      errorCode: number,
      errorDescription: string,
      validatedURL: string,
      isMainFrame: boolean
    ): void => {
      if (!isMainFrame || errorCode === -3 || isInternalSurface()) return
      if (!validatedURL || validatedURL === 'about:blank' || validatedURL.startsWith('data:')) {
        return
      }

      const errorKey = `${validatedURL}:${errorCode}`
      const now = Date.now()
      if (lastErrorKey === errorKey && now - lastErrorAt < 500) return
      lastErrorKey = errorKey
      lastErrorAt = now

      if (tab.wwwFallback) {
        const original = tab.wwwFallback.original
        if (validatedURL !== original.url)
          showError(original.url, original.errorCode, original.errorDescription)
        return
      }
      const fallbackUrl = getWwwFallbackUrl(validatedURL, errorCode)
      if (fallbackUrl && fallbackUrl === getWwwFallbackUrl(requestedNavigation, errorCode)) {
        tab.wwwFallback = {
          target: fallbackUrl,
          original: { url: validatedURL, errorCode, errorDescription }
        }
        wc.loadURL(fallbackUrl).catch(() => {
          /* The failure event restores the original address. */
        })
        return
      }

      showError(validatedURL, errorCode, errorDescription)
    }

    wc.on('did-fail-load', handleLoadError)
    wc.on(
      'did-fail-provisional-load',
      (event, errorCode, errorDescription, validatedURL, isMainFrame) => {
        handleLoadError(event, errorCode, errorDescription, validatedURL, isMainFrame)
      }
    )

    wc.on('found-in-page', (_event, result) => {
      if (this.findState?.tabId === tab.id && result.requestId === this.findRequestId) {
        this.findState.activeMatchOrdinal = result.activeMatchOrdinal
        this.findState.matches = result.matches
        this.uiView.webContents.send('browser:find-result', {
          activeMatchOrdinal: result.activeMatchOrdinal,
          matches: result.matches
        })
        this.pushState()
      }
    })

    wc.on('zoom-changed', (_event, zoomDirection) => {
      if (staleView()) return
      if (zoomDirection === 'in') {
        this.zoomIn(tab.id)
      } else {
        this.zoomOut(tab.id)
      }
      this.uiView.webContents.send('browser:toast', {
        id: 'zoom',
        text: `缩放：${Math.round(tab.zoomFactor * 100)}%`,
        duration: 2000
      })
    })

    wc.on('audio-state-changed', () => {
      if (
        staleView() ||
        wc.isDestroyed() ||
        (tab.isAudible === wc.isCurrentlyAudible() && tab.isMuted === wc.isAudioMuted())
      )
        return
      tab.isAudible = wc.isCurrentlyAudible()
      tab.isMuted = wc.isAudioMuted()
      this.pushState()
    })

    wc.on('update-target-url', (_event, url) => {
      if (staleView()) return
      this.uiView.webContents.send('browser:hover-url', url)
      this.updatePageHoverUrl(tab, url)
    })

    wc.on('before-input-event', (event, input) => {
      if (dispatchAppShortcut(input, wc)) {
        event.preventDefault()
      }
    })
  }

  private prepareDarkModeForNavigation(tab: ManagedTab, hideUntilReady = true): void {
    const enabled = getPreferences().webDarkMode
    applyViewBackgroundColor(tab.view)
    if (enabled) {
      if (hideUntilReady) {
        tab.darkModeHiddenUntilReady = true
        tab.view.setVisible(false)
      }
    } else {
      tab.darkModeHiddenUntilReady = false
      tab.view.setVisible(true)
    }
  }

  private revealAfterDarkModeNavigation(tab: ManagedTab): void {
    const enabled = getPreferences().webDarkMode
    if (enabled) {
      const contents = tab.view.webContents
      const url = contents.getURL()
      syncPageDarkMode(contents)
        .then(() => {
          if (
            contents.isDestroyed() ||
            this.tabs.get(tab.id) !== tab ||
            tab.isNewTab ||
            tab.internalPage ||
            contents.getURL() !== url
          )
            return
          tab.darkModeHiddenUntilReady = false
          if (tab.id === this.activeTabId) this.updateLayout()
        })
        .catch(() => {
          /* a later dom-ready or did-stop-loading event can reveal the view */
        })
    } else {
      tab.darkModeHiddenUntilReady = false
      tab.view.setVisible(true)
    }
  }

  private updatePageHoverUrl(tab: ManagedTab, url: string): void {
    const script = `
      (() => {
        const id = 'zhi-hover-url-overlay'
        const value = ${JSON.stringify(url)}
        let overlay = document.getElementById(id)

        if (!value) {
          overlay?.remove()
          return
        }

        const parent = document.body || document.documentElement
        if (!parent) return

        if (!overlay) {
          overlay = document.createElement('div')
          overlay.id = id
          overlay.className = 'hover-url-overlay'
          parent.appendChild(overlay)
        }

        overlay.textContent = value
        const style = overlay.style
        style.position = 'fixed'
        style.left = '0'
        style.bottom = '0'
        style.zIndex = '2147483647'
        style.maxWidth = '60vw'
        style.padding = '4px 10px'
        style.overflow = 'hidden'
        style.color = '#d8dae0'
        style.background = 'rgba(32, 34, 40, 0.96)'
        style.border = '1px solid rgba(255, 255, 255, 0.14)'
        style.borderRadius = '0 6px 0 0'
        style.boxShadow = '0 4px 12px rgba(0, 0, 0, 0.35)'
        style.font = '13px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif'
        style.textOverflow = 'ellipsis'
        style.whiteSpace = 'nowrap'
        style.pointerEvents = 'none'
      })()
    `

    tab.view.webContents.executeJavaScript(script, true).catch(() => {
      /* page may be navigating or unavailable */
    })
  }

  performAction(action: ActionId, tabId = this.activeTabId): void {
    const tab = this.tabs.get(tabId)
    if (!tab || this.activeTabId !== tabId) return
    if (action === 'duplicate') return this.duplicateTab(tabId)
    if (action === 'mute') return this.toggleMuteTab(tabId)
    if (action === 'pin') return this.togglePin(tabId)
    if (action === 'clean') {
      if (/^https?:/i.test(tab.url)) void clipboard.writeText(cleanAddress(tab.url)).catch(() => {})
      return
    }
    if (action === 'reopenTab' && tab.isIncognito) return
    executeGestureAction(
      action,
      () => this.getActiveTabView(),
      () => {
        this.openFromActive()
        this.uiView.webContents.send('browser:focus-address-bar')
      },
      () => this.closeTab(tabId),
      () => this.restoreClosed()
    )
  }

  private setupContextMenu(tab: ManagedTab, view: WebContentsView): void {
    view.webContents.on('context-menu', (_event, params) => {
      const menuItems: MenuItemConstructorOptions[] = []

      const prefs = getPreferences()
      for (const action of prefs.personal.menu) {
        const enabled =
          action === 'goBack'
            ? view.webContents.navigationHistory.canGoBack()
            : action === 'goForward'
              ? view.webContents.navigationHistory.canGoForward()
              : action === 'closeTab'
                ? !tab.isPinned || !prefs.personal.protectPinned
                : action === 'reopenTab'
                  ? !tab.isIncognito && this.recentlyClosed.length > 0
                  : true
        menuItems.push({
          label: menuActions[action],
          enabled,
          click: () => this.performAction(action, tab.id)
        })
      }
      if (menuItems.length) menuItems.push({ type: 'separator' })

      const pageTabIsHibernated = isTabHibernated(tab.id)
      menuItems.push(
        {
          label: pageTabIsHibernated ? '唤醒当前标签页' : '休眠当前标签页',
          enabled:
            pageTabIsHibernated || Boolean(tab.url && tab.url !== 'about:blank' && !tab.isAudible),
          click: () => {
            if (isTabHibernated(tab.id)) {
              wakeTab(tab.id)
              this.pushState()
            } else {
              hibernateTab(tab.id)
                .then(() => this.pushState())
                .catch(() => {})
            }
          }
        },
        { type: 'separator' }
      )

      if (params.linkURL) {
        menuItems.push(
          {
            label: '在新标签页打开',
            click: () => this.createTab(params.linkURL, { sourceId: tab.id })
          },
          {
            label: '在右侧分屏打开',
            enabled: !tab.isIncognito,
            click: () => {
              if (!tab.isIncognito && tab.id === this.activeTabId)
                this.uiView.webContents.send('splitView:openFromMenu', params.linkURL, tab.id)
            }
          },
          {
            label: '复制链接',
            click: () => {
              void clipboard.writeText(params.linkURL).catch(() => {})
            }
          },
          { type: 'separator' }
        )
      }

      if (params.hasImageContents && params.srcURL) {
        menuItems.push(
          {
            label: '复制图片',
            click: () => {
              try {
                tab.view.webContents.copyImageAt(params.x, params.y)
              } catch {
                /* ignore copy failures */
              }
            }
          },
          {
            label: '保存图片',
            click: () => tab.view.webContents.downloadURL(params.srcURL)
          },
          { type: 'separator' }
        )
      }

      if (params.isEditable) {
        menuItems.push(
          { label: '剪切', role: 'cut' },
          { label: '复制', role: 'copy' },
          { label: '粘贴', role: 'paste' },
          { label: '全选', role: 'selectAll' }
        )
      } else {
        menuItems.push(
          { label: '复制', role: 'copy', enabled: Boolean(params.selectionText) },
          { label: '粘贴', role: 'paste', enabled: false },
          { label: '全选', role: 'selectAll' }
        )
      }

      if (params.selectionText && params.formControlType !== 'input-password') {
        menuItems.push(
          { type: 'separator' },
          {
            label: '搜索所选文字',
            click: () => {
              this.createTab(getSearchUrl(params.selectionText.slice(0, 2048)), {
                sourceId: tab.id
              })
            }
          }
        )
      }
      if (
        params.selectionText &&
        prefs.ai.enabled &&
        !tab.isIncognito &&
        params.formControlType !== 'input-password'
      ) {
        menuItems.push(
          { type: 'separator' },
          {
            label: '基于选中文字追问',
            click: () => {
              if (this.activeTabId === tab.id) this.onAIAction?.('ask-selection')
            }
          },
          {
            label: '用 AI 解释',
            click: () => {
              this.onAIAction?.('explain-selection')
            }
          },
          {
            label: '用 AI 翻译',
            click: () => {
              this.onAIAction?.('translate-selection')
            }
          },
          {
            label: '用 AI 总结',
            click: () => {
              this.onAIAction?.('summarize-selection')
            }
          }
        )
      }

      if (getSettings().devToolsEnabled) {
        menuItems.push({
          type: 'separator'
        })
        menuItems.push({
          label: '检查元素',
          click: () => {
            tab.view.webContents.inspectElement(params.x, params.y)
          }
        })
      }

      const menu = Menu.buildFromTemplate(menuItems)
      menu.popup()
    })
  }

  private pushState(): void {
    this.onStateChange()
  }
}
