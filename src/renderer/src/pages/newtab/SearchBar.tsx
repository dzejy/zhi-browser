import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { Engine } from './defaultEngines'
import { engineTemplate, searchAddress, webUrl } from './urls'

interface SearchBarProps {
  focusMode: boolean
  onFocusToggle: () => void
  currentEngine: Engine
  engines: Engine[]
  onSearch: (url: string) => void
  onChangeEngine: (engine: Engine) => void
  onManageEngines: () => void
}

function Clock(): React.JSX.Element {
  const [now, setNow] = useState(() => new Date())
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 1000)
    return () => clearInterval(timer)
  }, [])
  const weekday = '星期' + '日一二三四五六'[now.getDay()]
  const time = now.toTimeString().slice(0, 8)
  return (
    <div className="datetime-display">
      <time className="time" dateTime={time}>
        {time.slice(0, 5)}
        <span>{time.slice(5)}</span>
      </time>
      <div className="date">
        <span>
          {now.getFullYear()}年{now.getMonth() + 1}月{now.getDate()}日 {weekday}
        </span>
        <div className="sl-date">
          {weekday}
          <small>
            {now.getMonth() + 1} 月 {now.getDate()} 日
          </small>
        </div>
      </div>
    </div>
  )
}

export function SearchBar({
  focusMode,
  onFocusToggle,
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
      <div className="search-container">
        <button
          className="z-btn"
          title={focusMode ? '退出专注模式' : '专注模式 · 清除积雪'}
          aria-pressed={focusMode}
          onClick={onFocusToggle}
        >
          Z
        </button>
        <div className="search-bar-wrapper" id="searchBarWrapper" role="search">
          <input
            type="text"
            className="search-input"
            ref={inputRef}
            placeholder="搜索你想要的内容..."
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
              <svg viewBox="0 0 12 12" aria-hidden>
                <path d="M3 4.5h6l-3 4Z" />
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
          <button className="search-btn" title="搜索" aria-label="搜索" onClick={handleSearch}>
            <svg aria-hidden viewBox="0 0 24 24">
              <path d="M15.5 14h-.79l-.28-.27A6.471 6.471 0 0016 9.5 6.5 6.5 0 109.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z" />
            </svg>
          </button>
        </div>
      </div>
    </div>
  )
}
