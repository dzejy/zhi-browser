import { useWallpaper, storeWallpaper } from './wallpaper'
import { PublicWelcome } from './PublicWelcome'
import type { Layout } from '../../../../shared/personalization'
import { useRef, useState } from 'react'
import './newtab.css'
import './newtab.elegant.css'
import { DEFAULT_CATEGORIES, type Category } from './defaultLinks'
import type { Engine } from './defaultEngines'
import { SnowCanvas, type SnowCanvasHandle } from './SnowCanvas'
import { SearchBar } from './SearchBar'
import { NavGrid, type EditTarget } from './NavGrid'
import { SettingsDrawer } from './SettingsDrawer'
import { EditDialog } from './EditDialog'
import {
  normalizeCategories,
  normalizeEngines,
  readStoredJSON,
  readStoredValue
} from './stored-data'

const STORAGE_KEY = 'zhi-nav-links'
const ENGINES_KEY = 'zhi-nav-engines'
const SELECTED_ENGINE_KEY = 'zhi-nav-selected-engine'

type Overlay = EditTarget | { type: 'settings' }

export function NewTabPage({
  onNavigate,
  layout,
  publicProfile
}: {
  publicProfile: boolean
  layout: Layout
  onNavigate: (url: string) => void
}): React.JSX.Element {
  const [photoRevision, refreshPhoto] = useState(0)
  const photo = useWallpaper(layout.wallpaper === 'custom', photoRevision)
  const [categories, setCategories] = useState(() =>
    normalizeCategories(readStoredJSON(STORAGE_KEY))
  )
  const [engines, setEngines] = useState(() => normalizeEngines(readStoredJSON(ENGINES_KEY)))
  const [selectedName, setSelectedName] = useState(() => readStoredValue(SELECTED_ENGINE_KEY))
  const currentEngine = engines.find((engine) => engine.name === selectedName) ?? engines[0]
  const [storageError, setStorageError] = useState('')
  const [undo, setUndo] = useState<{ previous: Category[]; message: string } | null>(null)
  const [focusMode, setFocusMode] = useState(false)
  const [editMode, setEditMode] = useState(false)
  const [snowMode, setSnowMode] = useState(() => {
    const mode = readStoredValue('zhi-snow-mode')
    return mode === 'normal' || mode === 'off' ? mode : 'extreme'
  })
  const [snowPaused, setSnowPaused] = useState(() => {
    const saved = readStoredValue('zhi-snow-paused')
    return saved === null
      ? matchMedia('(prefers-reduced-motion: reduce)').matches
      : saved === 'true'
  })
  const [overlay, setOverlay] = useState<Overlay | null>(null)
  const snowRef = useRef<SnowCanvasHandle>(null)
  const returnFocus = useRef<HTMLElement | null>(null)
  const editButton = useRef<HTMLButtonElement>(null)

  const open = (target: Overlay): void => {
    if (!overlay && document.activeElement instanceof HTMLElement)
      returnFocus.current = document.activeElement
    setStorageError('')
    setOverlay(target)
  }
  const close = (): void => {
    setOverlay(null)
    setStorageError('')
    const trigger = returnFocus.current
    requestAnimationFrame(() => {
      // A subsequent user action may already have selected an engine or another control.
      if (document.activeElement === document.body || !document.activeElement?.isConnected)
        (trigger?.isConnected ? trigger : editButton.current)?.focus({ preventScroll: true })
    })
  }
  const toggleEdit = (): void => {
    if (overlay) close()
    setFocusMode(false)
    setEditMode(!editMode)
  }
  const saveStoredValue = (key: string, value: string): boolean => {
    try {
      localStorage.setItem(key, value)
      setStorageError('')
      return true
    } catch {
      setStorageError('本地存储不可用或空间不足。修改尚未保存，请重试。')
      return false
    }
  }
  const saveCategories = (next: Category[], message?: string): void => {
    if (!saveStoredValue(STORAGE_KEY, JSON.stringify(next))) return
    setUndo(message ? { previous: categories, message } : null)
    setCategories(next)
    if (overlay) close()
  }
  const saveEngines = (next: Engine[]): void => {
    if (!saveStoredValue(ENGINES_KEY, JSON.stringify(next))) return
    setEngines(next)
    close()
  }

  return (
    <div
      data-home={layout.home}
      data-background={layout.wallpaper}
      data-no-clock={!layout.showClock || undefined}
      data-no-search={!layout.showSearch || undefined}
      className={'newtab-page' + (focusMode ? ' focus-mode' : '') + (editMode ? ' edit-mode' : '')}
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || event.nativeEvent.isComposing || event.keyCode === 229) return
        if (overlay) close()
        else if (focusMode) setFocusMode(false)
        else if (editMode) setEditMode(false)
      }}
    >
      <div
        className="bg-layer"
        style={photo ? { backgroundImage: 'url("' + photo + '")' } : undefined}
      />
      {publicProfile && <PublicWelcome customize={() => open({ type: 'settings' })} />}
      <div className="bg-overlay" />
      <SnowCanvas
        ref={snowRef}
        snowAccumMode={snowMode}
        isFocusMode={focusMode}
        isPaused={snowPaused}
      />
      <div className="main-container" inert={!!overlay}>
        <div className="nt-actions">
          {!focusMode && (
            <button
              ref={editButton}
              className="nt-edit"
              title={editMode ? '完成整理' : '整理快捷导航'}
              aria-label={editMode ? '完成整理' : '整理快捷导航'}
              aria-pressed={editMode}
              onClick={toggleEdit}
            >
              {editMode ? (
                '完成'
              ) : (
                <svg viewBox="0 0 24 24" aria-hidden>
                  <path d="M15 5l4 4M4 20l1-5L17 3a2 2 0 0 1 3 0l1 1a2 2 0 0 1 0 3L9 19Z" />
                </svg>
              )}
            </button>
          )}
          <button
            className="z-btn"
            title={focusMode ? '退出专注模式' : '专注模式 · 清除积雪'}
            aria-pressed={focusMode}
            onClick={() => {
              setEditMode(false)
              setFocusMode(!focusMode)
              snowRef.current?.triggerSnowBurst()
            }}
          >
            <svg viewBox="0 0 24 24" aria-hidden>
              <path d="M9 4H4v5M15 4h5v5M4 15v5h5M20 15v5h-5" />
            </svg>
          </button>
          <button
            className="settings-btn"
            title="新标签页设置"
            aria-label="新标签页设置"
            onClick={() => open({ type: 'settings' })}
          >
            <svg viewBox="0 0 24 24" aria-hidden>
              <path d="M3 7h4m4 0h10M3 17h10m4 0h4" />
              <circle cx="9" cy="7" r="2.5" />
              <circle cx="15" cy="17" r="2.5" />
            </svg>
          </button>
        </div>
        <SearchBar
          currentEngine={currentEngine}
          engines={engines}
          onSearch={onNavigate}
          onChangeEngine={(engine) => {
            if (saveStoredValue(SELECTED_ENGINE_KEY, engine.name)) setSelectedName(engine.name)
          }}
          onManageEngines={() => open({ type: 'engines' })}
        />
        {!focusMode && (layout.showLinks || editMode) && (
          <NavGrid
            categories={categories}
            isEditMode={editMode}
            onNavigate={onNavigate}
            onEdit={open}
          />
        )}
      </div>
      {overlay && (
        <div
          className="nt-overlay"
          onClick={(e) => {
            if (e.target === e.currentTarget && overlay.type === 'settings') close()
          }}
        >
          {overlay.type === 'settings' ? (
            <SettingsDrawer
              layout={layout}
              hasPhoto={!!photo}
              onPhoto={async (file) => {
                await storeWallpaper(file, () =>
                  window.api.updateSettings({
                    personal: { layout: { wallpaper: file ? 'custom' : 'default' } }
                  })
                )
                refreshPhoto((n) => n + 1)
              }}
              change={(patch) =>
                void window.api
                  .updateSettings({ personal: { layout: patch } })
                  .catch(() => setStorageError('布局尚未保存，请重试。'))
              }
              onClose={close}
              onEdit={() => {
                close()
                setEditMode(true)
                setFocusMode(false)
              }}
              onEngines={() => open({ type: 'engines' })}
              snowMode={snowMode}
              onSnowModeChange={(value) => {
                if (saveStoredValue('zhi-snow-mode', value)) setSnowMode(value)
              }}
              snowPaused={snowPaused}
              onSnowPausedChange={(value) => {
                if (saveStoredValue('zhi-snow-paused', String(value))) setSnowPaused(value)
              }}
              onResetAll={() => {
                if (!confirm('恢复默认分类和链接？当前的自定义导航将被替换。')) return
                saveCategories(structuredClone(DEFAULT_CATEGORIES), '已恢复默认导航')
              }}
            />
          ) : (
            <EditDialog
              target={overlay}
              categories={categories}
              engines={engines}
              onClose={close}
              onSaveCategories={saveCategories}
              onSaveEngines={saveEngines}
            />
          )}
        </div>
      )}
      {storageError ? (
        <div className="newtab-storage-error" role="alert">
          {storageError}
          <button aria-label="关闭保存错误提示" onClick={() => setStorageError('')}>
            ×
          </button>
        </div>
      ) : (
        undo &&
        !overlay && (
          <div className="nt-undo" role="status">
            <span>{undo.message}</span>
            <button onClick={() => saveCategories(undo.previous)}>撤销</button>
            <button aria-label="关闭提示" onClick={() => setUndo(null)}>
              ×
            </button>
          </div>
        )
      )}
    </div>
  )
}
