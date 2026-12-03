import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ExtensionCard, type ExtensionInfo } from './ExtensionCard'
import { ExtensionDetail } from './ExtensionDetail'
import './extensions.css'
import './extensions.elegant.css'
import './extensions.polish.css'

type ExtensionFilter = 'all' | 'enabled' | 'disabled'
interface ExtensionUpdateCandidate {
  id: string
  currentVersion: string
  availableVersion: string
}

export function ExtensionsPage(): React.JSX.Element {
  const [extensions, setExtensions] = useState<ExtensionInfo[]>([])
  const [loading, setLoading] = useState(true)
  const [filter, setFilter] = useState<ExtensionFilter>('all')
  const [query, setQuery] = useState('')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [webStoreInput, setWebStoreInput] = useState('')
  const [installing, setInstalling] = useState(false)
  const [checkingUpdates, setCheckingUpdates] = useState(false)
  const [updates, setUpdates] = useState<ExtensionUpdateCandidate[]>([])
  const [error, setError] = useState('')
  const webStoreInputRef = useRef<HTMLInputElement | null>(null)
  const installPending = useRef(false)

  const loadExtensions = useCallback(async () => {
    setLoading(true)
    try {
      const list = await window.api.extensionsGetAll()
      setExtensions(list || [])
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    loadExtensions().catch(() => undefined)
  }, [loadExtensions])

  const filtered = useMemo(() => {
    const keyword = query.trim().toLocaleLowerCase()
    return extensions.filter((extension) => {
      if (filter === 'enabled' && !extension.enabled) return false
      if (filter === 'disabled' && extension.enabled) return false
      return !keyword || `${extension.name} ${extension.description} ${extension.id}`.toLocaleLowerCase().includes(keyword)
    })
  }, [extensions, filter, query])

  const selected = extensions.find((extension) => extension.id === selectedId) || null

  async function installLocal(): Promise<void> {
    if (installPending.current) return
    installPending.current = true
    setInstalling(true)
    setError('')
    try {
      const result = await window.api.extensionsInstallLocal()
      if (result) await loadExtensions()
    } catch (err) {
      setError(`安装失败：${err instanceof Error ? err.message : String(err)}`)
    } finally {
      installPending.current = false
      setInstalling(false)
    }
  }

  async function installCrxFile(): Promise<void> {
    if (installPending.current) return
    installPending.current = true
    setInstalling(true)
    setError('')
    try {
      const result = await window.api.extensionsInstallCrxFile()
      if (result) await loadExtensions()
    } catch (err) {
      setError(`安装失败：${err instanceof Error ? err.message : String(err)}`)
    } finally {
      installPending.current = false
      setInstalling(false)
    }
  }

  async function installWebStore(): Promise<void> {
    if (!webStoreInput.trim() || installPending.current) return
    installPending.current = true
    setInstalling(true)
    setError('')
    try {
      await window.api.extensionsInstallWebStore(webStoreInput.trim())
      setWebStoreInput('')
      await loadExtensions()
    } catch (err) {
      setError(`安装失败：${err instanceof Error ? err.message : String(err)}`)
    } finally {
      installPending.current = false
      setInstalling(false)
    }
  }

  async function toggleExtension(id: string, enabled: boolean): Promise<void> {
    setError('')
    try {
      if (enabled) await window.api.extensionsDisable(id)
      else await window.api.extensionsEnable(id)
      await loadExtensions()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  async function uninstallExtension(id: string): Promise<void> {
    setError('')
    try {
      await window.api.extensionsUninstall(id)
      if (selectedId === id) setSelectedId(null)
      await loadExtensions()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  async function reloadExtension(id: string): Promise<void> {
    setError('')
    try {
      await window.api.extensionsReload(id)
      await loadExtensions()
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  async function checkUpdates(): Promise<void> {
    setCheckingUpdates(true)
    setError('')
    try {
      const result = await window.api.extensionsCheckUpdates()
      setUpdates(result || [])
    } catch (err) {
      setError(`检查失败：${err instanceof Error ? err.message : String(err)}`)
    } finally {
      setCheckingUpdates(false)
    }
  }

  async function applyUpdate(id: string): Promise<void> {
    setError('')
    try {
      await window.api.extensionsApplyUpdate(id)
      setUpdates((current) => current.filter((item) => item.id !== id))
      await loadExtensions()
    } catch (err) {
      setError(`更新失败：${err instanceof Error ? err.message : String(err)}`)
    }
  }

  return (
    <div className="ext-page">
      <header className="ext-header">
        <div>
          <span className="ext-eyebrow">浏览器工具</span>
          <h1>扩展程序</h1>
          <p>已安装 {extensions.length} 个 · 已启用 {extensions.filter((item) => item.enabled).length} 个，让常用工具随手可用。</p>
        </div>
        <div className="ext-header-actions">
          <button className="ext-secondary-btn" disabled={checkingUpdates} onClick={() => checkUpdates().catch(() => undefined)}>{checkingUpdates ? '检查中...' : '检查更新'}</button>
          <button className="ext-secondary-btn" disabled={installing} onClick={() => installCrxFile().catch(() => undefined)}>安装 CRX 文件</button>
          <button className="ext-primary-btn" disabled={installing} onClick={() => installLocal().catch(() => undefined)}>加载已解压的扩展</button>
        </div>
      </header>

      <section className="ext-install-bar">
        <div
          className="ext-search"
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) {
              webStoreInputRef.current?.focus()
            }
          }}
          onClick={() => {
            webStoreInputRef.current?.focus()
          }}
        >
          <span>⌕</span>
          <input
            ref={webStoreInputRef}
            aria-label="扩展商店链接或 ID"
            disabled={installing}
            value={webStoreInput}
            onChange={(event) => setWebStoreInput(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && !event.nativeEvent.isComposing && event.keyCode !== 229) installWebStore().catch(() => undefined)
            }}
            placeholder="粘贴 Chrome Web Store 链接或 32 位扩展 ID"
          />
        </div>
        <div className="ext-install-actions">
          <button className="ext-secondary-btn" disabled={installing || !webStoreInput.trim()} onClick={() => installWebStore().catch(() => undefined)}>
            {installing ? '安装中...' : '从商店安装'}
          </button>
          <button
            className="ext-secondary-btn ext-icon-small-btn"
            title="打开 Chrome 网上应用店"
            aria-label="打开 Chrome 网上应用店"
            onClick={() => window.api.openUrl('https://chromewebstore.google.com/', true)}
          >
            ↗
          </button>
        </div>
      </section>

      {error && (
        <div className="ext-error" role="alert">
          <span>{error}</span>
          <button aria-label="关闭错误提示" onClick={() => setError('')}>×</button>
        </div>
      )}

      {updates.length > 0 && (
        <section className="ext-updates">
          {updates.map((update) => (
            <div key={update.id}>
              <span>{update.id}：{update.currentVersion} → {update.availableVersion}</span>
              <button onClick={() => applyUpdate(update.id).catch(() => undefined)}>更新</button>
            </div>
          ))}
        </section>
      )}

      <nav className="ext-filters" aria-label="筛选扩展">
        {([
          ['all', '全部'],
          ['enabled', '已启用'],
          ['disabled', '已禁用']
        ] as Array<[ExtensionFilter, string]>).map(([value, label]) => (
          <button key={value} aria-pressed={filter === value} className={filter === value ? 'active' : ''} onClick={() => setFilter(value)}>{label}</button>
        ))}
        <input className="ext-list-search" aria-label="搜索已安装扩展" placeholder="搜索已安装扩展" value={query} onChange={(event) => setQuery(event.target.value)} />
      </nav>

      <div className="ext-body">
        <main className="ext-list">
          {loading ? (
            <div className="ext-empty"><div>⧉</div><p>加载中...</p></div>
          ) : filtered.length === 0 ? (
            <div className="ext-empty">
              <div>⧉</div>
              <p>{extensions.length === 0 ? '为浏览器添加更多能力' : '没有符合条件的扩展'}</p>
              <span>{extensions.length === 0 ? '从 Chrome 网上应用店安装，或加载本地扩展。' : '试试其他关键词，或切换筛选条件。'}</span>
              {extensions.length > 0 && <button className="ext-secondary-btn" onClick={() => { setQuery(''); setFilter('all') }}>显示全部扩展</button>}
            </div>
          ) : (
            filtered.map((extension) => (
              <ExtensionCard
                key={extension.id}
                extension={extension}
                selected={selectedId === extension.id}
                onSelect={(id) => setSelectedId(id === selectedId ? null : id)}
                onToggle={(id, enabled) => toggleExtension(id, enabled).catch(() => undefined)}
              />
            ))
          )}
        </main>

        {selected && (
          <ExtensionDetail
            key={selected.id}
            extension={selected}
            onClose={() => setSelectedId(null)}
            onReload={(id) => reloadExtension(id).catch(() => undefined)}
            onUninstall={(id) => uninstallExtension(id).catch(() => undefined)}
          />
        )}
      </div>
    </div>
  )
}
