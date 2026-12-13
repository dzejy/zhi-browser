import { useRef, useState, type ReactElement } from 'react'

import type { Layout } from '../../../../shared/personalization'
interface SettingsDrawerProps {
  hasPhoto: boolean
  onPhoto: (file: File | null) => Promise<void>
  layout: Layout
  change: (patch: Partial<Layout>) => void
  onClose: () => void
  onEdit: () => void
  onEngines: () => void
  snowMode: string
  onSnowModeChange: (val: string) => void
  snowPaused: boolean
  onSnowPausedChange: (val: boolean) => void
  onResetAll: () => void
}

export function SettingsDrawer({
  layout,
  change,
  onClose,
  hasPhoto,
  onPhoto,
  onEdit,
  onEngines,
  snowMode,
  onSnowModeChange,
  snowPaused,
  onSnowPausedChange,
  onResetAll
}: SettingsDrawerProps): ReactElement {
  const picker = useRef<HTMLInputElement>(null)
  const chooser = useRef<HTMLButtonElement>(null)
  const closeButton = useRef<HTMLButtonElement>(null)
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState('')
  const choose = async (file: File | null): Promise<void> => {
    if (busy) return
    // The initiating button will be disabled or removed. Keep Escape in the drawer.
    closeButton.current?.focus({ preventScroll: true })
    setBusy(true)
    setProblem('')
    try {
      await onPhoto(file)
    } catch {
      setProblem('未能保存，请使用 20 MB 以内的 JPG、PNG、WebP 或 AVIF 图片。')
    } finally {
      setBusy(false)
      requestAnimationFrame(() => {
        if (document.activeElement === closeButton.current)
          chooser.current?.focus({ preventScroll: true })
      })
    }
  }
  return (
    <aside className="settings-drawer" role="dialog" aria-label="新标签页设置">
      <div className="drawer-header">
        <h3>新标签页设置</h3>
        <button
          ref={closeButton}
          className="drawer-close"
          autoFocus
          aria-label="关闭设置"
          onClick={onClose}
        >
          ×
        </button>
      </div>
      <div className="drawer-section">
        <button onClick={onEdit}>
          整理快捷导航 <span aria-hidden>›</span>
        </button>
        <button onClick={onEngines}>
          管理搜索引擎 <span aria-hidden>›</span>
        </button>
      </div>
      <div className="drawer-section">
        <label>
          首页构图
          <select
            value={layout.home}
            onChange={(e) => change({ home: e.target.value as Layout['home'] })}
          >
            <option value="snowline">雪线 · 靠左</option>
            <option value="classic">经典 · 居中</option>
          </select>
        </label>
        {(
          [
            ['showClock', '时间与日期'],
            ['showSearch', '搜索框'],
            ['showLinks', '快捷导航']
          ] as const
        ).map(([key, name]) => (
          <label key={key}>
            {name}
            <input
              type="checkbox"
              role="switch"
              checked={layout[key]}
              onChange={(e) => change({ [key]: e.target.checked })}
            />
          </label>
        ))}
        <label>
          暂停雪花
          <input
            type="checkbox"
            role="switch"
            checked={snowPaused}
            onChange={(e) => onSnowPausedChange(e.target.checked)}
          />
        </label>
        <label>
          积雪模式
          <select value={snowMode} onChange={(e) => onSnowModeChange(e.target.value)}>
            <option value="extreme">持续堆积</option>
            <option value="normal">自动融化</option>
            <option value="off">关闭积雪</option>
          </select>
        </label>
      </div>
      <input
        ref={picker}
        type="file"
        hidden
        accept="image/jpeg,image/png,image/webp,image/avif"
        aria-label="选择本地背景"
        onChange={(e) => {
          const file = e.target.files?.[0]
          e.currentTarget.value = ''
          if (file) void choose(file)
        }}
      />
      <div className="drawer-section">
        <label>
          首页背景
          <select
            value={layout.wallpaper}
            disabled={busy}
            onChange={(e) => change({ wallpaper: e.target.value as Layout['wallpaper'] })}
          >
            <option value="default">雪山 / 主题</option>
            <option value="solid">纯色</option>
            <option value="custom">本地图片</option>
          </select>
        </label>
        <button ref={chooser} disabled={busy} onClick={() => picker.current?.click()}>
          {busy ? '正在处理图片…' : hasPhoto ? '更换本地图片' : '选择本地图片'}
          <span aria-hidden>›</span>
        </button>
        {layout.wallpaper === 'custom' &&
          (hasPhoto ? (
            <button disabled={busy} onClick={() => void choose(null)}>
              移除本地图片
            </button>
          ) : (
            <small>尚未选择图片，当前显示默认背景。</small>
          ))}
        {problem && <small role="alert">{problem}</small>}
      </div>
      <button className="nt-danger" onClick={onResetAll}>
        恢复默认分类和链接
      </button>
    </aside>
  )
}
