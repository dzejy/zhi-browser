import { useState } from 'react'
import type { TabState } from '../../../shared/types'
import type { useTabTools } from './TabTools'
import { useTabPreview } from './useTabPreview'
import { InternalIcon, SiteIcon } from '../components/ChromeTools'
import { reportUIError } from '../reportError'

interface TabStripProps {
  vertical?: boolean
  activeId: string
  all: TabState[]
  tabs: TabState[]
  pinnedIds?: string[]
  tools: ReturnType<typeof useTabTools>
  loadedTabIds: Set<string>
  enteringTabIds: Set<string>
  rightClose: boolean
  previewEnabled: boolean
  close: (id: string, event?: React.MouseEvent) => void
}

function AudioToggle({ tab }: { tab: TabState }): React.ReactElement | null {
  if (!tab.isAudible && !tab.isMuted) return null
  return (
    <button
      className={`tab-audio tab-audio-icon${tab.isMuted ? ' muted' : ''}`}
      onClick={(event) => {
        event.stopPropagation()
        window.api.toggleMuteTab(tab.id).catch(reportUIError)
      }}
      onDoubleClick={(event) => event.stopPropagation()}
      title={tab.isMuted ? '取消静音' : '静音'}
    >
      {tab.isMuted ? '◌' : '◔'}
    </button>
  )
}

export default function TabStrip({
  vertical = false,
  activeId,
  all,
  tabs,
  pinnedIds,
  tools,
  loadedTabIds,
  enteringTabIds,
  rightClose,
  previewEnabled,
  close
}: TabStripProps): React.ReactElement {
  const [dragTabId, setDragTabId] = useState<string | null>(null)
  const [dragOverTabId, setDragOverTabId] = useState<string | null>(null)

  const preview = useTabPreview(previewEnabled)
  const pinnedSet = new Set(pinnedIds)
  const pinned = (tab: TabState): boolean => tab.isPinned || pinnedSet.has(tab.id)
  const order = vertical ? [...tabs.filter(pinned), ...tabs.filter((tab) => !pinned(tab))] : tabs

  function finishDrag(): void {
    setDragTabId(null)
    setDragOverTabId(null)
  }

  function keyDown(tab: TabState, event: React.KeyboardEvent<HTMLElement>): void {
    if (
      event.target !== event.currentTarget ||
      event.altKey ||
      event.metaKey ||
      event.ctrlKey ||
      event.shiftKey
    )
      return
    const index = order.findIndex((item) => item.id === tab.id)
    let next = index
    switch (event.key) {
      case 'Enter':
      case ' ':
        break
      case 'Home':
        next = 0
        break
      case 'End':
        next = order.length - 1
        break
      case 'ArrowUp':
      case 'ArrowLeft':
        next = (index + order.length - 1) % order.length
        break
      case 'ArrowDown':
      case 'ArrowRight':
        next = (index + 1) % order.length
        break
      default:
        return
    }
    event.preventDefault()
    const target = order[next]
    if (!target) return
    const strip = event.currentTarget.closest('[role=tablist]')
    strip?.querySelectorAll<HTMLElement>('[role=tab]')[next]?.focus()
    window.api.switchTab(target.id)
  }

  function attributes(tab: TabState): React.HTMLAttributes<HTMLElement> {
    return {
      ...tools.attributes(tab),
      role: 'tab',
      'aria-selected': tab.id === activeId,
      'aria-label': tab.title || '新标签页',
      tabIndex: tab.id === activeId ? 0 : -1,
      onKeyDown: (event) => keyDown(tab, event),
      onMouseDown: (event) => {
        preview.leave()
        if (event.button === 1) {
          event.preventDefault()
          close(tab.id, event)
        }
      },
      onMouseEnter: (event) => preview.enter(tab, event),
      onMouseLeave: preview.leave,
      onContextMenu: (event) => {
        event.preventDefault()
        event.stopPropagation()
        if (rightClose && !event.shiftKey) return close(tab.id, event)
        window.api.tabContextMenu(tab.id).catch(reportUIError)
      },
      draggable: true,
      onDragStart: (event) => {
        preview.leave()
        setDragTabId(tab.id)
        event.dataTransfer.effectAllowed = 'move'
        event.dataTransfer.setData('application/x-zhi-tab', tab.id)
      },
      onDragOver: (event) => {
        if (!dragTabId) return
        event.preventDefault()
        event.dataTransfer.dropEffect = 'move'
        setDragOverTabId(dragTabId === tab.id ? null : tab.id)
      },
      onDragLeave: () => setDragOverTabId(null),
      onDrop: (event) => {
        event.preventDefault()
        finishDrag()
        if (!dragTabId || dragTabId === tab.id) return
        const destination = all.findIndex((item) => item.id === tab.id)
        if (destination >= 0) window.api.moveTab(dragTabId, destination)
      },
      onDragEnd: finishDrag
    }
  }

  if (vertical) {
    const pinnedTabs = tabs.filter(pinned)
    const normalTabs = tabs.filter((tab) => !pinned(tab))
    return (
      <div
        className="vsidebar-tabs-area"
        role="tablist"
        aria-label="工作区标签"
        aria-orientation="vertical"
        onWheel={tools.wheel}
      >
        {pinnedTabs.length > 0 && (
          <div className="vsidebar-pinned-grid">
            {pinnedTabs.map((tab) => (
              <button
                key={tab.id}
                className={`vsidebar-pinned-tab ${dragOverTabId === tab.id ? 'drag-over' : ''} ${tab.id === activeId ? 'active' : ''}`}
                {...attributes(tab)}
              >
                <SiteIcon src={tab.favicon}>
                  <span className="vsidebar-tab-letter">{(tab.title || 'Z').slice(0, 1)}</span>
                </SiteIcon>
              </button>
            ))}
          </div>
        )}
        {pinnedTabs.length > 0 && normalTabs.length > 0 && <div className="vsidebar-tab-divider" />}
        <div className="vsidebar-tab-list">
          {tabs.length === 0 && <div className="vsidebar-empty">此工作区暂无标签页</div>}
          {normalTabs.map((tab) => (
            <div
              key={tab.id}
              className={`vsidebar-tab ${dragOverTabId === tab.id ? 'drag-over' : ''} ${tab.id === activeId ? 'active' : ''} ${tab.isLoading ? 'loading' : ''} ${tab.isHibernated ? 'is-hibernated' : ''}`}
              {...attributes(tab)}
            >
              <span className="vsidebar-tab-icon">
                {tab.isLoading ? (
                  <span className="tab-spinner" />
                ) : (
                  <SiteIcon src={tab.favicon}>
                    <span className="vsidebar-tab-letter">{(tab.title || 'Z').slice(0, 1)}</span>
                  </SiteIcon>
                )}
              </span>
              <span className="vsidebar-tab-title">{tab.title || '新标签页'}</span>
              {tab.isHibernated ? <span className="vsidebar-tab-hint">☾</span> : null}

              <AudioToggle tab={tab} />
              <button className="vsidebar-tab-close" onClick={(e) => close(tab.id, e)} title="关闭">
                ✕
              </button>
            </div>
          ))}
        </div>
      </div>
    )
  }
  return (
    <div className="tabs-container" role="tablist" aria-label="工作区标签" onWheel={tools.wheel}>
      {tabs.map((tab) => (
        <div
          key={tab.id}
          className={`tab ${tab.id === activeId ? 'active' : ''} ${tab.isPinned ? 'pinned' : ''} ${tab.isIncognito ? 'incognito' : ''} ${tab.isLoading ? 'tab-loading' : ''} ${tab.isHibernated ? 'is-hibernated' : ''} ${loadedTabIds.has(tab.id) ? 'tab-loaded' : ''} ${tab.isAudible && !tab.isMuted ? 'tab-audible' : ''} ${enteringTabIds.has(tab.id) ? 'tab-entering' : ''} ${dragTabId === tab.id ? 'dragging' : ''} ${dragOverTabId === tab.id ? 'drag-over' : ''}`}
          {...attributes(tab)}
        >
          <span className="tab-icon">
            {(tab.isNewTab || tab.url.startsWith('zhi://')) && !tab.isHibernated ? (
              <InternalIcon url={tab.url} />
            ) : tab.isHibernated ? (
              <span className="tab-hibernated-mark" title="已休眠">
                ☾
              </span>
            ) : tab.isLoading ? (
              <span className="tab-spinner" />
            ) : (
              <SiteIcon src={tab.favicon} className="tab-favicon">
                <span className="tab-dot" />
              </SiteIcon>
            )}
          </span>
          {!tab.isPinned && <span className="tab-title">{tab.title || '新标签页'}</span>}
          {tab.isIncognito && <span className="tab-incognito-mark">◐</span>}

          <AudioToggle tab={tab} />
          {tab.isHibernated && !tab.isPinned && <span className="tab-hibernated-label">休眠</span>}
          {!tab.isPinned && (
            <button className="tab-close" onClick={(e) => close(tab.id, e)} title="关闭标签页">
              ✕
            </button>
          )}
        </div>
      ))}
    </div>
  )
}
