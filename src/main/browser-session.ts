import { join } from 'node:path'
import type { PersistedSession } from '../shared/types'
import { normalizeUrl, isValidNavigableUrl } from '../shared/preferences'
import { getPreferences, getUserDataPath } from './settings'
import { readJsonFile, writeJSON } from './storage'
import type { TabManager } from './tabs'

type SessionTabs = Pick<TabManager, 'getSessionData' | 'createTab' | 'switchTab' | 'warmPinnedTabs'>

/** Owns the recovery file for one browser window. A checkpoint never creates
 * a WebContents. Failed shutdown writes retry from the same in-memory copy. */
export class BrowserSession {
  private saved = false
  private pending?: PersistedSession
  private recoveryPath?: string
  private timer?: ReturnType<typeof setTimeout>
  private warming?: ReturnType<typeof setTimeout>
  private lastCheckpoint = ''

  constructor(
    private readonly tabs: SessionTabs,
    private readonly alive: () => boolean
  ) {}

  schedule(): void {
    if (this.timer || this.saved || this.pending || !this.alive()) return
    this.timer = setTimeout(() => {
      this.timer = undefined
      if (!this.alive()) return
      const snapshot = this.tabs.getSessionData()
      const key = JSON.stringify(snapshot)
      if (key !== this.lastCheckpoint && this.write(snapshot)) this.lastCheckpoint = key
    }, 1000)
  }

  save(): void {
    clearTimeout(this.timer)
    clearTimeout(this.warming)
    this.timer = this.warming = undefined
    if (this.saved) return
    this.pending ??= this.tabs.getSessionData()
    if (this.write(this.pending)) {
      this.saved = true
      this.pending = undefined
    }
  }

  private write(snapshot: PersistedSession): boolean {
    if (!writeJSON('session.json', snapshot, this.recoveryPath)) return false
    this.recoveryPath = undefined
    return true
  }

  restore(explicitStartupTarget: string | null): void {
    const prefs = getPreferences()
    const restoreAll = prefs.startup.behavior === 'restoreSession'
    const sessionPath = join(getUserDataPath(), 'session.json')
    // An incompatible file must survive even when the next write is an
    // empty checkpoint made after opting out of session recovery.
    const markDamaged = (): void => {
      this.recoveryPath ??= sessionPath + '.recovery-' + Date.now()
    }
    let saved: PersistedSession | undefined
    try {
      saved = readJsonFile(sessionPath) as PersistedSession | undefined
    } catch {
      markDamaged()
    }
    let firstRestoredId = ''
    let activeId = ''
    let matchingId = ''
    if (
      Array.isArray(saved?.tabs) &&
      (saved.version === undefined || saved.version === 3 || saved.version === 4)
    ) {
      for (const [index, tabData] of saved.tabs.entries()) {
        if (
          !tabData ||
          typeof tabData !== 'object' ||
          ('isIncognito' in tabData && tabData.isIncognito) ||
          ('incognito' in tabData && tabData.incognito)
        ) {
          markDamaged()
          continue
        }
        const url = typeof tabData.url === 'string' ? tabData.url.trim() : ''
        if (
          !URL.canParse(url) ||
          !/^(?:https?:\/\/|file:\/\/|chrome-extension:\/\/|zhi:\/\/|about:blank$)/i.test(url)
        ) {
          markDamaged()
          continue
        }
        if (!restoreAll && !(prefs.personal.keepPinned && tabData.isPinned === true)) continue
        const id = this.tabs.createTab(url, {
          restoredId: tabData.id,
          restoredTitle: typeof tabData.title === 'string' ? tabData.title : '',
          workspaceId: typeof tabData.workspaceId === 'string' ? tabData.workspaceId : undefined,
          scrollY: tabData.scrollY,
          deferred: !!explicitStartupTarget || !restoreAll || index !== saved.activeIndex,
          background: true,
          insertMode: 'atEnd',
          pinned: tabData.isPinned === true
        })
        firstRestoredId ||= id
        if (index === saved.activeIndex) activeId = id
        if (url === explicitStartupTarget) matchingId ||= id
      }
    } else if (saved !== undefined) markDamaged()

    // A link opened from another program takes focus without discarding the
    // previous session or waking its former foreground page in the background.
    if (firstRestoredId && restoreAll && !explicitStartupTarget) {
      this.tabs.switchTab(activeId || firstRestoredId)
      this.tabs.warmPinnedTabs()
      return
    }
    if (firstRestoredId)
      this.warming = setTimeout(() => {
        if (this.alive()) this.tabs.warmPinnedTabs()
      }, 1000)
    if (explicitStartupTarget) {
      if (matchingId) this.tabs.switchTab(matchingId)
      else this.tabs.createTab(explicitStartupTarget, { background: false })
      return
    }
    if (prefs.startup.behavior === 'homepage') {
      const homepageUrl = prefs.startup.homepageUrl.trim()
      if (!homepageUrl || /^zhi:\/\/newtab\/?$/i.test(homepageUrl)) {
        this.tabs.createTab('zhi://newtab', { background: false })
        return
      }

      const normalized = normalizeUrl(homepageUrl)
      const url = isValidNavigableUrl(homepageUrl) ? normalized || homepageUrl : 'zhi://newtab'
      this.tabs.createTab(url, { background: false })
      return
    }

    if (prefs.startup.behavior === 'specificPages') {
      const pages = prefs.startup.specificPages
        .map((page) => normalizeUrl(page) || page)
        .filter((page) => isValidNavigableUrl(page))
      if (pages.length > 0) {
        pages.forEach((page, index) => {
          this.tabs.createTab(page, { background: index > 0, insertMode: 'atEnd' })
        })
      } else {
        this.tabs.createTab(prefs.startup.newTabUrl || undefined, { background: false })
      }
      return
    }

    this.tabs.createTab(prefs.startup.newTabUrl || undefined, { background: false })
  }
}
