import type { SidePanelType } from '../../../shared/types'
export interface ToastMessage {
  id: string
  text: string
  duration: number
}
export type SuperMenuPage =
  | SidePanelType
  | 'shortcuts'
  | 'commands'
  | 'extensions'
  | 'themes'
  | 'notes'

const SIDE_PANEL_TYPES = new Set<SidePanelType>([
  'bookmarks',
  'history',
  'downloads',
  'settings',
  'proxy',
  'about',
  'ai',
  'scripts',
  'webpanel',
  'sniffer'
])

export function isSidePanelType(value: unknown): value is SidePanelType {
  return typeof value === 'string' && SIDE_PANEL_TYPES.has(value as SidePanelType)
}

export function getSuperMenuPageFromUrl(url?: string): SuperMenuPage {
  const page = url
    ?.match(
      /^zhi:\/\/(all|settings|bookmarks|history|downloads|shortcuts|commands|extensions|themes)\/?$/i
    )?.[1]
    ?.toLowerCase()
  if (page === 'all') return 'settings'
  if (page === 'settings') return 'settings'
  if (page === 'bookmarks') return 'bookmarks'
  if (page === 'history') return 'history'
  if (page === 'downloads') return 'downloads'
  if (page === 'shortcuts') return 'shortcuts'
  if (page === 'commands') return 'commands'
  if (page === 'extensions') return 'extensions'
  if (page === 'themes') return 'themes'
  return 'settings'
}

export type ToastTone = 'info' | 'success' | 'error'

export interface LocalToastMessage extends ToastMessage {
  tone?: ToastTone
}

export interface WebPanelItem {
  id: string
  name: string
  url: string
  icon: string
  order: number
}
