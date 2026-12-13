// src/shared/types.ts
import type {
  CloseTabActivate,
  DeepPartial,
  NewTabFocus,
  NewTabPosition,
  Preferences,
  SearchEngineId,
  StartupBehavior,
  ThemeMode,
  UIDensity
} from './preferences'

export interface TabState {
  workspaceId?: string
  id: string
  webContentsId: number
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
  isHibernated?: boolean
  lifecycle?: 'deferred' | 'sleeping' | 'waking' | 'loading' | 'active' | 'background' | 'failed'
}

export interface LoadError {
  url: string
  errorCode: number
  errorDescription: string
}

export interface RecentlyClosedTab {
  id?: string
  url: string
  title: string
  favicon: string
  closedAt: number
}

export interface BrowserState {
  revision?: number
  tabs: TabState[]
  activeTabId: string
  findState: FindState | null
  downloads: DownloadItem[]
  recentlyClosed: RecentlyClosedTab[]
  toast?: ToastMessage
}

export interface FindState {
  tabId: string
  text: string
  activeMatchOrdinal: number
  matches: number
}

export interface BookmarkItem {
  id?: string
  url: string
  title: string
  favicon: string
  createdAt: number
  folder?: string
}

export interface HistoryItem {
  id?: string
  url: string
  title: string
  visitedAt: number
  favicon?: string
}

export interface DownloadItem {
  id: string
  filename: string
  url: string
  totalBytes: number
  receivedBytes: number
  state: 'progressing' | 'completed' | 'cancelled' | 'interrupted'
  phase?: 'pending' | 'downloading' | 'paused' | 'merging' | 'interrupted'
  speed?: number
  error?: string
  savePath: string
  startedAt: number
}

export interface BrowserSettings extends Preferences {
  publicProfile: boolean
  credentials: { ai: boolean; proxy: boolean; subscription: boolean; locked: boolean }
  searchEngine: SearchEngineId
  homepage: string
  newTabBehavior: 'homepage' | 'blank'
  restoreSession: boolean
  downloadPath: string
  askWhereToSaveBeforeDownloading: boolean
  saveHistory: boolean
  saveDownloadsHistory: boolean
  devToolsEnabled: boolean
}

export type BrowserSettingsPatch = DeepPartial<Preferences> &
  Partial<{
    searchEngine: SearchEngineId
    homepage: string
    newTabBehavior: 'homepage' | 'blank'
    restoreSession: boolean
    downloadPath: string
    askWhereToSaveBeforeDownloading: boolean
    saveHistory: boolean
    saveDownloadsHistory: boolean
    devToolsEnabled: boolean
    startupBehavior: StartupBehavior
    themeMode: ThemeMode
    density: UIDensity
    newTabPosition: NewTabPosition
    newTabFocus: NewTabFocus
    closeTabActivate: CloseTabActivate
  }>

export interface AdBlockState {
  enabled: boolean
  whitelist: string[]
  blockedCount: number
}

export interface AdBlockBlockRecord {
  id: string
  url: string
  hostname: string
  resourceType: string
  pageUrl: string
  pageHostname: string
  blockedAt: number
}

export interface AdBlockCurrentSite {
  hostname: string
  canWhitelist: boolean
}

export interface AboutInfo {
  appName: string
  appVersion: string
  electronVersion: string
  chromiumVersion: string
  nodeVersion: string
  userDataPath: string
}

export interface ToastMessage {
  id: string
  text: string
  duration: number
}

export interface PersistedSession {
  version?: number
  activeWorkspaceId?: string
  tabs: {
    workspaceId?: string
    scrollY?: number
    id?: string
    url: string
    title: string
    isPinned: boolean
  }[]
  activeIndex: number
}

export type ZoomAction = 'in' | 'out' | 'reset'

export type SidePanelType =
  | 'bookmarks'
  | 'history'
  | 'downloads'
  | 'settings'
  | 'proxy'
  | 'about'
  | 'ai'
  | 'scripts'
  | 'webpanel'
  | 'sniffer'

export interface BrowserLayout {
  uiViewHeight: number
  pageTop: number
  uiViewWidth?: number | null
  sidebarCollapsed?: boolean
}
