import { useCallback, useEffect, useRef, useState } from 'react'
import './styles.css'
import './styles.elegant.css'

interface Note {
  id: string
  title: string
  content: string
  updatedAt: number
}

export default function QuickNote(): React.JSX.Element {
  const [notes, setNotes] = useState<Note[]>([])
  const [activeId, setActiveId] = useState<string>('')
  const [error, setError] = useState('')
  const [confirmDiscard, setConfirmDiscard] = useState(false)
  const [busy, setBusy] = useState(false)
  const busyRef = useRef(false)
  const drafts = useRef(new Map<string, Note>())
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const mounted = useRef(true)
  const saveMessage = '笔记未能保存，草稿仍在窗口中。'

  const saveDrafts = useCallback(async (): Promise<void> => {
    // Send this batch in order before yielding. A later save or delete must win.
    const changes = [...drafts.current.values()]
    const results = await Promise.all(
      changes.map(async (note) => {
        try {
          const { success } = await window.api.quickNoteSave(note)
          if (!success) return false
          if (drafts.current.get(note.id) === note) drafts.current.delete(note.id)
          return true
        } catch {
          return false
        }
      })
    )
    if (mounted.current) {
      const failed = results.includes(false) && drafts.current.size > 0
      setError(failed ? saveMessage : '')
      if (!drafts.current.size) setConfirmDiscard(false)
    }
  }, [])

  const requestClose = useCallback(async (): Promise<void> => {
    if (busyRef.current) return
    if (drafts.current.size) await saveDrafts()
    if (!drafts.current.size && mounted.current) await window.api.quickNoteClose()
  }, [saveDrafts])

  useEffect(() => {
    mounted.current = true
    let cancelled = false
    window.api
      .quickNoteGetAll()
      .then((all) => {
        if (cancelled) return
        setNotes(all)
        if (all.length > 0) setActiveId(all[0].id)
      })
      .catch(() => {
        if (!cancelled) setError('笔记读取失败，请重新打开窗口。')
      })
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape' && !e.isComposing) void requestClose()
    }
    const beforeClose = (event: BeforeUnloadEvent): void => {
      if (busyRef.current) {
        event.preventDefault()
        event.returnValue = false
        return
      }
      if (!drafts.current.size) return
      try {
        if (window.api.quickNoteFlushBeforeClose([...drafts.current.values()])) {
          drafts.current.clear()
          return
        }
      } catch {
        // Closing is vetoed below even if the IPC transport itself failed.
      }
      event.preventDefault()
      event.returnValue = false
      setError(saveMessage)
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('beforeunload', beforeClose)
    return () => {
      cancelled = true
      mounted.current = false
      if (saveTimer.current) clearTimeout(saveTimer.current)
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('beforeunload', beforeClose)
    }
  }, [requestClose])

  const active = notes.find((n) => n.id === activeId)

  const updateActive = (patch: Partial<Note>): void => {
    if (!active) return
    const next = { ...active, ...patch, updatedAt: Date.now() }
    setNotes((prev) => prev.map((n) => (n.id === next.id ? next : n)))
    drafts.current.set(next.id, next)
    if (saveTimer.current) clearTimeout(saveTimer.current)
    saveTimer.current = setTimeout(() => {
      void saveDrafts()
    }, 500)
  }

  const handleAdd = async (): Promise<void> => {
    if (busyRef.current) return
    busyRef.current = true
    setBusy(true)
    try {
      const newNote = await window.api.quickNoteCreate()
      if (mounted.current) {
        setNotes((prev) => [...prev, newNote])
        setActiveId(newNote.id)
      }
    } catch {
      if (mounted.current) setError('无法新建笔记，请检查存储空间后重试。')
    } finally {
      busyRef.current = false
      if (mounted.current) setBusy(false)
    }
  }

  const handleDelete = async (id: string): Promise<void> => {
    if (notes.length <= 1 || busyRef.current) return
    busyRef.current = true
    setBusy(true)
    const draft = drafts.current.get(id)
    drafts.current.delete(id)
    try {
      const { success } = await window.api.quickNoteDelete(id)
      if (!success) throw new Error()
      if (mounted.current) {
        setNotes((prev) => prev.filter((n) => n.id !== id))
        setActiveId((active) => (active === id ? notes.find((n) => n.id !== id)?.id || '' : active))
      }
    } catch {
      if (draft && !drafts.current.has(id)) drafts.current.set(id, draft)
      if (mounted.current) setError('无法删除笔记，请重试。')
    } finally {
      busyRef.current = false
      if (mounted.current) setBusy(false)
    }
  }

  const formatTime = (ts: number): string => {
    try {
      return new Date(ts).toLocaleString()
    } catch {
      return ''
    }
  }

  return (
    <div className="qn-root">
      <div className="qn-header">
        <div className="qn-tabs">
          {notes.map((n) => (
            <button
              key={n.id}
              className={`qn-tab ${activeId === n.id ? 'active' : ''}`}
              onClick={() => setActiveId(n.id)}
              onContextMenu={(e) => {
                e.preventDefault()
                if (notes.length > 1 && confirm(`删除「${n.title}」？`)) handleDelete(n.id)
              }}
              title={n.title}
            >
              {n.title || '未命名'}
            </button>
          ))}
        </div>
        <div className="qn-actions">
          <button className="qn-btn" onClick={handleAdd} disabled={busy} title="新建笔记">
            ＋
          </button>
          <button
            className="qn-btn"
            onClick={() => {
              void requestClose()
            }}
            title="关闭"
          >
            ✕
          </button>
        </div>
      </div>
      {error && (
        <div className="qn-error" role="alert">
          {confirmDiscard ? (
            <>
              <span>放弃未保存的修改并关闭？</span>
              <button onClick={() => setConfirmDiscard(false)}>继续编辑</button>
              <button
                onClick={() => {
                  drafts.current.clear()
                  void window.api.quickNoteClose()
                }}
              >
                放弃并关闭
              </button>
            </>
          ) : (
            <>
              <span>{error}</span>
              {drafts.current.size > 0 && (
                <>
                  <button
                    onClick={() => {
                      void saveDrafts()
                    }}
                  >
                    重试
                  </button>
                  <button onClick={() => setConfirmDiscard(true)}>放弃修改</button>
                </>
              )}
            </>
          )}
        </div>
      )}
      {active && (
        <>
          <input
            className="qn-title-input"
            readOnly={busy}
            value={active.title}
            placeholder="标题"
            onChange={(e) => updateActive({ title: e.target.value })}
          />
          <textarea
            className="qn-content"
            readOnly={busy}
            value={active.content}
            placeholder="开始记录…"
            onChange={(e) => updateActive({ content: e.target.value })}
          />
          <div className="qn-footer">
            <span>{active.content.length} 字</span>
            <span>{formatTime(active.updatedAt)}</span>
          </div>
        </>
      )}
    </div>
  )
}
