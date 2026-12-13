import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import type { BookmarkItem, HistoryItem } from '../../../../shared/types'
import './bookmarks.css'

export const PAGE_SIZE = 60

export interface LibraryProps {
  fullPage: boolean
  closePanel: () => void
  showToast: (text: string, tone?: 'success' | 'error') => void
}

interface ViewProps extends LibraryProps {
  kind: 'bookmarks' | 'history'
  items: Array<BookmarkItem | HistoryItem>
  count: number
  query: string
  onQuery: (query: string) => void
  page: number
  onPage: (page: number) => void
  filtered: boolean
  selectionKey: string
  onDeleted?: () => void
  loading?: boolean
  error?: boolean
  notice?: string
  extraActions?: ReactNode
  filters?: ReactNode
  onEdit?: (bookmark: BookmarkItem) => void
}

function displaySource(url: string): string {
  try {
    const parsed = new URL(url)
    if (parsed.protocol === 'file:') return '本地文件'
    return parsed.hostname || parsed.protocol
  } catch {
    return url
  }
}
const dateFormat = new Intl.DateTimeFormat('zh-CN', {
  year: 'numeric',
  month: 'long',
  day: 'numeric',
  weekday: 'short'
})
function dayLabel(stamp: number): string {
  if (!stamp) return '日期未知'
  const now = new Date()
  const date = new Date(stamp)
  const floor = (v: Date): number => new Date(v.getFullYear(), v.getMonth(), v.getDate()).getTime()
  if (floor(now) === floor(date)) return '今天'
  now.setDate(now.getDate() - 1)
  return floor(now) === floor(date) ? '昨天' : dateFormat.format(date)
}
const timeFormat = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit' })

export function LibraryDialog({
  title,
  close,
  busy,
  children
}: {
  title: string
  close: () => void
  busy: boolean
  children: ReactNode
}): React.JSX.Element {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const dialog = ref.current!
    dialog.showModal()
    return () => dialog.close()
  }, [])
  return (
    <dialog
      ref={ref}
      className="library-dialog panel-modal"
      aria-label={title}
      onKeyDown={(event) => {
        if (event.key === 'Escape') event.stopPropagation()
      }}
      onCancel={(event) => {
        event.preventDefault()
        if (!busy) close()
      }}
    >
      <h3>{title}</h3>
      {children}
    </dialog>
  )
}

function LinkIcon({ item }: { item: BookmarkItem | HistoryItem }): React.JSX.Element {
  const [failed, setFailed] = useState('')
  return (
    <span className="library-icon" aria-hidden="true">
      {item.favicon && failed !== item.favicon ? (
        <img
          loading="lazy"
          src={item.favicon}
          alt=""
          onError={() => setFailed(item.favicon || '')}
        />
      ) : (
        Array.from(item.title || item.url)[0]?.toUpperCase()
      )}
    </span>
  )
}

export function LibraryView(props: ViewProps): React.JSX.Element {
  const { kind, fullPage, closePanel, query, onQuery, count, extraActions, filters, selectionKey } =
    props
  const name = kind === 'bookmarks' ? '书签' : '历史记录'
  return (
    <section className={'library-view ' + kind + '-page'} aria-label={name}>
      <div className="library-content">
        <header className="library-header">
          <h3>{name}</h3>
          {!props.loading && !props.error && (
            <span className="library-total" aria-live="polite">
              {count} 条
            </span>
          )}
          <div className="library-header-actions">
            {extraActions}
            {!fullPage && (
              <>
                <button
                  title="打开完整页"
                  aria-label="打开完整页"
                  onClick={() => {
                    window.api.openUrl('zhi://' + kind, true)
                    closePanel()
                  }}
                >
                  ↗
                </button>
                <button title="关闭" aria-label="关闭" onClick={closePanel}>
                  ×
                </button>
              </>
            )}
          </div>
        </header>
        <div className="library-filters">
          <label className="library-search">
            <span aria-hidden="true" />
            <input
              type="search"
              value={query}
              aria-label={'搜索' + name}
              placeholder={'搜索' + name}
              onChange={(event) => onQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Escape' && query && !event.nativeEvent.isComposing) {
                  event.stopPropagation()
                  event.preventDefault()
                  onQuery('')
                }
              }}
            />
          </label>
          {filters}
        </div>
        {props.notice && (
          <p className="library-notice" role="status">
            {props.notice}
          </p>
        )}
        <Results key={selectionKey} {...props} />
      </div>
    </section>
  )
}

function Results({
  kind,
  items,
  count,
  page,
  onPage,
  filtered,
  onDeleted,
  loading,
  error,
  onEdit,
  closePanel,
  showToast
}: ViewProps): React.JSX.Element {
  const [bulk, setBulk] = useState(false)
  const [selection, setSelection] = useState(new Set<string>())
  const [removal, setRemoval] = useState<string[] | 'all' | null>(null)
  const [busy, setBusy] = useState(false)
  const name = kind === 'bookmarks' ? '书签' : '历史记录'
  const ids = items.map((item) => item.id || item.url)
  const selected = ids.filter((id) => selection.has(id))
  const pages = Math.max(1, Math.ceil(count / PAGE_SIZE))
  const selectAll = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (selectAll.current)
      selectAll.current.indeterminate = selected.length > 0 && selected.length < ids.length
  }, [selected.length, ids.length])

  async function confirmRemoval(): Promise<void> {
    if (!removal || busy) return
    setBusy(true)
    const clear = removal === 'all'
    try {
      const result =
        kind === 'bookmarks'
          ? await (clear ? window.api.clearBookmarks() : window.api.bookmarksDelete(removal))
          : await (clear ? window.api.clearHistory() : window.api.historyDelete(removal))
      if (!result.success) throw new Error('write failed')
      setSelection(new Set())
      onDeleted?.()
      showToast(name + (clear ? '已清空' : '已删除'))
    } catch {
      showToast(
        kind === 'history'
          ? '删除失败，历史记录仍保留'
          : clear
            ? '书签未清空，请检查本地存储后重试'
            : '书签未删除，请检查本地存储后重试',
        'error'
      )
    } finally {
      setRemoval(null)
      setBusy(false)
    }
  }
  function open(url: string, newTab = false): void {
    window.api.openUrl(url, newTab)
    closePanel()
  }

  if (error)
    return (
      <div className="library-empty" role="alert">
        读取失败<button onClick={onDeleted}>重试</button>
      </div>
    )
  if (loading)
    return (
      <div className="library-empty" role="status">
        正在读取{name}…
      </div>
    )
  if (!items.length)
    return (
      <div className="library-empty" role="status">
        {filtered ? '没有匹配的' : '暂时没有'}
        {name}
      </div>
    )

  return (
    <>
      <div className="library-bulk">
        <button
          className="library-select"
          aria-pressed={bulk}
          onClick={() => {
            setBulk(!bulk)
            setSelection(new Set())
          }}
        >
          {bulk ? '退出批量' : '批量管理'}
        </button>
        {bulk && (
          <label>
            <input
              type="checkbox"
              ref={selectAll}
              aria-label="全选本页"
              checked={selected.length === items.length}
              onChange={(event) => setSelection(new Set(event.target.checked ? ids : []))}
            />
            {selected.length ? '已选 ' + selected.length + ' 条' : '全选本页'}
          </label>
        )}
        {selected.length > 0 && (
          <button className="library-danger" onClick={() => setRemoval(selected)}>
            删除选中
          </button>
        )}
      </div>
      <div className="library-scroll" data-bulk={bulk || undefined}>
        {items.map((item, index) => {
          const id = ids[index]
          const previous = items[index - 1]
          const history = 'visitedAt' in item
          const day = history ? dayLabel(item.visitedAt) : ''
          const newDay =
            history &&
            (!previous || !('visitedAt' in previous) || dayLabel(previous.visitedAt) !== day)
          return (
            <div key={id}>
              {newDay && <h4 className="library-day">{day}</h4>}
              <div className={'library-row panel-item' + (selection.has(id) ? ' is-selected' : '')}>
                {bulk && (
                  <input
                    type="checkbox"
                    aria-label={'选择 ' + item.title}
                    checked={selection.has(id)}
                    onChange={(event) => {
                      const next = new Set(selection)
                      if (event.target.checked) next.add(id)
                      else next.delete(id)
                      setSelection(next)
                    }}
                  />
                )}
                <button
                  className="library-link"
                  title={item.title + '\n' + item.url}
                  onClick={(event) => open(item.url, event.ctrlKey || event.metaKey)}
                  onAuxClick={(event) => {
                    if (event.button === 1) open(item.url, true)
                  }}
                >
                  <LinkIcon item={item} />
                  <span className="library-info">
                    <strong>{item.title || item.url}</strong>
                    <span title={item.url}>{displaySource(item.url)}</span>
                  </span>
                </button>
                <span className="library-meta" title={history ? day : item.folder}>
                  {history
                    ? item.visitedAt
                      ? timeFormat.format(item.visitedAt)
                      : ''
                    : item.folder || '未分类'}
                </span>
                <button
                  className="library-more"
                  aria-label={'更多操作 · ' + item.title}
                  title="更多操作"
                  onClick={(event) => {
                    event.currentTarget.nextElementSibling?.querySelector('button')?.focus()
                  }}
                >
                  ···
                </button>
                <div className="library-actions" role="group" aria-label={item.title + ' 的操作'}>
                  <button
                    title="新标签打开"
                    aria-label="新标签打开"
                    onClick={() => open(item.url, true)}
                  >
                    ↗
                  </button>
                  {!history && onEdit && <button onClick={() => onEdit(item)}>编辑</button>}
                  <button
                    onClick={() =>
                      window.api
                        .copyToClipboard(item.url)
                        .then(() => showToast('已复制到剪贴板'))
                        .catch(() => showToast('复制失败，请重试', 'error'))
                    }
                  >
                    复制
                  </button>
                  <button className="library-danger" onClick={() => setRemoval([id])}>
                    删除
                  </button>
                </div>
              </div>
            </div>
          )
        })}
      </div>
      <footer className="library-footer">
        {!filtered && (
          <button className="library-danger" onClick={() => setRemoval('all')}>
            清空全部
          </button>
        )}
        {pages > 1 && (
          <nav aria-label="翻页">
            <button
              disabled={page === 0}
              onClick={() => onPage(page - 1)}
              aria-label="上一页"
              title="上一页"
            >
              ‹
            </button>
            <span>
              {page + 1} / {pages}
            </span>
            <button
              disabled={page + 1 >= pages}
              onClick={() => onPage(page + 1)}
              aria-label="下一页"
              title="下一页"
            >
              ›
            </button>
          </nav>
        )}
      </footer>
      {removal && (
        <LibraryDialog
          title={
            removal === 'all'
              ? '清空全部' + name + '？'
              : '删除选中的 ' + removal.length + ' 条' + name + '？'
          }
          busy={busy}
          close={() => setRemoval(null)}
        >
          <p>
            {removal === 'all'
              ? '将清空全部 ' + count + ' 条' + name + '，包括其他页的记录。'
              : '删除后无法恢复。'}
          </p>
          <div className="library-dialog-actions">
            <button disabled={busy} onClick={() => setRemoval(null)}>
              取消
            </button>
            <button className="library-danger" disabled={busy} onClick={confirmRemoval}>
              确认删除
            </button>
          </div>
        </LibraryDialog>
      )}
    </>
  )
}
