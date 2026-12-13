import { useState, useRef, useCallback } from 'react'
import googleIcon from '../assets/icons/google.ico'
import baiduIcon from '../assets/icons/baidu.ico'
import bingIcon from '../assets/icons/bing.ico'
import duckduckgoIcon from '../assets/icons/duckduckgo.ico'
import githubIcon from '../assets/icons/github.ico'
import youtubeIcon from '../assets/icons/youtube.ico'
import type { BrowserSettings } from '../../../shared/types'
import { type ThemeId } from '../shell/appearance'

interface QuickSearchEngine {
  id: string
  name: string
  icon: string
  urlTemplate: string
}

const QUICK_SEARCH_ENGINES: QuickSearchEngine[] = [
  {
    id: 'google',
    name: 'Google',
    icon: 'G',
    urlTemplate: 'https://www.google.com/search?q={query}'
  },
  {
    id: 'baidu',
    name: '百度',
    icon: '百',
    urlTemplate: 'https://www.baidu.com/s?wd={query}'
  },
  {
    id: 'bing',
    name: 'Bing',
    icon: 'B',
    urlTemplate: 'https://www.bing.com/search?q={query}'
  },
  {
    id: 'duckduckgo',
    name: 'DuckDuckGo',
    icon: 'D',
    urlTemplate: 'https://duckduckgo.com/?q={query}'
  },
  {
    id: 'github',
    name: 'GitHub',
    icon: 'GH',
    urlTemplate: 'https://github.com/search?q={query}'
  },
  {
    id: 'youtube',
    name: 'YouTube',
    icon: '▶️',
    urlTemplate: 'https://www.youtube.com/results?search_query={query}'
  }
]

export function getQuickSearchEngines(settings: BrowserSettings | null): QuickSearchEngine[] {
  const customEngine = settings?.search.customEngine
  return [
    ...QUICK_SEARCH_ENGINES,
    {
      id: 'custom',
      name: customEngine?.name?.trim() || '自定义',
      icon: '自',
      urlTemplate: customEngine?.urlTemplate?.trim() || ''
    }
  ]
}

export function hasSearchPlaceholder(template: string): boolean {
  return template.includes('{query}') || template.includes('%s')
}

export function buildQuickSearchUrl(template: string, query: string): string {
  const encoded = encodeURIComponent(query)
  return template.replaceAll('{query}', encoded).replaceAll('%s', encoded)
}

function getQuickSearchEngineFavicon(engineId: string): string {
  switch (engineId) {
    case 'google':
      return googleIcon
    case 'baidu':
      return baiduIcon
    case 'bing':
      return bingIcon
    case 'duckduckgo':
      return duckduckgoIcon
    case 'github':
      return githubIcon
    case 'youtube':
      return youtubeIcon
    default:
      return googleIcon
  }
}

const quickSearchIconDataUrlCache = new Map<string, string>()

async function resolveIconToDataUrl(iconSrc: string): Promise<string> {
  if (!iconSrc) return ''
  if (iconSrc.startsWith('data:')) return iconSrc
  const cached = quickSearchIconDataUrlCache.get(iconSrc)
  if (cached) return cached
  try {
    const res = await fetch(iconSrc)
    const blob = await res.blob()
    const dataUrl = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader()
      reader.onload = () => resolve(String(reader.result || ''))
      reader.onerror = () => reject(reader.error)
      reader.readAsDataURL(blob)
    })
    quickSearchIconDataUrlCache.set(iconSrc, dataUrl)
    return dataUrl
  } catch {
    return ''
  }
}

interface SearchEngineDropdownProps {
  selectedEngine: QuickSearchEngine
  engines: QuickSearchEngine[]
  onSelect: (engineId: string) => void
  onOpenCustomSettings: () => void
  currentTheme: ThemeId
}

export function SearchEngineDropdown({
  selectedEngine,
  engines,
  onSelect,
  onOpenCustomSettings,
  currentTheme
}: SearchEngineDropdownProps): React.ReactElement {
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const triggerRef = useRef<HTMLButtonElement | null>(null)

  const selectedIcon = getQuickSearchEngineFavicon(selectedEngine.id)

  const handleOpenNativeMenu = useCallback(async (): Promise<void> => {
    if (busy) return
    const trigger = triggerRef.current
    if (!trigger) return
    const rect = trigger.getBoundingClientRect()
    const x = Math.round(window.screenX + rect.left)
    const y = Math.round(window.screenY + rect.bottom + 6)
    setOpen(true)
    setBusy(true)
    try {
      const enginesWithIcons = await Promise.all(
        engines.map(async (engine) => {
          const iconSrc = getQuickSearchEngineFavicon(engine.id)
          const icon = await resolveIconToDataUrl(iconSrc)
          return {
            id: engine.id,
            name: engine.name,
            urlTemplate: engine.urlTemplate,
            icon
          }
        })
      )
      const selected = await window.api.quickSearchMenuOpen({
        x,
        y,
        selectedId: selectedEngine.id,
        engines: enginesWithIcons,
        appTheme: currentTheme
      })
      if (selected) {
        if (selected === '__custom_settings__') {
          onOpenCustomSettings()
        } else {
          onSelect(selected)
        }
      }
    } finally {
      setOpen(false)
      setBusy(false)
    }
  }, [busy, currentTheme, engines, onOpenCustomSettings, onSelect, selectedEngine.id])

  return (
    <div className="search-engine-dropdown">
      <button
        ref={triggerRef}
        type="button"
        className={`search-engine-trigger ${open ? 'is-open' : ''}`}
        onClick={(event) => {
          event.preventDefault()
          event.stopPropagation()
          handleOpenNativeMenu().catch(() => {
            setOpen(false)
            setBusy(false)
          })
        }}
        aria-haspopup="listbox"
        aria-expanded={open || busy}
        disabled={busy}
        title={`当前搜索引擎：${selectedEngine.name}`}
      >
        <span className="search-engine-current">
          {selectedEngine.id === 'custom' ? (
            <span className="search-engine-custom-glyph">自</span>
          ) : (
            <img className="search-engine-icon" src={selectedIcon} alt="" draggable={false} />
          )}
          <span className="search-engine-label">{selectedEngine.name}</span>
        </span>
        <svg
          className="search-engine-chevron"
          width="14"
          height="14"
          viewBox="0 0 24 24"
          aria-hidden="true"
        >
          <path
            d="M7 10l5 5 5-5"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      </button>
    </div>
  )
}
