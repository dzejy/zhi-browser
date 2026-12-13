// These dimensions are CSS pixels in the renderer and device-independent pixels in Electron.
export const DENSITY_VALUES = {
  compact: { tabbar: 36, toolbar: 42, tab: 30, address: 32 },
  normal: { tabbar: 42, toolbar: 48, tab: 34, address: 36 },
  spacious: { tabbar: 48, toolbar: 54, tab: 40, address: 40 }
} as const

export const DEFAULT_CHROME_HEIGHT = DENSITY_VALUES.normal.tabbar + DENSITY_VALUES.normal.toolbar
export const BOOKMARK_BAR_HEIGHT = 30
export const FIND_BAR_HEIGHT = 42
export const ERROR_BAR_HEIGHT = 40

// Leave enough room for navigation and the native Windows caption controls.
export function fitSidebar(windowWidth: number, requested: number): number {
  if (windowWidth < 760) return 48
  return Math.min(requested, windowWidth - 600)
}

type Side = 'left' | 'right'
interface PanelArrangement {
  width: number
  rail: number
  verticalTabs: number
  tabSide: Side
  webPanel: number
  panel: number
  panelSide: Side
  dock: boolean
}

// Use one coordinate space for every WebContentsView. Preserve the tab rail on
// both edges. A small window can temporarily overlay the assistant without
// changing the user's preferred width or the dock preference.
export function fitPanels(layout: PanelArrangement): {
  webX: number
  webWidth: number
  panelX: number
  panelWidth: number
  pageX: number
  pageWidth: number
  docked: boolean
} {
  const margin = 8
  const readingWidth = 320
  const left = layout.rail + (layout.tabSide === 'left' ? layout.verticalTabs : 0)
  const available = Math.max(0, layout.width - layout.rail - layout.verticalTabs)
  const webWidth = Math.min(layout.webPanel, available, Math.max(180, available - readingWidth))
  const remaining = available - webWidth
  const docked = layout.dock && remaining >= readingWidth + 340 + margin
  const accessible = remaining >= 340 + 2 * margin ? remaining : available
  const panelWidth = Math.max(
    0,
    Math.min(layout.panel, docked ? remaining - readingWidth - margin : accessible - 2 * margin)
  )
  const dockWidth = docked ? panelWidth + margin : 0
  const onLeft = layout.panelSide === 'left'
  const panelX = left + (onLeft ? available - accessible + margin : available - margin - panelWidth)
  return {
    webX: left,
    webWidth,
    panelX: Math.max(0, panelX),
    panelWidth,
    pageX: left + webWidth + (onLeft ? dockWidth : 0),
    pageWidth: remaining - dockWidth,
    docked
  }
}
