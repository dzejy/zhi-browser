import { useState } from 'react'
import { DEFAULT_ENGINES, type Engine } from './defaultEngines'
import { DEFAULT_CATEGORIES, type Category } from './defaultLinks'
import type { EditTarget } from './NavGrid'
import { engineTemplate, shortcutUrl } from './urls'

interface EditDialogProps {
  target: EditTarget
  categories: Category[]
  engines: Engine[]
  onClose: () => void
  onSaveCategories: (categories: Category[], message?: string) => void
  onSaveEngines: (engines: Engine[]) => void
}

export function EditDialog({
  target,
  categories,
  engines,
  onClose,
  onSaveCategories,
  onSaveEngines
}: EditDialogProps): React.JSX.Element {
  if (target.type === 'engines')
    return <EngineDialog engines={engines} onClose={onClose} onSaveEngines={onSaveEngines} />
  return (
    <ShortcutDialog
      target={target}
      categories={categories}
      onClose={onClose}
      onSaveCategories={onSaveCategories}
    />
  )
}

type ShortcutProps = Pick<EditDialogProps, 'categories' | 'onClose' | 'onSaveCategories'> & {
  target: Exclude<EditTarget, { type: 'engines' }>
}

function ShortcutDialog({
  target,
  categories,
  onSaveCategories,
  onClose
}: ShortcutProps): React.JSX.Element {
  const isLink = target.type === 'link'
  const initialGroup = isLink ? target.category : 0
  const index = target.index
  const original =
    index === null ? null : isLink ? categories[initialGroup].links[index] : categories[index]
  const defaults =
    index === null
      ? null
      : isLink
        ? DEFAULT_CATEGORIES[initialGroup]?.links[index]
        : DEFAULT_CATEGORIES[index]
  const [name, setName] = useState(original?.name ?? '')
  const [url, setUrl] = useState(original && 'url' in original ? original.url : '')
  const [group, setGroup] = useState(initialGroup)
  const [position, setPosition] = useState(
    index ?? (isLink ? categories[initialGroup].links.length : categories.length)
  )
  const [error, setError] = useState('')
  const total = isLink ? categories[group].links.length : categories.length
  const count = total + (index === null || group !== initialGroup ? 1 : 0)
  const heading = (original ? '编辑' : '添加') + (isLink ? '链接' : '分类')

  const save = (): void => {
    if (!name.trim()) return setError('请输入名称。')
    const updated = structuredClone(categories)
    if (isLink) {
      const address = shortcutUrl(url)
      if (!address) return setError('请输入正确的网址，例如 https://example.com。')
      if (index !== null) updated[initialGroup].links.splice(index, 1)
      updated[group].links.splice(position, 0, { name: name.trim(), url: address })
    } else {
      const links = index === null ? [] : updated.splice(index, 1)[0].links
      updated.splice(position, 0, { name: name.trim(), links })
    }
    onSaveCategories(updated)
  }

  const remove = (): void => {
    if (index === null || !original) return
    const updated = structuredClone(categories)
    if (isLink) updated[initialGroup].links.splice(index, 1)
    else {
      const size = updated[index].links.length
      if (size && !confirm('删除“' + original.name + '”和其中的 ' + size + ' 个链接？')) return
      updated.splice(index, 1)
    }
    onSaveCategories(updated, '已删除「' + original.name + '」')
  }
  return (
    <form
      className="edit-dialog"
      role="dialog"
      aria-label={heading}
      onSubmit={(e) => {
        e.preventDefault()
        save()
      }}
    >
      <h3>{heading}</h3>
      <label className="edit-field">
        名称
        <input
          autoFocus
          placeholder="输入名称"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </label>
      {isLink && (
        <label className="edit-field">
          网址
          <input
            placeholder="https://example.com"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
          />
        </label>
      )}
      <div className="edit-order">
        {isLink && (
          <label className="edit-field">
            所在分类
            <select
              value={group}
              onChange={(event) => {
                const next = Number(event.target.value)
                setGroup(next)
                setPosition(
                  next === initialGroup && index !== null ? index : categories[next].links.length
                )
              }}
            >
              {categories.map((cat, i) => (
                <option value={i} key={i}>
                  {cat.name}
                </option>
              ))}
            </select>
          </label>
        )}
        <label className="edit-field">
          排列位置
          <select value={position} onChange={(e) => setPosition(Number(e.target.value))}>
            {Array.from({ length: count }, (_, i) => (
              <option value={i} key={i}>
                第 {i + 1} 位
              </option>
            ))}
          </select>
        </label>
      </div>
      {error && (
        <p className="nt-danger" role="alert">
          {error}
        </p>
      )}
      <div className="dialog-actions">
        {original && (isLink || categories.length > 1) && (
          <button type="button" className="nt-danger" onClick={remove}>
            删除
          </button>
        )}
        {defaults && (
          <button
            type="button"
            className="btn-reset"
            title="恢复原位置的默认内容"
            onClick={() => {
              setName(defaults.name)
              if ('url' in defaults) setUrl(defaults.url)
              setError('')
            }}
          >
            恢复默认
          </button>
        )}
        <button type="button" className="btn-cancel" onClick={onClose}>
          取消
        </button>
        <button className="btn-save" type="submit">
          保存
        </button>
      </div>
    </form>
  )
}

function EngineDialog({
  engines,
  onClose,
  onSaveEngines
}: Pick<EditDialogProps, 'engines' | 'onClose' | 'onSaveEngines'>): React.JSX.Element {
  const [draft, setDraft] = useState(engines)
  const [error, setError] = useState('')
  const update = (index: number, change: Partial<Engine>): void => {
    setDraft(draft.map((item, i) => (i === index ? { ...item, ...change } : item)))
  }
  const save = (): void => {
    const result: Engine[] = []
    for (const [i, entry] of draft.entries()) {
      const name = entry.name.trim()
      const url = engineTemplate(entry.url)
      const row = '第 ' + (i + 1) + ' 行'
      if (!name || !url) return setError(row + '需要名称和有效的 HTTP 或 HTTPS 搜索网址。')
      if (result.some((item) => item.name === name))
        return setError(row + '名称重复，请换一个名称。')
      result.push({ name, url })
    }
    onSaveEngines(result)
  }
  return (
    <form
      className="edit-dialog engine-manage-dialog"
      role="dialog"
      aria-label="管理搜索引擎"
      onSubmit={(e) => {
        e.preventDefault()
        save()
      }}
    >
      <h3>管理搜索引擎</h3>
      <p className="edit-hint">用 %s 标记关键词的位置，留空时会将关键词追加到网址末尾。</p>
      <div className="engine-rows">
        {draft.map((engine, i) => (
          <div key={i} className="engine-list-item">
            <input
              className="name"
              autoFocus={i === 0}
              aria-label={'引擎名称 ' + (i + 1)}
              value={engine.name}
              placeholder="名称"
              onChange={(e) => update(i, { name: e.target.value })}
            />
            <input
              className="url"
              aria-label={'搜索网址 ' + (i + 1)}
              value={engine.url}
              placeholder="https://example.com/?q=%s"
              onChange={(e) => update(i, { url: e.target.value })}
            />
            <button
              type="button"
              className="nt-danger del-btn"
              disabled={draft.length === 1}
              aria-label={'删除引擎 ' + (i + 1)}
              onClick={() => setDraft(draft.filter((_, pos) => pos !== i))}
            >
              ×
            </button>
          </div>
        ))}
        <button
          type="button"
          className="add-engine-btn"
          onClick={(event) => {
            const container = event.currentTarget.parentElement
            setDraft([...draft, { name: '', url: '' }])
            requestAnimationFrame(() =>
              container
                ?.querySelector<HTMLInputElement>('.engine-list-item:last-of-type .name')
                ?.focus()
            )
          }}
        >
          ＋ 添加搜索引擎
        </button>
      </div>
      {error && (
        <p className="nt-danger" role="alert">
          {error}
        </p>
      )}
      <div className="dialog-actions">
        <button
          type="button"
          className="btn-reset"
          onClick={() => {
            setDraft(DEFAULT_ENGINES)
            setError('')
          }}
        >
          恢复默认
        </button>
        <button type="button" className="btn-cancel" onClick={onClose}>
          取消
        </button>
        <button type="submit" className="btn-save">
          保存
        </button>
      </div>
    </form>
  )
}
