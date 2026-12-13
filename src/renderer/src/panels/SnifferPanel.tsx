import { useCallback, useEffect, useRef, useState } from 'react'
import type { SniffedResource as Resource } from '../../../shared/sniffer'
import type { TabState } from '../../../shared/types'

const kinds = {
  all: '全部',
  video: '视频',
  audio: '音频',
  image: '图片',
  document: '文档',
  archive: '压缩包',
  other: '其他'
}
function bytes(size: string | null): string {
  if (!size) return '大小未知'
  const n = Number(size)
  return n >= 1048576
    ? (n / 1048576).toFixed(1) + ' MB'
    : n >= 1024
      ? (n / 1024).toFixed(1) + ' KB'
      : n + ' B'
}
function format(item: Resource): string {
  const ext = item.filename.match(/\.([a-z0-9]{1,10})$/i)?.[1]
  return (ext || item.contentType.split('/')[1] || 'FILE').toUpperCase().slice(0, 9)
}
function Preview({ item }: { item: Resource }): React.JSX.Element {
  const [failed, setFailed] = useState(false)
  const onError = (): void => setFailed(true)
  if (failed) return <p>当前资源无法预览，链接可能已过期或需要登录。</p>
  if (item.resourceType === 'image')
    return <img src={item.url} alt={item.filename} referrerPolicy="no-referrer" onError={onError} />
  if (item.resourceType === 'video')
    return <video src={item.url} preload="metadata" controls onError={onError} />
  if (item.resourceType === 'audio')
    return <audio src={item.url} preload="metadata" controls onError={onError} />
  return (
    <p>
      来源 · {new URL(item.url).host}
      <br />
      {item.contentType}
    </p>
  )
}

interface Props {
  active?: TabState
  close: () => void
  toast: (message: string, tone?: 'success' | 'error') => void
}
export default function SnifferPanel({ active, close, toast }: Props): React.JSX.Element {
  const [rows, setRows] = useState<Resource[]>([])
  const [kind, setKind] = useState<keyof typeof kinds>('all')
  const [query, setQuery] = useState('')
  const [largest, setLargest] = useState(false)
  const [min, setMin] = useState(0)
  const [selected, setSelected] = useState(new Set<string>())
  const [preview, setPreview] = useState('')
  const [busy, setBusy] = useState(false)
  const latest = useRef(0)
  const alive = useRef(true)
  const id = active?.webContentsId
  const blocked = !id || id < 0 || active?.isIncognito || active?.isNewTab
  const refresh = useCallback(async () => {
    const request = ++latest.current
    if (blocked) {
      setRows([])
      return
    }
    try {
      const result = await window.api.snifferGetResourcesForTab(id)
      if (alive.current && request === latest.current) setRows(result)
    } catch {
      if (alive.current && request === latest.current) toast('暂时无法读取当前标签资源', 'error')
    }
  }, [blocked, id, toast])
  useEffect(() => {
    alive.current = true
    void refresh()
    const off = window.api.onResourceFound((data) => {
      if (data.tabId === id) void refresh()
    })
    return () => {
      alive.current = false
      off()
    }
  }, [refresh, id])
  const visible = rows
    .filter(
      (r) =>
        (kind === 'all' || r.resourceType === kind) &&
        Number(r.size) >= min &&
        (r.filename + ' ' + r.url + ' ' + r.contentType)
          .toLowerCase()
          .includes(query.trim().toLowerCase())
    )
    .sort((a, b) => (largest ? Number(b.size) - Number(a.size) : b.timestamp - a.timestamp))
  const checked = visible.filter((r) => selected.has(r.id))
  const all = visible.length > 0 && checked.length === visible.length
  function toggle(ids: string[], value: boolean): void {
    const next = new Set(selected)
    for (const id of ids)
      if (value) next.add(id)
      else next.delete(id)
    setSelected(next)
  }
  async function download(items: Resource[]): Promise<void> {
    if (busy || !items.length || blocked) return
    setBusy(true)
    const done = new Set<string>()
    try {
      const external = await window.api.downloaderGetConfig()
      for (const item of items) {
        if (!alive.current) break
        const referer =
          active?.url && /^https?:/i.test(active.url) ? new URL(active.url).origin + '/' : ''
        const task = { url: item.url, filename: item.filename, referer }
        const result =
          external?.enabled && external.type !== 'builtin'
            ? await window.api.downloaderSend(task)
            : await window.api.builtinDownloadStart(task)
        if (result.success) done.add(item.id)
        else if (result.error?.includes('取消')) break
      }
    } catch {
      /* Keep unsent selections for retry. */
    } finally {
      if (alive.current) {
        setBusy(false)
        setSelected((current) => new Set([...current].filter((key) => !done.has(key))))
        const remaining = items.length - done.size
        toast(
          '已提交 ' + done.size + ' 项' + (remaining ? '，' + remaining + ' 项未提交' : ''),
          remaining ? 'error' : 'success'
        )
      }
    }
  }

  return (
    <>
      <div className="panel-header">
        <h3>资源嗅探 · {visible.length}</h3>
        <button className="panel-header-btn" onClick={() => void refresh()}>
          刷新
        </button>
        <button className="panel-close" aria-label="关闭资源嗅探" onClick={close}>
          ✕
        </button>
      </div>
      <div className="resource-filters">
        <input
          type="search"
          aria-label="搜索资源"
          placeholder="搜索名称、格式或来源"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <div>
          <select
            aria-label="资源类型"
            value={kind}
            onChange={(e) => setKind(e.target.value as keyof typeof kinds)}
          >
            {Object.entries(kinds).map(([id, name]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
          <select
            aria-label="资源大小"
            value={min}
            onChange={(e) => setMin(Number(e.target.value))}
          >
            <option value="0">所有大小</option>
            <option value="102400">100 KB 以上</option>
            <option value="1048576">1 MB 以上</option>
            <option value="10485760">10 MB 以上</option>
          </select>
          <button onClick={() => setLargest(!largest)}>{largest ? '最大优先' : '最新优先'}</button>
        </div>
        <div>
          <label>
            <input
              type="checkbox"
              checked={all}
              disabled={!visible.length}
              onChange={(e) =>
                toggle(
                  visible.map((r) => r.id),
                  e.target.checked
                )
              }
            />{' '}
            全选结果
          </label>
          <button
            className="resource-download"
            disabled={busy || !checked.length}
            onClick={() => void download(checked)}
          >
            {busy ? '提交中…' : '下载所选 · ' + checked.length}
          </button>
          <button
            disabled={busy || !id || !rows.length}
            onClick={() =>
              void window.api.snifferClearTab(id!).then(() => {
                setSelected(new Set())
                void refresh()
              })
            }
          >
            清空
          </button>
        </div>
      </div>
      <div className="panel-list resource-list">
        {!visible.length && (
          <div className="panel-empty-state">
            <p>
              {active?.isIncognito
                ? '无痕页不收集资源'
                : rows.length
                  ? '没有匹配的资源'
                  : '当前标签页暂无可下载资源'}
            </p>
            {!rows.length && !blocked && <p>网页加载的图片、文档和媒体会显示在这里。</p>}
          </div>
        )}
        {visible.map((item) => (
          <article key={item.id} aria-label={item.filename} className="resource-entry">
            <label>
              <input
                type="checkbox"
                checked={selected.has(item.id)}
                onChange={(e) => toggle([item.id], e.target.checked)}
              />
              <span title={item.filename}>{item.filename}</span>
            </label>
            <p title={item.url}>
              {kinds[item.resourceType]} · {format(item)} · {bytes(item.size)} ·{' '}
              {new URL(item.url).host}
            </p>
            {preview === item.id && <Preview item={item} />}
            <footer>
              {item.resourceType === 'document' && format(item) === 'PDF' ? (
                <button onClick={() => window.api.openUrl(item.url, true)}>新标签预览</button>
              ) : (
                <button onClick={() => setPreview(preview === item.id ? '' : item.id)}>
                  {preview === item.id
                    ? '收起'
                    : ['audio', 'video', 'image'].includes(item.resourceType)
                      ? '预览'
                      : '详情'}
                </button>
              )}
              <button
                onClick={() =>
                  void window.api
                    .copyToClipboard(item.url)
                    .then(() => toast('链接已复制'))
                    .catch(() => toast('复制失败', 'error'))
                }
              >
                复制
              </button>
              <button disabled={busy} onClick={() => void download([item])}>
                下载
              </button>
            </footer>
          </article>
        ))}
      </div>
    </>
  )
}
