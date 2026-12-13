import { getRule, hostname, recordRule, enabledRules } from '../rules/store'
import { getPreferences, updatePreferences } from '../settings'
import { HibernatedTabState, HibernationPrefs } from './types'

interface TabAdapter {
  getTab(tabId: string):
    | {
        url: string
        title: string
        favicon: string
        view: Electron.WebContentsView
        isAudible: boolean
        isIncognito?: boolean
        isPinned?: boolean
        materialized?: boolean
        error?: unknown
      }
    | undefined
  getTabOrder(): string[]
  getActiveTabId(): string
  loadUrl(tabId: string, url: string, restoreScrollY?: number): void
  suspendTab(tabId: string): Promise<void>
}

const lastActive: Map<string, number> = new Map()
const hibernatedTabs: Map<string, HibernatedTabState> = new Map()
let adapter: TabAdapter | null = null
let timer: ReturnType<typeof setInterval> | null = null

export function initHibernationManager(tabAdapter: TabAdapter): void {
  adapter = tabAdapter
  if (timer) clearInterval(timer)
  timer = setInterval(checkHibernation, 60000)
}

export function disposeHibernation(): void {
  if (timer) clearInterval(timer)
  timer = null
  adapter = null
  lastActive.clear()
  hibernatedTabs.clear()
}

export function recordTabActive(tabId: string): void {
  lastActive.set(tabId, Date.now())
}

export function getHibernationPrefs(): HibernationPrefs {
  return getPreferences().hibernation
}

export function setHibernationPrefs(p: Partial<HibernationPrefs>): void {
  updatePreferences({ hibernation: p })
}

export function isTabHibernated(tabId: string): boolean {
  return hibernatedTabs.has(tabId)
}

export function getHibernatedTabState(tabId: string): HibernatedTabState | null {
  return hibernatedTabs.get(tabId) ?? null
}

export function getHibernatedTabIds(): string[] {
  return Array.from(hibernatedTabs.keys())
}

function isWhitelisted(url: string): boolean {
  try {
    const u = new URL(url)
    return getHibernationPrefs().whitelist.some((w) => u.hostname.includes(w))
  } catch {
    return false
  }
}

// Each frame returns only a flag and scroll position. Form values stay inside the page.
const inspectDocument = `(() => {
  const edited = document.querySelector('[data-zhi-unsaved-edit]') ||
    Array.from(document.querySelectorAll('textarea, input, select, [contenteditable]')).some(field => {
      if (field.isContentEditable) return Boolean(field.textContent.trim())
      if (field.tagName === 'SELECT') {
        if (!field.multiple && !Array.from(field.options).some(o => o.defaultSelected)) return field.selectedIndex > 0
        return Array.from(field.options).some(o => o.selected !== o.defaultSelected)
      }
      if (field.type === 'checkbox' || field.type === 'radio') return field.checked !== field.defaultChecked
      return !['hidden', 'button', 'submit', 'reset', 'image', 'range', 'color'].includes(field.type) &&
        typeof field.value === 'string' && field.value !== field.defaultValue
    })
  return { edited: Boolean(edited), y: scrollY }
})()`

async function inspectPage(contents: Electron.WebContents): Promise<number | null> {
  let timeout: ReturnType<typeof setTimeout> | undefined
  try {
    const frames = contents.mainFrame.framesInSubtree
    if (!frames.length || frames.length > 64) return null
    const mainIndex = frames.indexOf(contents.mainFrame)
    const result = await Promise.race([
      Promise.all(frames.map((frame) => frame.executeJavaScript(inspectDocument))) as Promise<
        Array<{ edited: boolean; y: number }>
      >,
      new Promise<null>((resolve) => {
        timeout = setTimeout(() => resolve(null), 2000)
      })
    ])
    if (!result || result.some((frame) => frame?.edited !== false)) return null
    const y = result[mainIndex]?.y
    return Number.isFinite(y) ? y : null
  } catch {
    return null
  } finally {
    if (timeout) clearTimeout(timeout)
  }
}

export async function hibernateTab(tabId: string, allowActive = true): Promise<boolean> {
  const source = adapter
  if (!source || (!allowActive && source.getActiveTabId() === tabId)) return false
  if (hibernatedTabs.has(tabId)) return true
  const tab = source.getTab(tabId)
  if (!tab || tab.materialized === false || tab.error) return false
  if (
    !/^(https?:|file:)/i.test(tab.url) ||
    tab.view.webContents.isDestroyed() ||
    tab.view.webContents.isLoadingMainFrame()
  )
    return false
  if (tab.isAudible) return false
  if (isWhitelisted(tab.url)) return false

  const url = tab.url
  const lastAccess = lastActive.get(tabId)
  const frame = tab.view.webContents.mainFrame
  const scrollY = await inspectPage(tab.view.webContents)
  if (scrollY === null) return false

  if (hibernatedTabs.has(tabId)) return true
  if (
    source !== adapter ||
    source.getTab(tabId) !== tab ||
    tab.url !== url ||
    lastActive.get(tabId) !== lastAccess ||
    (!allowActive && source.getActiveTabId() === tabId) ||
    tab.view.webContents.isDestroyed() ||
    tab.view.webContents.mainFrame !== frame ||
    tab.isAudible ||
    tab.view.webContents.isCurrentlyAudible() ||
    tab.view.webContents.isLoadingMainFrame()
  )
    return false
  if (hibernatedTabs.has(tabId)) return true
  const snapshot: HibernatedTabState = {
    tabId,
    url: tab.url,
    title: tab.title,
    favicon: tab.favicon,
    scrollY,
    hibernatedAt: Date.now()
  }
  hibernatedTabs.set(tabId, snapshot)
  try {
    await source.suspendTab(tabId)
    return hibernatedTabs.get(tabId) === snapshot
  } catch {
    if (hibernatedTabs.get(tabId) === snapshot) wakeTab(tabId)
    return false
  }
}

export function parkTab(snapshot: HibernatedTabState): void {
  hibernatedTabs.set(snapshot.tabId, snapshot)
}

export function wakeTab(tabId: string): boolean {
  if (!adapter) return false
  const state = hibernatedTabs.get(tabId)
  if (!state) return false
  hibernatedTabs.delete(tabId)
  adapter.loadUrl(tabId, state.url, state.scrollY)
  recordTabActive(tabId)
  return true
}

export async function hibernateOthers(): Promise<number> {
  if (!adapter) return 0
  const active = adapter.getActiveTabId()
  const order = adapter.getTabOrder()
  let count = 0
  for (const id of order) {
    if (id === active || hibernatedTabs.has(id)) continue
    const ok = await hibernateTab(id, false)
    if (ok) count++
  }
  return count
}

export async function checkHibernation(): Promise<void> {
  const prefs = getHibernationPrefs()
  if (!adapter || (!prefs.enabled && !enabledRules('idle').length)) return
  const now = Date.now()
  const active = adapter.getActiveTabId()
  for (const id of adapter.getTabOrder()) {
    if (id === active) continue
    if (hibernatedTabs.has(id)) continue
    const tab = adapter?.getTab(id)
    if (!tab || tab.isPinned || tab.isIncognito) continue
    const host = hostname(tab.url)
    const rule = host ? getRule('idle', host) : undefined
    if (!rule && !prefs.enabled) continue
    const last = lastActive.get(id) ?? now
    const threshold = (rule ? Number(rule.value) : prefs.timeoutMinutes) * 60_000
    if (now - last >= threshold) {
      const ok = await hibernateTab(id, false).catch(() => false)
      if (rule && ok) recordRule(rule)
    }
  }
}

export function notifyTabClosed(tabId: string): void {
  hibernatedTabs.delete(tabId)
  lastActive.delete(tabId)
}

export function discardHibernation(tabId: string): void {
  hibernatedTabs.delete(tabId)
}
