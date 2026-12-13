import { useWallpaper, storeWallpaper } from './wallpaper'
import { PublicWelcome } from './PublicWelcome'
import type { Layout } from '../../../../shared/personalization'
import { lazy, memo, Suspense, useRef, useState } from 'react'
import { DEFAULT_CATEGORIES, type Category } from './defaultLinks'
import type { Engine } from './defaultEngines'
import { SnowCanvas, type SnowCanvasHandle } from './SnowCanvas'
import { SearchBar } from './SearchBar'
import { NavGrid, type EditTarget } from './NavGrid'
import {
  normalizeCategories,
  normalizeEngines,
  readStoredJSON,
  readStoredValue
} from './stored-data'

const SettingsDrawer = lazy(() =>
  import('./SettingsDrawer').then((m) => ({ default: m.SettingsDrawer }))
)
const EditDialog = lazy(() => import('./EditDialog').then((m) => ({ default: m.EditDialog })))

const STORAGE_KEY = 'zhi-nav-links'
const ENGINES_KEY = 'zhi-nav-engines'
const SELECTED_ENGINE_KEY = 'zhi-nav-selected-engine'

type Overlay = EditTarget | { type: 'settings' }

export const NewTabPage = memo(function NewTabPage({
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
  const settingsButton = useRef<HTMLButtonElement>(null)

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
        (trigger?.isConnected ? trigger : settingsButton.current)?.focus({ preventScroll: true })
    })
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
      <div className="nt-wallpaper" aria-hidden>
        <div
          className="bg-layer"
          style={photo ? { backgroundImage: 'url("' + photo + '")' } : undefined}
        />
        <div className="bg-overlay" />
      </div>
      {publicProfile && <PublicWelcome customize={() => open({ type: 'settings' })} />}
      {!snowPaused && <SnowCanvas ref={snowRef} snowAccumMode={snowMode} isFocusMode={focusMode} />}
      <div className="nt-actions" inert={!!overlay}>
        {editMode && (
          <button className="nt-edit" onClick={() => setEditMode(false)}>
            完成整理
          </button>
        )}
        <button
          ref={settingsButton}
          className="settings-btn"
          title="新标签页设置"
          aria-label="新标签页设置"
          onClick={() => open({ type: 'settings' })}
        >
          <svg aria-hidden viewBox="0 0 24 24">
            <path d="M19.14 12.94c.04-.3.06-.61.06-.94 0-.32-.02-.64-.07-.94l2.03-1.58a.49.49 0 00.12-.61l-1.92-3.32a.488.488 0 00-.59-.22l-2.39.96c-.5-.38-1.03-.7-1.62-.94l-.36-2.54a.484.484 0 00-.48-.41h-3.84c-.24 0-.43.17-.47.41l-.36 2.54c-.59.24-1.13.57-1.62.94l-2.39-.96a.49.49 0 00-.59.22L2.74 8.87c-.12.21-.08.47.12.61l2.03 1.58c-.05.3-.07.62-.07.94s.02.64.07.94l-2.03 1.58a.49.49 0 00-.12.61l1.92 3.32c.12.22.37.29.59.22l2.39-.96c.5.38 1.03.7 1.62.94l.36 2.54c.05.24.24.41.48.41h3.84c.24 0 .44-.17.47-.41l.36-2.54c.59-.24 1.13-.56 1.62-.94l2.39.96c.22.08.47 0 .59-.22l1.92-3.32c.12-.22.07-.47-.12-.61l-2.01-1.58zM12 15.6A3.6 3.6 0 1115.6 12 3.611 3.611 0 0112 15.6z" />
          </svg>
        </button>
      </div>
      <div className="main-container" inert={!!overlay}>
        <SearchBar
          focusMode={focusMode}
          onFocusToggle={() => {
            setEditMode(false)
            setFocusMode(!focusMode)
            snowRef.current?.triggerSnowBurst()
          }}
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
        <footer className="nt-footer">
          <span className="footer-left">Tips：雪太多的时候点击Z清理雪吧</span>
          <span className="footer-center">@Dzejy — 2026 — Zhi导航</span>
          <span className="footer-right">孤舟蓑笠翁，独钓寒江雪。</span>
        </footer>
      </div>
      {overlay && (
        <div
          className="nt-overlay"
          onClick={(e) => {
            if (e.target === e.currentTarget && overlay.type === 'settings') close()
          }}
        >
          <Suspense fallback={null}>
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
          </Suspense>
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
})
