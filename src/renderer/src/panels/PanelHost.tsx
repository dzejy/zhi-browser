import { reportUIError } from '../reportError'
import { useLocalClicks } from '../shell/useLocalClicks'
import { useBrowserState } from '../shell/useBrowserState'
import { SettingsNav, type Section } from '../settings/SettingsNav'
import { useState, useEffect, useLayoutEffect, useRef, useCallback, lazy, Suspense } from 'react'
import { aiConfigured, type AIResponse, type AIStart, type AIStatus } from '../../../shared/aiTypes'
import { ChromeIcon } from '../components/ChromeTools'
import { BookmarksPage } from '../pages/bookmarks/BookmarksPage'
import { HistoryPage } from '../pages/history/HistoryPage'
import { DownloadsPage } from '../pages/downloads/DownloadsPage'
import type { BrowserSettings, BookmarkItem, AboutInfo } from '../../../shared/types'
import { useAppearance } from '../shell/appearance'
import {
  type SuperMenuPage,
  type ToastTone,
  type LocalToastMessage,
  type WebPanelItem
} from '../shell/surfaces'
import ManagementNav from './ManagementNav'
import { renderMarkdownMessage } from '../panels/Markdown'

import type { DeepPartial } from '../settings/section-types'
import SkeletonRows from '../components/SkeletonRows'

const ExtensionsPage = lazy(() =>
  import('../pages/extensions/ExtensionsPage').then((m) => ({ default: m.ExtensionsPage }))
)
const ThemesPage = lazy(() =>
  import('../pages/themes/ThemesPage').then((m) => ({ default: m.ThemesPage }))
)
const CommandsPage = lazy(() =>
  import('../pages/commands/CommandsPage').then((m) => ({ default: m.CommandsPage }))
)
const ShortcutsPage = lazy(() =>
  import('../pages/shortcuts/ShortcutsPage').then((m) => ({ default: m.ShortcutsPage }))
)
const SettingsPanel = lazy(() => import('../settings/SettingsPanel'))
const AISettings = lazy(() => import('../settings/AISettings'))
interface ConfirmDialogState {
  title: string
  message: string
  confirmLabel: string
  cancelLabel: string
  danger?: boolean
  onConfirm: () => void | Promise<void>
}

interface UserScriptItem {
  id: string
  meta: {
    name: string
    version: string
    description: string
    author: string
    match: string[]
  }
  enabled: boolean
  installTime: number
  updateTime: number
}

const ResearchTools = lazy(() => import('../panels/ResearchTools'))
const ProxyPanel = lazy(() => import('../panels/ProxyPanel'))
const SnifferPanel = lazy(() => import('../panels/SnifferPanel'))

const SUPER_MENU_PAGE_TITLES: Record<SuperMenuPage, string> = {
  bookmarks: '书签',
  history: '历史',
  downloads: '下载',
  settings: '设置',
  proxy: '代理',
  about: '关于',
  ai: 'AI 助手',
  scripts: '用户脚本',
  webpanel: '网页面板',
  sniffer: '资源嗅探',
  shortcuts: '快捷键',
  commands: '命令',
  extensions: '扩展',
  themes: '主题中心',
  notes: '笔记'
}

type AIInputMode = 'chat' | 'page' | 'library'
const aiModes = {
  chat: { label: '对话', placeholder: '输入问题，Shift + Enter 换行' },
  page: { label: '问本页', placeholder: '基于当前网页提问…' },
  library: { label: '搜资料', placeholder: '描述要查找的书签或历史记录…' }
}
interface AIChatMessage {
  sources?: string[]
  role: 'user' | 'assistant'
  content: string
}

function formatAboutInfo(aboutInfo: AboutInfo): string {
  return `${aboutInfo.appName} ${aboutInfo.appVersion}\nElectron ${aboutInfo.electronVersion}\nChromium ${aboutInfo.chromiumVersion}\nNode.js ${aboutInfo.nodeVersion}\n数据目录 ${aboutInfo.userDataPath}`
}

export default function PanelHost({
  mode = 'panel',
  directSettings = false,
  initialPanelType = 'bookmarks'
}: {
  mode?: 'panel' | 'all'
  directSettings?: boolean
  initialPanelType?: SuperMenuPage
} = {}): React.ReactElement {
  const isAllMenu = mode === 'all'
  const [section, setSection] = useState<Section>('startup')
  const goSection = (id: Section): void => {
    if (id === 'proxy' || id === 'ai') {
      if (!isAllMenu) window.api.showPanel(id)
      else setPanelType(id)
      if (id === 'ai') setAiShowSettings(true)
      return
    }
    if (directSettings) {
      setPanelType('settings')
      setAiShowSettings(false)
    }
    setSection(id)
  }
  const [panelType, setPanelType] = useState<SuperMenuPage>(initialPanelType)
  const [browserState, setBrowserState] = useBrowserState()
  const [bookmarks, setBookmarks] = useState<BookmarkItem[]>([])
  const [historyCount, setHistoryCount] = useState<number | null>(null)
  const [libraryRevision, setLibraryRevision] = useState(0)
  const [settings, setSettings] = useState<BrowserSettings | null>(null)
  useLocalClicks(!isAllMenu && !!settings?.personal.localStats)
  const [showBookmarkBar, setShowBookmarkBar] = useState(true)
  const [confirmDialog, setConfirmDialog] = useState<ConfirmDialogState | null>(null)
  const [aboutInfo, setAboutInfo] = useState<AboutInfo | null>(null)
  const [toast, setToast] = useState<LocalToastMessage | null>(null)
  const [aiMessages, setAiMessages] = useState<AIChatMessage[]>([])
  const activeAIRequest = useRef<symbol | null>(null)
  const completedAITurns = useRef<AIChatMessage[]>([])
  const [researchStart, setResearchStart] = useState<AIStart>()
  const [partialAI, setPartialAI] = useState('')
  const [retryAction, setRetryAction] = useState<(() => void) | null>(null)
  const [aiInput, setAiInput] = useState('')
  const [aiLoading, setAiLoading] = useState(false)
  const [aiError, setAiError] = useState<string | null>(null)
  const [aiStatus, setAiStatus] = useState<AIStatus | null>(null)
  const [aiContextLoading, setAiContextLoading] = useState(false)
  const [aiShowSettings, setAiShowSettings] = useState(false)
  const [aiMode, setAiMode] = useState<AIInputMode>('chat')
  const [failedPrompt, setFailedPrompt] = useState<{
    text: string
    mode: AIInputMode
    page?: string
  } | null>(null)
  const [userScripts, setUserScripts] = useState<UserScriptItem[]>([])
  const [scriptInstallUrl, setScriptInstallUrl] = useState('')
  const [webPanelVisible, setWebPanelVisible] = useState(false)
  const [savedWebPanels, setSavedWebPanels] = useState<WebPanelItem[]>([])
  const webPanelOpening = useRef(false)
  const [webPanelInput, setWebPanelInput] = useState('')
  const toastTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  useEffect(() => {
    return () => {
      if (toastTimer.current) clearTimeout(toastTimer.current)
    }
  }, [])

  const aiMessageListRef = useRef<HTMLDivElement | null>(null)
  const aiInputRef = useRef<HTMLTextAreaElement>(null)

  const showToast = useCallback((text: string, tone: ToastTone = 'success', duration = 2200) => {
    setToast({ id: `${Date.now()}`, text, duration, tone })
    if (toastTimer.current) clearTimeout(toastTimer.current)
    toastTimer.current = setTimeout(() => setToast(null), duration)
  }, [])

  useEffect(() => {
    if (!isAllMenu) return
    window.api.setAllMenuSectionTitle(SUPER_MENU_PAGE_TITLES[panelType] || '')
  }, [isAllMenu, panelType])

  const requestConfirm = useCallback(
    (
      title: string,
      message: string,
      confirmLabel: string,
      onConfirm: () => void | Promise<void>,
      cancelLabel = '我再想想',
      danger = true
    ): void => {
      setConfirmDialog({ title, message, confirmLabel, cancelLabel, danger, onConfirm })
    },
    []
  )

  const refreshAIContext = useCallback(async (): Promise<void> => {
    setAiContextLoading(true)
    try {
      try {
        const status = await window.api.getAIStatus()
        setAiStatus(status)
      } catch {
        setAiStatus(null)
      }
    } finally {
      setAiContextLoading(false)
    }
  }, [])

  useEffect(() => {
    if (panelType === 'ai') {
      const timer = setTimeout(() => {
        if (aiInputRef.current) {
          aiInputRef.current.focus()
        }
      }, 150)
      return () => clearTimeout(timer)
    }
    return undefined
  }, [panelType])

  useEffect(() => {
    if (panelType !== 'ai' || aiShowSettings) return undefined

    const frameId = window.requestAnimationFrame(() => {
      const messageList = aiMessageListRef.current
      if (messageList) {
        messageList.scrollTop = messageList.scrollHeight
      }
    })

    return () => window.cancelAnimationFrame(frameId)
  }, [aiError, aiLoading, aiMessages, aiShowSettings, panelType])

  useEffect(
    () =>
      window.api.onAIPartial((text) => {
        if (activeAIRequest.current) setPartialAI(text)
      }),
    []
  )
  const runAIAction = useCallback(async function executeAI(
    userLabel: string,
    request: () => Promise<AIResponse | null>,
    prompt?: { mode: AIInputMode; page?: string },
    retry = false
  ): Promise<void> {
    if (activeAIRequest.current) return
    const ticket = Symbol()
    activeAIRequest.current = ticket
    setAiLoading(true)
    setPartialAI('')
    setRetryAction(
      prompt
        ? null
        : () => () => {
            void executeAI(userLabel, request, undefined, true)
          }
    )
    setAiError(null)
    setFailedPrompt(prompt ? { text: userLabel, ...prompt } : null)
    if (!retry) setAiMessages((current) => [...current, { role: 'user', content: userLabel }])

    try {
      const result = await request()
      if (activeAIRequest.current !== ticket) return
      const text = result?.text
      if (result?.success && text) {
        setFailedPrompt(null)
        if (prompt?.mode === 'chat')
          completedAITurns.current = [
            ...completedAITurns.current.slice(-10),
            { role: 'user', content: userLabel },
            { role: 'assistant', content: text }
          ]
        setRetryAction(null)
        setAiMessages((current) => [
          ...current,
          { role: 'assistant', content: text, sources: result.sources }
        ])
      } else {
        setAiError(result?.error || '请求失败')
      }
    } catch {
      if (activeAIRequest.current === ticket) setAiError('请求异常')
    } finally {
      if (activeAIRequest.current === ticket) {
        activeAIRequest.current = null
        setAiLoading(false)
      }
    }
  }, [])

  const handleAITranslateSelection = useCallback(async (): Promise<void> => {
    await runAIAction('翻译选中内容', () => window.api.translateSelection())
  }, [runAIAction])

  const handleAIExplainSelection = useCallback(async (): Promise<void> => {
    await runAIAction('解释选中内容', () => window.api.explainSelection())
  }, [runAIAction])

  const handleAISummarizeSelection = useCallback(async (): Promise<void> => {
    await runAIAction('总结选中内容', () => window.api.summarizeSelection())
  }, [runAIAction])

  const activeAIPageTab = browserState.tabs.find((tab) => tab.id === browserState.activeTabId)
  const hasPage =
    !!activeAIPageTab &&
    !activeAIPageTab.isNewTab &&
    !activeAIPageTab.isHibernated &&
    !activeAIPageTab.isIncognito &&
    /^https?:\/\//i.test(activeAIPageTab.url) &&
    !activeAIPageTab.error &&
    !activeAIPageTab.url.startsWith('zhi://') &&
    !activeAIPageTab.isLoading
  const pageKey = activeAIPageTab ? JSON.stringify([activeAIPageTab.id, activeAIPageTab.url]) : ''
  const canRetry =
    failedPrompt && (!failedPrompt.page || (hasPage && failedPrompt.page === pageKey))
  const canSend = Boolean(
    aiStatus?.enabled &&
    aiStatus.configured &&
    (aiMode !== 'page' || hasPage) &&
    (!activeAIPageTab?.isIncognito || aiMode === 'chat')
  )
  const sendPrompt = (retry = false): void => {
    if (
      activeAIRequest.current ||
      !aiStatus?.enabled ||
      !aiStatus.configured ||
      (activeAIPageTab?.isIncognito && aiMode !== 'chat')
    )
      return
    const message = retry ? failedPrompt?.text : aiInput.trim()
    const mode = retry ? failedPrompt?.mode : aiMode
    if (!mode || !message || (retry && !canRetry) || (mode === 'page' && !hasPage)) return
    if (!retry) setAiInput('')
    void runAIAction(
      message,
      () => {
        if (mode === 'page') return window.api.askCurrentPage(message)
        if (mode === 'library') return window.api.aiSearchLibrary(message)
        return window.api.chatWithAI(message, completedAITurns.current)
      },
      { mode, page: mode === 'page' ? pageKey : undefined },
      retry
    )
  }

  const cancelPendingAI = useCallback((): void => {
    if (!activeAIRequest.current) return
    activeAIRequest.current = null
    window.api.cancelAIRequest().catch(reportUIError)
  }, [])
  useEffect(() => cancelPendingAI, [cancelPendingAI])
  const handleClearAIMessages = useCallback((): void => {
    cancelPendingAI()
    completedAITurns.current = []
    setFailedPrompt(null)
    setAiLoading(false)
    setAiMessages([])
    setRetryAction(null)
    setResearchStart(undefined)
    setPartialAI('')
    setAiError(null)
  }, [cancelPendingAI])

  useEffect(() => {
    setRetryAction(null)
    setResearchStart(undefined)
  }, [pageKey])
  const providerUrl =
    (settings && JSON.stringify([settings.ai.baseUrl, settings.ai.model])) || undefined
  const privateChat = Boolean(activeAIPageTab?.isIncognito)
  const aiScope = useRef({ privateChat, providerUrl })
  const regularChat = useRef<{
    messages: AIChatMessage[]
    turns: AIChatMessage[]
    input: string
    mode: AIInputMode
  } | null>(null)
  // Reset before paint so the previous scope's question, partial response and draft
  // cannot appear in a private tab. Only the regular conversation survives a switch.
  useLayoutEffect(() => {
    const previous = aiScope.current
    aiScope.current = { privateChat, providerUrl }
    const providerChanged =
      previous.providerUrl !== undefined && providerUrl !== previous.providerUrl
    if (!providerChanged && privateChat === previous.privateChat) return

    if (providerChanged) regularChat.current = null
    else if (privateChat) {
      regularChat.current = {
        messages: aiMessages,
        turns: completedAITurns.current,
        input: aiInput,
        mode: aiMode
      }
    }
    handleClearAIMessages()
    const restore = !privateChat ? regularChat.current : null
    setAiInput(restore?.input || '')
    setAiMode(restore?.mode || 'chat')
    if (restore) {
      completedAITurns.current = restore.turns
      setAiMessages(restore.messages)
      regularChat.current = null
    }
  }, [privateChat, providerUrl, aiMessages, aiInput, aiMode, handleClearAIMessages])

  const handleCopyAIMessage = useCallback(
    async (content: string): Promise<void> => {
      await window.api.copyToClipboard(content)
      showToast('已复制')
    },
    [showToast]
  )

  const handleAITriggeredAction = useCallback(
    (action: AIStart): void => {
      setPanelType('ai')
      setAiShowSettings(false)
      setAiError(null)
      refreshAIContext().catch(() => {
        /* panel context will retry when opened */
      })

      if (typeof action === 'object' || action === 'ask-selection') {
        setResearchStart(action)
      } else if (action === 'explain-selection') {
        handleAIExplainSelection().catch(() => setAiError('请求异常'))
      } else if (action === 'translate-selection') {
        handleAITranslateSelection().catch(() => setAiError('请求异常'))
      } else if (action === 'summarize-selection') {
        handleAISummarizeSelection().catch(() => setAiError('请求异常'))
      }
    },
    [
      handleAIExplainSelection,
      handleAISummarizeSelection,
      handleAITranslateSelection,
      refreshAIContext
    ]
  )

  useEffect(() => {
    const unsubPanelType = window.api.onPanelType((type) => {
      if (isAllMenu) return
      setPanelType(type)
      if (type !== 'ai') setAiShowSettings(false)
      if (type !== 'ai') {
        setAiMode('chat')
        setResearchStart(undefined)
      }
      setConfirmDialog(null)
      if (type === 'bookmarks' || type === 'history') setLibraryRevision((value) => value + 1)
    })
    const offNativeDownload = window.api.onDownloadUpdate((item) => {
      if (panelType === 'downloads' && item.phase === 'downloading')
        setBrowserState((current) => ({
          ...current,
          downloads: current.downloads.map((d) => (d.id === item.id ? item : d))
        }))
    })
    const unsubDownloadProgress = window.api.onDownloadProgress((progress) => {
      if (panelType !== 'downloads' || progress.status !== 'downloading') return
      setBrowserState((current) => ({
        ...current,
        downloads: current.downloads.map((item) =>
          item.id === progress.id && item.phase === 'downloading'
            ? {
                ...item,
                receivedBytes: progress.downloadedSize,
                totalBytes: progress.totalSize,
                speed: progress.speed
              }
            : item
        )
      }))
    })
    const unsubSettings = window.api.onSettings((updated) => {
      setSettings(updated)
      setAiStatus({
        enabled: updated.ai.enabled,
        configured: aiConfigured(updated.ai, updated.credentials.ai)
      })
    })
    const unsubBookmarkBar = window.api.onBookmarkBarChanged((visible) => {
      setShowBookmarkBar(visible)
    })
    const unsubUserScriptInstalled = window.api.onUserScriptInstalled((data) => {
      if (panelType === 'scripts') {
        loadUserScripts().catch(reportUIError)
      }
      showToast(`已安装脚本：${data.name}`)
    })
    const unsubClearData = window.api.onClearDataConfirm(() => {
      requestConfirm(
        '清除浏览数据？',
        '将清空浏览历史和下载记录。书签和设置不受影响。',
        '清除',
        async () => {
          if (!(await window.api.clearHistory()).success) {
            showToast('历史记录未清除，请检查本地存储后重试', 'error')
            return
          }
          setHistoryCount(0)
          setLibraryRevision((value) => value + 1)
          try {
            await window.api.clearDownloads()
          } catch {
            showToast('历史已清除，下载记录未清除，请重试', 'error')
            return
          }
          const downloads = await window.api.getDownloads()
          setBrowserState((current) => ({ ...current, downloads }))
          showToast('已清除')
        },
        '取消'
      )
    })

    window.api.getBookmarkBarVisible().then(setShowBookmarkBar)
    window.api.getSettings().then((loaded) => {
      setSettings(loaded)
    })
    return () => {
      unsubPanelType()
      offNativeDownload()
      unsubDownloadProgress()
      unsubSettings()
      unsubBookmarkBar()
      unsubClearData()
      unsubUserScriptInstalled()
    }
  }, [panelType, requestConfirm, showToast, isAllMenu, setBrowserState])

  useEffect(() => {
    const unsubscribe = window.api.onAITriggerAction(handleAITriggeredAction)
    return () => unsubscribe()
  }, [handleAITriggeredAction])

  useAppearance(isAllMenu ? null : settings)

  useEffect(() => {
    function handleKeyDown(e: KeyboardEvent): void {
      if (e.key !== 'Escape') return
      if (confirmDialog) {
        setConfirmDialog(null)
        return
      }
      if (isAllMenu) return
      window.api.hidePanel()
    }

    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [confirmDialog, isAllMenu])

  useEffect(() => {
    if (panelType === 'downloads') {
      void window.api
        .getDownloads()
        .then((downloads) => setBrowserState((s) => ({ ...s, downloads })))
    } else if (panelType === 'proxy') {
      window.api.getSettings().then((loaded) => {
        setSettings(loaded)
      })
    } else if (panelType === 'settings') {
      const requested = window.localStorage.getItem('zhi.settings.open')
      if (requested === 'search') {
        setSection('search')
        window.localStorage.removeItem('zhi.settings.open')
      }
      window.api.getSettings().then((loaded) => {
        setSettings(loaded)
      })
    } else if (panelType === 'about') {
      window.api.getAboutInfo().then(setAboutInfo).catch(reportUIError)
    } else if (panelType === 'ai') {
      Promise.resolve()
        .then(refreshAIContext)
        .catch(() => {
          /* context is optional */
        })
    } else if (panelType === 'scripts') {
      loadUserScripts().catch(reportUIError)
    } else if (panelType === 'webpanel') {
      loadSavedWebPanels().catch(reportUIError)
    }
  }, [
    panelType,
    setBrowserState,
    refreshAIContext,
    settings?.ai.enabled,
    settings?.ai.baseUrl,
    settings?.credentials.ai,
    settings?.ai.model,
    settings?.ai.maxInputChars
  ])

  useEffect(() => {
    let acceptInitial = true
    const unsubscribe = window.api.onBookmarksChanged((items) => {
      acceptInitial = false
      setBookmarks(items)
    })
    window.api
      .getBookmarks()
      .then((items) => {
        if (acceptInitial) setBookmarks(items)
      })
      .catch(() => {
        if (acceptInitial) showToast('书签读取失败，请重试', 'error')
      })
    return () => {
      acceptInitial = false
      unsubscribe()
    }
  }, [showToast])

  const showHistoryCount = isAllMenu && panelType !== 'history'
  useEffect(() => {
    if (!showHistoryCount) return
    let active = true
    window.api
      .historyGetAll({ limit: 1 })
      .then(({ total }) => {
        if (active) setHistoryCount(total)
      })
      .catch(() => {
        if (active) setHistoryCount(null)
      })
    return () => {
      active = false
    }
  }, [showHistoryCount])

  const canUseAI = Boolean(aiStatus?.enabled && aiStatus.configured)
  const aiUnavailableText = !aiStatus?.enabled
    ? '请在 AI 设置中启用 AI 功能。'
    : !aiStatus?.configured
      ? '请在 AI 设置中完成 Base URL、API Key 和模型名称。'
      : ''
  const pageActions = [
    { label: '总结全文', name: '省流版本', run: window.api.summarizeCurrentPage },
    { label: '核查事实', name: '丁真一下', run: window.api.verifyCurrentPage },
    { label: '补充资料', name: '全网通缉', run: window.api.searchCurrentPage },
    { label: '反方观点', name: '大司马模式', run: window.api.debateCurrentPage },
    { label: '生成问答', name: '你问我答', run: window.api.youAskCurrentPage },
    { label: '解释本页', name: '解释本页', run: window.api.explainCurrentPage }
  ]
  const aiPageInfo = activeAIPageTab
    ? {
        title: activeAIPageTab.isIncognito
          ? '无痕网页'
          : hasPage
            ? activeAIPageTab.title || '无标题'
            : '对话',
        url: hasPage ? new URL(activeAIPageTab.url).host : '未附加网页内容'
      }
    : null

  function closePanel(): void {
    if (panelType === 'ai') setAiShowSettings(false)
    if (isAllMenu) return
    window.api.hidePanel()
  }

  async function handleToggleBookmarkBar(): Promise<void> {
    const visible = await window.api.toggleBookmarkBar()
    setShowBookmarkBar(visible)
    showToast(visible ? '已显示书签栏' : '已隐藏书签栏')
  }

  function handleUpdateSettings(partial: DeepPartial<BrowserSettings>): void {
    window.api
      .updateSettings(partial)
      .then((updated) => {
        setSettings(updated)
        showToast('已保存')
      })
      .catch(() => showToast('设置未保存，请检查本地存储后重试', 'error'))
  }

  async function loadUserScripts(): Promise<void> {
    const scripts = await window.api.userscriptGetAll()
    setUserScripts(scripts)
  }

  async function handleToggleUserScript(id: string, enabled: boolean): Promise<void> {
    await window.api.userscriptToggle(id, enabled)
    await loadUserScripts()
    showToast(enabled ? '脚本已启用' : '脚本已停用')
  }

  function handleRemoveUserScript(id: string): void {
    requestConfirm('删除这个用户脚本？', '删除后脚本文件和配置会从本机移除。', '删除', async () => {
      await window.api.userscriptRemove(id)
      await loadUserScripts()
      showToast('脚本已删除')
    })
  }

  async function handleInstallFromUrl(): Promise<void> {
    if (!scriptInstallUrl.trim()) return
    const result = await window.api.userscriptInstallFromUrl(scriptInstallUrl.trim())
    if (result.success) {
      setScriptInstallUrl('')
      await loadUserScripts()
      showToast('脚本已安装')
    } else {
      showToast(result.error || '安装失败', 'error')
    }
  }

  async function handleUpdateUserScript(id: string): Promise<void> {
    const result = await window.api.userscriptUpdate(id)
    await loadUserScripts()
    showToast(
      result.success ? `已更新到 ${result.newVersion}` : result.error || '无需更新',
      result.success ? 'success' : 'info'
    )
  }

  async function loadSavedWebPanels(): Promise<void> {
    const [panels, visible] = await Promise.all([
      window.api.webPanelGetAll(),
      window.api.webPanelIsVisible()
    ])
    setSavedWebPanels(panels)
    setWebPanelVisible(visible)
  }

  useEffect(() => {
    if (panelType !== 'webpanel') return
    return window.api.onWebPanelsChanged(() => {
      void loadSavedWebPanels().catch(reportUIError)
    })
  }, [panelType])

  async function handleOpenWebPanel(input: string, savedId?: string): Promise<void> {
    if (webPanelOpening.current) return
    webPanelOpening.current = true
    try {
      const url = new URL(input)
      if (!['http:', 'https:'].includes(url.protocol)) throw new Error()
      const panels = await window.api.webPanelGetAll()
      let panel = savedId
        ? panels.find((p) => p.id === savedId)
        : panels.find((p) => p.url === input || p.url === url.href)
      if (savedId && !panel) throw new Error('面板已移除')
      if (!panel)
        panel = await window.api.webPanelAdd({ url: url.href, name: url.host, icon: '🌐' })
      const result = await window.api.webPanelToggle(panel.id)
      await loadSavedWebPanels()
      setWebPanelInput('')
      showToast(result.visible ? '网页面板已打开' : '网页面板已关闭')
    } catch {
      showToast('网页面板未打开，请检查网址和存储空间', 'error')
    } finally {
      webPanelOpening.current = false
    }
  }

  async function handleCloseWebPanel(): Promise<void> {
    await window.api.webPanelHide()
    setWebPanelVisible(false)
    showToast('网页面板已关闭')
  }

  async function handleAddWebPanel(): Promise<void> {
    const value = webPanelInput.trim()
    if (value)
      await handleOpenWebPanel(/^[a-z][a-z0-9+.-]*:/i.test(value) ? value : 'https://' + value)
  }

  async function handleRemoveWebPanel(id: string): Promise<void> {
    try {
      if (!(await window.api.webPanelRemove(id))) throw new Error()
      await loadSavedWebPanels()
      showToast('已移除')
    } catch {
      showToast('网页面板未移除，请重试', 'error')
    }
  }

  function handleUpdateAISettings(patch: Partial<BrowserSettings['ai']>): void {
    if (!settings) return

    setAiError(null)
    handleUpdateSettings({ ai: patch })
  }

  async function handleTestAIConnection(): Promise<void> {
    try {
      const result = await window.api.testAIConnection()
      if (result?.success) {
        showToast('AI 连接测试成功')
      } else {
        showToast(result?.error || 'AI 连接测试失败', 'error')
      }
    } catch {
      showToast('AI 连接测试失败', 'error')
    } finally {
      refreshAIContext().catch(() => undefined)
    }
  }

  async function handleOpenUserDataFolder(): Promise<void> {
    await window.api.openUserDataFolder()
    showToast('已打开数据目录')
  }

  async function handleCopyAboutInfo(aboutInfo: AboutInfo): Promise<void> {
    await window.api.copyToClipboard(formatAboutInfo(aboutInfo))
    showToast('版本信息已复制')
  }

  async function handleConfirmDialog(): Promise<void> {
    const dialog = confirmDialog
    if (!dialog) return
    try {
      await dialog.onConfirm()
    } catch (error) {
      reportUIError(error)
    } finally {
      setConfirmDialog(null)
    }
  }

  const activeSection = panelType === 'ai' || panelType === 'proxy' ? panelType : section
  return (
    <div className={`panel-only-shell ${isAllMenu ? 'all-menu-page' : ''}`}>
      {isAllMenu &&
        (directSettings ? (
          <aside className="all-menu-sidebar settings-sidebar">
            <div className="all-menu-brand">
              <strong>设置</strong>
            </div>
            <SettingsNav section={activeSection} select={goSection} full />
            <button
              className="all-menu-nav-item return-tools"
              onClick={() => window.api.openUrl('zhi://all', false)}
            >
              <ChromeIcon name="menu" />
              <span>全部工具</span>
            </button>
          </aside>
        ) : (
          <ManagementNav
            current={panelType}
            counts={{
              bookmarks: bookmarks.length,
              history: historyCount,
              downloads: browserState.downloads.length,
              scripts: userScripts.length,
              webpanel: savedWebPanels.length
            }}
            proxy={!!settings?.proxy.enabled}
            select={(id) => {
              setPanelType(id === 'appearance' ? 'settings' : id)
              setAiShowSettings(false)
              if (id === 'settings') setSection('startup')
              if (id === 'appearance') setSection('appearance')
            }}
          />
        ))}
      <div className={`panel panel-only-panel ${panelType}-panel`}>
        {panelType === 'bookmarks' && (
          <BookmarksPage
            key={libraryRevision}
            bookmarks={bookmarks}
            fullPage={isAllMenu}
            closePanel={closePanel}
            barVisible={showBookmarkBar}
            toggleBar={handleToggleBookmarkBar}
            showToast={showToast}
          />
        )}
        {panelType === 'history' && (
          <HistoryPage
            key={libraryRevision}
            fullPage={isAllMenu}
            closePanel={closePanel}
            updateCount={setHistoryCount}
            showToast={showToast}
          />
        )}
        {panelType === 'downloads' && (
          <DownloadsPage
            downloads={browserState.downloads}
            compact={!isAllMenu}
            closePanel={closePanel}
            requestConfirm={requestConfirm}
          />
        )}

        {panelType === 'notes' && (
          <>
            <div className="panel-header">
              <h3>快捷笔记</h3>
              <button className="panel-close" onClick={closePanel}>
                ✕
              </button>
            </div>
            <div className="panel-list settings-list">
              <div className="settings-group-title">笔记功能页</div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>打开快捷笔记</label>
                  <p>沿用现有的 Alt+N 快捷笔记窗口，入口保留在超级菜单里。</p>
                </div>
                <button onClick={() => window.api.quickNoteToggle().catch(reportUIError)}>
                  打开笔记
                </button>
              </div>
            </div>
          </>
        )}

        <Suspense fallback={<SkeletonRows />}>
          {panelType === 'shortcuts' && (
            <div className="all-embedded-page">
              <ShortcutsPage />
            </div>
          )}

          {panelType === 'commands' && (
            <div className="all-embedded-page">
              <CommandsPage />
            </div>
          )}

          {panelType === 'extensions' && (
            <div className="all-embedded-page">
              <ExtensionsPage />
            </div>
          )}

          {panelType === 'themes' && (
            <div className="all-embedded-page">
              <ThemesPage embedded />
            </div>
          )}
        </Suspense>
        {panelType === 'scripts' && (
          <>
            <div className="panel-header">
              <h3>用户脚本</h3>
              <button
                className="panel-header-btn"
                onClick={() => {
                  window.api.openUrl('zhi://extensions', true)
                  closePanel()
                }}
              >
                【脚本还不够?试试拓展】
              </button>
              <button className="panel-close" onClick={closePanel}>
                ✕
              </button>
            </div>
            <div className="script-install-bar">
              <input
                type="text"
                className="script-install-input"
                placeholder="输入 .user.js 链接安装..."
                value={scriptInstallUrl}
                onChange={(e) => setScriptInstallUrl(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') handleInstallFromUrl().catch(reportUIError)
                }}
              />
              <button
                className="script-install-btn"
                onClick={() => handleInstallFromUrl().catch(reportUIError)}
              >
                安装
              </button>
            </div>
            <div className="script-tip">
              <span>访问 Greasy Fork 点击脚本安装按钮，或粘贴 .user.js 链接。</span>
            </div>
            <div className="panel-list">
              {userScripts.length === 0 ? (
                <div className="panel-empty-state">
                  <p>暂无已安装的脚本</p>
                  <p>从 Greasy Fork 安装脚本或粘贴链接</p>
                </div>
              ) : (
                <div className="script-list">
                  {userScripts.map((script) => (
                    <div
                      key={script.id}
                      className={`script-item ${script.enabled ? '' : 'disabled'}`}
                    >
                      <div className="script-item-header">
                        <label className="script-toggle">
                          <input
                            type="checkbox"
                            checked={script.enabled}
                            onChange={(e) =>
                              handleToggleUserScript(script.id, e.target.checked).catch(
                                reportUIError
                              )
                            }
                          />
                          <span className="script-toggle-slider"></span>
                        </label>
                        <span className="script-name">{script.meta.name}</span>
                        <span className="script-version">v{script.meta.version}</span>
                      </div>
                      <div className="script-item-desc">{script.meta.description}</div>
                      <div className="script-item-meta">
                        <span className="script-author">{script.meta.author}</span>
                        <span className="script-match">
                          {script.meta.match.slice(0, 2).join(', ')}
                          {script.meta.match.length > 2 ? '...' : ''}
                        </span>
                      </div>
                      <div className="script-item-actions">
                        <button
                          className="script-action-btn"
                          onClick={() => handleUpdateUserScript(script.id).catch(reportUIError)}
                        >
                          更新
                        </button>
                        <button
                          className="script-action-btn danger"
                          onClick={() => handleRemoveUserScript(script.id)}
                        >
                          删除
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </>
        )}

        {panelType === 'sniffer' && (
          <Suspense fallback={<SkeletonRows />}>
            <SnifferPanel
              key={activeAIPageTab?.id + '-' + activeAIPageTab?.url}
              active={activeAIPageTab}
              close={closePanel}
              toast={showToast}
            />
          </Suspense>
        )}

        {panelType === 'webpanel' && (
          <>
            <div className="panel-header">
              <h3>网页面板</h3>
              <button className="panel-close" onClick={closePanel}>
                ✕
              </button>
            </div>
            <div className="panel-list">
              <div className="webpanel-input-bar">
                <input
                  type="text"
                  className="webpanel-input"
                  placeholder="输入网址添加面板..."
                  value={webPanelInput}
                  onChange={(e) => setWebPanelInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (
                      e.key === 'Enter' &&
                      !e.nativeEvent.isComposing &&
                      e.nativeEvent.keyCode !== 229
                    )
                      handleAddWebPanel().catch(reportUIError)
                  }}
                />
                <button
                  className="webpanel-add-btn"
                  onClick={() => handleAddWebPanel().catch(reportUIError)}
                >
                  添加
                </button>
              </div>

              <div className="webpanel-presets">
                <div className="webpanel-preset-title">常用面板</div>
                <div className="webpanel-preset-grid">
                  <button
                    className="webpanel-preset-item"
                    onClick={() =>
                      handleOpenWebPanel('https://chat.openai.com').catch(reportUIError)
                    }
                  >
                    <span className="webpanel-preset-icon">AI</span>
                    <span className="webpanel-preset-label">ChatGPT</span>
                  </button>
                  <button
                    className="webpanel-preset-item"
                    onClick={() =>
                      handleOpenWebPanel('https://translate.google.com').catch(reportUIError)
                    }
                  >
                    <span className="webpanel-preset-icon">译</span>
                    <span className="webpanel-preset-label">翻译</span>
                  </button>
                  <button
                    className="webpanel-preset-item"
                    onClick={() => handleOpenWebPanel('https://wx.qq.com').catch(reportUIError)}
                  >
                    <span className="webpanel-preset-icon">微</span>
                    <span className="webpanel-preset-label">微信</span>
                  </button>
                  <button
                    className="webpanel-preset-item"
                    onClick={() => handleOpenWebPanel('https://music.163.com').catch(reportUIError)}
                  >
                    <span className="webpanel-preset-icon">乐</span>
                    <span className="webpanel-preset-label">网易云</span>
                  </button>
                </div>
              </div>

              {savedWebPanels.length > 0 && (
                <div className="webpanel-saved">
                  <div className="webpanel-saved-title">已保存</div>
                  {savedWebPanels.map((panel) => (
                    <div key={panel.id} className="webpanel-saved-item">
                      <button
                        className="webpanel-saved-open"
                        onClick={() => handleOpenWebPanel(panel.url, panel.id).catch(reportUIError)}
                      >
                        {panel.name || panel.url}
                      </button>
                      <button
                        className="webpanel-saved-remove"
                        onClick={() => handleRemoveWebPanel(panel.id).catch(reportUIError)}
                      >
                        ✕
                      </button>
                    </div>
                  ))}
                </div>
              )}

              {webPanelVisible && (
                <div className="webpanel-status">
                  <span className="webpanel-status-dot"></span>
                  <span className="webpanel-status-text">面板运行中</span>
                  <button
                    className="webpanel-status-close"
                    onClick={() => handleCloseWebPanel().catch(reportUIError)}
                  >
                    关闭
                  </button>
                </div>
              )}
            </div>
          </>
        )}

        {panelType === 'proxy' && settings && (
          <Suspense fallback={<SkeletonRows />}>
            <ProxyPanel
              settings={settings}
              closePanel={closePanel}
              showToast={showToast}
              handleUpdateSettings={handleUpdateSettings}
              setSettings={setSettings}
            />
          </Suspense>
        )}

        {panelType === 'settings' && (
          <Suspense fallback={<SkeletonRows rows={4} />}>
            {settings ? (
              <SettingsPanel
                section={section}
                directSettings={directSettings}
                isAllMenu={isAllMenu}
                goSection={goSection}
                closePanel={closePanel}
                settings={settings}
                setSettings={setSettings}
                showToast={showToast}
                requestConfirm={requestConfirm}
                handleUpdateSettings={handleUpdateSettings}
                handleOpenUserDataFolder={handleOpenUserDataFolder}
                handleToggleBookmarkBar={handleToggleBookmarkBar}
                browserState={browserState}
                setBrowserState={setBrowserState}
                setHistoryCount={setHistoryCount}
              />
            ) : (
              <SkeletonRows rows={4} />
            )}
          </Suspense>
        )}

        {panelType === 'ai' && (
          <>
            <div className="panel-header">
              <div className="ai-panel-header-left">
                <ChromeIcon name="ai" />
                <h3>AI 助手</h3>
                <button
                  className={`ai-settings-icon ${aiShowSettings ? 'active' : ''}`}
                  onClick={() => setAiShowSettings((current) => !current)}
                  title={aiShowSettings ? '返回 AI 助手' : 'AI 设置'}
                  aria-pressed={aiShowSettings}
                >
                  <ChromeIcon name="settings" />
                </button>
              </div>
              <button className="panel-close" onClick={closePanel}>
                ✕
              </button>
            </div>
            {aiShowSettings ? (
              <div className="ai-settings-content">
                {!settings && <SkeletonRows rows={4} />}
                {settings && (
                  <Suspense fallback={<SkeletonRows rows={4} />}>
                    <AISettings
                      settings={settings}
                      handleUpdateAISettings={handleUpdateAISettings}
                      handleUpdateSettings={handleUpdateSettings}
                      handleTestAIConnection={handleTestAIConnection}
                    />
                  </Suspense>
                )}
              </div>
            ) : !aiStatus ? (
              <div className="panel-list ai-panel-body">
                <SkeletonRows rows={3} />
              </div>
            ) : (
              <>
                <div className="ai-modes" role="group" aria-label="提问方式">
                  {(Object.keys(aiModes) as AIInputMode[]).map((mode) => (
                    <button
                      key={mode}
                      aria-pressed={aiMode === mode}
                      onClick={() => {
                        setAiMode(mode)
                        aiInputRef.current?.focus()
                      }}
                      disabled={
                        (mode === 'page' && !hasPage) ||
                        (mode === 'library' && activeAIPageTab?.isIncognito)
                      }
                    >
                      {aiModes[mode].label}
                    </button>
                  ))}
                </div>
                <div className="ai-page-context">
                  <div className="ai-page-context-main">
                    <div className="ai-page-title">
                      {aiContextLoading ? '正在刷新 AI 状态...' : aiPageInfo?.title || '无标题'}
                    </div>
                    <div className="ai-page-url">{aiPageInfo?.url || '当前页面'}</div>
                  </div>
                  <button
                    className="ai-refresh-context"
                    onClick={() => refreshAIContext().catch(() => undefined)}
                    disabled={aiContextLoading || aiLoading}
                    title="刷新 AI 状态"
                  >
                    ↻
                  </button>
                </div>
                <Suspense fallback={null}>
                  <ResearchTools
                    key={String(privateChat) + providerUrl}
                    state={browserState}
                    start={researchStart}
                    busy={aiLoading}
                    enabled={canUseAI}
                    images={!!settings?.personal.aiImages}
                    project={settings?.personal.projectNote || ''}
                    saveProject={(id) => handleUpdateSettings({ personal: { projectNote: id } })}
                    ready={hasPage}
                    tools={pageActions}
                    run={runAIAction}
                  />
                </Suspense>
                <div className="panel-list ai-message-list" ref={aiMessageListRef}>
                  {aiMessages.length === 0 && !aiLoading && !aiError && (
                    <div className="ai-empty-hint">
                      {aiUnavailableText ||
                        (privateChat
                          ? '仅发送你输入的内容。返回普通标签后将清空本次无痕对话。'
                          : hasPage
                            ? '选择上方操作，或用「问本页」针对正文提问。'
                            : '打开网页后，可以总结、翻译选段或针对正文提问。')}
                      {!canUseAI && (
                        <button className="ai-configure" onClick={() => setAiShowSettings(true)}>
                          打开 AI 设置
                        </button>
                      )}
                    </div>
                  )}
                  {aiUnavailableText && aiMessages.length > 0 && (
                    <div className="ai-placeholder">{aiUnavailableText}</div>
                  )}
                  {aiMessages.map((message, index) => (
                    <div
                      key={`${message.role}-${index}`}
                      className={`ai-message ai-message-${message.role}`}
                    >
                      <div className="ai-message-label">
                        {message.role === 'user' ? '你' : 'Zhi'}
                      </div>
                      {message.sources?.length ? (
                        <div className="ai-answer-sources">
                          {message.sources.map((title, i) => (
                            <span key={i} title={title}>
                              [{i + 1}] {title}
                            </span>
                          ))}
                        </div>
                      ) : null}
                      <div className="ai-message-content">
                        {message.role === 'assistant'
                          ? renderMarkdownMessage(message.content)
                          : message.content}
                        {message.role === 'assistant' && (
                          <div className="ai-answer-tools">
                            <button
                              className="ai-message-copy"
                              onClick={() =>
                                handleCopyAIMessage(message.content).catch(() =>
                                  showToast('复制失败', 'error')
                                )
                              }
                              title="复制这条回答"
                              aria-label="复制这条回答"
                            >
                              <ChromeIcon name="copy" />
                            </button>
                            {!privateChat && (
                              <button
                                className="ai-message-note"
                                aria-label="保存到快捷笔记"
                                title="保存到快捷笔记"
                                onClick={() =>
                                  void window.api
                                    .quickNoteSave({
                                      id: 'n_' + crypto.randomUUID(),
                                      title:
                                        aiMessages[index - 1]?.content.slice(0, 54) || 'AI 回答',
                                      content:
                                        message.content +
                                        (message.sources?.length
                                          ? '\n\n资料来源\n' + message.sources.join('\n')
                                          : '')
                                    })
                                    .then((result) => {
                                      if (result.success) showToast('已保存到快捷笔记')
                                      else showToast('笔记保存失败', 'error')
                                    })
                                    .catch(() => showToast('笔记保存失败', 'error'))
                                }
                              >
                                <ChromeIcon name="note" />
                              </button>
                            )}
                          </div>
                        )}
                      </div>
                    </div>
                  ))}
                  {aiLoading && (
                    <div className="ai-message ai-message-assistant">
                      <div className="ai-message-label">Zhi</div>
                      <div className="ai-message-content ai-loading">{partialAI || '思考中…'}</div>
                    </div>
                  )}
                </div>
                {aiError && (
                  <div className="ai-error" role="status">
                    <span>{aiError}</span>
                    {!canRetry && retryAction && (
                      <button onClick={retryAction} disabled={aiLoading}>
                        重试
                      </button>
                    )}
                    {canRetry && (
                      <button onClick={() => sendPrompt(true)} disabled={!canUseAI || aiLoading}>
                        重试
                      </button>
                    )}
                  </div>
                )}
                <div className="ai-input-area">
                  {aiMode === 'library' && (
                    <small>将把匹配的书签和历史记录发送给已配置的 AI 服务。</small>
                  )}
                  {aiMode === 'page' && (
                    <small>
                      {hasPage
                        ? '将把当前网页正文随问题一起发送。'
                        : '页面不可用，请切换到网页或选择「对话」。'}
                    </small>
                  )}
                  <textarea
                    ref={aiInputRef}
                    className="ai-input"
                    value={aiInput}
                    onChange={(e) => setAiInput(e.target.value)}
                    placeholder={aiModes[aiMode].placeholder}
                    aria-label={aiModes[aiMode].label}
                    disabled={!canUseAI}
                    rows={3}
                    onKeyDown={(e) => {
                      if (
                        e.key === 'Enter' &&
                        !e.shiftKey &&
                        !e.nativeEvent.isComposing &&
                        e.nativeEvent.keyCode !== 229
                      ) {
                        e.preventDefault()
                        sendPrompt()
                      }
                    }}
                  />
                  <div className="ai-input-buttons">
                    <button
                      className={`ai-send-button ${aiLoading ? 'loading' : ''}`}
                      onClick={() => {
                        if (!aiLoading) return sendPrompt()
                        cancelPendingAI()
                        setAiLoading(false)
                        setAiError('已停止生成')
                      }}
                      disabled={!aiLoading && (!aiInput.trim() || !canSend)}
                    >
                      {aiLoading ? '停止' : '发送'}
                    </button>
                    <button
                      className="ai-clear-button"
                      onClick={handleClearAIMessages}
                      disabled={aiMessages.length === 0 && !aiError}
                    >
                      清空
                    </button>
                  </div>
                </div>
              </>
            )}
          </>
        )}

        {panelType === 'about' && (
          <>
            <div className="panel-header">
              <h3>关于</h3>
              <button className="panel-close" onClick={closePanel}>
                ✕
              </button>
            </div>
            <div className="panel-list about-list">
              {!aboutInfo && <SkeletonRows rows={3} />}
              {aboutInfo && (
                <div className="about-card">
                  <div className="about-app-name">{aboutInfo.appName}</div>
                  <p className="about-description">
                    一个人写给自己用的浏览器。没什么宏大愿景，能用、好用、顺手就行。
                  </p>
                  <div className="about-row">
                    <span>版本</span>
                    <strong>{aboutInfo.appVersion}</strong>
                  </div>
                  <div className="about-row">
                    <span>Electron</span>
                    <strong>{aboutInfo.electronVersion}</strong>
                  </div>
                  <div className="about-row">
                    <span>Chromium</span>
                    <strong>{aboutInfo.chromiumVersion}</strong>
                  </div>
                  <div className="about-row">
                    <span>Node.js</span>
                    <strong>{aboutInfo.nodeVersion}</strong>
                  </div>
                  <div className="about-row about-row-path">
                    <span>数据目录</span>
                    <strong title={aboutInfo.userDataPath}>{aboutInfo.userDataPath}</strong>
                  </div>
                  <div className="settings-actions">
                    <button onClick={() => handleCopyAboutInfo(aboutInfo).catch(reportUIError)}>
                      复制信息
                    </button>
                    <button onClick={() => handleOpenUserDataFolder().catch(reportUIError)}>
                      打开目录
                    </button>
                  </div>
                </div>
              )}
            </div>
          </>
        )}
      </div>
      {confirmDialog && (
        <div className="panel-modal-overlay" onClick={() => setConfirmDialog(null)}>
          <div className="panel-modal confirm-modal" onClick={(e) => e.stopPropagation()}>
            <div className="panel-modal-header">
              <span>{confirmDialog.title}</span>
              <button onClick={() => setConfirmDialog(null)}>✕</button>
            </div>
            <p>{confirmDialog.message}</p>
            <div className="panel-modal-actions">
              <button
                className={confirmDialog.danger ? 'danger' : ''}
                onClick={() => handleConfirmDialog().catch(reportUIError)}
              >
                {confirmDialog.confirmLabel}
              </button>
              <button className="secondary" onClick={() => setConfirmDialog(null)}>
                {confirmDialog.cancelLabel}
              </button>
            </div>
          </div>
        </div>
      )}
      {toast && <div className={`toast toast-${toast.tone || 'info'}`}>{toast.text}</div>}
    </div>
  )
}
