import { useEffect, useState } from 'react'
import type { HistoryItem } from '../../../../shared/types'
import { LibraryView, PAGE_SIZE } from '../bookmarks/LibraryView'
import type { LibraryProps } from '../bookmarks/LibraryView'

interface Props extends LibraryProps {
  updateCount: (count: number) => void
}

interface Results {
  items: HistoryItem[]
  total: number
  key: string
  recovery?: 'legacy' | 'sqlite'
  error?: boolean
}

export function HistoryPage({ updateCount, ...props }: Props): React.JSX.Element {
  const [period, setPeriod] = useState('all')
  const [query, setQuery] = useState('')
  const [page, setPage] = useState(0)
  const [revision, setRevision] = useState(0)
  const [results, setResults] = useState<Results | null>(null)
  const search = query.trim()
  const key = JSON.stringify([search, page, revision, period])

  useEffect(() => {
    let current = true
    const timer = window.setTimeout(
      () => {
        const now = new Date()
        const start = (daysAgo: number): number =>
          new Date(now.getFullYear(), now.getMonth(), now.getDate() - daysAgo).getTime()
        const since =
          period === 'all' ? undefined : start(period === 'yesterday' ? 1 : Number(period) - 1)
        const before = period === 'yesterday' ? start(0) : undefined
        window.api
          .historyGetAll({ search, offset: page * PAGE_SIZE, limit: PAGE_SIZE, since, before })
          .then(({ items, total, recovery }) => {
            if (!current) return
            if (!search && period === 'all') updateCount(total)
            if (!items.length && page > 0) {
              setPage(Math.max(0, Math.ceil(total / PAGE_SIZE) - 1))
              return
            }
            setResults({ items, total, key, recovery })
          })
          .catch(() => {
            if (current) setResults({ items: [], total: 0, error: true, key })
          })
      },
      search ? 100 : 0
    )
    return () => {
      current = false
      window.clearTimeout(timer)
    }
  }, [search, page, key, updateCount, period])

  function reload(): void {
    setRevision((value) => value + 1)
  }
  return (
    <LibraryView
      {...props}
      kind="history"
      items={results?.items || []}
      count={results?.total || 0}
      loading={results?.key !== key}
      error={results?.key === key && results.error}
      query={query}
      onQuery={(value) => {
        setQuery(value)
        setPage(0)
      }}
      page={page}
      onPage={setPage}
      filtered={!!search || period !== 'all'}
      filters={
        <select
          aria-label="历史时间范围"
          value={period}
          onChange={(e) => {
            setPeriod(e.target.value)
            setPage(0)
          }}
        >
          <option value="all">全部时间</option>
          <option value="1">今天</option>
          <option value="yesterday">昨天</option>
          <option value="7">近 7 天</option>
          <option value="30">近 30 天</option>
        </select>
      }
      selectionKey={key}
      onDeleted={reload}
      notice={
        results?.recovery === 'sqlite'
          ? '已从上次完整快照恢复历史。快照之后的记录可能缺失，原数据库已保留。'
          : results?.recovery === 'legacy'
            ? '已保留损坏的旧历史文件，并读取可用记录。'
            : undefined
      }
      extraActions={<button onClick={reload}>刷新</button>}
    />
  )
}
