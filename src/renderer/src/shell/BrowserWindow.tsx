import TabStrip from './TabStrip'
import { reportUIError } from '../reportError'
import { useLocalClicks } from '../shell/useLocalClicks'
import { useBrowserState } from '../shell/useBrowserState'
import type { ProxyStatus } from '../../../main/proxy/types'
import { useTabTools } from '../shell/TabTools'
import { resolveAddressCommand } from '../pages/commands/store'
import { useState, useEffect, useRef, useCallback, useLayoutEffect, lazy, Suspense } from 'react'
import { createPortal } from 'react-dom'
import {
  BOOKMARK_BAR_HEIGHT,
  DENSITY_VALUES,
  ERROR_BAR_HEIGHT,
  FIND_BAR_HEIGHT,
  fitSidebar
} from '../../../shared/uiScale'
import {
  ChromeIcon,
  SiteIcon,
  TabSearch,
  ToolButton,
  type ToolAction
} from '../components/ChromeTools'
import { NewTabPage } from '../pages/newtab/NewTabPage'
import type {
  DownloadItem,
  BrowserSettings,
  BookmarkItem,
  HistoryItem,
  AdBlockState,
  AdBlockCurrentSite
} from '../../../shared/types'
import { AddressBar } from './AddressBar'
import { defaultPersonalization, aliasUrl } from '../../../shared/personalization'
import {
  useAppearance,
  THEMES,
  readUiVisualMode,
  UI_VISUAL_MODE_STORAGE_KEY,
  type ThemeId,
  type UiVisualMode
} from '../shell/appearance'
import { type SidePanelType } from '../../../shared/types'
import {
  isSidePanelType,
  getSuperMenuPageFromUrl,
  type ToastTone,
  type ToastMessage,
  type LocalToastMessage,
  type WebPanelItem
} from '../shell/surfaces'
import {
  SearchEngineDropdown,
  hasSearchPlaceholder,
  buildQuickSearchUrl,
  getQuickSearchEngines
} from '../shell/QuickSearch'
const PanelHost = lazy(() => import('../panels/PanelHost'))

interface AddressSuggestion {
  type: 'default' | 'bookmark' | 'history' | 'tab'
  tabId?: string
  title: string
  url: string
  favicon?: string
}

interface PasswordSavePrompt {
  token: string
  url: string
  username: string
  existing: boolean
}

interface PasswordFillPrompt {
  url: string
  webContentsId: number
  entries: Array<{ id: string; username: string }>
}

interface ToolbarExtensionInfo {
  id: string
  name: string
  version: string
  description: string
  enabled: boolean
  url: string
  icons: Record<string, string>
  hasPopup: boolean
  hasOptions: boolean
  popupUrl: string
  optionsUrl: string
}

export default function BrowserWindow(): React.ReactElement {
  const [browserState] = useBrowserState()
  const [inputUrl, setInputUrl] = useState('')
  const [activePanel, setActivePanel] = useState<SidePanelType | null>(null)
  const [settings, setSettings] = useState<BrowserSettings | null>(null)
  useLocalClicks(!!settings?.personal.localStats)
  const [hoverUrl, setHoverUrl] = useState('')
  const [isFullscreen, setIsFullscreen] = useState(false)

  // ---------- Proxy state ----------
  const [proxyEnabled, setProxyEnabled] = useState(false)
  const [networkOnline, setNetworkOnline] = useState(navigator.onLine)

  // ---------- Quick Search states ----------
  const [quickSearchEngine, setQuickSearchEngine] = useState('google')
  const [quickSearchQuery, setQuickSearchQuery] = useState('')
  const quickSearchRef = useRef<HTMLInputElement>(null)

  // ---------- Left Web Panel states ----------
  const [webPanels, setWebPanels] = useState<WebPanelItem[]>([])
  const [activePanelId, setActivePanelId] = useState<string | null>(null)
  const [panelVisible, setPanelVisible] = useState(false)
  const [showAddPanelDialog, setShowAddPanelDialog] = useState(false)
  const [savingPanel, setSavingPanel] = useState(false)
  const [newPanelName, setNewPanelName] = useState('')
  const [newPanelUrl, setNewPanelUrl] = useState('')
  const [newPanelIcon, setNewPanelIcon] = useState('🌐')

  // ---------- Workspace / Vertical sidebar states ----------
  interface WorkspaceItem {
    id: string
    name: string
    icon: string
    color: string
    tabIds: string[]
    pinnedTabIds: string[]
    isDefault: boolean
  }
  const [tabLayoutState, setTabLayoutState] = useState<'horizontal' | 'vertical'>('horizontal')
  const [workspaces, setWorkspaces] = useState<WorkspaceItem[]>([])
  const [activeWorkspaceId, setActiveWorkspaceId] = useState('default')
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false)
  const [sidebarWidth, setSidebarWidth] = useState(240)
  const [autoCollapse, setAutoCollapse] = useState(true)
  const [isHoveringSidebar, setIsHoveringSidebar] = useState(false)
  const [showNewWorkspaceDialog, setShowNewWorkspaceDialog] = useState(false)
  const [newWorkspaceName, setNewWorkspaceName] = useState('')
  const [newWorkspaceIcon, setNewWorkspaceIcon] = useState('📁')
  const [newWorkspaceColor, setNewWorkspaceColor] = useState('#6366f1')
  const [drawer, setDrawer] = useState<'tools' | 'tabs' | 'workspaces' | 'batch' | null>(null)
  const [toolbarWidth, setToolbarWidth] = useState(0)
  const [drawerHeight, setDrawerHeight] = useState(0)
  const toolbarRef = useRef<HTMLDivElement>(null)
  const drawerRef = useRef<HTMLDivElement>(null)
  const [matchCase, setMatchCase] = useState(false)
  const [extensionsMenuOpen, setExtensionsMenuOpen] = useState(false)
  const [toolbarExtensions, setToolbarExtensions] = useState<ToolbarExtensionInfo[]>([])
  const [extensionsMenuLoading, setExtensionsMenuLoading] = useState(false)
  const [uiVisualMode, setUiVisualMode] = useState<UiVisualMode>(() => readUiVisualMode())
  const [currentTheme, setCurrentTheme] = useState<ThemeId>(() => {
    const saved = window.localStorage.getItem('zhi.theme.current')
    return (THEMES.find((theme) => theme.id === saved)?.id ?? 'ocean') as ThemeId
  })
  const sidebarHoverTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const creatingWorkspaceRef = useRef(false)

  const [bookmarks, setBookmarks] = useState<BookmarkItem[]>([])
  const [showFind, setShowFind] = useState(false)
  const [findText, setFindText] = useState('')
  const findResult =
    browserState.findState?.tabId === browserState.activeTabId &&
    browserState.findState.text === findText
      ? browserState.findState
      : null
  const [toast, setToast] = useState<LocalToastMessage | null>(null)
  const [adBlockState, setAdBlockState] = useState<AdBlockState | null>(null)
  const [currentAdBlockSite, setCurrentAdBlockSite] = useState<AdBlockCurrentSite | null>(null)
  const [isEditingAddress, setIsEditingAddress] = useState(false)
  const [addressSuggestions, setAddressSuggestions] = useState<AddressSuggestion[]>([])
  const [selectedAddressSuggestionIndex, setSelectedAddressSuggestionIndex] = useState(0)
  const [showBookmarkBar, setShowBookmarkBar] = useState(true)
  const [enteringTabIds, setEnteringTabIds] = useState<Set<string>>(new Set())
  const [loadedTabIds, setLoadedTabIds] = useState<Set<string>>(new Set())
  const [webDarkMode, setWebDarkMode] = useState(false)
  const [isTranslating, setIsTranslating] = useState(false)
  const [readerActive, setReaderActive] = useState(false)
  const [readerAvailable, setReaderAvailable] = useState(false)
  const [snifferCounts, setSnifferCounts] = useState<Record<number, number>>({})
  const [splitViewActive, setSplitViewActive] = useState(false)
  const [splitOpening, setSplitOpening] = useState(false)
  const splitRequest = useRef(0)
  const [splitViewInput, setSplitViewInput] = useState('')
  const [passwordSavePrompt, setPasswordSavePrompt] = useState<PasswordSavePrompt | null>(null)
  const [passwordFillPrompt, setPasswordFillPrompt] = useState<PasswordFillPrompt | null>(null)
  const addressBarWrapperRef = useRef<HTMLDivElement>(null)
  const urlInputRef = useRef<HTMLInputElement>(null)
  const findInputRef = useRef<HTMLInputElement>(null)
  const toastTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const knownTabIdsRef = useRef<Set<string>>(new Set())
  const loadingTabIdsRef = useRef<Set<string>>(new Set())
  const themeBtnRef = useRef<HTMLButtonElement>(null)

  const activeTab = browserState.tabs.find((t) => t.id === browserState.activeTabId)
  const navigateFromHome = useCallback(
    (url: string) => void window.api.loadUrl(browserState.activeTabId, url),
    [browserState.activeTabId]
  )
  const activeWorkspace = workspaces.find((workspace) => workspace.id === activeWorkspaceId)
  const visibleTabs = (() => {
    if (!activeWorkspace) return browserState.tabs
    const assignedTabs = browserState.tabs.filter((tab) => tab.workspaceId === activeWorkspaceId)
    if (activeTab && !assignedTabs.some((tab) => tab.id === activeTab.id)) {
      return [activeTab, ...assignedTabs]
    }
    return assignedTabs
  })()

  const showToast = useCallback((text: string, tone: ToastTone = 'success', duration = 2200) => {
    setToast({ id: `${Date.now()}`, text, duration, tone })
    if (toastTimer.current) clearTimeout(toastTimer.current)
    toastTimer.current = setTimeout(() => setToast(null), duration)
  }, [])

  const handleThemeChange = useCallback((themeId: ThemeId): void => {
    setCurrentTheme(themeId)
    document.documentElement.setAttribute('data-app-theme', themeId)
    window.localStorage.setItem('zhi.theme.current', themeId)
  }, [])

  const handleToggleUiVisualMode = useCallback((): void => {
    setUiVisualMode((current) => (current === 'lumen' ? 'elegant' : 'lumen'))
  }, [])

  useEffect(() => {
    document.documentElement.setAttribute('data-app-theme', currentTheme)
  }, [currentTheme])

  useEffect(() => {
    document.documentElement.setAttribute('data-ui-variant', uiVisualMode)
    window.localStorage.setItem(UI_VISUAL_MODE_STORAGE_KEY, uiVisualMode)
  }, [uiVisualMode])

  const handleOpenThemeMenu = useCallback(async (): Promise<void> => {
    const trigger = themeBtnRef.current
    if (!trigger) return
    const rect = trigger.getBoundingClientRect()
    const x = Math.round(window.screenX + rect.left)
    const y = Math.round(window.screenY + rect.bottom + 6)
    try {
      const selected = await window.api.themeMenuOpen({
        x,
        y,
        selectedId: currentTheme,
        themes: THEMES.map((theme) => ({ id: theme.id, name: theme.name, color: theme.color })),
        appTheme: currentTheme
      })
      if (selected && THEMES.some((theme) => theme.id === selected)) {
        handleThemeChange(selected as ThemeId)
      }
    } catch (error) {
      reportUIError(error)
      showToast('主题菜单打开失败，请重启应用后重试', 'error', 2800)
    }
  }, [currentTheme, handleThemeChange, showToast])

  const collapseFullscreenUi = useCallback((): void => {
    setShowNewWorkspaceDialog(false)
    setShowAddPanelDialog(false)
    setExtensionsMenuOpen(false)
    setDrawer(null)
    setActivePanel(null)
    setPanelVisible(false)
    setActivePanelId(null)
    window.api.hidePanel()
    window.api.webPanelHide().catch(() => {})
  }, [])

  const applySettingsSnapshot = useCallback((updated: BrowserSettings): void => {
    setSettings(updated)
    setProxyEnabled(updated.proxy.enabled)
  }, [])

  // Keep async bookmark actions pointed at the latest active tab.
  const activeTabRef = useRef(activeTab)
  // ---------- Effects ----------
  useLayoutEffect(() => {
    // Load quick search engine preference
    window.api
      .quickSearchGetEngine()
      .then((engine: string) => {
        setQuickSearchEngine(engine)
      })
      .catch(() => {})

    // Load workspace state
    const refreshWorkspace = (): void => {
      void window.api
        .workspaceGetState()
        .then((s) => {
          if (!s) return
          setTabLayoutState(s.tabLayout)
          setWorkspaces(s.workspaces as WorkspaceItem[])
          setActiveWorkspaceId(s.activeWorkspaceId)
          setSidebarCollapsed(s.sidebarCollapsed)
          setSidebarWidth(s.sidebarWidth)
          setAutoCollapse(s.autoCollapse)
        })
        .catch(() => {})
    }
    refreshWorkspace()
    const unsubscribeWorkspace = window.api.onWorkspaceChanged(refreshWorkspace)
    const connectionChanged = (): void => {
      const online = navigator.onLine
      setNetworkOnline(online)
      showToast(online ? '网络连接已恢复' : '网络连接已中断', online ? 'success' : 'error')
      if (online)
        void window.api
          .proxyStatus()
          .then((value) => setProxyEnabled(value.enabled))
          .catch(() => {})
    }
    window.addEventListener('online', connectionChanged)
    window.addEventListener('offline', connectionChanged)
    // Load proxy status
    window.api
      .proxyStatus()
      .then((status: ProxyStatus) => {
        setProxyEnabled(status.enabled)
      })
      .catch(() => {})

    window.api
      .isFullscreen()
      .then((fullscreen) => {
        setIsFullscreen(fullscreen)
        if (fullscreen) {
          collapseFullscreenUi()
        }
      })
      .catch(() => {})
    const unsubscribeFullscreen = window.api.onFullscreenChanged((fullscreen) => {
      setIsFullscreen(fullscreen)
      if (fullscreen) {
        collapseFullscreenUi()
      }
    })

    return () => {
      window.removeEventListener('online', connectionChanged)
      window.removeEventListener('offline', connectionChanged)
      unsubscribeFullscreen()
      unsubscribeWorkspace()
    }
  }, [collapseFullscreenUi, showToast])

  useLayoutEffect(() => {
    const toolbar = toolbarRef.current
    if (!toolbar) return
    const observer = new ResizeObserver(([entry]) =>
      setToolbarWidth(Math.floor(entry.contentRect.width))
    )
    observer.observe(toolbar)
    return () => observer.disconnect()
  }, [])

  useEffect(
    () =>
      window.api.onSearchTabs(() => {
        setExtensionsMenuOpen(false)
        setDrawer((current) => (current === 'tabs' ? null : 'tabs'))
      }),
    []
  )

  useEffect(() => {
    if (!drawer && !extensionsMenuOpen) return
    const dismiss = (): void => {
      setDrawer(null)
      setExtensionsMenuOpen(false)
    }
    const outside = (event: MouseEvent): void => {
      const target = event.target
      if (
        target instanceof Element &&
        drawer === 'batch' &&
        (event.ctrlKey || event.metaKey || event.shiftKey) &&
        target.closest('.tab,.vsidebar-tab,.vsidebar-pinned-tab')
      )
        return
      if (target instanceof Element && !target.closest('.chrome-drawer, .chrome-trigger')) dismiss()
    }
    const escape = (event: KeyboardEvent): void => {
      if (event.key !== 'Escape' || event.isComposing) return
      const trigger = document.querySelector<HTMLButtonElement>(
        '.chrome-trigger[aria-expanded=true]'
      )
      dismiss()
      trigger?.focus()
    }
    document.addEventListener('mousedown', outside)
    document.addEventListener('keydown', escape)
    return () => {
      document.removeEventListener('mousedown', outside)
      document.removeEventListener('keydown', escape)
    }
  }, [drawer, extensionsMenuOpen])

  // ---------- Quick Search handlers ----------
  const handleQuickSearchEngineChange = async (engineId: string): Promise<void> => {
    if (engineId === '__custom_settings__') {
      window.localStorage.setItem('zhi.settings.open', 'search')
      setActivePanel('settings')
      window.api.showPanel('settings')
      return
    }
    try {
      if (!(await window.api.quickSearchSetEngine(engineId))) throw new Error()
      setQuickSearchEngine(engineId)
    } catch {
      showToast('搜索引擎未保存，请检查本地存储后重试', 'error')
    }
  }

  const handleQuickSearch = (): void => {
    const query = quickSearchQuery.trim()
    if (!query) return
    const engine = quickSearchEngines.find((e) => e.id === quickSearchEngine)
    if (!engine) return
    if (!engine.urlTemplate || !hasSearchPlaceholder(engine.urlTemplate)) {
      showToast('当前搜索引擎不可用', 'error')
      return
    }
    const url = buildQuickSearchUrl(engine.urlTemplate, query)
    setInputUrl(url)
    if (activeTab) {
      window.api.loadUrl(activeTab.id, url)
    }
    setQuickSearchQuery('')
    quickSearchRef.current?.blur()
  }

  const handleQuickSearchKeyDown = (e: React.KeyboardEvent): void => {
    if (e.key === 'Enter' && !e.nativeEvent.isComposing && e.nativeEvent.keyCode !== 229) {
      handleQuickSearch()
      setDrawer(null)
    }
  }

  const handleFullscreenToggle = async (): Promise<void> => {
    const fullscreen = await window.api.toggleFullscreen()
    setIsFullscreen(fullscreen)
    if (fullscreen) {
      collapseFullscreenUi()
    }
  }

  useEffect(() => {
    let current = 0
    const refresh = async (): Promise<void> => {
      const version = ++current
      const [panels, active] = await Promise.all([
        window.api.webPanelGetAll(),
        window.api.webPanelGetActive()
      ])
      if (version !== current) return
      setWebPanels(panels)
      setActivePanelId(active)
      setPanelVisible(!!active)
    }
    void refresh().catch(reportUIError)
    const unsubscribe = window.api.onWebPanelsChanged(() => {
      void refresh().catch(reportUIError)
    })
    return () => {
      ++current
      unsubscribe()
    }
  }, [])

  // ---------- Web Panel handlers ----------
  const handlePanelToggle = async (id: string): Promise<void> => {
    const result = await window.api.webPanelToggle(id)
    setPanelVisible(result.visible)
    setActivePanelId(result.activeId)
  }

  const handleAddPanel = async (): Promise<void> => {
    if (savingPanel || !newPanelName.trim() || !newPanelUrl.trim()) return
    const input = newPanelUrl.trim()
    const url = /^https?:\/\//i.test(input) ? input : 'https://' + input
    setSavingPanel(true)
    try {
      await window.api.webPanelAdd({ name: newPanelName.trim(), url, icon: newPanelIcon })
    } catch {
      showToast('网页面板未保存，请检查网址和存储空间', 'error')
      return
    } finally {
      setSavingPanel(false)
    }
    setNewPanelName('')
    setNewPanelUrl('')
    setNewPanelIcon('🌐')
    setShowAddPanelDialog(false)
  }

  const handleRemovePanel = async (id: string): Promise<void> => {
    try {
      if (!(await window.api.webPanelRemove(id))) throw new Error()
    } catch {
      showToast('网页面板未移除，请重试', 'error')
      return
    }
    setWebPanels((prev) => prev.filter((p) => p.id !== id))
    if (activePanelId === id) {
      setActivePanelId(null)
      setPanelVisible(false)
    }
  }

  // ---------- Workspace handlers ----------
  const handleToggleTabLayout = async (): Promise<void> => {
    const next = tabLayoutState === 'horizontal' ? 'vertical' : 'horizontal'
    try {
      if (!(await window.api.workspaceSetLayout(next)).success) throw new Error()
      setTabLayoutState(next)
      setDrawer(null)
    } catch {
      showToast('标签布局未保存，请重试', 'error')
    }
  }

  const handleSwitchWorkspace = async (id: string, tabId?: string): Promise<void> => {
    try {
      if (!(await window.api.workspaceSwitch(id)).success) throw new Error()
    } catch {
      showToast('工作区切换失败，请重试', 'error')
      return
    }
    setActiveWorkspaceId(id)
    const targetTab = browserState.tabs.find((tab) =>
      tabId ? tab.id === tabId : tab.workspaceId === id
    )
    if (targetTab) {
      handleSwitchTab(targetTab.id)
    } else {
      window.api.createTab(undefined, true)
    }
  }

  const handleAddWorkspace = async (): Promise<void> => {
    if (creatingWorkspaceRef.current) return
    creatingWorkspaceRef.current = true
    const name = newWorkspaceName.trim() || '新工作区'
    try {
      const result = await window.api.workspaceAdd({
        name,
        icon: newWorkspaceIcon,
        color: newWorkspaceColor,
        activate: true
      })
      if (!result.success || !result.workspace) throw new Error()
      const workspace = result.workspace
      setWorkspaces((prev) => [...prev.filter((ws) => ws.id !== workspace.id), workspace])
      setActiveWorkspaceId(workspace.id)
      window.api.createTab(undefined, true)
    } catch {
      showToast('工作区未创建，请检查本地存储', 'error')
      return
    } finally {
      creatingWorkspaceRef.current = false
    }
    setNewWorkspaceName('')
    setNewWorkspaceIcon('📁')
    setNewWorkspaceColor('#6366f1')
    setShowNewWorkspaceDialog(false)
  }

  const handleRemoveWorkspace = async (id: string): Promise<void> => {
    if (id === 'default') return
    if (!confirm('删除该工作区？其中的标签页设置也会移除')) return
    try {
      if (!(await window.api.workspaceRemove(id)).success) throw new Error()
      setWorkspaces((prev) => prev.filter((ws) => ws.id !== id))
      if (activeWorkspaceId === id) setActiveWorkspaceId('default')
    } catch {
      showToast('工作区未删除，请重试', 'error')
    }
  }

  useEffect(
    () => () => {
      if (sidebarHoverTimerRef.current) clearTimeout(sidebarHoverTimerRef.current)
      sidebarHoverTimerRef.current = null
    },
    [autoCollapse, tabLayoutState, isFullscreen]
  )

  const handleSidebarMouseEnter = (event: React.MouseEvent<HTMLDivElement>): void => {
    if (sidebarHoverTimerRef.current) {
      clearTimeout(sidebarHoverTimerRef.current)
      sidebarHoverTimerRef.current = null
    }
    if (
      autoCollapse &&
      sidebarCollapsed &&
      event.clientX - event.currentTarget.getBoundingClientRect().left > 56
    ) {
      return
    }
    setIsHoveringSidebar(true)
    if (autoCollapse && sidebarCollapsed) {
      setSidebarCollapsed(false)
    }
  }

  const handleSidebarMouseLeave = (): void => {
    if (!autoCollapse) return
    if (sidebarHoverTimerRef.current) clearTimeout(sidebarHoverTimerRef.current)
    sidebarHoverTimerRef.current = setTimeout(() => {
      const sidebar = document.querySelector('.vertical-sidebar')
      if (sidebar?.matches(':hover')) {
        sidebarHoverTimerRef.current = null
        return
      }
      setIsHoveringSidebar((current) => (current ? false : current))
      setSidebarCollapsed((current) => (current ? current : true))
      sidebarHoverTimerRef.current = null
    }, 300)
  }

  const handleToggleAutoCollapse = async (): Promise<void> => {
    const next = !autoCollapse
    try {
      if (!(await window.api.workspaceSetAutoCollapse(next)).success) throw new Error()
      setAutoCollapse(next)
      if (!(await window.api.workspaceSetSidebarCollapsed(next)).success) throw new Error()
      setSidebarCollapsed(next)
    } catch {
      showToast('侧栏设置未全部保存，请重试', 'error')
    }
  }

  const quickSearchEngines = getQuickSearchEngines(settings)
  const currentEngine =
    quickSearchEngines.find((e) => e.id === quickSearchEngine) || quickSearchEngines[0]

  useEffect(() => {
    activeTabRef.current = activeTab
  }, [activeTab])

  useEffect(() => {
    if (activeTab?.workspaceId) setActiveWorkspaceId(activeTab.workspaceId)
  }, [activeTab?.workspaceId, activeTab?.id])

  useEffect(
    () =>
      window.api.onSplitState((state) => {
        setSplitViewActive(state.active)
        setSplitViewInput(state.rightUrl && state.rightUrl !== 'about:blank' ? state.rightUrl : '')
      }),
    []
  )

  useEffect(() => {
    const previousIds = knownTabIdsRef.current
    const previousLoadingIds = loadingTabIdsRef.current
    const currentIds = new Set(browserState.tabs.map((tab) => tab.id))
    const currentLoadingIds = new Set(
      browserState.tabs.filter((tab) => tab.isLoading).map((tab) => tab.id)
    )
    const isInitialSync = previousIds.size === 0

    if (!isInitialSync) {
      const nextEnteringIds = browserState.tabs
        .map((tab) => tab.id)
        .filter((tabId) => !previousIds.has(tabId))

      if (nextEnteringIds.length > 0) {
        setEnteringTabIds((current) => {
          const next = new Set(current)
          nextEnteringIds.forEach((tabId) => next.add(tabId))
          return next
        })
        nextEnteringIds.forEach((tabId) => {
          window.setTimeout(() => {
            setEnteringTabIds((current) => {
              const next = new Set(current)
              next.delete(tabId)
              return next
            })
          }, 320)
        })
      }
    }

    const nextLoadedIds = browserState.tabs
      .map((tab) => tab.id)
      .filter((tabId) => previousLoadingIds.has(tabId) && !currentLoadingIds.has(tabId))

    if (nextLoadedIds.length > 0) {
      setLoadedTabIds((current) => {
        const next = new Set(current)
        nextLoadedIds.forEach((tabId) => next.add(tabId))
        return next
      })
      nextLoadedIds.forEach((tabId) => {
        window.setTimeout(() => {
          setLoadedTabIds((current) => {
            const next = new Set(current)
            next.delete(tabId)
            return next
          })
        }, 340)
      })
    }

    knownTabIdsRef.current = currentIds
    loadingTabIdsRef.current = currentLoadingIds
  }, [browserState.tabs])

  const openPanel = useCallback((panel: SidePanelType): void => {
    setActivePanel(panel)
  }, [])

  const closePanel = useCallback((): void => {
    setActivePanel(null)
  }, [])

  const togglePanel = useCallback((panel: SidePanelType): void => {
    setActivePanel((current) => (current === panel ? null : panel))
  }, [])

  const openAIPanel = useCallback((): void => {
    openPanel('ai')
  }, [openPanel])

  const toggleAIPanel = useCallback((): void => {
    togglePanel('ai')
  }, [togglePanel])

  const handleToggleBookmark = useCallback(async () => {
    const tab = activeTabRef.current
    if (!tab || tab.isNewTab) return
    try {
      const bms = await window.api.getBookmarks()
      const existing = bms.find((b) => b.url === tab.url)
      const result = existing
        ? await window.api.bookmarksDelete([existing.id || existing.url])
        : await window.api.bookmarksAdd({ url: tab.url, title: tab.title, favicon: tab.favicon })
      if (!result.success) throw new Error()
      setBookmarks(await window.api.getBookmarks())
      showToast(existing ? '书签已删除' : '已收藏')
    } catch {
      showToast('书签未保存，请检查本地存储后重试', 'error')
    }
  }, [showToast])

  const handleToggleDarkMode = useCallback(async () => {
    try {
      setWebDarkMode(await window.api.toggleDarkMode())
    } catch {
      showToast('网页暗色模式未保存，请检查本地存储后重试', 'error')
    }
  }, [showToast])

  const modeReadVersion = useRef(0)
  const refreshReadingModes = useCallback(async () => {
    const version = ++modeReadVersion.current
    const state = await window.api
      .readerState()
      .catch(() => ({ reader: false, available: false, translating: false }))
    if (version !== modeReadVersion.current) return
    setReaderActive(state.reader)
    setReaderAvailable(state.available)
    setIsTranslating(state.translating)
  }, [])

  const translationAction = useRef(0)
  const handleToggleTranslate = useCallback(async () => {
    const tab = activeTabRef.current
    if (!tab || tab.url.startsWith('zhi://') || tab.isNewTab || tab.error) return
    const version = ++translationAction.current
    const enable = !isTranslating
    setIsTranslating(enable)
    try {
      await window.api.translatePage(enable)
      if (
        version !== translationAction.current ||
        activeTabRef.current?.id !== tab.id ||
        activeTabRef.current?.url !== tab.url
      )
        return
      const state = await window.api.readerState()
      if (version !== translationAction.current) return
      setIsTranslating(state.translating)
      showToast(
        enable
          ? state.translating
            ? '沉浸式翻译已开启'
            : '当前页面没有可翻译的段落'
          : '沉浸式翻译已关闭'
      )
    } catch {
      if (version === translationAction.current) {
        await refreshReadingModes()
        showToast('翻译失败', 'error')
      }
    }
  }, [isTranslating, refreshReadingModes, showToast])

  const handleToggleReader = useCallback(async () => {
    const tab = activeTabRef.current
    if (!tab || tab.url.startsWith('zhi://') || tab.isNewTab || tab.error) return
    try {
      if (readerActive) await window.api.readerExit()
      else {
        const result = await window.api.readerEnter()
        if (!result.success && activeTabRef.current?.id === tab.id)
          showToast(result.error || '当前页面不适合阅读模式', 'error')
      }
    } finally {
      await refreshReadingModes()
    }
  }, [readerActive, refreshReadingModes, showToast])

  useEffect(
    () =>
      window.api.onPageAction((action) => {
        const toggle = action === 'reader' ? handleToggleReader : handleToggleTranslate
        toggle().catch(reportUIError)
      }),
    [handleToggleReader, handleToggleTranslate]
  )

  useEffect(
    () =>
      window.api.onReadingModesChanged(() => {
        void refreshReadingModes()
      }),
    [refreshReadingModes]
  )

  const handleSplitViewOpen = async (): Promise<void> => {
    if (activeTab?.isIncognito) return
    const url = activeTab?.url || ''
    const target = /^https?:\/\//i.test(url) ? url : 'about:blank'
    const request = ++splitRequest.current
    setSplitOpening(true)
    try {
      const result = await window.api.splitViewOpen(target)
      if (request !== splitRequest.current) return
      if (!result.success) throw new Error()
      setSplitViewActive(true)
    } catch {
      if (request === splitRequest.current) showToast('分屏打开失败，请检查网络后重试', 'error')
    } finally {
      if (request === splitRequest.current) setSplitOpening(false)
    }
  }

  const handleSplitViewClose = async (): Promise<void> => {
    const request = ++splitRequest.current
    setSplitOpening(false)
    await window.api.splitViewClose()
    if (request === splitRequest.current) setSplitViewActive(false)
  }

  const handleSaveDetectedPassword = useCallback(async (): Promise<void> => {
    if (!passwordSavePrompt) return
    const result = await window.api.passwordAutoSave(passwordSavePrompt.token)
    if (!result.success) {
      showToast(result.error || '保存提示已过期，请重新提交登录表单', 'error')
      return
    }
    setPasswordSavePrompt((current) =>
      current?.token === passwordSavePrompt.token ? null : current
    )
    showToast(passwordSavePrompt.existing ? '密码已更新' : '密码已保存')
  }, [passwordSavePrompt, showToast])

  useEffect(() => {
    if (!passwordSavePrompt) return
    const timer = window.setTimeout(() => setPasswordSavePrompt(null), 30000)
    return () => window.clearTimeout(timer)
  }, [passwordSavePrompt])

  const handleFillDetectedPassword = useCallback(
    async (id: string): Promise<void> => {
      if (!passwordFillPrompt) return
      const result = await window.api.passwordAutoFill(id, passwordFillPrompt.webContentsId)
      setPasswordFillPrompt((current) => (current === passwordFillPrompt ? null : current))
      showToast(
        result.success ? '已填充密码' : '密码填充失败',
        result.success ? 'success' : 'error'
      )
    },
    [passwordFillPrompt, showToast]
  )

  useEffect(() => {
    window.api.getBookmarks().then(setBookmarks)
    window.api.getBookmarkBarVisible().then(setShowBookmarkBar)
    window.api.getSettings().then((loaded) => {
      applySettingsSnapshot(loaded)
      setWebDarkMode(loaded.webDarkMode)
    })
    window.api.getDarkMode().then(setWebDarkMode)
    window.api.getAdBlockState().then(setAdBlockState).catch(reportUIError)
    window.api
      .splitViewGetState()
      .then((state) => setSplitViewActive(state.active))
      .catch(reportUIError)
  }, [applySettingsSnapshot])

  useAppearance(settings)

  // Listeners
  useEffect(() => {
    const unsub2 = window.api.onFocusAddressBar(() => {
      setDrawer(null)
      setExtensionsMenuOpen(false)
      urlInputRef.current?.focus()
      urlInputRef.current?.select()
    })
    const unsub3 = window.api.onFocusFind(() => {
      setShowFind(true)
      setTimeout(() => {
        findInputRef.current?.focus()
        findInputRef.current?.select()
      }, 50)
    })
    const unsub4 = window.api.onToggleBookmark(() => {
      handleToggleBookmark()
    })
    const unsub7 = window.api.onToast((msg: ToastMessage) => {
      setToast(msg)
      if (msg.duration > 0) {
        if (toastTimer.current) clearTimeout(toastTimer.current)
        toastTimer.current = setTimeout(() => setToast(null), msg.duration)
      }
    })

    const unsub8 = window.api.onOpenHistoryPanel(() => openPanel('history'))
    const unsub9 = window.api.onOpenDownloadsPanel(() => {
      if (!activeTabRef.current?.url.startsWith('zhi://downloads')) openPanel('downloads')
    })
    const unsub10 = window.api.onPanelClosed(() => {
      setDrawer(null)
      setExtensionsMenuOpen(false)
      closePanel()
    })
    const unsub11 = window.api.onOpenBookmarksPanel(() => openPanel('bookmarks'))
    const unsub12 = window.api.onOpenSettingsPanel(() => openPanel('settings'))
    const unsub13 = window.api.onOpenAboutPanel(() => openPanel('about'))
    const unsub14 = window.api.onAddBookmark(() => {
      handleToggleBookmark()
    })
    const unsub15 = window.api.onSettings((updated) => {
      applySettingsSnapshot(updated)
      setWebDarkMode(updated.webDarkMode)
    })
    const unsub16 = window.api.onDownloadCompleted((item: DownloadItem) => {
      showToast(`下载完成：${item.filename}`, 'success')
    })
    const unsub17 = window.api.onHoverUrl((url) => setHoverUrl(typeof url === 'string' ? url : ''))
    const unsub18 = window.api.onAdBlockStateChanged((state: AdBlockState) => {
      setAdBlockState(state)
      window.api.getCurrentSiteForAdBlock().then(setCurrentAdBlockSite).catch(reportUIError)
    })
    const unsub19 = window.api.onOpenAIPanel(openAIPanel)
    const unsub20 = window.api.onToggleAIPanel(toggleAIPanel)
    const unsub21 = window.api.onOpenPanel((panel) => {
      if (isSidePanelType(panel)) {
        openPanel(panel)
      }
    })
    const unsub22 = window.api.onBookmarkBarChanged((visible) => {
      setShowBookmarkBar(visible)
    })
    const unsub23 = window.api.onBookmarksChanged((updatedBookmarks) => {
      setBookmarks(updatedBookmarks)
    })
    const unsub24 = window.api.onResourceFound((data) => {
      setSnifferCounts((current) => ({ ...current, [data.tabId]: data.count }))
    })
    const unsub25 = window.api.onPasswordSavePrompt((data) => {
      setPasswordSavePrompt(data)
    })
    const unsub26 = window.api.onPasswordFillPrompt((data) => {
      setPasswordFillPrompt(data)
    })

    return () => {
      unsub2()
      unsub3()
      unsub4()
      unsub7()
      unsub8()
      unsub9()
      unsub10()
      unsub11()
      unsub12()
      unsub13()
      unsub14()
      unsub15()
      unsub16()
      unsub17()
      unsub18()
      unsub19()
      unsub20()
      unsub21()
      unsub22()
      unsub23()
      unsub24()
      unsub25()
      unsub26()
    }
  }, [
    applySettingsSnapshot,
    closePanel,
    handleToggleBookmark,
    openAIPanel,
    openPanel,
    showToast,
    toggleAIPanel
  ])

  const personal = settings?.personal ?? defaultPersonalization
  const layout = personal.layout
  const tabTools = useTabTools({
    tabs: visibleTabs,
    active: browserState.activeTabId,
    prefs: personal,
    expanded: drawer === 'batch',
    expand: (show) => setDrawer(show ? 'batch' : null),
    close: handleCloseTab,
    toast: showToast
  })
  const appearanceDensity = settings?.appearance.density

  const dimensions = DENSITY_VALUES[appearanceDensity || 'normal']
  const bookmarksVisible = showBookmarkBar && (!!bookmarks.length || !layout.hideEmptyBookmarks)
  const pageTop =
    dimensions.toolbar +
    (splitViewActive ? 40 : 0) +
    (tabLayoutState === 'vertical' ? 0 : layout.tabHeight || dimensions.tabbar) +
    (bookmarksVisible ? layout.bookmarkSize || BOOKMARK_BAR_HEIGHT : 0) +
    (showFind ? FIND_BAR_HEIGHT : 0) +
    (activeTab?.error ? ERROR_BAR_HEIGHT : 0)
  const showSuggestions =
    isEditingAddress &&
    Boolean(inputUrl.trim()) &&
    addressSuggestions[0]?.url === inputUrl.trim() &&
    !drawer &&
    !extensionsMenuOpen
  const showDrawer = !isFullscreen && Boolean(drawer || extensionsMenuOpen || showSuggestions)
  // A batch selection must leave the full vertical strip interactive. Dock
  // its actions above the live page instead of clipping the sidebar to them.
  const dockBatch = showDrawer && drawer === 'batch' && tabLayoutState === 'vertical'
  const hasWebPanelShortcuts = webPanels.length > 0
  const sidebarFolded = sidebarCollapsed && !isHoveringSidebar
  const dialogOpen = showNewWorkspaceDialog || showAddPanelDialog
  useLayoutEffect(() => {
    if (showSuggestions)
      document
        .getElementById('address-option-' + selectedAddressSuggestionIndex)
        ?.scrollIntoView({ block: 'nearest' })
  }, [selectedAddressSuggestionIndex, showSuggestions])
  useLayoutEffect(() => {
    const tab = document.querySelector<HTMLElement>('.tabs-container .tab.active')
    tab?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [browserState.activeTabId, tabLayoutState, toolbarWidth, activeWorkspaceId])

  useLayoutEffect(() => {
    const element = drawerRef.current
    if (!element || !showDrawer) return
    const measure = (): void => setDrawerHeight(Math.ceil(element.getBoundingClientRect().height))
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
  }, [showDrawer])

  useLayoutEffect(() => {
    if (isFullscreen) {
      window.api.setLayout({
        uiViewHeight: dimensions.tab,
        uiViewWidth: dimensions.tab,
        pageTop: 0
      })
      return
    }
    // Extend the shell over the page only as far as the open controls.
    const uiViewHeight =
      dialogOpen ||
      dockBatch ||
      ((tabLayoutState === 'vertical' || hasWebPanelShortcuts) && !showDrawer)
        ? 100000
        : pageTop + (showDrawer ? drawerHeight : 0)
    // Hover changes the native page offset without writing transient UI state to disk.
    window.api.setLayout({
      uiViewHeight,
      uiViewWidth: null,
      pageTop: pageTop + (dockBatch ? drawerHeight : 0),
      sidebarCollapsed: sidebarFolded
    })
  }, [
    dialogOpen,
    dockBatch,
    dimensions,
    drawerHeight,
    hasWebPanelShortcuts,
    isFullscreen,
    pageTop,
    showDrawer,
    sidebarFolded,
    tabLayoutState
  ])

  const overlayOpen = (showDrawer && !dockBatch) || dialogOpen
  useLayoutEffect(() => {
    if (!overlayOpen) return
    window.api.overlayShow()
    return () => window.api.overlayHide()
  }, [overlayOpen])

  useEffect(() => {
    if (activePanel && !isFullscreen) window.api.showPanel(activePanel)
    else window.api.hidePanel()
  }, [activePanel, isFullscreen, activeTab?.id])

  useEffect(() => {
    let current = true
    window.api
      .getCurrentSiteForAdBlock()
      .then((site) => {
        if (current) setCurrentAdBlockSite(site)
      })
      .catch(reportUIError)
    return () => {
      current = false
    }
  }, [activeTab?.id, activeTab?.url])

  useEffect(() => {
    ++translationAction.current
    void refreshReadingModes()
  }, [activeTab?.id, activeTab?.url, activeTab?.isLoading, refreshReadingModes])

  useEffect(() => {
    if (activeTab?.webContentsId) {
      window.api
        .snifferGetResourcesForTab(activeTab.webContentsId)
        .then((resources) => {
          setSnifferCounts((current) => ({
            ...current,
            [activeTab.webContentsId]: resources.length
          }))
        })
        .catch(() => {})
    }
  }, [activeTab?.id, activeTab?.url, activeTab?.webContentsId])

  // Sync address bar
  const [prevActiveTabId, setPrevActiveTabId] = useState<string | undefined>(undefined)
  const [prevActiveTabUrl, setPrevActiveTabUrl] = useState<string | undefined>(undefined)
  const [prevActiveTabIsNew, setPrevActiveTabIsNew] = useState<boolean | undefined>(undefined)
  if (
    activeTab &&
    (activeTab.id !== prevActiveTabId ||
      (!isEditingAddress && activeTab.url !== prevActiveTabUrl) ||
      activeTab.isNewTab !== prevActiveTabIsNew)
  ) {
    if (prevActiveTabId && activeTab.id !== prevActiveTabId) {
      setShowFind(false)
      setFindText('')
      setDrawer(null)
      setExtensionsMenuOpen(false)
      setAddressSuggestions([])
    }
    setPrevActiveTabId(activeTab.id)
    setPrevActiveTabUrl(activeTab.url)
    setPrevActiveTabIsNew(activeTab.isNewTab)
    setInputUrl(activeTab.isNewTab ? '' : activeTab.url)
  }

  useEffect(() => {
    if (!isEditingAddress || activeTab?.isIncognito) {
      return
    }

    const query = inputUrl.trim()
    if (query.length < 1) {
      return
    }

    let cancelled = false
    const timer = window.setTimeout(() => {
      Promise.all([
        personal.suggestions.bookmarks ? window.api.bookmarksSearch(query) : Promise.resolve([]),
        personal.suggestions.history ? window.api.historySearch(query) : Promise.resolve([])
      ])
        .then(([bookmarkResults, historyResults]) => {
          if (cancelled) return

          const seen = new Set<string>()
          const suggestions: AddressSuggestion[] = []
          suggestions.push({
            type: 'default',
            title:
              resolveAddressCommand(query)?.label ||
              aliasUrl(query, personal.aliases) ||
              `使用默认搜索：${query}`,
            url: query
          })
          const pushSuggestion = (
            item: BookmarkItem | HistoryItem,
            type: AddressSuggestion['type']
          ): void => {
            if (!item.url || seen.has(item.url)) return
            seen.add(item.url)
            suggestions.push({
              type,
              title: item.title || item.url,
              url: item.url,
              favicon: item.favicon
            })
          }

          if (personal.suggestions.tabs) {
            for (const tab of browserState.tabs) {
              if (tab.id === activeTab?.id || tab.isIncognito || tab.isNewTab || seen.has(tab.url))
                continue
              if (!(tab.title + ' ' + tab.url).toLowerCase().includes(query.toLowerCase())) continue
              seen.add(tab.url)
              suggestions.push({
                type: 'tab',
                tabId: tab.id,
                title: tab.title || tab.url,
                url: tab.url,
                favicon: tab.favicon
              })
              if (suggestions.length >= 4) break
            }
          }
          bookmarkResults.slice(0, 6).forEach((item) => pushSuggestion(item, 'bookmark'))
          historyResults.slice(0, 8).forEach((item) => pushSuggestion(item, 'history'))

          setAddressSuggestions(suggestions.slice(0, 8))
          setSelectedAddressSuggestionIndex(0)
        })
        .catch(() => {
          if (!cancelled) setAddressSuggestions([])
        })
    }, 65)

    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [
    inputUrl,
    isEditingAddress,
    activeTab?.id,
    activeTab?.isIncognito,
    personal.suggestions,
    personal.aliases,
    browserState.tabs
  ])

  // Handlers
  function triggerAddressRipple(): void {
    const wrapper = addressBarWrapperRef.current
    if (!wrapper) return
    wrapper.classList.remove('ripple')
    void wrapper.offsetWidth
    wrapper.classList.add('ripple')
    window.setTimeout(() => wrapper.classList.remove('ripple'), 550)
  }

  function handleNavigate(): void {
    if (!activeTab) return
    const trimmed = inputUrl.trim()
    if (!trimmed) return
    triggerAddressRipple()
    window.api.loadUrl(activeTab.id, resolveAddressCommand(trimmed)?.url ?? trimmed)
    setIsEditingAddress(false)
    urlInputRef.current?.blur()
  }

  function handleAddressSuggestionNavigate(suggestion: AddressSuggestion): void {
    if (suggestion.tabId) {
      setAddressSuggestions([])
      setIsEditingAddress(false)
      selectSearchedTab(suggestion.tabId)
      urlInputRef.current?.blur()
      return
    }
    if (suggestion.type === 'default') {
      handleNavigate()
      return
    }
    if (!activeTab) return
    triggerAddressRipple()
    setInputUrl(suggestion.url)
    setAddressSuggestions([])
    setIsEditingAddress(false)
    window.api.loadUrl(activeTab.id, suggestion.url)
    urlInputRef.current?.blur()
  }

  function handleUrlKeyDown(e: React.KeyboardEvent<HTMLInputElement>): void {
    if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return
    if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'v' && activeTab) {
      e.preventDefault()
      void window.api.pasteAndGo(activeTab.id)
      urlInputRef.current?.blur()
      return
    }
    if (e.key === 'ArrowDown' && showSuggestions) {
      e.preventDefault()
      setSelectedAddressSuggestionIndex((idx) => (idx + 1) % addressSuggestions.length)
    } else if (e.key === 'ArrowUp' && showSuggestions) {
      e.preventDefault()
      setSelectedAddressSuggestionIndex(
        (idx) => (idx - 1 + addressSuggestions.length) % addressSuggestions.length
      )
    } else if (e.key === 'Enter') {
      if (showSuggestions) {
        e.preventDefault()
        handleAddressSuggestionNavigate(
          addressSuggestions[
            Math.min(selectedAddressSuggestionIndex, addressSuggestions.length - 1)
          ]
        )
      } else {
        handleNavigate()
      }
    } else if (e.key === 'Escape') {
      if (activeTab) setInputUrl(activeTab.isNewTab ? '' : activeTab.url)
      setAddressSuggestions([])
      setIsEditingAddress(false)
      urlInputRef.current?.blur()
    }
  }

  function handleUrlMouseDown(e: React.MouseEvent<HTMLInputElement>): void {
    const input = e.currentTarget
    if (document.activeElement !== input) {
      // Keep full-selection behavior on first click focus.
      // Otherwise the click caret placement can override select() from onFocus.
      e.preventDefault()
      input.focus()
      input.select()
    }
  }

  function handleNewTab(): void {
    window.api.createTab()
  }

  const handleNewIncognitoTab = useCallback((): void => {
    window.api.incognitoNewTab().catch(() => showToast('无痕标签页创建失败', 'error'))
  }, [showToast])

  const refreshToolbarExtensions = useCallback(async (): Promise<void> => {
    setExtensionsMenuLoading(true)
    try {
      const list = await window.api.extensionsGetAll()
      setToolbarExtensions(list as ToolbarExtensionInfo[])
    } catch {
      showToast('扩展列表加载失败', 'error')
    } finally {
      setExtensionsMenuLoading(false)
    }
  }, [showToast])

  const handleOpenExtensionsMenu = useCallback((): void => {
    setDrawer(null)
    if (!extensionsMenuOpen) void refreshToolbarExtensions()
    setExtensionsMenuOpen(!extensionsMenuOpen)
  }, [extensionsMenuOpen, refreshToolbarExtensions])

  const handleOpenExtensionsManager = (): void => {
    setExtensionsMenuOpen(false)
    if (activeTab) window.api.loadUrl(activeTab.id, 'zhi://extensions')
    else window.api.createTab('zhi://extensions')
  }

  const handleOpenExtensionUrl = useCallback(
    (url: string, fallback: string): void => {
      if (!url) {
        showToast(fallback, 'error')
        return
      }
      setExtensionsMenuOpen(false)
      window.api.openUrl(url, true)
    },
    [showToast]
  )

  function handleCloseTab(tabId: string, e?: React.MouseEvent): void {
    if (e) e.stopPropagation()
    if (
      personal.protectPinned &&
      browserState.tabs.some((tab) => tab.id === tabId && tab.isPinned)
    ) {
      showToast('此标签已固定，请先取消固定')
      return
    }
    window.api.closeTab(tabId)
  }
  function selectSearchedTab(tabId: string): void {
    const owner = workspaces.find(
      (workspace) => workspace.id === browserState.tabs.find((tab) => tab.id === tabId)?.workspaceId
    )
    if (owner && owner.id !== activeWorkspaceId) void handleSwitchWorkspace(owner.id, tabId)
    else handleSwitchTab(tabId)
  }

  function handleSwitchTab(tabId: string): void {
    window.api.switchTab(tabId)
  }
  function handleShowSettings(): void {
    togglePanel('settings')
  }

  async function handleAdBlockQuickToggle(): Promise<void> {
    try {
      const nextState = await window.api.toggleAdBlock()
      setAdBlockState(nextState)
      setSettings((current) =>
        current ? { ...current, adblock: { ...current.adblock, ...nextState } } : current
      )
      showToast(nextState.enabled ? '已启用 AdBlock Zhi' : '已关闭 AdBlock Zhi')
    } catch {
      showToast('广告拦截设置未保存，请检查本地存储后重试', 'error')
    }
  }

  function handleOpenBookmarkFromBar(url: string): void {
    window.api.openUrl(url, false)
  }
  function handleFindKeyDown(e: React.KeyboardEvent<HTMLInputElement>): void {
    if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return
    if (e.key === 'Enter') {
      if (!activeTab) return
      if (findText) window.api.findNext(activeTab.id, !e.shiftKey)
    } else if (e.key === 'Escape') handleCloseFind()
  }

  function handleFindChange(text: string): void {
    setFindText(text)
    if (!activeTab) return
    if (text) window.api.findStart(activeTab.id, text, { matchCase })
    else window.api.findStop(activeTab.id, 'clearSelection')
  }

  function handleCloseFind(): void {
    if (activeTab) window.api.findStop(activeTab.id, 'clearSelection')
    setShowFind(false)
    setFindText('')
  }

  const isCurrentBookmarked = bookmarks.some((b) => activeTab && b.url === activeTab.url)
  const activeSnifferCount = activeTab?.webContentsId
    ? snifferCounts[activeTab.webContentsId] || 0
    : 0
  const currentAdBlockHostname = currentAdBlockSite?.hostname || ''
  const isCurrentAdBlockWhitelisted = Boolean(
    currentAdBlockHostname && adBlockState?.whitelist.includes(currentAdBlockHostname)
  )
  const tabLayout = tabLayoutState
  const quickSearchBox = (
    <div className="quick-search-wrapper">
      <SearchEngineDropdown
        selectedEngine={currentEngine}
        engines={quickSearchEngines}
        currentTheme={currentTheme}
        onSelect={(engineId) => {
          handleQuickSearchEngineChange(engineId).catch(reportUIError)
        }}
        onOpenCustomSettings={() => {
          setDrawer(null)
          setActivePanel('settings')
        }}
      />

      <input
        className="quick-search-input"
        aria-label="快速搜索"
        ref={quickSearchRef}
        type="text"
        value={quickSearchQuery}
        onChange={(e) => setQuickSearchQuery(e.target.value)}
        onKeyDown={handleQuickSearchKeyDown}
        placeholder={`搜索 ${currentEngine.name}`}
        spellCheck={false}
      />
    </div>
  )
  const options = settings?.toolbar
  const toggleDrawer = (kind: 'tools' | 'tabs' | 'workspaces'): void => {
    setExtensionsMenuOpen(false)
    setDrawer((current) => (current === kind ? null : kind))
  }
  const adBlockTitle = !adBlockState?.enabled
    ? 'AdBlock Zhi 已关闭'
    : isCurrentAdBlockWhitelisted
      ? `AdBlock Zhi 已启用，当前网站在白名单 (${currentAdBlockHostname})`
      : 'AdBlock Zhi 已启用'
  const shortcuts: ToolAction[] = [
    {
      icon: 'command',
      label: '命令面板',
      title: '命令面板 (Ctrl+K)',
      className: 'command-palette-btn',
      onClick: () => window.api.commandPaletteToggle().catch(reportUIError)
    },
    {
      icon: 'screenshot',
      label: '截图',
      title: '截图 (Alt+A)',
      className: 'screenshot-btn',
      onClick: () => window.api.screenshotOpen().catch(reportUIError)
    },
    {
      icon: 'note',
      label: '快捷笔记',
      title: '快捷笔记 (Alt+N)',
      className: 'quick-note-btn',
      onClick: () => window.api.quickNoteToggle().catch(reportUIError)
    },
    {
      icon: 'proxy',
      label: '代理面板',
      title: !networkOnline
        ? '代理面板 - 网络已断开'
        : proxyEnabled
          ? '代理面板 - 已开启'
          : '代理面板 - 已关闭',
      className: `proxy-btn ${!networkOnline ? 'offline' : proxyEnabled ? 'active' : ''}`,
      active: activePanel === 'proxy',
      onClick: () => togglePanel('proxy'),
      hidden: options?.proxyButton === false
    },
    {
      icon: 'shield',
      label: '广告拦截',
      title: adBlockTitle,
      className: `adblock-quick-button ${isCurrentAdBlockWhitelisted ? 'whitelisted' : ''}`,
      active: Boolean(adBlockState?.enabled),
      onClick: handleAdBlockQuickToggle,
      hidden: options?.adBlockButton === false
    }
  ]
  const actions: ToolAction[] = [
    {
      icon: 'ai',
      label: 'AI 助手',
      className: 'toolbar-ai-btn',
      onClick: toggleAIPanel,
      active: activePanel === 'ai',
      hidden: options?.aiButton === false
    },
    {
      icon: 'star',
      label: '收藏',
      title: '收藏 (Ctrl+D)',
      className: `bookmark-btn ${isCurrentBookmarked ? 'bookmarked' : ''}`,
      active: isCurrentBookmarked,
      onClick: handleToggleBookmark,
      hidden: options?.bookmarkButton === false
    },
    {
      icon: 'reader',
      label: readerActive ? '退出阅读模式' : '阅读模式',
      onClick: () => handleToggleReader().catch(reportUIError),
      active: readerActive,
      disabled: !readerActive && !readerAvailable,
      hidden: options?.readerButton === false
    },
    {
      icon: 'translate',
      label: '沉浸式翻译',
      onClick: () => handleToggleTranslate().catch(reportUIError),
      active: isTranslating,
      disabled:
        !activeTab ||
        activeTab.isNewTab ||
        activeTab.url.startsWith('zhi://') ||
        Boolean(activeTab.error),
      hidden: options?.translateButton === false
    },
    {
      icon: 'downloads',
      label: '下载',
      active: activePanel === 'downloads',
      onClick: () => togglePanel('downloads'),
      hidden: options?.downloadsButton === false
    },
    {
      icon: 'bookmarks',
      label: '书签',
      active: activePanel === 'bookmarks',
      onClick: () => togglePanel('bookmarks'),
      hidden: options?.bookmarksButton === false
    },
    {
      icon: 'history',
      label: '历史',
      active: activePanel === 'history',
      onClick: () => togglePanel('history'),
      hidden: options?.historyButton === false
    },
    {
      icon: 'moon',
      label: '网页暗色模式',
      active: webDarkMode,
      onClick: () => handleToggleDarkMode().catch(reportUIError),
      hidden: options?.darkModeButton === false
    },
    {
      icon: 'split',
      label: '分屏浏览',
      title: splitOpening
        ? '取消打开分屏'
        : activeTab?.isIncognito && !splitViewActive
          ? '无痕页面无法复制到普通分屏'
          : undefined,
      disabled: activeTab?.isIncognito && !splitViewActive && !splitOpening,
      active: splitViewActive || splitOpening,
      onClick: () =>
        (splitViewActive || splitOpening ? handleSplitViewClose() : handleSplitViewOpen()).catch(
          reportUIError
        ),
      hidden: options?.splitViewButton === false
    },
    {
      icon: 'panel',
      label: '侧边栏网页面板',
      onClick: () => togglePanel('webpanel'),
      active: activePanel === 'webpanel',
      hidden: options?.webPanelButton === false
    },
    {
      icon: 'media',
      label: '资源嗅探',
      className: 'sniffer-action-btn',
      onClick: () => togglePanel('sniffer'),
      count: activeSnifferCount,
      active: activePanel === 'sniffer',
      hidden: options?.snifferButton === false
    },
    {
      icon: 'code',
      label: '用户脚本',
      onClick: () => togglePanel('scripts'),
      active: activePanel === 'scripts',
      hidden: options?.scriptsButton === false
    }
  ]
  const addressBookmark =
    layout.addressActions &&
    layout.addressBookmark &&
    !layout.pins.includes('star') &&
    !layout.hidden.includes('star')
      ? actions.find((tool) => tool.icon === 'star' && !tool.hidden)
      : undefined
  const available = actions.filter((tool) => !tool.hidden && tool !== addressBookmark)
  const quickTools = shortcuts.filter((tool) => !tool.hidden)
  const inlineSearch = layout.quickSearch && toolbarWidth >= 820
  // Reserve the address field, navigation cluster and overflow trigger before fitting 34px tools.
  const reserve = (inlineSearch ? 200 : 0) + 464
  const slots = Math.max(
    1,
    Math.min(toolbarWidth < 1340 ? 13 : 17, Math.floor((toolbarWidth - reserve) / 34))
  )
  const leftSlots = Math.min(quickTools.length, Math.floor(slots / 3))
  let leftTools = quickTools.slice(0, leftSlots)
  const rightSlots = slots - leftTools.length
  let rightTools = available.slice(0, rightSlots).reverse()
  let overflow = [...quickTools.slice(leftSlots), ...available.slice(rightSlots)]
  if (layout.order.length) {
    const tools = [...quickTools, ...available]
    const ids = [...new Set([...layout.pins, ...layout.order])].filter(
      (id) => !layout.hidden.includes(id)
    )
    const ordered = ids.flatMap((id) => tools.filter((t) => t.icon === id))
    const pinCount = ordered.filter((tool) => layout.pins.some((key) => key === tool.icon)).length
    const capacity = layout.toolLimit
      ? Math.min(slots, Math.max(layout.toolLimit, pinCount))
      : slots
    const shown = ordered.slice(0, capacity)
    leftTools = layout.addressSide === 'right' ? shown : []
    rightTools = layout.addressSide === 'left' ? shown : []
    overflow = ordered.slice(capacity)
  }
  if (tabLayout === 'vertical')
    overflow.push({ icon: 'search', label: '搜索标签页', onClick: () => toggleDrawer('tabs') })
  const hasOverflow = (layout.quickSearch && !inlineSearch) || overflow.length > 0
  useEffect(() => {
    if (!hasOverflow && drawer === 'tools') setDrawer(null)
  }, [hasOverflow, drawer])
  const [windowWidth, setWindowWidth] = useState(window.innerWidth)
  useLayoutEffect(() => {
    const resize = (): void => setWindowWidth(window.innerWidth)
    window.addEventListener('resize', resize)
    return () => window.removeEventListener('resize', resize)
  }, [])
  const sidebarPixels =
    tabLayout === 'vertical' ? fitSidebar(windowWidth, sidebarFolded ? 48 : sidebarWidth) : 0
  const strip = {
    tabs: visibleTabs,
    all: browserState.tabs,
    activeId: browserState.activeTabId,
    pinnedIds: activeWorkspace?.pinnedTabIds,
    tools: tabTools,
    loadedTabIds,
    enteringTabIds,
    previewEnabled: personal.hoverPreview && !activeTab?.isIncognito,
    rightClose: personal.rightClose,
    close: handleCloseTab
  }
  return (
    <div
      className={`browser-root browser-layout-${tabLayout} ${hasWebPanelShortcuts ? 'browser-has-web-panels' : ''} ${bookmarksVisible && !isFullscreen ? 'browser-bookmark-bar-visible' : ''} ${isFullscreen ? 'browser-fullscreen' : ''}`}
    >
      {/* ===== Left Icon Bar (Web Panels) ===== */}
      {hasWebPanelShortcuts && !isFullscreen && (
        <div className="left-icon-bar">
          <div className="left-icon-list">
            {webPanels.map((panel) => (
              <button
                key={panel.id}
                className={`left-icon-btn ${activePanelId === panel.id && panelVisible ? 'active' : ''}`}
                onClick={() => handlePanelToggle(panel.id)}
                onContextMenu={(e) => {
                  e.preventDefault()
                  if (confirm(`删除面板 "${panel.name}"？`)) {
                    handleRemovePanel(panel.id)
                  }
                }}
                title={panel.name}
              >
                <span className="left-icon-emoji">{panel.icon}</span>
              </button>
            ))}
          </div>
          <button
            className="left-icon-btn left-icon-add"
            onClick={() => setShowAddPanelDialog(true)}
            title="添加网页面板"
          >
            <span className="left-icon-emoji">＋</span>
          </button>
        </div>
      )}

      {/* ===== Vertical Sidebar (Workspaces + Tabs) ===== */}
      {tabLayout === 'vertical' && !isFullscreen && (
        <div
          className={`vertical-sidebar ${sidebarPixels === 48 ? 'collapsed' : ''}`}
          style={{ width: sidebarPixels }}
          onMouseEnter={handleSidebarMouseEnter}
          onMouseLeave={handleSidebarMouseLeave}
        >
          <div className="vsidebar-workspaces">
            {workspaces.map((ws) => (
              <button
                key={ws.id}
                className={`vsidebar-ws-btn ${activeWorkspaceId === ws.id ? 'active' : ''}`}
                style={{ ['--ws-color' as string]: ws.color }}
                onClick={() => handleSwitchWorkspace(ws.id)}
                onContextMenu={(e) => {
                  e.preventDefault()
                  handleRemoveWorkspace(ws.id)
                }}
                title={ws.name}
              >
                <span className="vsidebar-ws-icon">{ws.icon}</span>
              </button>
            ))}
            <button
              className="vsidebar-ws-btn vsidebar-ws-add"
              onClick={() => {
                setShowNewWorkspaceDialog(true)
              }}
              title="新建工作区"
            >
              ＋
            </button>
          </div>
          <div className="vsidebar-divider" />
          <TabStrip {...strip} vertical />
          <div className="vsidebar-footer">
            <button
              className="vsidebar-footer-btn"
              onClick={handleNewTab}
              title="新标签页 (Ctrl+T)"
            >
              <ChromeIcon name="plus" />
            </button>
            <button
              className="vsidebar-footer-btn"
              onClick={handleToggleAutoCollapse}
              title={autoCollapse ? '关闭自动收起' : '开启自动收起'}
            >
              {autoCollapse ? '⇤' : '⇥'}
            </button>
            <button
              className="vsidebar-footer-btn"
              onClick={handleToggleTabLayout}
              title="切换为水平标签栏"
            >
              <ChromeIcon name="layout" />
            </button>
          </div>
        </div>
      )}

      {showNewWorkspaceDialog &&
        createPortal(
          <div
            className="ws-dialog-overlay"
            onClick={(e) => {
              if (e.target === e.currentTarget) {
                setShowNewWorkspaceDialog(false)
              }
            }}
          >
            <div className="ws-dialog" onClick={(e) => e.stopPropagation()}>
              <div className="ws-dialog-title">新建工作区</div>
              <input
                className="ws-dialog-input"
                type="text"
                placeholder="工作区名称"
                value={newWorkspaceName}
                onChange={(e) => setNewWorkspaceName(e.target.value)}
                autoFocus
              />
              <div className="ws-dialog-section-label">图标</div>
              <div className="ws-dialog-emoji-grid">
                {['📁', '💼', '🎨', '🚀', '⚡', '🌟', '🎯', '📚', '🎮', '🛠️'].map((emo) => (
                  <button
                    key={emo}
                    className={`ws-dialog-emoji ${newWorkspaceIcon === emo ? 'active' : ''}`}
                    onClick={() => setNewWorkspaceIcon(emo)}
                  >
                    {emo}
                  </button>
                ))}
              </div>
              <div className="ws-dialog-section-label">颜色</div>
              <div className="ws-dialog-color-grid">
                {[
                  '#6366f1',
                  '#ec4899',
                  '#22c55e',
                  '#eab308',
                  '#ef4444',
                  '#06b6d4',
                  '#a855f7',
                  '#f97316'
                ].map((c) => (
                  <button
                    key={c}
                    className={`ws-dialog-color ${newWorkspaceColor === c ? 'active' : ''}`}
                    style={{ background: c }}
                    onClick={() => setNewWorkspaceColor(c)}
                  />
                ))}
              </div>
              <div className="ws-dialog-actions">
                <button
                  className="ws-dialog-btn"
                  onClick={() => {
                    setShowNewWorkspaceDialog(false)
                  }}
                >
                  取消
                </button>
                <button
                  className="ws-dialog-btn ws-dialog-btn-primary"
                  onClick={handleAddWorkspace}
                >
                  创建
                </button>
              </div>
            </div>
          </div>,
          document.body
        )}

      <div
        className="main-area browser-shell browser-ui-shell"
        data-split={splitViewActive || undefined}
        style={{ ['--page-top' as string]: `${pageTop}px` }}
        data-hover-url-active={hoverUrl ? 'true' : undefined}
      >
        <div className="browser-chrome">
          <div className="tab-bar">
            <button
              className="zhi-logo-btn"
              onClick={() => handleFullscreenToggle().catch(reportUIError)}
              title="切换全屏"
              aria-label="切换全屏"
              aria-pressed={isFullscreen}
            >
              <svg viewBox="0 0 28 24" width="25" height="22" aria-hidden>
                <path
                  fill="currentColor"
                  d="M5 2H26L18 11H11L15 6H2ZM2 13L8 7L13 13H9L8 12L7 13ZM15 13H22L18 18H27L24 22H5Z"
                />
              </svg>
            </button>
            {tabLayout === 'horizontal' && (
              <button
                className="workspace-picker chrome-trigger"
                onClick={() => toggleDrawer('workspaces')}
                aria-expanded={drawer === 'workspaces'}
                title="切换工作区"
              >
                <span>{activeWorkspace?.name || '默认'}</span>
                <ChromeIcon name="chevron" />
              </button>
            )}
            <TabStrip {...strip} />
            <button
              className="new-tab-btn tabbar-new-tab-btn"
              onClick={handleNewTab}
              title="新标签页 (Ctrl+T)"
            >
              <ChromeIcon name="plus" />
            </button>
            <button
              className="menu-button tabbar-aux-btn chrome-trigger tab-search-btn"
              title="搜索标签页"
              aria-label="搜索标签页"
              aria-expanded={drawer === 'tabs'}
              onClick={() => toggleDrawer('tabs')}
            >
              <ChromeIcon name="search" />
            </button>
            <button
              data-title-item="private"
              className="new-tab-btn incognito-tab-btn tabbar-aux-btn"
              onClick={handleNewIncognitoTab}
              title="新建无痕标签页 (Ctrl+Shift+N)"
            >
              <ChromeIcon name="private" />
            </button>
            <button
              data-title-item="theme"
              ref={themeBtnRef}
              className="menu-button tabbar-aux-btn theme-btn"
              onClick={() => handleOpenThemeMenu().catch(reportUIError)}
              title="主题菜单"
              aria-label="主题菜单"
            >
              <svg
                width="16"
                height="16"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
              >
                <path d="M12 3a9 9 0 1 0 0 18h.5a2.5 2.5 0 0 0 0-5H12a2 2 0 0 1 0-4h4a4 4 0 0 0 4-4 9 9 0 0 0-8-5z" />
                <circle cx="7.5" cy="10.5" r="1" />
                <circle cx="10.5" cy="7.5" r="1" />
                <circle cx="14.5" cy="7.5" r="1" />
              </svg>
            </button>
            <div data-title-item="extensions" className="extensions-toolbar-wrap">
              <button
                className={`menu-button tabbar-aux-btn chrome-trigger extensions-manage-btn ${extensionsMenuOpen ? 'active' : ''}`}
                onClick={handleOpenExtensionsMenu}
                title="扩展"
                aria-label="扩展"
                aria-haspopup="menu"
                aria-expanded={extensionsMenuOpen}
              >
                <svg
                  width="16"
                  height="16"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.9"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                >
                  <path d="M14.3 2.8a2.1 2.1 0 0 0-2.1 2.1v1.4h-2.8V4.9a2.1 2.1 0 0 0-4.2 0v2.8H3.8a2.1 2.1 0 1 0 0 4.2h1.4v2.8H3.8a2.1 2.1 0 1 0 0 4.2h2.8v1.4a2.1 2.1 0 1 0 4.2 0v-1.4h2.8v1.4a2.1 2.1 0 1 0 4.2 0v-2.8h1.4a2.1 2.1 0 1 0 0-4.2h-1.4v-2.8h1.4a2.1 2.1 0 1 0 0-4.2h-2.8V4.9a2.1 2.1 0 0 0-2.1-2.1z" />
                </svg>
              </button>
            </div>
            <button
              data-title-item="variant"
              className={`menu-button tabbar-aux-btn ui-visual-mode-btn ui-visual-mode-btn-${uiVisualMode}`}
              onClick={handleToggleUiVisualMode}
              title={uiVisualMode === 'lumen' ? '当前：炫。点击切换到雅' : '当前：雅。点击切换到炫'}
              aria-label={uiVisualMode === 'lumen' ? '当前视觉模式：炫' : '当前视觉模式：雅'}
              aria-pressed={uiVisualMode === 'lumen'}
            >
              {uiVisualMode === 'lumen' ? '炫' : '雅'}
            </button>
            {settings?.toolbar.settingsButton !== false && (
              <button
                data-title-item="settings"
                className={`menu-button tabbar-settings-btn tabbar-aux-btn ${activePanel === 'settings' ? 'active' : ''}`}
                onClick={handleShowSettings}
                title="设置"
                aria-pressed={activePanel === 'settings'}
              >
                <ChromeIcon name="settings" />
              </button>
            )}
            <button
              className="menu-button tabbar-aux-btn"
              onClick={() => {
                if (activeTab) window.api.loadUrl(activeTab.id, 'zhi://all')
                else window.api.createTab('zhi://all')
              }}
              title="超级菜单"
              style={{ order: 10 }}
            >
              <ChromeIcon name="menu" />
            </button>
          </div>

          <div className="toolbar" ref={toolbarRef}>
            <div className="nav-buttons">
              <button
                className="nav-btn"
                onClick={() => handleToggleTabLayout().catch(reportUIError)}
                title={tabLayout === 'horizontal' ? '切换为垂直标签栏' : '切换为水平标签栏'}
              >
                <ChromeIcon name="layout" />
              </button>
              {settings?.toolbar.backButton !== false && (
                <button
                  className="nav-btn"
                  onClick={() => activeTab && window.api.goBack(activeTab.id)}
                  disabled={!activeTab?.canGoBack}
                  title="后退 (Alt+←)"
                >
                  <ChromeIcon name="back" />
                </button>
              )}
              {settings?.toolbar.forwardButton !== false && (
                <button
                  className="nav-btn"
                  onClick={() => activeTab && window.api.goForward(activeTab.id)}
                  disabled={!activeTab?.canGoForward}
                  title="前进 (Alt+→)"
                >
                  <ChromeIcon name="forward" />
                </button>
              )}
              {settings?.toolbar.reloadStopButton !== false && (
                <button
                  className="nav-btn"
                  onClick={() => {
                    if (!activeTab) return
                    activeTab.isLoading
                      ? window.api.stop(activeTab.id)
                      : window.api.reload(activeTab.id)
                  }}
                  title={activeTab?.isLoading ? '停止 (Esc)' : '刷新 (Ctrl+R)'}
                >
                  <ChromeIcon name={activeTab?.isLoading ? 'close' : 'reload'} />
                </button>
              )}
              {settings?.toolbar.homeButton !== false && (
                <button
                  className="nav-btn"
                  onClick={() =>
                    activeTab &&
                    window.api.loadUrl(activeTab.id, settings?.startup.homepageUrl || '')
                  }
                  title="主页"
                >
                  <ChromeIcon name="home" />
                </button>
              )}
            </div>

            {leftTools.length > 0 && (
              <div className="toolbar-actions toolbar-left-actions">
                {leftTools.map((tool) => (
                  <ToolButton key={tool.icon} tool={tool} />
                ))}
              </div>
            )}
            <AddressBar
              wrapper={addressBarWrapperRef}
              input={urlInputRef}
              tab={activeTab}
              layout={layout}
              value={inputUrl}
              selected={selectedAddressSuggestionIndex}
              suggestions={showSuggestions}
              bookmark={addressBookmark}
              toast={showToast}
              onMouseDown={handleUrlMouseDown}
              onKeyDown={handleUrlKeyDown}
              edit={(value) => {
                setInputUrl(value)
                setSelectedAddressSuggestionIndex(0)
                setAddressSuggestions([])
              }}
              focus={() => {
                setDrawer(null)
                setExtensionsMenuOpen(false)
                setIsEditingAddress(true)
                if (!inputUrl.trim()) setAddressSuggestions([])
              }}
              blur={() => {
                setIsEditingAddress(false)
                setAddressSuggestions([])
                if (activeTab) setInputUrl(activeTab.isNewTab ? '' : activeTab.url)
              }}
            />

            {inlineSearch && quickSearchBox}
            <div className="toolbar-actions toolbar-right-actions">
              {rightTools.map((tool) => (
                <ToolButton key={tool.icon} tool={tool} />
              ))}
              {hasOverflow && (
                <button
                  className="action-btn chrome-trigger tools-trigger"
                  title="更多工具"
                  aria-label="更多工具"
                  aria-expanded={drawer === 'tools'}
                  onClick={() => toggleDrawer('tools')}
                >
                  <ChromeIcon name="more" />
                </button>
              )}
            </div>
          </div>
        </div>

        {splitViewActive && (
          <div className="split-view-bar">
            <button
              className="split-view-btn"
              onClick={() => window.api.splitViewGoBack().catch(reportUIError)}
              title="右侧后退"
            >
              ←
            </button>
            <button
              className="split-view-btn"
              onClick={() => window.api.splitViewGoForward().catch(reportUIError)}
              title="右侧前进"
            >
              →
            </button>
            <button
              className="split-view-btn"
              onClick={() => window.api.splitViewReload().catch(reportUIError)}
              title="右侧刷新"
            >
              ↻
            </button>
            <input
              className="split-view-url"
              value={splitViewInput}
              onChange={(e) => setSplitViewInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key !== 'Enter' || e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229)
                  return
                const value = splitViewInput.trim()
                if (!value) return
                const request = ++splitRequest.current
                const onFailure = (): void => {
                  if (request === splitRequest.current)
                    showToast('右侧页面加载失败，请检查地址', 'error')
                }
                window.api.splitViewNavigate(value).then((ok) => {
                  if (!ok) onFailure()
                }, onFailure)
              }}
              aria-label="右侧窗口地址"
              placeholder="在右侧搜索或输入网址"
            />
            <button
              className="split-view-btn close"
              onClick={() => handleSplitViewClose().catch(reportUIError)}
              title="关闭分屏"
            >
              ✕
            </button>
          </div>
        )}

        {showDrawer && (
          <div ref={drawerRef} className="chrome-drawer">
            {tabTools.bar}
            {drawer === 'workspaces' && (
              <div className="hbar-workspaces">
                {workspaces.map((ws) => (
                  <button
                    key={ws.id}
                    className={`hbar-ws-btn ${activeWorkspaceId === ws.id ? 'active' : ''}`}
                    style={{ ['--ws-color' as string]: ws.color }}
                    onClick={() => {
                      setDrawer(null)
                      void handleSwitchWorkspace(ws.id)
                    }}
                    onContextMenu={(e) => {
                      e.preventDefault()
                      handleRemoveWorkspace(ws.id)
                    }}
                    title={ws.name}
                  >
                    {ws.name}
                  </button>
                ))}
                <button
                  className="hbar-ws-btn hbar-ws-add"
                  onClick={() => {
                    setDrawer(null)
                    setShowNewWorkspaceDialog(true)
                  }}
                  title="新建工作区"
                >
                  新建工作区
                </button>
              </div>
            )}
            {drawer === 'tabs' && (
              <TabSearch
                tabs={browserState.tabs}
                closed={browserState.recentlyClosed}
                activeId={browserState.activeTabId}
                onSelect={selectSearchedTab}
                onDismiss={() => setDrawer(null)}
              />
            )}
            {drawer === 'tools' && (
              <div className="tools-drawer" role="group" aria-label="更多工具">
                {layout.quickSearch && !inlineSearch && quickSearchBox}
                {overflow.map((tool) => (
                  <ToolButton
                    key={tool.icon}
                    tool={tool}
                    expanded
                    onSelect={() => setDrawer(null)}
                  />
                ))}
              </div>
            )}
            {extensionsMenuOpen && (
              <div className="extensions-toolbar-menu" role="menu">
                <div className="extensions-toolbar-menu-head">
                  <strong>扩展</strong>
                  <span>{toolbarExtensions.length} 个已安装</span>
                </div>
                <div className="extensions-toolbar-list">
                  {extensionsMenuLoading && (
                    <div className="extensions-toolbar-empty">正在加载扩展...</div>
                  )}
                  {!extensionsMenuLoading && toolbarExtensions.length === 0 && (
                    <div className="extensions-toolbar-empty">暂无已安装扩展</div>
                  )}
                  {!extensionsMenuLoading &&
                    toolbarExtensions.map((extension) => {
                      const iconPath =
                        extension.icons['128'] ||
                        extension.icons['48'] ||
                        extension.icons['32'] ||
                        extension.icons['16'] ||
                        ''
                      return (
                        <div
                          key={extension.id}
                          className={`extensions-toolbar-item ${!extension.enabled ? 'is-disabled' : ''}`}
                        >
                          <div className="extensions-toolbar-icon">
                            {iconPath ? (
                              <img
                                src={`${extension.url}${iconPath}`}
                                alt=""
                                onError={(event) => (event.currentTarget.style.display = 'none')}
                              />
                            ) : (
                              <span>{extension.name.slice(0, 1).toUpperCase()}</span>
                            )}
                          </div>
                          <div className="extensions-toolbar-main">
                            <strong>{extension.name}</strong>
                            <span>
                              {extension.enabled
                                ? extension.description || `v${extension.version}`
                                : '已停用'}
                            </span>
                          </div>
                          <div className="extensions-toolbar-actions">
                            <button
                              type="button"
                              onClick={() =>
                                handleOpenExtensionUrl(extension.optionsUrl, '这个扩展没有设置页面')
                              }
                              disabled={!extension.enabled || !extension.optionsUrl}
                            >
                              设置
                            </button>
                            <button
                              type="button"
                              onClick={() =>
                                handleOpenExtensionUrl(extension.popupUrl, '这个扩展没有弹窗页面')
                              }
                              disabled={!extension.enabled || !extension.popupUrl}
                            >
                              打开
                            </button>
                          </div>
                        </div>
                      )
                    })}
                </div>
                <button
                  className="extensions-toolbar-manage"
                  type="button"
                  onClick={handleOpenExtensionsManager}
                >
                  管理扩展
                </button>
              </div>
            )}
            {showSuggestions && (
              <div
                className="address-suggestions"
                id="address-options"
                role="listbox"
                aria-label="地址建议"
              >
                {addressSuggestions.map((suggestion, index) => (
                  <button
                    id={'address-option-' + index}
                    role="option"
                    tabIndex={-1}
                    aria-selected={index === selectedAddressSuggestionIndex}
                    key={`${suggestion.type}-${suggestion.url}`}
                    className={`address-suggestion-item ${index === selectedAddressSuggestionIndex ? 'active' : ''}`}
                    onMouseDown={(event) => {
                      event.preventDefault()
                      handleAddressSuggestionNavigate(suggestion)
                    }}
                    onMouseEnter={() => setSelectedAddressSuggestionIndex(index)}
                  >
                    <span className="address-suggestion-icon">
                      <SiteIcon src={suggestion.favicon}>
                        <span>
                          {suggestion.type === 'default'
                            ? '⌕'
                            : suggestion.type === 'bookmark'
                              ? '★'
                              : '↺'}
                        </span>
                      </SiteIcon>
                    </span>
                    <span className="address-suggestion-main">
                      <span className="address-suggestion-title">{suggestion.title}</span>
                      <span className="address-suggestion-url">{suggestion.url}</span>
                    </span>
                    <span className="address-suggestion-source">
                      {suggestion.type === 'default'
                        ? '默认'
                        : suggestion.type === 'bookmark'
                          ? '书签'
                          : suggestion.type === 'tab'
                            ? '切换标签'
                            : '历史'}
                    </span>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}
        {!isFullscreen && showBookmarkBar && (
          <div className="bookmark-bar" aria-label="书签栏" aria-hidden={!bookmarksVisible}>
            {bookmarks.length > 0 ? (
              bookmarks.map((bookmark) => (
                <button
                  key={bookmark.id || bookmark.url}
                  className="bookmark-bar-item"
                  onClick={() => handleOpenBookmarkFromBar(bookmark.url)}
                  title={bookmark.url}
                >
                  <SiteIcon className="bookmark-bar-item-icon" src={bookmark.favicon} />
                  <span className="bookmark-bar-item-title">{bookmark.title || bookmark.url}</span>
                </button>
              ))
            ) : (
              <span className="bookmark-bar-empty">将书签添加到书签栏以便快速访问</span>
            )}
          </div>
        )}

        {!isFullscreen && showFind && (
          <div className="find-bar">
            <input
              ref={findInputRef}
              className="find-input"
              type="text"
              value={findText}
              onChange={(e) => handleFindChange(e.target.value)}
              onKeyDown={handleFindKeyDown}
              placeholder="在页面中查找"
              spellCheck={false}
            />
            <button
              className="find-btn find-case"
              title="区分大小写"
              aria-pressed={matchCase}
              onClick={() => {
                setMatchCase(!matchCase)
                if (activeTab && findText)
                  window.api.findStart(activeTab.id, findText, { matchCase: !matchCase })
              }}
            >
              Aa
            </button>
            {findResult && (
              <span className="find-count">
                {findResult.matches > 0
                  ? `${findResult.activeMatchOrdinal}/${findResult.matches}`
                  : '0/0'}
              </span>
            )}
            <button
              className="find-btn"
              onClick={() => activeTab && window.api.findNext(activeTab.id, false)}
              title="上一项 (Shift+Enter)"
            >
              ▲
            </button>
            <button
              className="find-btn"
              onClick={() => activeTab && window.api.findNext(activeTab.id, true)}
              title="下一项 (Enter)"
            >
              ▼
            </button>
            <button className="find-btn find-close" onClick={handleCloseFind} title="关闭 (Esc)">
              ✕
            </button>
          </div>
        )}

        {!isFullscreen && activeTab?.error && (
          <div className="error-bar">
            <span className="error-text">
              页面没打开：可能是地址写错了、网络断了，或者对面服务器在摸鱼。技术信息：
              {activeTab.error.url} · {activeTab.error.errorDescription} (
              {activeTab.error.errorCode})
            </span>
            <button className="error-retry-btn" onClick={() => window.api.retryLoad(activeTab.id)}>
              重新加载
            </button>
            <button
              className="error-secondary-btn"
              onClick={() => activeTab && window.api.goBack(activeTab.id)}
              disabled={!activeTab.canGoBack}
            >
              返回
            </button>
            <button
              className="error-secondary-btn"
              onClick={() => {
                window.api
                  .copyToClipboard(activeTab.error?.url || activeTab.url)
                  .catch(reportUIError)
                showToast('已复制到剪贴板')
              }}
            >
              复制地址
            </button>
          </div>
        )}

        {toast && <div className={`toast toast-${toast.tone || 'info'}`}>{toast.text}</div>}

        {passwordSavePrompt &&
          createPortal(
            <div className="password-prompt password-save-prompt">
              <div className="password-prompt-main">
                <strong>{passwordSavePrompt.existing ? '更新密码？' : '保存密码？'}</strong>
                <span title={passwordSavePrompt.url}>
                  {passwordSavePrompt.url} · {passwordSavePrompt.username || '未填写用户名'}
                </span>
              </div>
              <div className="password-prompt-actions">
                <button onClick={() => setPasswordSavePrompt(null)}>忽略</button>
                <button
                  className="primary"
                  onClick={() => handleSaveDetectedPassword().catch(reportUIError)}
                >
                  {passwordSavePrompt.existing ? '更新' : '保存'}
                </button>
              </div>
            </div>,
            document.body
          )}

        {passwordFillPrompt &&
          createPortal(
            <div className="password-prompt password-fill-prompt">
              <div className="password-prompt-main">
                <strong>填充密码</strong>
                <span title={passwordFillPrompt.url}>
                  {passwordFillPrompt.url} ·{' '}
                  {passwordFillPrompt.entries[0]?.username || '未填写用户名'}
                </span>
              </div>
              <div className="password-prompt-actions">
                <button onClick={() => setPasswordFillPrompt(null)}>关闭</button>
                {passwordFillPrompt.entries.slice(0, 2).map((entry) => (
                  <button
                    key={entry.id}
                    className="primary"
                    onClick={() => handleFillDetectedPassword(entry.id).catch(reportUIError)}
                  >
                    {entry.username || '填充'}
                  </button>
                ))}
              </div>
            </div>,
            document.body
          )}

        {activeTab?.isHibernated && (
          <section className="sleeping-page">
            <strong>标签页已休眠</strong>
            <p>{activeTab.title || activeTab.url}</p>
            <button className="btn-primary" onClick={() => window.api.switchTab(activeTab.id)}>
              唤醒标签页
            </button>
          </section>
        )}
        {!activeTab?.isHibernated &&
          (activeTab?.isNewTab || activeTab?.url === 'zhi://newtab' || activeTab?.url === '') && (
            <NewTabPage
              layout={layout}
              publicProfile={!!settings?.publicProfile && !activeTab?.isIncognito}
              onNavigate={navigateFromHome}
            />
          )}
        {activeTab?.url &&
          /^zhi:\/\/(all|settings|bookmarks|history|downloads|shortcuts|commands|extensions|themes)\/?$/i.test(
            activeTab.url
          ) && (
            <Suspense fallback={null}>
              <PanelHost
                key={activeTab.url}
                mode="all"
                directSettings={/^zhi:\/\/settings\/?$/i.test(activeTab.url)}
                initialPanelType={getSuperMenuPageFromUrl(activeTab.url)}
              />
            </Suspense>
          )}

        {/* ===== Add Panel Dialog ===== */}
        {showAddPanelDialog && (
          <div
            className="dialog-overlay"
            onClick={() => !savingPanel && setShowAddPanelDialog(false)}
            onKeyDown={(e) => {
              if (e.key === 'Escape' && !e.nativeEvent.isComposing && !savingPanel) {
                setShowAddPanelDialog(false)
              }
            }}
          >
            <div
              className="dialog-box add-panel-dialog"
              role="dialog"
              aria-modal="true"
              aria-labelledby="add-panel-title"
              onClick={(e) => e.stopPropagation()}
            >
              <h3 className="dialog-title" id="add-panel-title">
                添加网页面板
              </h3>

              <div className="dialog-field">
                <label className="dialog-label">图标</label>
                <div className="icon-picker">
                  {['🌐', '🎵', '🤖', '💬', '📝', '📧', '📺', '🎮', '📚', '🔧', '☁️', '📊'].map(
                    (emoji) => (
                      <button
                        key={emoji}
                        className={`icon-picker-item ${newPanelIcon === emoji ? 'active' : ''}`}
                        disabled={savingPanel}
                        aria-pressed={newPanelIcon === emoji}
                        onClick={() => setNewPanelIcon(emoji)}
                      >
                        {emoji}
                      </button>
                    )
                  )}
                </div>
              </div>

              <div className="dialog-field">
                <label className="dialog-label" htmlFor="new-panel-name">
                  名称
                </label>
                <input
                  id="new-panel-name"
                  disabled={savingPanel}
                  className="dialog-input"
                  type="text"
                  value={newPanelName}
                  onChange={(e) => setNewPanelName(e.target.value)}
                  placeholder="如：网易云音乐"
                  autoFocus
                />
              </div>

              <div className="dialog-field">
                <label className="dialog-label" htmlFor="new-panel-url">
                  网址
                </label>
                <input
                  id="new-panel-url"
                  disabled={savingPanel}
                  className="dialog-input"
                  type="text"
                  value={newPanelUrl}
                  onChange={(e) => setNewPanelUrl(e.target.value)}
                  placeholder="https://music.163.com"
                  onKeyDown={(e) => {
                    if (
                      e.key === 'Enter' &&
                      !e.nativeEvent.isComposing &&
                      e.nativeEvent.keyCode !== 229
                    ) {
                      handleAddPanel().catch(reportUIError)
                    }
                  }}
                />
              </div>

              <div className="dialog-actions">
                <button
                  className="dialog-btn dialog-btn-cancel"
                  disabled={savingPanel}
                  onClick={() => setShowAddPanelDialog(false)}
                >
                  取消
                </button>
                <button
                  className="dialog-btn dialog-btn-confirm"
                  onClick={() => handleAddPanel().catch(reportUIError)}
                  disabled={savingPanel || !newPanelName.trim() || !newPanelUrl.trim()}
                >
                  {savingPanel ? '正在添加…' : '添加'}
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  )
}
