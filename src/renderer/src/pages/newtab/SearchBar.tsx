import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { Engine } from './defaultEngines'
import { engineTemplate, searchAddress, webUrl } from './urls'

interface SearchBarProps {
  currentEngine: Engine
  engines: Engine[]
  onSearch: (url: string) => void
  onChangeEngine: (engine: Engine) => void
  onManageEngines: () => void
}

const dateFormat = new Intl.DateTimeFormat('zh-CN', {
  month: 'long',
  day: 'numeric',
  weekday: 'long',
  year: 'numeric'
})

function Clock(): React.JSX.Element {
  const [now, setNow] = useState(() => new Date())
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 1000)
    return () => clearInterval(timer)
  }, [])
  const time = now.toTimeString().slice(0, 8)
  return (
    <div className="datetime-display">
      <time className="time" dateTime={time}>
        {time.slice(0, 5)}
        <span>{time.slice(5)}</span>
      </time>
      <div className="date">
        <span>{dateFormat.format(now)}</span>
        <div className="sl-date">
          {now.toLocaleDateString('zh-CN', { weekday: 'long' })}
          <small>
            {now.getMonth() + 1} 月 {now.getDate()} 日
          </small>
        </div>
      </div>
    </div>
  )
}

export function SearchBar({
  currentEngine,
  engines,
  onSearch,
  onChangeEngine,
  onManageEngines
}: SearchBarProps): React.JSX.Element {
  const [query, setQuery] = useState('')
  const [isOpen, setOpen] = useState(false)
  const selectorRef = useRef<HTMLButtonElement>(null)
  const dropdownRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)

  useLayoutEffect(() => {
    if (!isOpen) return
    dropdownRef.current?.querySelector<HTMLButtonElement>('button.active')?.focus()
    const closeOutside = (e: PointerEvent): void => {
      if (
        !dropdownRef.current?.contains(e.target as Node) &&
        !selectorRef.current?.contains(e.target as Node)
      )
        setOpen(false)
    }
    document.addEventListener('pointerdown', closeOutside)
    return () => document.removeEventListener('pointerdown', closeOutside)
  }, [isOpen])

  const handleSearch = (): void => {
    const value = query.trim()
    if (!value) {
      inputRef.current?.focus()
      return
    }
    const direct = webUrl(value)
    const engineUrl = engineTemplate(currentEngine.url)
    if (direct) onSearch(direct)
    else if (engineUrl) onSearch(searchAddress(engineUrl, value))
    else onManageEngines()
  }

  return (
    <div className="search-section">
      <Clock />
      <div className="search-bar-wrapper" id="searchBarWrapper" role="search">
        <div
          className="engine-menu"
          onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) setOpen(false)
          }}
        >
          <button
            ref={selectorRef}
            className="engine-selector"
            title={'切换搜索引擎 · ' + currentEngine.name}
            aria-expanded={isOpen}
            onClick={() => setOpen(!isOpen)}
            onKeyDown={(e) => {
              if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                e.preventDefault()
                setOpen(true)
              }
            }}
          >
            <span>{currentEngine.name}</span>
            <svg viewBox="0 0 24 24" aria-hidden>
              <path d="m6 9 6 6 6-6" />
            </svg>
          </button>
          {isOpen && (
            <div
              className="engine-dropdown"
              ref={dropdownRef}
              onKeyDown={(e) => {
                if (e.key === 'Escape') {
                  e.stopPropagation()
                  setOpen(false)
                  selectorRef.current?.focus()
                  return
                }
                const items = Array.from(e.currentTarget.querySelectorAll('button'))
                const index = items.indexOf(e.target as HTMLButtonElement)
                const next: Record<string, number> = {
                  ArrowRight: index + 1,
                  ArrowLeft: index - 1,
                  ArrowDown: index + 2,
                  ArrowUp: index - 2,
                  Home: 0,
                  End: items.length - 1
                }
                if (Object.hasOwn(next, e.key)) {
                  e.preventDefault()
                  items[(next[e.key] + items.length) % items.length]?.focus()
                }
              }}
            >
              {engines.map((engine, index) => (
                <button
                  key={index}
                  className={'engine-item' + (engine === currentEngine ? ' active' : '')}
                  aria-pressed={engine === currentEngine}
                  title={engine.name}
                  onClick={() => {
                    onChangeEngine(engine)
                    setOpen(false)
                    inputRef.current?.focus()
                  }}
                >
                  {engine.name}
                </button>
              ))}
              <button
                className="engine-item manage-btn"
                onClick={() => {
                  setOpen(false)
                  selectorRef.current?.focus()
                  onManageEngines()
                }}
              >
                管理搜索引擎
              </button>
            </div>
          )}
        </div>
        <input
          type="text"
          className="search-input"
          ref={inputRef}
          placeholder="搜索或输入网址"
          aria-label="搜索或输入网址"
          autoComplete="off"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return
            if (event.key === 'Enter' && !event.repeat) handleSearch()
            if (event.key === 'Escape' && query) {
              event.stopPropagation()
              setQuery('')
            }
          }}
        />
        {query && (
          <button
            className="clear-query"
            aria-label="清空搜索"
            onClick={() => {
              setQuery('')
              inputRef.current?.focus()
            }}
          >
            ×
          </button>
        )}
        <button className="search-btn" title="搜索" aria-label="搜索" onClick={handleSearch}>
          <svg viewBox="0 0 24 24" aria-hidden>
            <circle cx="10.5" cy="10.5" r="6.7" />
            <path d="m16 16 5 5" />
          </svg>
        </button>
      </div>
    </div>
  )
}
