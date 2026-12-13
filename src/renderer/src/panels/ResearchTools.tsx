import { useEffect, useRef, useState } from 'react'
import type {
  AIImageDraft,
  AIResponse,
  AIStart,
  ResearchInput,
  PageReference
} from '../../../shared/aiTypes'
import type { BrowserState, TabState } from '../../../shared/types'

type Detail = 'compare' | 'context' | 'selection' | 'screenshot' | 'tools'
type Note = { id: string; title: string; updatedAt: number }
interface Props {
  state: BrowserState
  start?: AIStart
  busy: boolean
  enabled: boolean
  images: boolean
  project: string
  saveProject: (id: string) => void
  ready: boolean
  tools: Array<{ label: string; name: string; run: () => Promise<AIResponse | null> }>
  run: (label: string, request: () => Promise<AIResponse | null>) => Promise<void>
}
function ref(tab: TabState): PageReference {
  return { id: tab.id, url: tab.url, webContentsId: tab.webContentsId }
}
function usable(tab: TabState): boolean {
  return (
    !tab.isIncognito &&
    !tab.isHibernated &&
    !tab.isLoading &&
    !tab.error &&
    /^https?:\/\//i.test(tab.url)
  )
}
export default function ResearchTools({
  state,
  start,
  busy,
  enabled,
  images,
  project,
  saveProject,
  ready,
  tools,
  run
}: Props): React.JSX.Element | null {
  const active = state.tabs.find((t) => t.id === state.activeTabId)
  const [mode, setMode] = useState<Detail>()
  const [draft, setDraft] = useState<AIImageDraft>()
  const [selection, setSelection] = useState('')
  const [question, setQuestion] = useState('')
  const [checked, setChecked] = useState<string[]>([])
  const [notes, setNotes] = useState<Note[]>([])
  const [noteId, setNoteId] = useState('')
  const [error, setError] = useState('')
  const request = useRef(0)
  const handled = useRef<AIStart | undefined>(undefined)
  const input = useRef<HTMLTextAreaElement>(null)
  const pages = state.tabs.filter(usable)
  const workspace = pages.filter((t) => active && t.workspaceId === active.workspaceId)
  const chosen = pages.filter((t) => checked.includes(t.id))
  const note = notes.find((n) => n.id === noteId)
  const activeKey = active?.id + '-' + active?.url
  function reset(): void {
    request.current++
    setMode(undefined)
    setError('')
    setQuestion('')
    setSelection('')
    setDraft(undefined)
    setChecked([])
    setNoteId('')
  }
  useEffect(() => {
    reset()
  }, [activeKey])
  useEffect(() => {
    if (!mode || mode === 'tools') return
    input.current?.focus()
  }, [mode])
  useEffect(() => {
    if (mode === 'context')
      void window.api
        .aiNoteList()
        .then(setNotes)
        .catch(() => setError('无法读取笔记列表'))
    if (mode === 'selection')
      void window.api
        .extractSelection()
        .then((s) => setSelection(s || ''))
        .catch(() => setError('无法提取选中文字'))
  }, [mode])
  useEffect(() => {
    if (!start || handled.current === start) return
    handled.current = start
    reset()
    if (start === 'ask-selection') setMode('selection')
    if (typeof start === 'object') {
      if (start.type === 'choose-tabs') {
        setChecked(start.ids)
        setMode('compare')
      }
      if (start.type === 'preview') {
        setDraft(start.draft)
        setMode('screenshot')
      }
    }
  }, [start])
  if (active?.isIncognito)
    return <p className="research-private">无痕对话 · 只向 AI 服务发送你手动输入的内容。</p>
  function send(label: string, input: ResearchInput): void {
    setMode(undefined)
    setError('')
    void run(label, () => window.api.aiResearch(input))
  }
  function simple(kind: 'extract' | 'markdown' | 'tables'): void {
    if (!active || !ready) return
    const label = { extract: '提取要点', tables: '整理表格', markdown: '整理为 Markdown' }[kind]
    send(label, { action: kind, pages: [ref(active)], localOnly: kind !== 'extract' })
  }
  function show(next: Detail): void {
    reset()
    setMode(next)
    if ((next === 'context' || next === 'compare') && ready && active) setChecked([active.id])
    if (next === 'screenshot' && active) {
      const current = ++request.current
      void window.api
        .aiPreviewImage(ref(active))
        .then((result) => {
          if (request.current !== current) return
          if (result) setDraft(result)
          else setError('截图不可用，请返回可见的网页重试')
        })
        .catch(() => setError('截图失败'))
    }
  }
  function submit(): void {
    if (!mode || mode === 'tools' || busy || !enabled) return
    const label = question.trim() || '对比所选 ' + chosen.length + ' 个页面'
    if (!question.trim() && mode !== 'compare') {
      setError('请先输入问题')
      return
    }
    if (mode === 'selection' && !selection) {
      setError('请先在页面中选择文字')
      return
    }
    if (mode === 'screenshot' && !draft) {
      setError('请等待预览')
      return
    }
    if (mode === 'compare' && chosen.length < 2) {
      setError('请至少选择两个已加载的页面')
      return
    }
    if (mode === 'context' && !chosen.length && !note) {
      setError('请先选择资料')
      return
    }
    if (chosen.length > 12) {
      setError('至多选择 12 个页面')
      return
    }
    if (checked.length !== chosen.length) {
      setError('部分标签已关闭，请重新选择')
      return
    }
    send(label, {
      action: mode,
      question: question.trim(),
      imageId: draft?.id,
      selection: mode === 'selection' ? selection : undefined,
      pages:
        mode === 'context' || mode === 'compare' ? chosen.map(ref) : active ? [ref(active)] : [],
      note: mode === 'context' && note ? { id: note.id, updatedAt: note.updatedAt } : undefined
    })
  }
  return (
    <section className="research" aria-label="阅读工具">
      <div className="research-quick">
        {enabled && ready && (
          <>
            <button disabled={busy} onClick={() => void run(tools[0].label, tools[0].run)}>
              总结全文
            </button>
            <button disabled={busy} onClick={() => simple('extract')}>
              提取要点
            </button>
          </>
        )}
        {ready && (
          <>
            <button
              disabled={busy}
              title="本地整理，不发送给模型"
              onClick={() => simple('markdown')}
            >
              Markdown
            </button>
            <button disabled={busy} title="本地提取表格" onClick={() => simple('tables')}>
              表格
            </button>
          </>
        )}
        {enabled && (
          <button
            disabled={busy}
            aria-expanded={!!mode}
            onClick={() => (mode ? reset() : show('tools'))}
          >
            {mode ? '收起' : '更多'}
          </button>
        )}
      </div>
      {mode === 'tools' && enabled && (
        <div className="research-options">
          <button onClick={() => show('compare')}>对比标签</button>
          <button onClick={() => show('context')}>工作区与笔记</button>
          {ready && (
            <>
              <button onClick={() => show('selection')}>选段追问</button>
              {images && <button onClick={() => show('screenshot')}>截图提问</button>}
              {tools.slice(1).map((t) => (
                <button
                  key={t.name}
                  onClick={() => {
                    reset()
                    void run(t.label, t.run)
                  }}
                >
                  {t.label}
                </button>
              ))}
              <button
                onClick={() =>
                  active && send('AI 整理表格', { action: 'tables', pages: [ref(active)] })
                }
              >
                AI 整理表格
              </button>
              <button
                onClick={() =>
                  active && send('AI 整理为 Markdown', { action: 'markdown', pages: [ref(active)] })
                }
              >
                AI 整理为 Markdown
              </button>
            </>
          )}
        </div>
      )}
      {mode && mode !== 'tools' && (
        <div className="research-picker">
          {(mode === 'compare' || mode === 'context') && (
            <>
              <div className="research-row">
                <strong>选定网页 · {chosen.length} / 12</strong>
                <button onClick={() => setChecked(workspace.slice(0, 12).map((t) => t.id))}>
                  选当前工作区
                </button>
                <button onClick={() => setChecked([])}>清空</button>
              </div>
              <div className="research-pages">
                {pages.length === 0 && <small>暂无可用网页，休眠和无痕页已排除。</small>}
                {pages.map((t) => (
                  <label key={t.id} title={new URL(t.url).host}>
                    <input
                      type="checkbox"
                      checked={checked.includes(t.id)}
                      disabled={checked.length >= 12 && !checked.includes(t.id)}
                      onChange={(e) =>
                        setChecked(
                          e.target.checked
                            ? [...checked, t.id]
                            : checked.filter((id) => id !== t.id)
                        )
                      }
                    />
                    <span>{t.title || new URL(t.url).host}</span>
                  </label>
                ))}
              </div>
              {mode === 'context' && (
                <>
                  <div className="research-row">
                    <select
                      aria-label="引用笔记"
                      value={noteId}
                      onChange={(e) => setNoteId(e.target.value)}
                    >
                      <option value="">不引用笔记</option>
                      {notes.map((n) => (
                        <option key={n.id} value={n.id}>
                          {project === n.id ? '★ ' : ''}
                          {n.title}
                        </option>
                      ))}
                    </select>
                    {noteId && (
                      <button onClick={() => saveProject(noteId === project ? '' : noteId)}>
                        {noteId === project ? '取消常用' : '设为常用项目'}
                      </button>
                    )}
                  </div>
                  <small>
                    可以在笔记中保存长期项目与个人偏好。标为常用仅方便查找，每次发送都需选中。
                  </small>
                </>
              )}
              <small>只发送勾选页面的正文及主动选择的笔记，过长内容会截断。</small>
            </>
          )}
          {mode === 'selection' && (
            <blockquote>
              {selection
                ? selection.slice(0, 240) + (selection.length > 240 ? '…' : '')
                : '未选择文字'}
            </blockquote>
          )}
          {mode === 'screenshot' && (
            <>
              {draft && <img alt="即将发送的网页截图" src={draft.preview} />}
              <small>仅发送上图与问题，请确认没有敏感内容。模型需支持图片输入。</small>
            </>
          )}
          <textarea
            rows={2}
            ref={input}
            aria-label="针对资料提问"
            placeholder={mode === 'compare' ? '想重点比较什么？可留空' : '输入问题'}
            value={question}
            onChange={(e) => setQuestion(e.target.value)}
          />
          {error && <p role="alert">{error}</p>}
          <div className="research-row">
            <button
              onClick={() => {
                if (draft) void window.api.aiDiscardImage(draft.id)
                reset()
              }}
            >
              取消
            </button>
            <button disabled={!enabled || busy} onClick={submit}>
              {mode === 'compare' ? '发送并对比' : '发送所选资料'}
            </button>
          </div>
        </div>
      )}
    </section>
  )
}
