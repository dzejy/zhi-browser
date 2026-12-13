import { reportUIError } from '../../reportError'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { getUiLanguage, t, type DisplayLanguage, type UiLanguage } from '../../../../shared/i18n'
import './themes.css'

type ThemeTab = 'mine' | 'store' | 'create'
type ThemeSource = 'builtin' | 'cws' | 'local' | 'user'
type ThemeCopyKey = keyof ReturnType<typeof t>['themes']
type CustomColorSlot =
  | 'frame'
  | 'toolbar'
  | 'tab_text'
  | 'tab_background_text'
  | 'bookmark_text'
  | 'ntp_background'
  | 'ntp_text'
  | 'ntp_link'
  | 'button_background'

type CustomThemeColors = Record<CustomColorSlot, string>

interface ThemeSummary {
  id: string
  name: string
  version: string
  source: ThemeSource
  installedAt: number
  preview: {
    frame: string
    toolbar: string
    accent: string
    image?: string
  }
  active: boolean
}

const CUSTOM_IMAGE_MAX_BYTES = 5 * 1024 * 1024

const DEFAULT_CUSTOM_THEME_COLORS: CustomThemeColors = {
  frame: '#20242c',
  toolbar: '#27313f',
  tab_text: '#f3f6ff',
  tab_background_text: '#aab1c0',
  bookmark_text: '#edf2ff',
  ntp_background: '#151922',
  ntp_text: '#f6f7fb',
  ntp_link: '#79b8ff',
  button_background: '#ffffff'
}

const CUSTOM_COLOR_SLOTS: Array<{ id: CustomColorSlot; label: ThemeCopyKey }> = [
  { id: 'frame', label: 'frame' },
  { id: 'toolbar', label: 'toolbar' },
  { id: 'tab_text', label: 'tabText' },
  { id: 'tab_background_text', label: 'inactiveTabText' },
  { id: 'bookmark_text', label: 'bookmarkText' },
  { id: 'ntp_background', label: 'ntpBackground' },
  { id: 'ntp_text', label: 'ntpText' },
  { id: 'ntp_link', label: 'ntpLink' },
  { id: 'button_background', label: 'buttonBackground' }
]

function getSourceLabel(source: ThemeSource): string {
  if (source === 'cws') return 'Chrome Web Store'
  if (source === 'user') return '自创'
  if (source === 'local') return '本地'
  return '内置'
}

export function ThemesPage({ embedded = false }: { embedded?: boolean } = {}): React.JSX.Element {
  const [themes, setThemes] = useState<ThemeSummary[]>([])
  const [tab, setTab] = useState<ThemeTab>('mine')
  const [installInput, setInstallInput] = useState('')
  const [language, setLanguage] = useState<UiLanguage>(() =>
    getUiLanguage('system', navigator.language)
  )
  const [busy, setBusy] = useState(false)
  const mutationPending = useRef(false)
  const [error, setError] = useState('')
  const [customName, setCustomName] = useState('')
  const [customColors, setCustomColors] = useState<CustomThemeColors>(DEFAULT_CUSTOM_THEME_COLORS)
  const [customBackground, setCustomBackground] = useState<string | undefined>()

  const activeTheme = useMemo(() => themes.find((theme) => theme.active) || themes[0], [themes])

  const loadThemes = useCallback(async () => {
    const list = await window.api.themesList()
    setThemes(list || [])
  }, [])

  useEffect(() => {
    loadThemes().catch((err) => setError(err instanceof Error ? err.message : String(err)))
    window.api
      .getSettings()
      .then((settings) => {
        setLanguage(getUiLanguage(settings.displayLanguage as DisplayLanguage, navigator.language))
      })
      .catch(() => undefined)
    const unsubscribe = window.api.onThemeChanged(() => {
      loadThemes().catch(() => undefined)
    })
    const unsubscribeSettings = window.api.onSettings((settings) => {
      setLanguage(getUiLanguage(settings.displayLanguage as DisplayLanguage, navigator.language))
      loadThemes().catch(() => undefined)
    })
    return () => {
      unsubscribe()
      unsubscribeSettings()
    }
  }, [loadThemes])

  const copy = t(language).themes

  async function activateTheme(themeId: string): Promise<void> {
    if (mutationPending.current) return
    mutationPending.current = true
    setBusy(true)
    setError('')
    try {
      const snapshot = await window.api.themesActivate(themeId)
      document.documentElement.setAttribute('data-active-zhi-theme', snapshot.id)
      await loadThemes()
    } catch (err) {
      setError(`应用失败：${err instanceof Error ? err.message : String(err)}`)
    } finally {
      mutationPending.current = false
      setBusy(false)
    }
  }

  async function installFromStore(): Promise<void> {
    if (!installInput.trim() || mutationPending.current) return
    mutationPending.current = true
    setBusy(true)
    setError('')
    try {
      await window.api.themesInstallFromCws(installInput.trim())
      setInstallInput('')
      await loadThemes()
      setTab('mine')
    } catch (err) {
      setError(`安装失败：${err instanceof Error ? err.message : String(err)}`)
    } finally {
      mutationPending.current = false
      setBusy(false)
    }
  }

  async function removeTheme(themeId: string): Promise<void> {
    if (mutationPending.current) return
    mutationPending.current = true
    setBusy(true)
    setError('')
    try {
      await window.api.themesRemove(themeId)
      await loadThemes()
    } catch (err) {
      setError(`移除失败：${err instanceof Error ? err.message : String(err)}`)
    } finally {
      mutationPending.current = false
      setBusy(false)
    }
  }

  async function loadCustomBackground(files: FileList | null): Promise<void> {
    const file = files?.[0]
    if (!file) return
    if (
      !['image/png', 'image/jpeg', 'image/webp'].includes(file.type) ||
      file.size > CUSTOM_IMAGE_MAX_BYTES
    ) {
      setError('背景图仅支持 PNG/JPEG/WebP，且不能超过 5MB')
      return
    }
    try {
      setCustomBackground(await readFileAsDataUrl(file))
      setError('')
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  async function createCustomTheme(): Promise<void> {
    if (mutationPending.current) return
    mutationPending.current = true
    setBusy(true)
    setError('')
    try {
      await window.api.themesCreateCustom({
        name: customName.trim() || copy.customNamePlaceholder,
        colors: customColors,
        backgroundDataUrl: customBackground
      })
      setCustomName('')
      setCustomBackground(undefined)
      await loadThemes()
      setTab('mine')
    } catch (err) {
      setError(`创建失败：${err instanceof Error ? err.message : String(err)}`)
    } finally {
      mutationPending.current = false
      setBusy(false)
    }
  }

  return (
    <div className={`themes-page ${embedded ? 'themes-page-embedded' : ''}`}>
      <header className="themes-header">
        <div>
          <span className="themes-eyebrow">{copy.personalization}</span>
          <h1>{copy.title}</h1>
          <p>
            {copy.installedPrefix} {themes.length} · {copy.current}：
            {activeTheme?.name || 'Lumen 原生'}
          </p>
        </div>
        <div className="themes-current-chip" aria-label="当前主题缩略图">
          <span style={{ background: activeTheme?.preview.frame }} />
          <span style={{ background: activeTheme?.preview.toolbar }} />
        </div>
      </header>

      <nav className="themes-tabs">
        {(
          [
            ['mine', copy.myThemes],
            ['store', copy.store],
            ['create', copy.create]
          ] as Array<[ThemeTab, string]>
        ).map(([value, label]) => (
          <button
            key={value}
            aria-pressed={tab === value}
            className={tab === value ? 'active' : ''}
            onClick={() => setTab(value)}
          >
            {label}
          </button>
        ))}
      </nav>

      {error && (
        <div className="themes-error" role="alert">
          <span>{error}</span>
          <button aria-label="关闭错误提示" onClick={() => setError('')}>
            ×
          </button>
        </div>
      )}

      <main className="themes-body">
        {tab === 'mine' && (
          <section className="themes-grid" aria-label="已安装主题">
            {themes.map((theme) => (
              <article className={`theme-tile ${theme.active ? 'active' : ''}`} key={theme.id}>
                <button
                  className="theme-preview"
                  disabled={busy || theme.active}
                  aria-label={`${copy.apply} ${theme.name}`}
                  onClick={() => activateTheme(theme.id)}
                >
                  <span
                    className="theme-preview-frame"
                    style={{ background: theme.preview.frame }}
                  />
                  <span
                    className="theme-preview-toolbar"
                    style={{ background: theme.preview.toolbar }}
                  />
                  <span
                    className="theme-preview-accent"
                    style={{ background: theme.preview.accent }}
                  />
                  <span
                    className="theme-preview-tab"
                    style={{ background: theme.preview.toolbar }}
                  />
                  <span className="theme-preview-address" />
                  <span className="theme-preview-dots">
                    <i />
                    <i />
                    <i />
                  </span>
                  {theme.active && <span className="theme-active-badge">{copy.current}</span>}
                </button>
                <div className="theme-tile-meta">
                  <strong>{theme.name}</strong>
                  <span>
                    {getSourceLabel(theme.source)} · v{theme.version}
                  </span>
                </div>
                <div className="theme-tile-actions">
                  <button disabled={busy || theme.active} onClick={() => activateTheme(theme.id)}>
                    {theme.active ? copy.current : copy.apply}
                  </button>
                  {theme.source !== 'builtin' && (
                    <button disabled={busy} onClick={() => removeTheme(theme.id)}>
                      {copy.remove}
                    </button>
                  )}
                </div>
              </article>
            ))}
          </section>
        )}

        {tab === 'store' && (
          <section className="themes-store">
            <div className="themes-store-toolbar">
              <input
                value={installInput}
                aria-label={copy.installInput}
                disabled={busy}
                onChange={(event) => setInstallInput(event.target.value)}
                onKeyDown={(event) => {
                  if (
                    event.key === 'Enter' &&
                    !event.nativeEvent.isComposing &&
                    event.keyCode !== 229
                  )
                    installFromStore().catch(reportUIError)
                }}
                placeholder={copy.installInput}
              />
              <button
                disabled={busy || !installInput.trim()}
                onClick={() => installFromStore().catch(reportUIError)}
              >
                {busy ? copy.installing : copy.install}
              </button>
              <button
                onClick={() =>
                  window.api.openUrl('https://chromewebstore.google.com/category/themes', true)
                }
              >
                {copy.openStore}
              </button>
            </div>
            <div className="themes-store-panel">
              <strong>{copy.storeTitle}</strong>
              <p>{copy.storeHint}</p>
            </div>
          </section>
        )}

        {tab === 'create' && (
          <section className="themes-create">
            <div className="themes-create-editor">
              <label className="themes-field">
                <span>{copy.customName}</span>
                <input
                  value={customName}
                  maxLength={80}
                  onChange={(event) => setCustomName(event.target.value)}
                  placeholder={copy.customNamePlaceholder}
                />
              </label>

              <div className="themes-color-grid">
                {CUSTOM_COLOR_SLOTS.map((slot) => (
                  <label className="themes-color-field" key={slot.id}>
                    <span>{copy[slot.label]}</span>
                    <input
                      type="color"
                      value={customColors[slot.id]}
                      onChange={(event) =>
                        setCustomColors((current) => ({
                          ...current,
                          [slot.id]: event.target.value
                        }))
                      }
                    />
                  </label>
                ))}
              </div>

              <div className="themes-background-row">
                <label className="themes-file-field">
                  <span>{copy.backgroundImage}</span>
                  <input
                    type="file"
                    accept="image/png,image/jpeg,image/webp"
                    onChange={(event) =>
                      loadCustomBackground(event.currentTarget.files).catch(reportUIError)
                    }
                  />
                </label>
                {customBackground && (
                  <button onClick={() => setCustomBackground(undefined)}>{copy.clearImage}</button>
                )}
              </div>

              <button
                className="themes-create-submit"
                disabled={busy}
                onClick={() => createCustomTheme().catch(reportUIError)}
              >
                {busy ? copy.installing : copy.createAndApply}
              </button>
            </div>

            <aside className="themes-create-preview">
              <div
                className="themes-create-ntp"
                style={{
                  backgroundColor: customColors.ntp_background,
                  backgroundImage: customBackground ? `url("${customBackground}")` : undefined
                }}
              >
                <span style={{ color: customColors.ntp_text }}>
                  {customName || copy.customNamePlaceholder}
                </span>
                <i style={{ background: customColors.ntp_link }} />
              </div>
              <div className="themes-create-chrome">
                <span style={{ background: customColors.frame }} />
                <span style={{ background: customColors.toolbar }} />
                <strong style={{ color: customColors.tab_text }}>{copy.createTitle}</strong>
                <em style={{ color: customColors.tab_background_text }}>{copy.createHint}</em>
              </div>
            </aside>
          </section>
        )}
      </main>
    </div>
  )
}

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      if (typeof reader.result === 'string') resolve(reader.result)
      else reject(new Error('图片读取失败'))
    }
    reader.onerror = () => reject(reader.error || new Error('图片读取失败'))
    reader.readAsDataURL(file)
  })
}
