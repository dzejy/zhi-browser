import type { Section } from './SettingsNav'
import { useEffect, useRef, useState, lazy, Suspense } from 'react'
const LocalMetrics = lazy(() => import('./LocalMetrics'))
const RulesCenter = lazy(() => import('./RulesCenter'))
import {
  layoutPresets,
  tools,
  titleItems,
  toolIds,
  menuActions,
  defaultGestures,
  type ActionId,
  type Personalization,
  type Layout
} from '../../../shared/personalization'
import { validateSearchTemplate, type Preferences } from '../../../shared/preferences'

function Row({ name, children }: { name: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <label className="settings-row sl-option">
      <span>{name}</span>
      {children}
    </label>
  )
}
function Toggle({
  name,
  value,
  change
}: {
  name: string
  value: boolean
  change: (next: boolean) => void
}): React.JSX.Element {
  return (
    <Row name={name}>
      <input
        type="checkbox"
        role="switch"
        checked={value}
        onChange={(e) => change(e.target.checked)}
      />
    </Row>
  )
}
function NumberField({
  name,
  value,
  min,
  max,
  change
}: {
  name: string
  value: number
  min: number
  max: number
  change: (next: number) => void
}): React.JSX.Element {
  return (
    <Row name={name}>
      <input
        type="number"
        min={min}
        max={max}
        key={value}
        defaultValue={value}
        onKeyDown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur()
        }}
        onBlur={(e) => {
          const n = e.target.valueAsNumber
          e.target.value = String(value)
          if (Number.isInteger(n) && n !== value) change(Math.min(max, Math.max(min, n)))
        }}
      />
    </Row>
  )
}

type Change = (patch: Partial<Personalization>) => void
function Reorder<T extends string>({
  items,
  labels,
  save,
  extras
}: {
  items: T[]
  labels: Record<T, string>
  save: (next: T[]) => void
  extras: (key: T) => React.ReactNode
}): React.JSX.Element {
  const from = useRef<number | null>(null)
  const move = (i: number, j: number): void => {
    if (i === j || j < 0 || j >= items.length) return
    const next = [...items]
    next.splice(j, 0, ...next.splice(i, 1))
    save(next)
  }
  return (
    <div className="sl-order">
      {items.map((id, i) => (
        <div
          key={id}
          draggable
          onDragStart={(e) => {
            from.current = i
            e.dataTransfer.setData('text/plain', id)
          }}
          onDragOver={(e) => {
            if (from.current !== null) e.preventDefault()
          }}
          onDrop={(e) => {
            e.preventDefault()
            if (from.current !== null) move(from.current, i)
            from.current = null
          }}
          onDragEnd={() => {
            from.current = null
          }}
        >
          <span className="sl-grip" aria-hidden>
            ⠿
          </span>
          <span>{labels[id]}</span>
          {extras(id)}
          <button aria-label={'上移' + labels[id]} disabled={!i} onClick={() => move(i, i - 1)}>
            ↑
          </button>
          <button
            aria-label={'下移' + labels[id]}
            disabled={i === items.length - 1}
            onClick={() => move(i, i + 1)}
          >
            ↓
          </button>
        </div>
      ))}
    </div>
  )
}
function flip<T>(items: T[], id: T): T[] {
  return items.includes(id) ? items.filter((i) => i !== id) : [...items, id]
}
function LayoutEditor({ p, save }: { p: Personalization; save: Change }): React.JSX.Element {
  const [name, setName] = useState('')
  const layout = p.layout
  const change = (patch: Partial<Layout>): void => save({ layout: { ...layout, ...patch } })
  const names = p.layouts
  const order = layout.order.length ? layout.order : toolIds
  const store = (): void => {
    const id = (name.trim() || layout.name).slice(0, 32)
    const item = { ...layout, name: id }
    save({ layout: item, layouts: [...names.filter((l) => l.name !== id), item] })
    setName('')
  }
  const position = (
    key: 'aiSide' | 'addressSide' | 'sidebarSide' | 'panelSide',
    label: string
  ): React.JSX.Element => (
    <Row name={label}>
      <select value={layout[key]} onChange={(e) => change({ [key]: e.target.value })}>
        <option value="left">左侧</option>
        <option value="right">右侧</option>
      </select>
    </Row>
  )
  return (
    <>
      <h4 className="settings-group-title">个人布局</h4>
      <div className="sl-layouts">
        {names.map((item) => (
          <button
            key={item.name}
            aria-pressed={layout.name === item.name}
            onClick={() => save({ layout: item })}
          >
            {item.name}
          </button>
        ))}
      </div>
      <div className="sl-line">
        <input
          aria-label="布局名称"
          placeholder={layout.name}
          maxLength={32}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <button
          onClick={store}
          disabled={
            names.length >= 32 && !names.some((l) => l.name === (name.trim() || layout.name))
          }
        >
          {name.trim() && !names.some((l) => l.name === name.trim()) ? '另存为' : '保存布局'}
        </button>
      </div>
      <div className="sl-line">
        <button onClick={() => save({ layout: layoutPresets[5] })}>切回经典布局</button>
        <button onClick={() => save({ layout: layoutPresets[0] })}>使用雪线布局</button>
        {names.some((l) => l.name === layout.name) &&
          !layoutPresets.some((l) => l.name === layout.name) && (
            <button
              onClick={() =>
                save({
                  layouts: names.filter((l) => l.name !== layout.name),
                  layout: layoutPresets[0]
                })
              }
            >
              删除此布局
            </button>
          )}
      </div>
      <Toggle
        name="独立搜索框"
        value={layout.quickSearch}
        change={(v) => change({ quickSearch: v })}
      />
      <Toggle
        name="地址栏内的快捷按钮"
        value={layout.addressActions}
        change={(v) => change({ addressActions: v })}
      />
      {layout.addressActions && (
        <>
          <Toggle
            name="在地址栏显示未固定的收藏按钮"
            value={layout.addressBookmark}
            change={(v) => change({ addressBookmark: v })}
          />
          <Toggle
            name="复制纯净网址"
            value={layout.addressCopy}
            change={(v) => change({ addressCopy: v })}
          />
          <Toggle
            name="粘贴并访问"
            value={layout.addressPaste}
            change={(v) => change({ addressPaste: v })}
          />
        </>
      )}
      {position('addressSide', '地址栏相对工具的位置')}
      <NumberField
        name="地址栏最大宽度 · 0 自动"
        min={0}
        max={1600}
        value={layout.addressWidth}
        change={(v) => change({ addressWidth: v })}
      />
      <details open>
        <summary>工具栏顺序和固定</summary>
        <p>拖动或用箭头排序。固定项优先显示，不受常驻数量限制，空间不足时收进「更多工具」。</p>
        <NumberField
          name="常驻工具数量 · 0 自动"
          min={0}
          max={toolIds.length}
          value={layout.toolLimit}
          change={(v) => change({ toolLimit: v, order })}
        />
        <Reorder
          items={order}
          labels={tools}
          save={(next) =>
            change({ order: next, pins: next.filter((id) => layout.pins.includes(id)) })
          }
          extras={(id) => (
            <>
              <button
                aria-label={'固定' + tools[id]}
                aria-pressed={layout.pins.includes(id)}
                onClick={() =>
                  change({
                    order,
                    pins: flip(layout.pins, id),
                    hidden: layout.hidden.filter((i) => i !== id)
                  })
                }
              >
                {layout.pins.includes(id) ? '已固定' : '固定'}
              </button>
              <button
                aria-label={'隐藏' + tools[id]}
                aria-pressed={layout.hidden.includes(id)}
                onClick={() =>
                  change({
                    order,
                    hidden: flip(layout.hidden, id),
                    pins: layout.pins.filter((i) => i !== id)
                  })
                }
              >
                {layout.hidden.includes(id) ? '已隐藏' : '隐藏'}
              </button>
            </>
          )}
        />
      </details>
      <details>
        <summary>标题栏、标签与书签栏</summary>
        <Reorder
          items={layout.titleOrder}
          labels={titleItems as Record<string, string>}
          save={(v) => change({ titleOrder: v })}
          extras={(id) => (
            <button
              aria-pressed={layout.titleHidden.includes(id)}
              onClick={() => change({ titleHidden: flip(layout.titleHidden, id) })}
            >
              {layout.titleHidden.includes(id) ? '已隐藏' : '隐藏'}
            </button>
          )}
        />
        <Row name="标签形状">
          <select
            value={layout.tabShape}
            onChange={(e) => change({ tabShape: e.target.value as Layout['tabShape'] })}
          >
            <option value="joined">连贯</option>
            <option value="round">圆角</option>
            <option value="square">直角</option>
          </select>
        </Row>
        <NumberField
          name="标签栏高度 · 0 随密度"
          value={layout.tabHeight}
          min={0}
          max={56}
          change={(v) => change({ tabHeight: v })}
        />
        <NumberField
          name="标签最大宽度"
          value={layout.tabWidth}
          min={110}
          max={360}
          change={(v) => change({ tabWidth: v })}
        />
        <Toggle
          name="没有书签时收起书签栏"
          value={layout.hideEmptyBookmarks}
          change={(v) => change({ hideEmptyBookmarks: v })}
        />
        <NumberField
          name="书签栏高度"
          value={layout.bookmarkSize}
          min={24}
          max={44}
          change={(v) => change({ bookmarkSize: v })}
        />
        <NumberField
          name="书签间距"
          value={layout.bookmarkGap}
          min={0}
          max={24}
          change={(v) => change({ bookmarkGap: v })}
        />
        <Row name="书签显示">
          <select
            value={layout.bookmarkLabels}
            onChange={(e) => change({ bookmarkLabels: e.target.value as Layout['bookmarkLabels'] })}
          >
            <option value="all">图标和文字</option>
            <option value="icon">优先图标</option>
            <option value="text">只显示文字</option>
          </select>
        </Row>
      </details>
      <details>
        <summary>侧边栏与面板</summary>
        {position('sidebarSide', '垂直标签栏')}
        {position('panelSide', '工具面板')}
        <NumberField
          name="工具面板宽度"
          value={layout.panelWidth}
          min={340}
          max={780}
          change={(v) => change({ panelWidth: v })}
        />
        {position('aiSide', 'AI 面板')}
        <NumberField
          name="AI 面板宽度"
          value={layout.aiWidth}
          min={340}
          max={900}
          change={(v) => change({ aiWidth: v })}
        />
        <Toggle
          name="AI 面板与网页并排"
          value={layout.aiDock}
          change={(v) => change({ aiDock: v })}
        />
      </details>
    </>
  )
}

function GestureEditor({ p, save }: { p: Personalization; save: Change }): React.JSX.Element {
  const [pattern, setPattern] = useState('')
  const [action, setAction] = useState<ActionId>('newTab')
  const options = (Object.keys(menuActions) as ActionId[]).map((id) => (
    <option key={id} value={id}>
      {menuActions[id]}
    </option>
  ))
  const set = (key: string, value: ActionId): void =>
    save({ gestures: { ...p.gestures, [key]: value } })
  return (
    <>
      <h4 className="settings-group-title">鼠标与拖拽</h4>
      <Toggle
        name="超级拖拽 · 拖动后按住 Alt 松开鼠标"
        value={p.superDrag}
        change={(v) => save({ superDrag: v })}
      />
      <p>
        将选中文字、链接或图片拖到网页空白处，可分别执行搜索、后台打开或保存。右键手势可以组合上、下、左、右。
      </p>
      {Object.entries(p.gestures).map(([key, value]) => (
        <Row
          key={key}
          name={
            key === 'blank'
              ? '双击页面空白'
              : key === 'X1'
                ? '侧键后退'
                : key === 'X2'
                  ? '侧键前进'
                  : key.replace(/U/g, '↑').replace(/D/g, '↓').replace(/L/g, '←').replace(/R/g, '→')
          }
        >
          <select value={value} onChange={(e) => set(key, e.target.value as ActionId)}>
            {options}
          </select>
        </Row>
      ))}
      <div className="sl-line">
        <input
          aria-label="手势路径"
          value={pattern}
          placeholder="如 UDR"
          maxLength={8}
          onChange={(e) => setPattern(e.target.value.toUpperCase().replace(/[^UDLR]/g, ''))}
        />
        <select value={action} onChange={(e) => setAction(e.target.value as ActionId)}>
          {options}
        </select>
        <button
          disabled={!pattern}
          onClick={() => {
            set(pattern, action)
            setPattern('')
          }}
        >
          保存手势
        </button>
      </div>
      <button onClick={() => save({ gestures: defaultGestures })}>恢复默认手势</button>
      <h4 className="settings-group-title">网页右键菜单</h4>
      <Reorder
        items={p.menu}
        labels={menuActions}
        save={(menu) => save({ menu })}
        extras={(id) => <button onClick={() => save({ menu: flip(p.menu, id) })}>隐藏</button>}
      />
      <Row name="添加操作">
        <select value="" onChange={(e) => save({ menu: [...p.menu, e.target.value as ActionId] })}>
          <option value="" disabled>
            选择操作
          </option>
          {(Object.keys(menuActions) as ActionId[])
            .filter((id) => id !== 'none' && !p.menu.includes(id))
            .map((id) => (
              <option key={id} value={id}>
                {menuActions[id]}
              </option>
            ))}
        </select>
      </Row>
    </>
  )
}

function SearchEditor({ p, save }: { p: Personalization; save: Change }): React.JSX.Element {
  const [word, setWord] = useState('')
  const [template, setTemplate] = useState('')
  const valid = /^[-a-z0-9_]{1,20}$/i.test(word) && validateSearchTemplate(template)
  return (
    <>
      <h4 className="settings-group-title">地址建议</h4>
      {(
        [
          ['tabs', '已打开的标签'],
          ['history', '浏览历史'],
          ['bookmarks', '书签']
        ] as const
      ).map(([id, name]) => (
        <Toggle
          key={id}
          name={name}
          value={p.suggestions[id]}
          change={(v) => save({ suggestions: { ...p.suggestions, [id]: v } })}
        />
      ))}
      <h4 className="settings-group-title">搜索快捷词</h4>
      <p>在地址栏输入快捷词、空格和关键词。模板使用 %s 代表关键词。</p>
      {p.aliases.map((a) => (
        <div className="sl-line" key={a.word}>
          <b>{a.word}</b>
          <span title={a.template}>{new URL(a.template).hostname}</span>
          <button
            onClick={() => {
              setWord(a.word)
              setTemplate(a.template)
            }}
          >
            编辑
          </button>
          <button onClick={() => save({ aliases: p.aliases.filter((v) => v.word !== a.word) })}>
            删除
          </button>
        </div>
      ))}
      <div className="sl-line">
        <input
          maxLength={20}
          placeholder="快捷词"
          value={word}
          onChange={(e) => setWord(e.target.value.trim().toLowerCase())}
        />
        <input
          placeholder="搜索网址模板"
          value={template}
          onChange={(e) => setTemplate(e.target.value)}
        />
        <button
          disabled={!valid}
          onClick={() => {
            save({ aliases: [...p.aliases.filter((v) => v.word !== word), { word, template }] })
            setWord('')
            setTemplate('')
          }}
        >
          保存
        </button>
      </div>
    </>
  )
}

export function PersonalSettings({
  section,
  settings,
  save,
  download
}: {
  section: Section
  settings: Preferences
  save: Change
  download: (patch: Partial<Preferences['downloader']>) => void
}): React.JSX.Element | null {
  const p = settings.personal
  const [width, setWidth] = useState(240)
  const [auto, setAuto] = useState(true)
  useEffect(() => {
    if (section === 'tabs')
      void window.api.workspaceGetState().then((s) => {
        if (s) {
          setWidth(s.sidebarWidth)
          setAuto(s.autoCollapse)
        }
      })
  }, [section])
  if (section === 'privacy')
    return (
      <Suspense fallback={null}>
        <LocalMetrics enabled={p.localStats} change={(localStats) => save({ localStats })} />
      </Suspense>
    )
  if (section === 'rules')
    return (
      <Suspense fallback={<p>读取规则…</p>}>
        <RulesCenter layouts={p.layouts} />
      </Suspense>
    )
  if (section === 'layout') return <LayoutEditor p={p} save={save} />
  if (section === 'gestures') return <GestureEditor p={p} save={save} />
  if (section === 'search') return <SearchEditor p={p} save={save} />
  if (section === 'tabs')
    return (
      <>
        <h4 className="settings-group-title">标签操作</h4>
        {(
          [
            ['wheel', '滚轮切换标签'],
            ['doubleClose', '双击关闭标签'],
            ['rightClose', '右键快速关闭 · Shift 显示菜单'],
            ['protectPinned', '防止误关固定标签'],
            ['keepPinned', '启动时保留固定标签'],
            ['detectDuplicates', '标记重复标签'],
            ['hoverPreview', '悬停预览']
          ] as const
        ).map(([id, label]) => (
          <Toggle key={id} name={label} value={p[id]} change={(v) => save({ [id]: v })} />
        ))}
        <p>按住 Ctrl 点选多个标签，按住 Shift 选择连续标签。</p>
        <NumberField
          name="垂直标签栏宽度"
          value={width}
          min={160}
          max={420}
          change={(v) =>
            void window.api.workspaceSetSidebarWidth(v).then((r) => {
              if (r.success) setWidth(v)
            })
          }
        />
        <Toggle
          name="自动收起垂直标签栏"
          value={auto}
          change={(v) =>
            void window.api.workspaceSetAutoCollapse(v).then((r) => {
              if (r.success) setAuto(v)
            })
          }
        />
      </>
    )
  if (section === 'downloads')
    return (
      <>
        <h4 className="settings-group-title">内置下载器</h4>
        <NumberField
          name="并发任务数"
          min={1}
          max={10}
          value={settings.downloader.maxConcurrent}
          change={(maxConcurrent) => download({ maxConcurrent })}
        />
        <NumberField
          name="每个任务的线程数"
          min={1}
          max={32}
          value={settings.downloader.defaultThreads}
          change={(defaultThreads) => download({ defaultThreads })}
        />
        <NumberField
          name="每任务限速 · KiB/s · 0 不限"
          min={0}
          max={1048576}
          value={p.bandwidth}
          change={(bandwidth) => save({ bandwidth })}
        />
        <NumberField
          name="网络异常自动重试次数"
          min={0}
          max={8}
          value={p.retries}
          change={(retries) => save({ retries })}
        />
        <Toggle
          name="记住每个站点的保存目录"
          value={p.rememberPaths}
          change={(rememberPaths) => save({ rememberPaths })}
        />
        <Row name="自动分类">
          <select
            value={p.organize}
            onChange={(e) => save({ organize: e.target.value as Personalization['organize'] })}
          >
            <option value="none">不分类</option>
            <option value="type">按文件类型</option>
            <option value="site">按来源站点</option>
          </select>
        </Row>
      </>
    )
  return null
}
