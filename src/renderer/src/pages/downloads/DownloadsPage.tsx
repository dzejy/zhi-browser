import { useEffect, useMemo, useRef, useState } from 'react'
import type { DownloadItem } from '../../../../shared/types'
import './downloads.css'

interface Props {
  downloads: DownloadItem[]
  compact: boolean
  closePanel: () => void
  requestConfirm: (
    title: string,
    message: string,
    confirmLabel: string,
    onConfirm: () => Promise<void>,
    cancelLabel: string
  ) => void
}

const filters = ['全部', '进行中', '已完成', '未完成'] as const
type Filter = (typeof filters)[number]
type Control = 'pause' | 'resume' | 'cancel'

function group(item: DownloadItem): Filter {
  if (item.phase) return '进行中'
  return item.state === 'completed' ? '已完成' : '未完成'
}

function size(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  const index = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)))
  return `${(bytes / 1024 ** index).toFixed(index > 0 ? 1 : 0)} ${units[index]}`
}

function label(item: DownloadItem): string {
  if (item.phase === 'pending') return '排队中'
  if (item.phase === 'paused') return '已暂停'
  if (item.phase === 'merging') return '正在合并'
  if (item.phase === 'downloading') return '下载中'
  if (item.state === 'cancelled') return '已取消'
  if (item.state === 'completed') return '已完成'
  return '已中断'
}

function sourceLabel(url: string): string {
  try {
    const source = new URL(url)
    if (source.protocol === 'blob:') return '网页生成的文件'
    return source.host || '本地文件'
  } catch {
    return '未知来源'
  }
}

const dateFormat = new Intl.DateTimeFormat('zh-CN', {
  year: 'numeric',
  month: 'short',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit'
})

function Details({ item }: { item: DownloadItem }): React.JSX.Element {
  const percent =
    item.totalBytes > 0
      ? Math.min(100, Math.max(0, Math.floor((100 * item.receivedBytes) / item.totalBytes)))
      : undefined
  const downloading = item.phase === 'downloading'
  const hasProgress = item.phase && item.phase !== 'merging'
  const error = item.state === 'interrupted' && item.error?.replace(/^Error:\s*/, '')
  return (
    <div className="dl-info">
      <div className="dl-title">
        <strong title={item.filename} dir="auto">
          {item.filename}
        </strong>
        <span className={`dl-status is-${item.phase || item.state}`}>
          {label(item)}
          {hasProgress && percent !== undefined ? ` ${percent}%` : ''}
        </span>
      </div>
      <div className="dl-meta">
        <span>
          {item.state === 'completed'
            ? size(item.receivedBytes || item.totalBytes)
            : size(item.receivedBytes)}
          {item.state !== 'completed' && item.totalBytes > 0 && ` / ${size(item.totalBytes)}`}
        </span>
        {downloading && Number(item.speed) > 0 && <span>{size(item.speed || 0)}/s</span>}
        <span className="dl-source">{sourceLabel(item.url)}</span>
      </div>
      {hasProgress && (
        <progress aria-label={`${item.filename} 下载进度`} max="100" value={percent} />
      )}
      {error && <div className="dl-reason">{error}</div>}
    </div>
  )
}

export function DownloadsPage({
  downloads,
  compact,
  closePanel,
  requestConfirm
}: Props): React.JSX.Element {
  const [query, setQuery] = useState('')
  const [expanded, expand] = useState<string | null>(null)
  const [filter, setFilter] = useState<Filter>('全部')
  const [notice, setNotice] = useState<{ text: string; error?: boolean } | null>(null)
  const [busy, setBusy] = useState(false)
  const locked = useRef(false)
  const search = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (!notice || notice.error) return
    const timer = window.setTimeout(() => setNotice(null), 2500)
    return () => window.clearTimeout(timer)
  }, [notice])

  const matching = useMemo(() => {
    const keyword = query.trim().toLowerCase()
    return downloads
      .filter(
        (item) =>
          !keyword ||
          [item.filename, item.savePath, item.url].some((field) =>
            field.toLowerCase().includes(keyword)
          )
      )
      .sort((a, b) => Number(!!b.phase) - Number(!!a.phase) || b.startedAt - a.startedAt)
  }, [downloads, query])
  const visible = filter === '全部' ? matching : matching.filter((item) => group(item) === filter)
  const finished = visible.filter((item) => !item.phase)
  const running = visible.filter((item) => item.phase === 'downloading' || item.phase === 'pending')
  const paused = visible.filter((item) => item.phase === 'paused')

  async function run(operation: () => Promise<void>, failure: string): Promise<void> {
    if (locked.current) return
    locked.current = true
    setBusy(true)
    setNotice(null)
    try {
      await operation()
    } catch {
      setNotice({ text: failure, error: true })
    } finally {
      locked.current = false
      setBusy(false)
    }
  }

  function control(items: DownloadItem[], action: Control): Promise<void> {
    return run(async () => {
      const results = await Promise.allSettled(
        items.map((item) => window.api.controlDownload(item.id, action))
      )
      const failed = results.filter((result) => result.status === 'rejected' || !result.value)
      if (failed.length) {
        setNotice({ text: `${failed.length} 个任务未能操作，请检查下载状态后重试。`, error: true })
      }
    }, '操作失败，请重试。')
  }

  function remove(items: DownloadItem[]): void {
    const ids = items.map((item) => item.id)
    requestConfirm(
      `移除 ${ids.length} 条下载记录？`,
      '只移除选中的记录，磁盘上的文件会保留。',
      '移除记录',
      () =>
        run(async () => {
          await window.api.clearDownloads(ids)
          setNotice({ text: '已移除下载记录' })
        }, '部分记录未能移除，请检查存储空间后重试。'),
      '取消'
    )
  }

  function retry(item: DownloadItem): void {
    void run(async () => {
      // A fresh picker prevents an old record from overwriting a file created since then.
      const result = await window.api.builtinDownloadStart({
        url: item.url,
        prompt: true,
        filename: item.filename
      })
      if (!result.success && !result.error?.includes('用户取消下载')) {
        setNotice({ text: '无法重新下载，请检查链接和保存位置。', error: true })
      }
    }, '无法重新下载，请检查网络后重试。')
  }

  return (
    <section className="downloads-page" aria-label="下载管理">
      <header className="panel-header">
        <h3>
          下载 <span className="dl-total">{downloads.length}</span>
        </h3>
        {compact && (
          <>
            <button
              className="panel-header-btn"
              onClick={() => {
                window.api.openUrl('zhi://downloads', true)
                closePanel()
              }}
            >
              打开完整页
            </button>
            <button className="panel-close" aria-label="关闭下载面板" onClick={closePanel}>
              ✕
            </button>
          </>
        )}
      </header>

      <div className="dl-body">
        <div className="dl-toolbar">
          <label className="dl-search">
            <svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true">
              <circle cx="10.5" cy="10.5" r="7" />
              <path d="m16 16 5 5" />
            </svg>
            <input
              ref={search}
              type="search"
              aria-label="搜索下载记录"
              placeholder="搜索文件名、来源或路径"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Escape' && query && !e.nativeEvent.isComposing) {
                  e.stopPropagation()
                  e.preventDefault()
                  setQuery('')
                }
              }}
            />
          </label>
          <div className="dl-filters" role="group" aria-label="按下载状态筛选">
            {filters.map((name) => (
              <button key={name} aria-pressed={name === filter} onClick={() => setFilter(name)}>
                {name}
              </button>
            ))}
          </div>
        </div>
        {notice && (
          <div className="dl-notice" role={notice.error ? 'alert' : 'status'}>
            {notice.text}
            <button aria-label="关闭提示" onClick={() => setNotice(null)}>
              ✕
            </button>
          </div>
        )}
        <div className="dl-list">
          {visible.length === 0 && (
            <div className="dl-empty">
              <svg width="32" height="32" viewBox="0 0 24 24" aria-hidden="true">
                <path d="M12 3v12m-5-5 5 5 5-5M4 15v4a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4" />
              </svg>
              <p>{downloads.length ? '没有匹配的下载记录' : '暂无下载记录'}</p>
              {(query || filter !== '全部') && (
                <button
                  onClick={() => {
                    setQuery('')
                    setFilter('全部')
                    search.current?.focus()
                  }}
                >
                  清除筛选
                </button>
              )}
            </div>
          )}
          {visible.map((item) => (
            <article className="dl-item" key={item.id} aria-label={item.filename}>
              <div className="dl-file" aria-hidden="true">
                <svg width="22" height="22" viewBox="0 0 24 24">
                  <path d="M13 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V10L13 3Zm0 0v7h7M8 14h8m-8 3h5" />
                </svg>
              </div>
              <Details item={item} />
              <fieldset disabled={busy} className="dl-actions" aria-label={`${item.filename} 操作`}>
                {(item.phase === 'downloading' || item.phase === 'pending') && (
                  <button onClick={() => control([item], 'pause')}>暂停</button>
                )}
                {(item.phase === 'paused' || item.phase === 'interrupted') && (
                  <button onClick={() => control([item], 'resume')}>继续</button>
                )}
                {item.phase && (
                  <button
                    onClick={() =>
                      requestConfirm(
                        '取消下载？',
                        item.filename,
                        '取消下载',
                        () => control([item], 'cancel'),
                        '保留任务'
                      )
                    }
                  >
                    取消
                  </button>
                )}
                {!item.phase && item.state === 'completed' && item.savePath && (
                  <>
                    <button
                      onClick={() =>
                        run(
                          () => window.api.openDownloadFile(item.id),
                          '无法打开文件，请检查文件位置和默认打开方式。'
                        )
                      }
                    >
                      打开
                    </button>
                    <button
                      onClick={() =>
                        run(
                          () => window.api.showDownloadInFolder(item.id),
                          '文件可能已移动或删除。'
                        )
                      }
                    >
                      打开目录
                    </button>
                  </>
                )}
                {!item.phase && item.state !== 'completed' && /^https?:\/\//i.test(item.url) && (
                  <button onClick={() => retry(item)}>重新下载</button>
                )}
                <button
                  aria-expanded={expanded === item.id}
                  onClick={() => expand(expanded === item.id ? null : item.id)}
                >
                  {expanded === item.id ? '收起' : '详情'}
                </button>
                {!item.phase && <button onClick={() => remove([item])}>移除</button>}
              </fieldset>
              {expanded === item.id && (
                <section className="dl-details" aria-label="下载详情">
                  {item.savePath && (
                    <div className="dl-path" title={item.savePath}>
                      <span>保存位置</span>
                      <bdi>{item.savePath}</bdi>
                    </div>
                  )}
                  {Number.isFinite(new Date(item.startedAt).getTime()) && item.startedAt > 0 && (
                    <div>
                      <span>开始时间</span>
                      <time>{dateFormat.format(item.startedAt)}</time>
                    </div>
                  )}
                  {item.url && (
                    <div>
                      <span>下载地址</span>
                      <bdi>{item.url}</bdi>
                    </div>
                  )}
                  {/^https?:\/\//i.test(item.url) && (
                    <button
                      onClick={() =>
                        run(async () => {
                          await window.api.copyToClipboard(item.url)
                          setNotice({ text: '链接已复制' })
                        }, '复制链接失败，请重试。')
                      }
                    >
                      复制链接
                    </button>
                  )}
                </section>
              )}
            </article>
          ))}
        </div>
        {visible.length > 0 && (
          <fieldset disabled={busy} className="dl-bulk">
            <span>
              {visible.length} 条{query || filter !== '全部' ? '匹配' : '记录'}
            </span>
            {running.length > 1 && (
              <button onClick={() => control(running, 'pause')}>全部暂停 ({running.length})</button>
            )}
            {paused.length > 1 && (
              <button onClick={() => control(paused, 'resume')}>全部继续 ({paused.length})</button>
            )}
            {finished.length > 0 && (
              <button onClick={() => remove(finished)}>移除已结束记录 ({finished.length})</button>
            )}
          </fieldset>
        )}
      </div>
    </section>
  )
}
