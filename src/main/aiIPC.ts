import { aiConfigured, type ResearchInput, type PageReference } from '../shared/aiTypes'
import {
  research,
  previewCapture,
  discardCapture,
  noteList,
  sourceTitle,
  sourceUrl as safePageUrl
} from './ai/research'
import { streaming } from './ai/stream'
import { ipcMain } from './ipc-transport'
import type { IpcMainInvokeEvent, WebContents, WebContentsView } from 'electron'
import type { AIMessage, AIResponse, AIStatus, ExtractedPageContent } from '../shared/aiTypes'
import type { AISearchMode, Preferences } from '../shared/preferences'
import { getPreferences } from './settings'
import { callAI, testAIConnection } from './aiProvider'
import { extractPageContent, extractSelection } from './pageExtractor'
import { getHistoryForAI } from './history'
import { isTrustedUIEvent } from './trusted-renderer'
import { getBookmarksForAI } from './bookmarks'

interface AIIPCOptions {
  uiView: WebContentsView
  panelView: WebContentsView | null
  getActiveWebContents: () => WebContents | null
  resolvePage?: (id: string) => WebContents | null
  privateActive?: () => boolean
  prepareComparison?: (ids: string[]) => void
}

interface PageActionOptions {
  enableWebSearch?: boolean
}

const PROMPTS = {
  summarizePage:
    '你是浏览器内置 AI 助手。请用中文总结当前网页的核心要点，要求：1. 提炼关键信息 2. 结构清晰 3. 不编造网页中没有的内容 4. 尽量简短，让用户快速了解全文大意。',
  verifyPage:
    '你是一个严谨的事实核查助手。请审视当前网页内容，检查其中可能存在的事实错误、数据偏差、逻辑矛盾、过时信息或未经证实的说法。如果当前配置启用了联网搜索，请结合搜索到的公开资料进行核对；如果没有可用联网搜索，请明确说明只能基于当前网页和模型已有知识进行判断。用中文回答，结论要分清“确认错误”“存在疑点”“暂无法核实”。',
  searchPage:
    '你是一个联网信息搜索和补充助手。请基于当前网页的主题、关键词和核心观点，尽可能使用可用的联网搜索能力，寻找相关补充资料、其他视角、背景信息、争议观点和延伸阅读方向。如果当前配置没有可用联网搜索，请明确说明无法真正联网搜索，只能基于当前网页和模型已有知识做补充分析。用中文回答。',
  debatePage:
    '你是一个批判性思维助手。请主动站在当前网页观点的对立面，给出有力的反对意见。具体要求：1. 找出文中的逻辑漏洞 2. 指出被忽略的因素 3. 提供反面论据 4. 质疑隐含假设。语气可以犀利但要有理有据。用中文回答。',
  youAskPage:
    '你是浏览器内置 AI 助手。请基于当前网页内容，为用户生成一个可继续追问的问答式导览。先用简短语言说明这个网页主要讲什么，再给出 5 个用户可能想继续问的问题，并简要回答每个问题。网页中没有的信息不要编造。用中文回答。',
  explainPage: '你是浏览器内置 AI 助手。请用中文解释当前网页的主要内容，适合普通用户理解。',
  askPage:
    '你是浏览器内置 AI 助手。请只基于用户提供的网页内容回答问题。网页中没有的信息，请明确说网页中没有提到。',
  chat: '你是浏览器内置 AI 助手。请用中文自然回答用户的问题。',
  translateSelection: '请把下面选中的内容翻译成自然流畅的中文，保留必要术语。',
  explainSelection: '请用中文解释下面选中的内容，要求简洁清楚。',
  summarizeSelection: '请用中文总结下面选中的内容，提炼要点。'
}

const AI_SEARCH_SYSTEM_PROMPT = `你是 Zhi Browser 的 AI 搜索助手。用户会用自然语言描述他们想找的网页。
我会提供用户的浏览历史和书签中与查询相关的条目。
请根据用户的描述，从提供的数据中找出最匹配的结果。

回复格式：
1. 直接给出最匹配的 1-3 个结果
2. 每个结果包含标题、链接和一句话说明为什么匹配
3. 如果没有找到匹配项，说明没有找到并建议用户换个描述

保持回复简洁，不要废话。`

export function registerAIIPC(options: AIIPCOptions): void {
  const { uiView, panelView, getActiveWebContents } = options

  const isValidSender = (event: IpcMainInvokeEvent): boolean => {
    return (
      isTrustedUIEvent(event) &&
      (event.sender === uiView.webContents || event.sender === panelView?.webContents)
    )
  }

  const pending = new Map<WebContents, AbortController>()

  async function runRequest(
    sender: WebContents,
    action: (signal: AbortSignal) => Promise<AIResponse>,
    page?: WebContents | null
  ): Promise<AIResponse> {
    pending.get(sender)?.abort()
    const controller = new AbortController()
    const abort = (): void => controller.abort()
    pending.set(sender, controller)
    const originalPage = page?.getURL()
    const privateChat = options.privateActive?.()
    const original = getPreferences().ai
    let replaced = false
    const invalidate = (): void => {
      replaced = true
      abort()
    }
    const stillValid = (): boolean => {
      if (replaced) return false
      const ai = getPreferences().ai
      if (
        privateChat !== options.privateActive?.() ||
        (page &&
          (page.isDestroyed() ||
            getActiveWebContents() !== page ||
            page.getURL() !== originalPage)) ||
        ai.enabled !== original.enabled ||
        ai.baseUrl !== original.baseUrl ||
        ai.model !== original.model ||
        ai.apiKey !== original.apiKey
      ) {
        invalidate()
        return false
      }
      return true
    }
    const watchdog = setInterval(stillValid, 120)
    const onNavigation = (
      _event: Electron.Event,
      _url: string,
      sameDocument: boolean,
      mainFrame: boolean
    ): void => {
      if (mainFrame && !sameDocument) invalidate()
    }
    sender.once('destroyed', abort)
    page?.on('did-start-navigation', onNavigation)
    page?.once('destroyed', invalidate)
    try {
      const result = await streaming.run(
        (text) => {
          if (
            !sender.isDestroyed() &&
            !controller.signal.aborted &&
            pending.get(sender) === controller &&
            stillValid()
          )
            sender.send('ai:partial', text)
        },
        () => action(controller.signal)
      )
      return !stillValid()
        ? { success: false, error: '页面已切换或模型设置已更改，请重新选择网页内容' }
        : result
    } finally {
      clearInterval(watchdog)
      page?.removeListener('did-start-navigation', onNavigation)
      page?.removeListener('destroyed', invalidate)
      sender.removeListener('destroyed', abort)
      if (pending.get(sender) === controller) pending.delete(sender)
    }
  }

  const source = { active: getActiveWebContents, resolve: options.resolvePage ?? (() => null) }
  ipcMain.handle('ai:research', async (event, input: ResearchInput) => {
    if (!isValidSender(event) || options.privateActive?.())
      return { success: false, error: '无痕会话不提供网页资料' }
    return runRequest(
      event.sender,
      (signal) => research(input, source, signal),
      getActiveWebContents()
    )
  })
  ipcMain.handle('ai:preview-image', async (event, ref: PageReference) => {
    if (!isValidSender(event) || options.privateActive?.() || !getPreferences().personal.aiImages)
      return null
    try {
      return await previewCapture(ref, source)
    } catch {
      return null
    }
  })
  ipcMain.handle('ai:discard-image', (event, id: string) => {
    if (isValidSender(event) && typeof id === 'string') discardCapture(id)
  })
  ipcMain.handle('ai:note-list', (event) =>
    isValidSender(event) && !options.privateActive?.() ? noteList() : []
  )
  ipcMain.handle('ai:prepare-compare', (event, ids: unknown) => {
    if (
      !isValidSender(event) ||
      event.sender !== uiView.webContents ||
      options.privateActive?.() ||
      !Array.isArray(ids) ||
      ids.length < 2 ||
      ids.length > 12 ||
      ids.some((id) => typeof id !== 'string' || !source.resolve(id))
    )
      return false
    options.prepareComparison?.(ids)
    return true
  })
  ipcMain.handle('ai:cancel', (event) => {
    if (isValidSender(event)) pending.get(event.sender)?.abort()
  })

  ipcMain.handle('ai:get-status', (event): AIStatus | null => {
    if (!isValidSender(event)) return null
    const prefs = getPreferences()
    return {
      enabled: prefs.ai.enabled,
      configured: aiConfigured(prefs.ai)
    }
  })

  ipcMain.handle(
    'ai:test-connection',
    async (event): Promise<{ success: boolean; error?: string } | null> => {
      if (!isValidSender(event)) return null
      const prefs = getPreferences()
      if (!prefs.ai.enabled) {
        return { success: false, error: 'AI 功能未启用' }
      }
      return testAIConnection(prefs)
    }
  )

  ipcMain.handle('ai:extract-current-page', async (event): Promise<ExtractedPageContent | null> => {
    if (!isValidSender(event)) return null
    const wc = getActiveWebContents()
    if (!wc) return null
    const prefs = getPreferences()
    return extractPageContent(wc, prefs.ai.maxInputChars)
  })

  ipcMain.handle('ai:extract-selection', async (event): Promise<string | null> => {
    if (!isValidSender(event)) return null
    const wc = getActiveWebContents()
    if (!wc) return ''
    return extractSelection(wc, getPreferences().ai.maxInputChars)
  })

  ipcMain.handle('ai:summarize-page', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) => handlePageAction(getActiveWebContents, PROMPTS.summarizePage, signal),
      getActiveWebContents()
    )
  })

  ipcMain.handle('ai:verify-page', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) =>
        handlePageAction(getActiveWebContents, PROMPTS.verifyPage, signal, {
          enableWebSearch: true
        }),
      getActiveWebContents()
    )
  })

  ipcMain.handle('ai:search-page', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) =>
        handlePageAction(getActiveWebContents, PROMPTS.searchPage, signal, {
          enableWebSearch: true
        }),
      getActiveWebContents()
    )
  })

  ipcMain.handle('ai:debate-page', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) => handlePageAction(getActiveWebContents, PROMPTS.debatePage, signal),
      getActiveWebContents()
    )
  })

  ipcMain.handle('ai:you-ask-page', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) => handlePageAction(getActiveWebContents, PROMPTS.youAskPage, signal),
      getActiveWebContents()
    )
  })

  ipcMain.handle('ai:explain-page', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) => handlePageAction(getActiveWebContents, PROMPTS.explainPage, signal),
      getActiveWebContents()
    )
  })

  ipcMain.handle('ai:ask-page', async (event, question: string): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    if (!question || typeof question !== 'string' || !question.trim()) {
      return { success: false, error: '问题不能为空' }
    }
    return runRequest(
      event.sender,
      (signal) => handlePageQuestion(getActiveWebContents, question.trim(), signal),
      getActiveWebContents()
    )
  })

  ipcMain.handle(
    'ai:chat',
    async (event, message: string, history?: unknown): Promise<AIResponse | null> => {
      if (!isValidSender(event)) return null
      if (!message || typeof message !== 'string' || !message.trim()) {
        return { success: false, error: '消息不能为空' }
      }
      return runRequest(event.sender, (signal) => handleChat(message.trim(), history, signal))
    }
  )

  ipcMain.handle('ai:search-library', async (event, query: string): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    if (options.privateActive?.()) return { success: false, error: '无痕模式不读取资料库' }
    if (!query || typeof query !== 'string' || !query.trim()) {
      return { success: false, error: '搜索描述不能为空' }
    }
    return runRequest(event.sender, (signal) => handleBrowserDataSearch(query.trim(), signal))
  })

  ipcMain.handle('ai:translate-selection', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) => handleSelectionAction(getActiveWebContents, PROMPTS.translateSelection, signal),
      getActiveWebContents()
    )
  })

  ipcMain.handle('ai:explain-selection', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) => handleSelectionAction(getActiveWebContents, PROMPTS.explainSelection, signal),
      getActiveWebContents()
    )
  })

  ipcMain.handle('ai:summarize-selection', async (event): Promise<AIResponse | null> => {
    if (!isValidSender(event)) return null
    return runRequest(
      event.sender,
      (signal) => handleSelectionAction(getActiveWebContents, PROMPTS.summarizeSelection, signal),
      getActiveWebContents()
    )
  })
}

function hasUsableAIConfig(): AIResponse | null {
  const prefs = getPreferences()
  if (!prefs.ai.enabled) {
    return { success: false, error: 'AI 功能未启用' }
  }
  if (!aiConfigured(prefs.ai)) {
    return { success: false, error: '请先完成 AI Provider 配置' }
  }
  return null
}

async function handlePageAction(
  getActiveWebContents: () => WebContents | null,
  systemPrompt: string,
  signal: AbortSignal,
  options: PageActionOptions = {}
): Promise<AIResponse> {
  const configError = hasUsableAIConfig()
  if (configError) return configError

  const wc = getActiveWebContents()
  if (!wc) {
    return { success: false, error: '无法获取当前页面' }
  }

  const prefs = getPreferences()
  const sourceUrl = wc.getURL()
  const page = await extractPageContent(wc, prefs.ai.maxInputChars)
  if (wc.isDestroyed() || getActiveWebContents() !== wc || wc.getURL() !== sourceUrl)
    return { success: false, error: '页面已切换，请重新选择网页内容' }
  if (!page.text || page.text.length < 10) {
    return { success: false, error: '当前页面没有可提取的正文内容' }
  }

  const messages: AIMessage[] = [
    { role: 'system', content: systemPrompt },
    {
      role: 'user',
      content: `页面标题：${sourceTitle(page.title, page.url)}\n页面网址：${safePageUrl(page.url)}\n\n页面正文：\n${page.text}`
    }
  ]

  const searchMode = getAISearchMode(prefs.ai)
  const shouldUseWebSearch = Boolean(options.enableWebSearch && supportsWebSearch(searchMode))
  const reply = await callAI(prefs, messages, {
    signal,
    extraBody: shouldUseWebSearch ? buildSearchTools(searchMode) : undefined,
    webSearchEnabled: shouldUseWebSearch
  })
  if (wc.isDestroyed() || getActiveWebContents() !== wc || wc.getURL() !== sourceUrl)
    return { success: false, error: '页面已切换，请重新选择网页内容' }
  return { ...reply, sources: [wc.getTitle().slice(0, 150) + ' · ' + new URL(sourceUrl).host] }
}

async function handlePageQuestion(
  getActiveWebContents: () => WebContents | null,
  question: string,
  signal: AbortSignal
): Promise<AIResponse> {
  const configError = hasUsableAIConfig()
  if (configError) return configError

  const wc = getActiveWebContents()
  if (!wc) {
    return { success: false, error: '无法获取当前页面' }
  }

  const prefs = getPreferences()
  const sourceUrl = wc.getURL()
  const page = await extractPageContent(wc, prefs.ai.maxInputChars)

  if (wc.isDestroyed() || getActiveWebContents() !== wc || wc.getURL() !== sourceUrl)
    return { success: false, error: '页面已切换，请重新选择网页内容' }
  const messages: AIMessage[] = [
    { role: 'system', content: PROMPTS.askPage },
    {
      role: 'user',
      content: page.text
        ? `页面标题：${sourceTitle(page.title, page.url)}\n页面网址：${safePageUrl(page.url)}\n\n页面正文：\n${page.text}\n\n我的问题：${question}`
        : `当前网页无正文内容。\n页面标题：${sourceTitle(page.title, page.url)}\n页面网址：${safePageUrl(page.url)}\n\n我的问题：${question}`
    }
  ]

  const reply = await callAI(prefs, messages, { signal })
  if (wc.isDestroyed() || getActiveWebContents() !== wc || wc.getURL() !== sourceUrl)
    return { success: false, error: '页面已切换，请重新选择网页内容' }
  return { ...reply, sources: [wc.getTitle().slice(0, 150) + ' · ' + new URL(sourceUrl).host] }
}

function recentConversation(history: unknown, maxChars: number): AIMessage[] {
  if (!Array.isArray(history)) return []
  const turns: AIMessage[] = []
  let remaining = Math.max(0, Math.min(maxChars, 32000))
  for (const turn of history.slice(-12).reverse()) {
    if (
      !turn ||
      (turn.role !== 'user' && turn.role !== 'assistant') ||
      typeof turn.content !== 'string'
    )
      continue
    if (!remaining) break
    const content = turn.content.slice(0, remaining)
    turns.unshift({ role: turn.role, content })
    remaining -= content.length
  }
  return turns
}

async function handleChat(
  message: string,
  history: unknown,
  signal: AbortSignal
): Promise<AIResponse> {
  const configError = hasUsableAIConfig()
  if (configError) return configError

  const prefs = getPreferences()
  const messages: AIMessage[] = [
    { role: 'system', content: PROMPTS.chat },
    ...recentConversation(history, prefs.ai.maxInputChars),
    { role: 'user', content: message }
  ]

  return callAI(prefs, messages, { signal })
}

async function handleBrowserDataSearch(query: string, signal: AbortSignal): Promise<AIResponse> {
  const configError = hasUsableAIConfig()
  if (configError) return configError

  const prefs = getPreferences()
  const historyResults = (await getHistoryForAI(query)).filter((item) => safePageUrl(item.url))
  const bookmarkResults = getBookmarksForAI(query).filter((item) => safePageUrl(item.url))
  if (signal.aborted) return { success: false, error: '已停止生成' }
  const historyContext =
    historyResults
      .map(
        (item) => `- ${sourceTitle(item.title, item.url)} | ${safePageUrl(item.url)} | ${item.time}`
      )
      .join('\n') || '无'
  const bookmarkContext =
    bookmarkResults
      .map(
        (item) =>
          `- ${sourceTitle(item.title, item.url)} | ${safePageUrl(item.url)} | 文件夹: ${item.folder}`
      )
      .join('\n') || '无'

  const context = `## 相关浏览历史\n${historyContext}\n\n## 相关书签\n${bookmarkContext}`
  const messages: AIMessage[] = [
    { role: 'system', content: AI_SEARCH_SYSTEM_PROMPT },
    { role: 'user', content: `用户查询: ${query}\n\n${context.slice(0, prefs.ai.maxInputChars)}` }
  ]

  const answer = await callAI(prefs, messages, { signal })
  return {
    ...answer,
    sources: ['相关历史 ' + historyResults.length + ' 项 · 书签 ' + bookmarkResults.length + ' 项']
  }
}

async function handleSelectionAction(
  getActiveWebContents: () => WebContents | null,
  systemPrompt: string,
  signal: AbortSignal
): Promise<AIResponse> {
  const configError = hasUsableAIConfig()
  if (configError) return configError

  const wc = getActiveWebContents()
  if (!wc) {
    return { success: false, error: '无法获取当前页面' }
  }

  const sourceUrl = wc.getURL()
  const prefs = getPreferences()
  const selection = await extractSelection(wc, prefs.ai.maxInputChars)
  if (wc.isDestroyed() || getActiveWebContents() !== wc || wc.getURL() !== sourceUrl)
    return { success: false, error: '页面已切换，请重新选择网页内容' }
  if (!selection) {
    return { success: false, error: '请先在网页中选中文字' }
  }

  const messages: AIMessage[] = [
    { role: 'system', content: systemPrompt },
    { role: 'user', content: selection }
  ]

  const reply = await callAI(prefs, messages, { signal })
  if (wc.isDestroyed() || getActiveWebContents() !== wc || wc.getURL() !== sourceUrl)
    return { success: false, error: '页面已切换，请重新选择网页内容' }
  return { ...reply, sources: [wc.getTitle().slice(0, 150) + ' · ' + new URL(sourceUrl).host] }
}

function getAISearchMode(aiPrefs: Preferences['ai']): AISearchMode {
  if (isDeepSeekProvider(aiPrefs)) return 'none'

  const searchMode = aiPrefs.searchMode ?? 'none'
  if (
    searchMode === 'xiaomi_web_search' ||
    searchMode === 'gemini_google_search' ||
    searchMode === 'none'
  ) {
    return searchMode
  }
  return 'none'
}

function supportsWebSearch(searchMode: AISearchMode): boolean {
  return searchMode === 'xiaomi_web_search' || searchMode === 'gemini_google_search'
}

function buildSearchTools(searchMode: AISearchMode): Record<string, unknown> {
  if (searchMode === 'xiaomi_web_search') {
    return {
      tools: [
        {
          type: 'web_search',
          force_search: true,
          max_keyword: 5,
          limit: 5
        }
      ]
    }
  }

  if (searchMode === 'gemini_google_search') {
    return {
      tools: [
        {
          google_search: {}
        }
      ]
    }
  }

  return {}
}

function isDeepSeekProvider(aiPrefs: Preferences['ai']): boolean {
  return [aiPrefs.providerName, aiPrefs.baseUrl, aiPrefs.model].some((value) =>
    value.toLowerCase().includes('deepseek')
  )
}
