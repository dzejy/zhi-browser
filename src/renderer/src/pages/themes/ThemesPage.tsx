import { useCallback, useEffect, useMemo, useState } from 'react'
import './themes.css'

type ThemeTab = 'mine' | 'store' | 'create'
type ThemeSource = 'builtin' | 'cws' | 'local' | 'user'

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

function getSourceLabel(source: ThemeSource): string {
  if (source === 'cws') return 'Chrome Web Store'
  if (source === 'user') return '自创'
  if (source === 'local') return '本地'
  return '内置'
}

export function ThemesPage(): React.JSX.Element {
  const [themes, setThemes] = useState<ThemeSummary[]>([])
  const [tab, setTab] = useState<ThemeTab>('mine')
  const [installInput, setInstallInput] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  const activeTheme = useMemo(() => themes.find((theme) => theme.active) || themes[0], [themes])

  const loadThemes = useCallback(async () => {
    const list = await window.api.themesList()
    setThemes(list || [])
  }, [])

  useEffect(() => {
    loadThemes().catch((err) => setError(err instanceof Error ? err.message : String(err)))
    const unsubscribe = window.api.onThemeChanged(() => {
      loadThemes().catch(() => undefined)
    })
    return () => unsubscribe()
  }, [loadThemes])

  async function activateTheme(themeId: string): Promise<void> {
    setError('')
    const snapshot = await window.api.themesActivate(themeId)
    document.documentElement.setAttribute('data-active-zhi-theme', snapshot.id)
    await loadThemes()
  }

  async function installFromStore(): Promise<void> {
    if (!installInput.trim()) return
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
      setBusy(false)
    }
  }

  async function removeTheme(themeId: string): Promise<void> {
    setError('')
    await window.api.themesRemove(themeId)
    await loadThemes()
  }

  return (
    <div className="themes-page">
      <header className="themes-header">
        <div>
          <span className="themes-eyebrow">个性化</span>
          <h1>主题中心</h1>
          <p>
            已安装 {themes.length} 个 · 当前：{activeTheme?.name || 'Lumen 原生'}
          </p>
        </div>
        <div className="themes-current-chip" aria-label="当前主题缩略图">
          <span style={{ background: activeTheme?.preview.frame }} />
          <span style={{ background: activeTheme?.preview.toolbar }} />
        </div>
      </header>

      <nav className="themes-tabs">
        {([
          ['mine', '我的主题'],
          ['store', '商店'],
          ['create', '创建']
        ] as Array<[ThemeTab, string]>).map(([value, label]) => (
          <button key={value} className={tab === value ? 'active' : ''} onClick={() => setTab(value)}>
            {label}
          </button>
        ))}
      </nav>

      {error && (
        <div className="themes-error">
          <span>{error}</span>
          <button onClick={() => setError('')}>×</button>
        </div>
      )}

      <main className="themes-body">
        {tab === 'mine' && (
          <section className="themes-grid" aria-label="已安装主题">
            {themes.map((theme) => (
              <article className={`theme-tile ${theme.active ? 'active' : ''}`} key={theme.id}>
                <button className="theme-preview" onClick={() => activateTheme(theme.id).catch(console.error)}>
                  <span className="theme-preview-frame" style={{ background: theme.preview.frame }} />
                  <span className="theme-preview-toolbar" style={{ background: theme.preview.toolbar }} />
                  <span className="theme-preview-accent" style={{ background: theme.preview.accent }} />
                </button>
                <div className="theme-tile-meta">
                  <strong>{theme.name}</strong>
                  <span>{getSourceLabel(theme.source)} · v{theme.version}</span>
                </div>
                <div className="theme-tile-actions">
                  <button disabled={theme.active} onClick={() => activateTheme(theme.id).catch(console.error)}>
                    应用
                  </button>
                  {theme.source !== 'builtin' && (
                    <button onClick={() => removeTheme(theme.id).catch(console.error)}>删除</button>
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
                onChange={(event) => setInstallInput(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') installFromStore().catch(console.error)
                }}
                placeholder="粘贴 Chrome Web Store 主题链接或 32 位 ID"
              />
              <button disabled={busy || !installInput.trim()} onClick={() => installFromStore().catch(console.error)}>
                {busy ? '安装中...' : '安装并应用'}
              </button>
              <button onClick={() => window.api.openUrl('https://chromewebstore.google.com/category/themes', true)}>
                打开主题商店
              </button>
            </div>
            <div className="themes-store-panel">
              <strong>Chrome Web Store 主题</strong>
              <p>在商店中复制主题链接，粘贴后会走 Zhi 的 CRX 主题安装管线并立即应用。</p>
            </div>
          </section>
        )}

        {tab === 'create' && (
          <section className="themes-create-placeholder">
            <strong>创建主题</strong>
            <p>自创主题编辑器会在 B5 接入，当前先保留入口和预览结构。</p>
          </section>
        )}
      </main>
    </div>
  )
}
