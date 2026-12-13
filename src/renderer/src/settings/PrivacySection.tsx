import { useState, useRef, useEffect, useCallback } from 'react'
import type { AdBlockState, AdBlockBlockRecord, AdBlockCurrentSite } from '../../../shared/types'
import type { SettingsActions } from './section-types'
import { reportUIError } from '../reportError'
interface PasswordListItem {
  id: string
  url: string
  username: string
  title: string
  createdAt: number
  updatedAt: number
}

interface PasswordFormState {
  id: string
  title: string
  url: string
  username: string
  password: string
}

export default function PrivacySection({
  settings,
  setSettings,
  showToast,
  requestConfirm,
  handleUpdateSettings,
  pageKey
}: SettingsActions & { pageKey: string }): React.ReactElement {
  const [adBlockState, setAdBlockState] = useState<AdBlockState | null>(null)
  const [adBlockHistory, setAdBlockHistory] = useState<AdBlockBlockRecord[]>([])
  const [currentAdBlockSite, setCurrentAdBlockSite] = useState<AdBlockCurrentSite | null>(null)
  const [passwordItems, setPasswordItems] = useState<PasswordListItem[]>([])
  const [passwordQuery, setPasswordQuery] = useState('')
  const [passwordForm, setPasswordForm] = useState<PasswordFormState>({
    id: '',
    title: '',
    url: '',
    username: '',
    password: ''
  })
  const [visiblePassword, setVisiblePassword] = useState<{ id: string; value: string } | null>(null)
  const passwordRevealTimer = useRef<ReturnType<typeof setTimeout> | null>(null)
  const passwordRequest = useRef(0)
  const hideRevealedPassword = useCallback((): void => {
    passwordRequest.current++
    if (passwordRevealTimer.current) clearTimeout(passwordRevealTimer.current)
    passwordRevealTimer.current = null
    setVisiblePassword(null)
  }, [])

  // Password metadata and block logs are only needed while this section is mounted.
  useEffect(() => {
    const unsubscribe = window.api.onPanelType(hideRevealedPassword)
    window.addEventListener('blur', hideRevealedPassword)
    document.addEventListener('visibilitychange', hideRevealedPassword)
    return () => {
      unsubscribe()
      window.removeEventListener('blur', hideRevealedPassword)
      document.removeEventListener('visibilitychange', hideRevealedPassword)
      hideRevealedPassword()
    }
  }, [hideRevealedPassword])
  useEffect(() => {
    window.api.passwordsGetAll().then(setPasswordItems).catch(reportUIError)
    window.api.getAdBlockState().then(setAdBlockState).catch(reportUIError)
    window.api.getAdBlockBlockHistory().then(setAdBlockHistory).catch(reportUIError)
    const unsubAdBlock = window.api.onAdBlockStateChanged((state) => {
      setAdBlockState(state)
      window.api.getAdBlockBlockHistory().then(setAdBlockHistory).catch(reportUIError)
      window.api.getCurrentSiteForAdBlock().then(setCurrentAdBlockSite).catch(reportUIError)
    })

    return unsubAdBlock
  }, [])
  useEffect(() => {
    let current = true
    window.api
      .getCurrentSiteForAdBlock()
      .then((site) => {
        if (current) setCurrentAdBlockSite(site)
      })
      .catch(reportUIError)
    return () => {
      current = false
    }
  }, [pageKey])

  const filteredPasswords = passwordQuery
    ? passwordItems.filter(
        (item) =>
          item.title.toLowerCase().includes(passwordQuery.toLowerCase()) ||
          item.url.toLowerCase().includes(passwordQuery.toLowerCase()) ||
          item.username.toLowerCase().includes(passwordQuery.toLowerCase())
      )
    : passwordItems
  async function loadPasswordItems(): Promise<void> {
    // Filter locally so clearing a query after refresh also restores other rows.
    setPasswordItems(await window.api.passwordsGetAll())
  }

  function resetPasswordForm(): void {
    setPasswordForm({ id: '', title: '', url: '', username: '', password: '' })
  }

  async function handleSavePassword(): Promise<void> {
    const url = passwordForm.url.trim()
    const username = passwordForm.username.trim()
    const password = passwordForm.password
    const title = passwordForm.title.trim() || url
    if (!url || !username || (!passwordForm.id && !password)) {
      showToast('网站、用户名和密码都要填', 'error')
      return
    }

    const result = passwordForm.id
      ? await window.api.passwordsUpdate(passwordForm.id, {
          url,
          username,
          title,
          ...(password ? { password } : {})
        })
      : await window.api.passwordsAdd({ url, username, password, title })

    if (result.success) {
      resetPasswordForm()
      await loadPasswordItems()
      showToast(passwordForm.id ? '密码已更新' : '密码已保存')
    } else {
      showToast('保存密码失败', 'error')
    }
  }

  async function handleRevealPassword(id: string): Promise<void> {
    hideRevealedPassword()
    if (visiblePassword?.id === id) return
    const request = passwordRequest.current
    const value = await window.api.passwordsGetPassword(id).catch(() => null)
    if (request !== passwordRequest.current) return
    if (!value) {
      showToast('无法读取密码', 'error')
      return
    }
    setVisiblePassword({ id, value })
    passwordRevealTimer.current = setTimeout(hideRevealedPassword, 3000)
  }

  function handleEditPassword(item: PasswordListItem): void {
    setPasswordForm({
      id: item.id,
      title: item.title,
      url: item.url,
      username: item.username,
      password: ''
    })
  }

  function handleDeletePassword(id: string): void {
    requestConfirm('删除这条密码？', '只会删除本机保存的这条登录信息。', '删除', async () => {
      const result = await window.api.passwordsDelete(id)
      if (result.success) {
        await loadPasswordItems()
        showToast('密码已删除')
      } else {
        showToast('删除失败', 'error')
      }
    })
  }

  async function handleAdBlockToggle(enabled: boolean): Promise<void> {
    const state = await window.api.setAdBlockEnabled(enabled)
    setAdBlockState(state)
    setSettings((current) =>
      current ? { ...current, adblock: { ...current.adblock, ...state } } : current
    )
    showToast(enabled ? '已启用 AdBlock Zhi' : '已关闭 AdBlock Zhi')
  }

  function showAdBlockSaveError(): void {
    showToast('广告拦截设置未保存，请检查本地存储后重试', 'error')
  }

  async function handleAdBlockWhitelistToggle(): Promise<void> {
    if (!currentAdBlockSite?.canWhitelist) return
    const state = await window.api.toggleCurrentSiteAdBlockWhitelist()
    setAdBlockState(state)
    const isWhitelisted = state.whitelist.includes(currentAdBlockSite.hostname)
    showToast(
      isWhitelisted ? '已将当前网站加入 AdBlock Zhi 白名单' : '已将当前网站移出 AdBlock Zhi 白名单'
    )
    window.api.getCurrentSiteForAdBlock().then(setCurrentAdBlockSite).catch(reportUIError)
  }

  async function handleRemoveAdBlockWhitelist(hostname: string): Promise<void> {
    const state = await window.api.removeAdBlockWhitelist(hostname)
    setAdBlockState(state)
    showToast('已将当前网站移出 AdBlock Zhi 白名单')
  }

  async function handleClearAdBlockCount(): Promise<void> {
    const state = await window.api.clearAdBlockCount()
    setAdBlockState(state)
    showToast('已清空 AdBlock Zhi 拦截计数')
  }

  async function handleAddAdBlockHistoryHost(hostname: string): Promise<void> {
    if (!hostname) return
    const state = await window.api.addAdBlockWhitelist(hostname)
    setAdBlockState(state)
    showToast(`已加入白名单：${hostname}`)
  }

  async function handleClearAdBlockHistory(): Promise<void> {
    await window.api.clearAdBlockBlockHistory()
    setAdBlockHistory([])
    showToast('已清空屏蔽记录')
  }

  return (
    <>
      <div className="settings-group-title" data-settings-anchor="advanced">
        浏览记录与权限
      </div>
      <label className="settings-row settings-check">
        <div className="settings-copy">
          <span>保存浏览历史</span>
          <p>关掉后不再记录历史。之前的记录不受影响。</p>
        </div>
        <input
          type="checkbox"
          checked={settings.advanced.saveHistory}
          onChange={(e) => handleUpdateSettings({ advanced: { saveHistory: e.target.checked } })}
        />
      </label>
      <label className="settings-row settings-check">
        <div className="settings-copy">
          <span>保存下载记录</span>
          <p>关掉后不再记录新的下载。已有记录不会消失。</p>
        </div>
        <input
          type="checkbox"
          checked={settings.advanced.saveDownloadsHistory}
          onChange={(e) =>
            handleUpdateSettings({
              advanced: { saveDownloadsHistory: e.target.checked }
            })
          }
        />
      </label>
      <label className="settings-row settings-check">
        <div className="settings-copy">
          <span>启用开发者工具</span>
          <p>允许 F12 和右键检查元素。普通用户可以关掉。</p>
        </div>
        <input
          type="checkbox"
          checked={settings.advanced.devToolsEnabled}
          onChange={(e) =>
            handleUpdateSettings({ advanced: { devToolsEnabled: e.target.checked } })
          }
        />
      </label>

      <div className="settings-group-title">AdBlock Zhi</div>
      <label className="settings-row settings-check">
        <div className="settings-copy">
          <span>启用 AdBlock Zhi</span>
          <p>拦截常见广告与追踪请求</p>
        </div>
        <input
          type="checkbox"
          checked={adBlockState?.enabled ?? settings.adblock.enabled}
          onChange={(e) => handleAdBlockToggle(e.target.checked).catch(showAdBlockSaveError)}
        />
      </label>
      <div className="settings-row adblock-site-row">
        <div className="settings-copy">
          <label>当前网站白名单</label>
          <p>
            {currentAdBlockSite?.canWhitelist
              ? currentAdBlockSite.hostname
              : '内部页面不可加入白名单。'}
          </p>
        </div>
        <button
          disabled={!currentAdBlockSite?.canWhitelist}
          onClick={() => handleAdBlockWhitelistToggle().catch(showAdBlockSaveError)}
        >
          {currentAdBlockSite?.hostname &&
          (adBlockState?.whitelist || settings.adblock.whitelist).includes(
            currentAdBlockSite.hostname
          )
            ? '从白名单移除当前网站'
            : '将当前网站加入白名单'}
        </button>
      </div>
      <div className="settings-row">
        <div className="settings-copy">
          <label>AdBlock Zhi 已拦截请求</label>
          <p>{adBlockState?.blockedCount ?? settings.adblock.blockedCount}</p>
        </div>
        <button onClick={() => handleClearAdBlockCount().catch(showAdBlockSaveError)}>
          清空计数
        </button>
      </div>
      <div className="settings-row adblock-history-section">
        <div className="settings-copy">
          <label>屏蔽记录</label>
          <p>最近 {adBlockHistory.length} 条被拦截请求，可快速加入白名单。</p>
        </div>
        <button
          disabled={adBlockHistory.length === 0}
          onClick={() => handleClearAdBlockHistory().catch(showAdBlockSaveError)}
        >
          清空记录
        </button>
      </div>
      <div className="adblock-history-list">
        {adBlockHistory.length === 0 ? (
          <p className="adblock-empty-hint">暂无屏蔽记录</p>
        ) : (
          adBlockHistory.slice(0, 60).map((record) => {
            const whitelisted = (adBlockState?.whitelist || settings.adblock.whitelist).includes(
              record.hostname
            )
            return (
              <div className="adblock-history-item" key={record.id}>
                <div className="adblock-history-main">
                  <strong>{record.hostname}</strong>
                  <span>{record.url}</span>
                  <small>
                    {record.resourceType} · {record.pageHostname || '未知来源'} ·{' '}
                    {new Date(record.blockedAt).toLocaleString()}
                  </small>
                </div>
                <button
                  disabled={whitelisted}
                  onClick={() =>
                    handleAddAdBlockHistoryHost(record.hostname).catch(showAdBlockSaveError)
                  }
                >
                  {whitelisted ? '已在白名单' : '加入白名单'}
                </button>
              </div>
            )
          })
        )}
      </div>
      <div className="settings-row adblock-whitelist-section">
        <div className="settings-copy">
          <label>AdBlock Zhi 白名单网站</label>
          <p>白名单网站不会触发广告拦截。</p>
        </div>
        {(adBlockState?.whitelist || settings.adblock.whitelist).length === 0 ? (
          <p className="adblock-empty-hint">暂无白名单网站</p>
        ) : (
          <ul className="adblock-whitelist">
            {(adBlockState?.whitelist || settings.adblock.whitelist).map((host) => (
              <li key={host} className="adblock-whitelist-item">
                <span>{host}</span>
                <button
                  onClick={() => handleRemoveAdBlockWhitelist(host).catch(showAdBlockSaveError)}
                  title="移除"
                >
                  ✕
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
      <div className="settings-group-title">密码管理</div>
      <div className="password-manager">
        <div className="password-toolbar">
          <input
            type="text"
            value={passwordQuery}
            onChange={(e) => {
              hideRevealedPassword()
              setPasswordQuery(e.target.value)
            }}
            placeholder="搜索网站、用户名"
          />
          <button onClick={() => loadPasswordItems().catch(reportUIError)}>刷新</button>
        </div>
        <div className="password-form-grid">
          <input
            type="text"
            value={passwordForm.title}
            onChange={(e) => setPasswordForm((current) => ({ ...current, title: e.target.value }))}
            placeholder="网站名称"
          />
          <input
            type="text"
            value={passwordForm.url}
            onChange={(e) => setPasswordForm((current) => ({ ...current, url: e.target.value }))}
            placeholder="https://example.com"
          />
          <input
            type="text"
            value={passwordForm.username}
            onChange={(e) =>
              setPasswordForm((current) => ({ ...current, username: e.target.value }))
            }
            placeholder="用户名"
          />
          <input
            type="password"
            value={passwordForm.password}
            onChange={(e) =>
              setPasswordForm((current) => ({ ...current, password: e.target.value }))
            }
            placeholder={passwordForm.id ? '留空则不改密码' : '密码'}
          />
          <button onClick={() => handleSavePassword().catch(reportUIError)}>
            {passwordForm.id ? '更新' : '新增'}
          </button>
          {passwordForm.id && <button onClick={resetPasswordForm}>取消</button>}
        </div>
        <div className="password-list">
          {filteredPasswords.length === 0 ? (
            <div className="panel-empty-state">
              <p>暂无保存的密码</p>
            </div>
          ) : (
            filteredPasswords.map((item) => (
              <div className="password-item" key={item.id}>
                <div className="password-item-main">
                  <strong>{item.title || item.url}</strong>
                  <span>{item.username}</span>
                  <small>{item.url}</small>
                  {visiblePassword?.id === item.id && <code>{visiblePassword.value}</code>}
                </div>
                <div className="password-item-actions">
                  <button onClick={() => handleRevealPassword(item.id).catch(reportUIError)}>
                    {visiblePassword?.id === item.id ? '隐藏' : '查看'}
                  </button>
                  <button onClick={() => handleEditPassword(item)}>编辑</button>
                  <button onClick={() => handleDeletePassword(item.id)}>删除</button>
                </div>
              </div>
            ))
          )}
        </div>
      </div>
    </>
  )
}
