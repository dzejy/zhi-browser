import { useEffect, useRef, useState } from 'react'
import type { RecentlyClosedTab, TabState } from '../../../shared/types'

const glyphs = {
  keyboard:
    'M2 5h20v14H2z M5 9h.3m3.1 0h.3m3 0h.3m3.1 0h.3m3.1 0h.3M5 12h.3m3.1 0h.3m3 0h.3m3.1 0h.3m3.1 0h.3M8 15h8',
  info: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 11v5m0-9v.5',
  palette:
    'M12 3a9 9 0 1 0 0 18q2 0 2-2c0-1-1-1.5-1-2.5S14 15 15 15h2a4 4 0 0 0 4-4q0-7-9-8ZM7 12v.3M9 8v.3m4-1v.3m4 2v.3',
  extension: 'M4 4h5a3 3 0 0 1 6 0h5v6a3 3 0 0 0 0 6v4h-6a3 3 0 0 0-6 0H4v-5a3 3 0 0 0 0-6Z',
  mountain: 'M2 20 9 5l4 8 3-5 6 12Z M7 10l2 2 2-2',
  chevron: 'm6 9 6 6 6-6',
  copy: 'M8 8h12v13H8zM16 8V3H3v13h5',
  paste: 'M9 5H5v16h14V5h-4M9 3h6v4H9z M9 12h6m-6 4h4',
  back: 'M19 12H5m7-7-7 7 7 7',
  forward: 'M5 12h14m-7-7 7 7-7 7',
  reload: 'M20 10a8 8 0 1 0-1 7M20 4v6h-6',
  home: 'M3 11l9-8 9 8M5 10v10h5v-6h4v6h5V10',
  layout: 'M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM9 4v16',
  close: 'M6 6l12 12M18 6 6 18',
  plus: 'M5 12h14M12 5v14',
  search: 'M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 1 1 15 0Zm-2 5.5 5 5',
  menu: 'M4 6h16M4 12h16M4 18h16',
  more: 'M5 12h.1M12 12h.1M19 12h.1',
  private:
    'M2 11h20M5 11l3-7 4 1 4-1 3 7M10 16.5a3 3 0 1 1-6 0 3 3 0 1 1 6 0Zm10 0a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM10 16h4',
  command: 'M8 8H5a3 3 0 1 1 3-3v14a3 3 0 1 1-3-3h14a3 3 0 1 1-3 3V5a3 3 0 1 1 3 3Z',
  screenshot: 'M3 8V4h5m8 0h5v4m0 8v4h-5m-8 0H3v-4M7 9h10v6H7z',
  note: 'M19 13v6q0 2-2 2H5q-2 0-2-2V7q0-2 2-2h6M9 15l1-4L19 2l3 3-9 9z',
  shield: 'M12 2 3.5 5v6q0 7 8.5 11Q20.5 18 20.5 11V5zM8 12l3 3 5-6',
  moon: 'M20 14A8.8 8.8 0 0 1 10 3a9 9 0 1 0 10 11Z',
  translate: 'M2 5h12M8 2v3M4 8q2 5 7 7M12 5Q10 13 3 17m9 4 5-12 5 12m-8-4h6',
  reader: 'M12 6Q8 3 2 5v14q6-2 10 1 4-3 10-1V5q-6-2-10 1v14',
  star: 'm12 2 3 6.5 7 1-5 5 1.2 7L12 18l-6.2 3.5L7 14.5l-5-5 7-1z',
  bookmarks: 'M6 4q0-1 1-1h10q1 0 1 1v17l-6-4-6 4Z',
  history: 'M3 5v5h5M4 9a9 9 0 1 1 0 7m8-9v5l4 2',
  downloads: 'M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4',
  media: 'M4 4h16q1 0 1 1v14q0 1-1 1H4q-1 0-1-1V5q0-1 1-1Zm6 4v8l6-4Z',
  code: 'm7 7-5 5 5 5m10-10 5 5-5 5M14 4l-4 16',
  panel: 'M3 4h18v16H3zM15 4v16',
  split: 'M3 4h7v16H3zM14 4h7v16h-7z',
  ai: 'M10 4q1 9 8 9-7 1-8 9-1-8-8-9 7-1 8-9ZM19 2v6m-3-3h6',
  proxy: 'M13 2 4 14h7l-1 8L20 9h-8Z',
  settings:
    'M4 7h5m5 0h6M4 17h10m5 0h1M14 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0Zm5 10a2.5 2.5 0 1 1-5 0 2.5 2.5 0 1 1 5 0Z'
}

export type IconName = keyof typeof glyphs

const internalIcons: Record<string, IconName> = {
  all: 'menu',
  settings: 'settings',
  history: 'history',
  bookmarks: 'bookmarks',
  downloads: 'downloads',
  shortcuts: 'keyboard',
  commands: 'command',
  extensions: 'extension',
  themes: 'palette'
}
export function InternalIcon({ url }: { url: string }): React.JSX.Element {
  const name = internalIcons[url.slice(6).replace(/\/$/, '').toLowerCase()] || 'mountain'
  return <ChromeIcon name={name} />
}

export function ChromeIcon({ name }: { name: keyof typeof glyphs }): React.JSX.Element {
  return (
    <svg
      className="chrome-icon"
      width="18"
      height="18"
      viewBox="0 0 24 24"
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeWidth={name === 'more' ? 4 : 1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d={glyphs[name]} />
    </svg>
  )
}

export function SiteIcon({
  src,
  className,
  children
}: {
  src?: string
  className?: string
  children?: React.ReactNode
}): React.JSX.Element {
  const [failed, setFailed] = useState('')
  if (!src || src === failed) return <>{children}</>
  return <img className={className} src={src} alt="" onError={() => setFailed(src)} />
}

export interface ToolAction {
  icon: keyof typeof glyphs
  label: string
  title?: string
  className?: string
  active?: boolean
  disabled?: boolean
  hidden?: boolean
  count?: number
  onClick: () => void
}

export function ToolButton({
  tool,
  expanded = false,
  onSelect
}: {
  tool: ToolAction
  expanded?: boolean
  onSelect?: () => void
}): React.JSX.Element {
  return (
    <button
      className={`action-btn ${tool.className || ''} ${tool.active ? 'active' : ''}`}
      title={tool.title || tool.label}
      aria-label={tool.label}
      aria-pressed={tool.active}
      disabled={tool.disabled}
      data-proxy-btn={tool.icon === 'proxy' || undefined}
      onClick={() => {
        onSelect?.()
        tool.onClick()
      }}
    >
      <ChromeIcon name={tool.icon} />
      {expanded && <span>{tool.label}</span>}
      {!!tool.count && <span className="sniffer-badge">{tool.count}</span>}
    </button>
  )
}

interface TabSearchProps {
  tabs: TabState[]
  closed: RecentlyClosedTab[]
  activeId: string
  onSelect: (id: string) => void
  onDismiss: () => void
}

export function TabSearch({
  tabs,
  closed,
  activeId,
  onSelect,
  onDismiss
}: TabSearchProps): React.JSX.Element {
  const [term, setTerm] = useState('')
  const [index, setIndex] = useState(0)
  const selectedRef = useRef<HTMLButtonElement>(null)
  const query = term.trim().toLowerCase()
  const rows = [
    ...tabs.map((tab) => ({ ...tab, kind: 'open' as const })),
    ...closed.map((tab) => ({ ...tab, kind: 'closed' as const }))
  ].filter((row) => row.id && (row.title + ' ' + row.url).toLowerCase().includes(query))
  const selected = Math.min(index, rows.length - 1)
  useEffect(() => {
    selectedRef.current?.scrollIntoView({ block: 'nearest' })
  }, [selected, term])
  function choose(row: (typeof rows)[number]): void {
    if (!row?.id) return
    onDismiss()
    if (row.kind === 'closed') window.api.restoreClosed(row.id)
    else onSelect(row.id)
  }
  return (
    <section className="tab-search" aria-label="搜索标签页">
      <div className="tab-search-field">
        <ChromeIcon name="search" />
        <input
          autoFocus
          type="text"
          aria-label="搜索标签页"
          role="combobox"
          aria-expanded="true"
          aria-controls="tab-search-list"
          aria-activedescendant={selected >= 0 ? 'tab-result-' + selected : undefined}
          placeholder="搜索打开的标签页和最近关闭的页面"
          value={term}
          onChange={(e) => {
            setTerm(e.target.value)
            setIndex(0)
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229 || !rows.length) return
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault()
              setIndex((selected + (e.key === 'ArrowDown' ? 1 : -1) + rows.length) % rows.length)
            } else if (e.key === 'Enter') {
              e.preventDefault()
              choose(rows[selected])
            }
          }}
        />
        <button onClick={onDismiss} aria-label="关闭标签搜索">
          <ChromeIcon name="close" />
        </button>
      </div>
      <div role="listbox" aria-label="匹配的标签页" id="tab-search-list">
        {rows.map((row, i) => (
          <button
            key={row.kind + row.id}
            id={'tab-result-' + i}
            role="option"
            ref={i === selected ? selectedRef : undefined}
            aria-selected={selected === i}
            tabIndex={-1}
            onClick={() => choose(row)}
          >
            <ChromeIcon
              name={row.kind === 'closed' ? 'history' : row.isIncognito ? 'private' : 'layout'}
            />
            <strong>{row.title || '新标签页'}</strong>
            <span>{row.url === 'about:blank' ? '' : row.url}</span>
            <small>
              {row.kind === 'closed'
                ? '恢复'
                : row.id === activeId
                  ? '当前'
                  : row.isHibernated
                    ? '休眠'
                    : '切换'}
            </small>
          </button>
        ))}
        {rows.length === 0 && <p role="status">没有匹配的标签页</p>}
      </div>
    </section>
  )
}
