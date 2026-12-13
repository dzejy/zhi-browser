import { useMemo, useState } from 'react'
import type { BookmarkItem } from '../../../../shared/types'
import { isValidNavigableUrl } from '../../../../shared/preferences'
import { LibraryDialog, LibraryView, PAGE_SIZE } from './LibraryView'
import type { LibraryProps } from './LibraryView'

interface Props extends LibraryProps {
  bookmarks: BookmarkItem[]
  barVisible: boolean
  toggleBar: () => Promise<void>
}

interface Draft {
  id?: string
  title: string
  url: string
  folder: string
}

export function BookmarksPage({
  bookmarks,
  barVisible,
  toggleBar,
  ...props
}: Props): React.JSX.Element {
  const [query, setQuery] = useState('')
  const [folder, setFolder] = useState('')
  const [sort, setSort] = useState('recent')
  const [page, setPage] = useState(0)
  const [draft, setDraft] = useState<Draft | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  const folders = useMemo(
    () => Array.from(new Set(bookmarks.map((b) => b.folder || '未分类'))),
    [bookmarks]
  )
  const selectedFolder = folders.includes(folder) ? folder : ''
  const keyword = query.trim().toLowerCase()
  const filtered = useMemo(() => {
    const items = bookmarks.filter(
      (b) =>
        (!selectedFolder || (b.folder || '未分类') === selectedFolder) &&
        (!keyword ||
          b.title.toLowerCase().includes(keyword) ||
          b.url.toLowerCase().includes(keyword))
    )
    if (sort === 'title') return items.sort((a, b) => a.title.localeCompare(b.title, 'zh-CN'))
    if (sort === 'oldest') return items.sort((a, b) => a.createdAt - b.createdAt)
    return items.sort((a, b) => b.createdAt - a.createdAt)
  }, [bookmarks, keyword, selectedFolder, sort])
  const currentPage = Math.min(page, Math.max(0, Math.ceil(filtered.length / PAGE_SIZE) - 1))

  function edit(bookmark?: BookmarkItem): void {
    setError('')
    setDraft(
      bookmark
        ? {
            id: bookmark.id || bookmark.url,
            title: bookmark.title,
            url: bookmark.url,
            folder: bookmark.folder || '未分类'
          }
        : { title: '', url: '', folder: selectedFolder }
    )
  }

  async function save(): Promise<void> {
    if (!draft || busy) return
    const url = draft.url.trim()
    const title = draft.title.trim() || url
    const destination = draft.folder.trim() || '未分类'
    if (!url) {
      setError('请填写书签地址')
      return
    }
    const original = bookmarks.find((item) => (item.id || item.url) === draft.id)
    if (original?.url !== url && !isValidNavigableUrl(url) && !/^zhi:\/\/[a-z]+\/?$/i.test(url)) {
      setError('请输入可打开的网址，例如 https://example.com')
      return
    }
    if (original?.url !== url && bookmarks.some((item) => item.url === url)) {
      setError('此地址已存在于书签中，请使用其他地址')
      return
    }
    setBusy(true)
    try {
      if (draft.id) {
        const result = await window.api.bookmarksUpdate(draft.id, {
          url,
          title,
          folder: destination,
          ...(original?.url === url ? {} : { favicon: '' })
        })
        if (!result.success) {
          setError(result.error || '保存失败，请检查地址和本地存储')
          return
        }
      } else {
        const result = await window.api.bookmarksAdd({ url, title, folder: destination })
        if (!result.success) {
          setError('添加书签失败，请检查本地存储后重试')
          return
        }
      }
      setDraft(null)
      if (!draft.id) {
        setQuery('')
        setSort('recent')
        setPage(0)
      }
      if (selectedFolder) setFolder(destination)
      props.showToast(draft.id ? '书签已更新' : '书签已添加')
    } catch {
      setError('保存失败，请稍后重试')
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <LibraryView
        {...props}
        kind="bookmarks"
        items={filtered.slice(currentPage * PAGE_SIZE, (currentPage + 1) * PAGE_SIZE)}
        count={filtered.length}
        query={query}
        onQuery={(value) => {
          setQuery(value)
          setPage(0)
        }}
        page={currentPage}
        onPage={setPage}
        filtered={!!(keyword || selectedFolder)}
        selectionKey={JSON.stringify([keyword, selectedFolder, sort, currentPage])}
        onEdit={edit}
        extraActions={
          <>
            <button
              title={barVisible ? '隐藏书签栏 (Ctrl+Shift+B)' : '显示书签栏 (Ctrl+Shift+B)'}
              onClick={() => toggleBar().catch(() => props.showToast('无法切换书签栏', 'error'))}
            >
              {barVisible ? '隐藏书签栏' : '显示书签栏'}
            </button>
            <button className="library-primary" onClick={() => edit()}>
              新增
            </button>
          </>
        }
        filters={
          <>
            <select
              aria-label="按文件夹筛选"
              value={selectedFolder}
              onChange={(event) => {
                setFolder(event.target.value)
                setPage(0)
              }}
            >
              <option value="">全部文件夹</option>
              {folders.map((folder) => (
                <option key={folder} value={folder}>
                  {folder}
                </option>
              ))}
            </select>
            <select
              aria-label="书签排序"
              value={sort}
              onChange={(event) => {
                setSort(event.target.value)
                setPage(0)
              }}
            >
              <option value="recent">最新添加</option>
              <option value="oldest">最早添加</option>
              <option value="title">按名称</option>
            </select>
          </>
        }
      />
      {draft && (
        <LibraryDialog
          title={draft.id ? '编辑书签' : '新增书签'}
          close={() => setDraft(null)}
          busy={busy}
        >
          <form
            onSubmit={(event) => {
              event.preventDefault()
              void save()
            }}
          >
            <label>
              名称
              <input
                disabled={busy}
                value={draft.title}
                placeholder="留空使用网址"
                onChange={(event) => {
                  setError('')
                  setDraft({ ...draft, title: event.target.value })
                }}
              />
            </label>
            <label>
              地址
              <input
                disabled={busy}
                value={draft.url}
                placeholder="https://example.com"
                onChange={(event) => {
                  setError('')
                  setDraft({ ...draft, url: event.target.value })
                }}
              />
            </label>
            <label>
              文件夹
              <input
                list="library-folders"
                disabled={busy}
                value={draft.folder}
                placeholder="选择或输入文件夹"
                onChange={(event) => setDraft({ ...draft, folder: event.target.value })}
              />
            </label>
            <datalist id="library-folders">
              {folders.map((folder) => (
                <option key={folder} value={folder} />
              ))}
            </datalist>
            {error && (
              <p role="alert" className="library-error">
                {error}
              </p>
            )}
            <div className="library-dialog-actions">
              <button type="button" disabled={busy} onClick={() => setDraft(null)}>
                取消
              </button>
              <button className="library-primary" disabled={busy} type="submit">
                保存
              </button>
            </div>
          </form>
        </LibraryDialog>
      )}
    </>
  )
}
