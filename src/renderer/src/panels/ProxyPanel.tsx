import { reportUIError } from '../reportError'
import { useState, useCallback, useEffect, useRef } from 'react'
import type { ProxyGroup, ProxyNode, ProxyStatus } from '../../../main/proxy/types'
import type { BrowserSettings, BrowserSettingsPatch } from '../../../shared/types'
import { normalizeSite } from '../../../shared/rules'

type Diagnosis = Awaited<ReturnType<typeof window.api.proxyDiagnose>>
interface Props {
  settings: BrowserSettings
  handleUpdateSettings: (patch: BrowserSettingsPatch) => void
  setSettings: (settings: BrowserSettings) => void
  closePanel: () => void
  showToast: (message: string, tone?: 'success' | 'error') => void
}
export default function ProxyPanel({
  settings,
  handleUpdateSettings,
  setSettings,
  closePanel,
  showToast
}: Props): React.JSX.Element {
  const [diagnosis, setDiagnosis] = useState<Diagnosis>()
  const [host, setHost] = useState('')
  const [search, setSearch] = useState('')
  const [onlyFavorites, setOnlyFavorites] = useState(false)
  const [busy, setBusy] = useState(false)
  const [bypass, setBypass] = useState(settings.personal.proxyBypass.join('\n'))
  const favorites = settings.personal.favorites
  const [proxyStatus, setProxyStatus] = useState<ProxyStatus | null>(null)
  const [proxyGroups, setProxyGroups] = useState<ProxyGroup[]>([])
  const [selectedProxyGroup, setSelectedProxyGroup] = useState('')
  const [proxyNodes, setProxyNodes] = useState<ProxyNode[]>([])
  const [proxyDelayMap, setProxyDelayMap] = useState<Record<string, number>>({})
  const [proxySubscriptionInput, setProxySubscriptionInput] = useState('')
  const [proxyUpdating, setProxyUpdating] = useState(false)
  const [proxyLogsVisible, setProxyLogsVisible] = useState(false)
  const [proxyLogs, setProxyLogs] = useState<string[]>([])
  const proxyGroupRef = useRef('')
  const proxyRequestVersion = useRef(0)
  const loadProxyNodes = useCallback(async (group: string): Promise<void> => {
    const version = ++proxyRequestVersion.current
    proxyGroupRef.current = group
    setSelectedProxyGroup(group)
    setProxyNodes([])
    setProxyDelayMap({})
    const nodes = group ? await window.api.proxyGetNodes(group) : []
    if (version === proxyRequestVersion.current) setProxyNodes(nodes)
  }, [])
  const loadProxyState = useCallback(async (): Promise<void> => {
    const version = ++proxyRequestVersion.current
    const status = await window.api.proxyStatus()
    const groups = status.groups ?? (await window.api.proxyGetGroups())
    if (version !== proxyRequestVersion.current) return
    setProxyStatus(status)
    setProxyGroups(groups)
    const nextGroup =
      groups.find((group) => group.name === proxyGroupRef.current)?.name || groups[0]?.name || ''
    await loadProxyNodes(nextGroup)
  }, [loadProxyNodes])

  const diagnose = useCallback(async (input: string) => {
    const target = input ? normalizeSite(input) : ''
    if (target.includes('*')) throw new Error('输入具体域名')
    setDiagnosis(await window.api.proxyDiagnose(target))
  }, [])
  useEffect(() => {
    const refresh = (): void => {
      void diagnose('').catch(() => {})
      void loadProxyState().catch(() => {})
    }
    refresh()
    window.addEventListener('online', refresh)
    window.addEventListener('offline', refresh)
    return () => {
      window.removeEventListener('online', refresh)
      window.removeEventListener('offline', refresh)
    }
  }, [diagnose, loadProxyState, settings.proxy.enabled, settings.proxy.lastUpdated])
  const savedBypass = settings.personal.proxyBypass.join('\n')
  useEffect(() => {
    setBypass(savedBypass)
  }, [savedBypass])
  function saveBypass(): void {
    try {
      const hosts = [
        ...new Set(
          bypass
            .split(/[\s,，]+/)
            .filter(Boolean)
            .map(normalizeSite)
        )
      ]
      if (hosts.length > 128 || hosts.includes('*')) throw new Error()
      handleUpdateSettings({ personal: { proxyBypass: hosts } })
      setDiagnosis(undefined)
    } catch {
      showToast('请填写有效域名，最多 128 个', 'error')
    }
  }
  function favorite(name: string): void {
    handleUpdateSettings({
      personal: {
        favorites: favorites.includes(name)
          ? favorites.filter((x) => x !== name)
          : [name, ...favorites].slice(0, 128)
      }
    })
  }
  const visible = proxyNodes
    .filter(
      (n) =>
        (!onlyFavorites || favorites.includes(n.name)) &&
        n.name.toLowerCase().includes(search.toLowerCase())
    )
    .sort((a, b) => Number(favorites.includes(b.name)) - Number(favorites.includes(a.name)))
  async function measure(name: string): Promise<void> {
    const current = proxyRequestVersion.current
    const { delay } = await window.api.proxyTestNodeDelay(name)
    if (current === proxyRequestVersion.current)
      setProxyDelayMap((existing) => ({ ...existing, [name]: delay }))
  }
  function getDelayClass(delay: number | null | undefined): string {
    if (delay === null || delay === undefined || delay < 0) return 'delay-timeout'
    if (delay < 150) return 'delay-fast'
    if (delay <= 300) return 'delay-medium'
    return 'delay-slow'
  }

  async function handleProxyToggle(enabled: boolean): Promise<void> {
    const result = await window.api.proxyToggle(enabled)
    if (result.success) {
      const updated = await window.api.getSettings()
      setSettings(updated)
      setProxySubscriptionInput('')
      await loadProxyState()
      showToast(enabled ? '代理已启用' : '代理已关闭')
    } else {
      showToast(result.error || '代理切换失败', 'error')
    }
  }

  async function handleUpdateProxySubscription(): Promise<void> {
    const url = proxySubscriptionInput.trim()
    if (!url && !settings?.credentials.subscription) {
      showToast('先填订阅链接', 'error')
      return
    }
    setProxyUpdating(true)
    try {
      const result = await window.api.proxyUpdateSubscription(url)
      if (result.success) {
        const updated = await window.api.getSettings()
        setSettings(updated)
        await loadProxyState()
        setProxySubscriptionInput('')
        showToast(`订阅已更新，共 ${result.nodeCount || 0} 个节点`)
      } else {
        showToast(result.error || '订阅更新失败', 'error')
      }
    } finally {
      setProxyUpdating(false)
    }
  }

  async function handleProxyTestAll(): Promise<void> {
    if (!selectedProxyGroup) return
    const result = await window.api.proxyTestAllDelay(selectedProxyGroup)
    if (proxyGroupRef.current !== selectedProxyGroup) return
    await loadProxyNodes(selectedProxyGroup)
    if (proxyGroupRef.current === selectedProxyGroup) setProxyDelayMap(result)
  }

  async function handleProxySwitch(node: string): Promise<void> {
    if (!selectedProxyGroup) return
    const result = await window.api.proxySwitch(selectedProxyGroup, node)
    if (result.success) {
      await loadProxyState()
      showToast('节点已切换')
    } else {
      showToast('节点切换失败', 'error')
    }
  }

  async function refreshProxyLogs(): Promise<void> {
    const logs = await window.api.proxyGetLogs()
    setProxyLogs(logs)
    setProxyLogsVisible(true)
  }

  return (
    <>
      <div className="panel-header">
        <h3>代理</h3>
        <button className="panel-header-btn" onClick={() => loadProxyState().catch(reportUIError)}>
          刷新
        </button>
        <button className="panel-close" onClick={closePanel}>
          ✕
        </button>
      </div>
      <div className="panel-list settings-list proxy-panel-list">
        {settings && (
          <>
            <div className="connection-summary" role="status">
              <span data-active={diagnosis?.online && proxyStatus?.running} />
              <div>
                <strong>
                  {!diagnosis
                    ? '检查中'
                    : !diagnosis.online
                      ? '系统网络已断开'
                      : proxyStatus?.running
                        ? diagnosis.ready
                          ? '代理已连接'
                          : '控制端未就绪'
                        : '当前直连'}
                </strong>
                <p>
                  {proxyStatus?.currentNode ||
                    (diagnosis?.configured ? '已保存可用配置' : '尚未配置代理')}
                </p>
              </div>
            </div>
            <label className="settings-row settings-check">
              <div className="settings-copy">
                <span>启用代理</span>
                <p>{proxyStatus?.running ? 'mihomo 内核运行中。' : '启用前需要先更新订阅。'}</p>
              </div>
              <input
                type="checkbox"
                checked={proxyStatus?.enabled ?? settings.proxy.enabled}
                disabled={busy}
                onChange={(e) => {
                  setBusy(true)
                  void handleProxyToggle(e.target.checked)
                    .catch(() => showToast('切换失败', 'error'))
                    .finally(() => setBusy(false))
                }}
              />
            </label>
            <label className="settings-row settings-check">
              <div className="settings-copy">
                <span>浏览器启动时自动连接</span>
                <p>启动后自动拉起已生成的 mihomo 配置。</p>
              </div>
              <input
                type="checkbox"
                checked={settings.proxy.autoStart}
                onChange={(e) => handleUpdateSettings({ proxy: { autoStart: e.target.checked } })}
              />
            </label>
            <div className="settings-row proxy-subscription-row">
              <div className="settings-copy">
                <label>订阅链接</label>
                <p>
                  {settings.proxy.lastUpdated
                    ? `上次更新 ${new Date(settings.proxy.lastUpdated).toLocaleString()}`
                    : '尚未更新订阅'}
                </p>
              </div>
              <div className="settings-path-row">
                <input
                  type="password"
                  aria-label="订阅链接"
                  autoComplete="new-password"
                  value={proxySubscriptionInput}
                  onChange={(e) => setProxySubscriptionInput(e.target.value)}
                  placeholder={
                    settings?.credentials.subscription ? '已保存，留空可直接更新' : 'https://...'
                  }
                />
                <button
                  disabled={proxyUpdating}
                  onClick={() => handleUpdateProxySubscription().catch(reportUIError)}
                >
                  {proxyUpdating ? '更新中' : '更新订阅'}
                </button>
              </div>
            </div>
            <div className="settings-row proxy-node-row">
              <div className="settings-copy">
                <label>节点选择</label>
                <p>
                  {proxyStatus?.currentNode
                    ? `当前节点：${proxyStatus.currentNode}`
                    : '暂无可用分组'}
                </p>
              </div>
              <div className="proxy-node-tools">
                <select
                  aria-label="选择代理组"
                  value={selectedProxyGroup}
                  onChange={(e) => loadProxyNodes(e.target.value).catch(reportUIError)}
                >
                  <option value="">选择分组</option>
                  {proxyGroups.map((group) => (
                    <option key={group.name} value={group.name}>
                      {group.name}
                    </option>
                  ))}
                </select>
                <button onClick={() => handleProxyTestAll().catch(reportUIError)}>全部测速</button>
                <button onClick={() => refreshProxyLogs().catch(reportUIError)}>查看日志</button>
              </div>
            </div>
            {selectedProxyGroup && (
              <div className="proxy-node-list">
                <div className="proxy-filter">
                  <input
                    type="search"
                    aria-label="查找节点"
                    value={search}
                    placeholder="查找节点"
                    onChange={(e) => setSearch(e.target.value)}
                  />
                  <button
                    aria-pressed={onlyFavorites}
                    onClick={() => setOnlyFavorites(!onlyFavorites)}
                  >
                    只看收藏
                  </button>
                </div>
                {visible.length === 0 ? (
                  <div className="panel-empty-state">
                    <p>没有匹配的节点</p>
                  </div>
                ) : (
                  visible.map((node) => {
                    const delay = proxyDelayMap[node.name] ?? node.delay
                    const active =
                      proxyGroups.find((group) => group.name === selectedProxyGroup)?.now ===
                      node.name
                    return (
                      <div key={node.name} className="proxy-node-line">
                        <button
                          aria-label={
                            (favorites.includes(node.name) ? '取消收藏 ' : '收藏 ') + node.name
                          }
                          aria-pressed={favorites.includes(node.name)}
                          onClick={() => favorite(node.name)}
                        >
                          {favorites.includes(node.name) ? '★' : '☆'}
                        </button>
                        <button
                          className={`proxy-node-item ${active ? 'active' : ''}`}
                          onClick={() => handleProxySwitch(node.name).catch(reportUIError)}
                        >
                          <span>{node.name}</span>
                          <span className={`proxy-delay ${getDelayClass(delay)}`}>
                            {delay === null || delay === undefined || delay < 0
                              ? delay == null
                                ? '未测'
                                : '超时'
                              : `${delay}ms`}
                          </span>
                        </button>
                        <button
                          onClick={() =>
                            void measure(node.name).catch(() => showToast('测速失败', 'error'))
                          }
                        >
                          测速
                        </button>
                      </div>
                    )
                  })
                )}
              </div>
            )}
            <div className="proxy-advanced">
              <details>
                <summary>连接诊断</summary>
                <p>检查系统联网状态、代理内核和域名路由，不会访问该网站。</p>
                <div className="proxy-filter">
                  <input
                    value={host}
                    aria-label="诊断域名"
                    placeholder="example.com"
                    onChange={(e) => setHost(e.target.value.trim())}
                  />
                  <button
                    onClick={() =>
                      void diagnose(host).catch(() => showToast('请填写具体域名', 'error'))
                    }
                  >
                    检测
                  </button>
                </div>
                {diagnosis && (
                  <p role="status">
                    {diagnosis.online ? '系统在线' : '系统离线'} ·{' '}
                    {diagnosis.ready
                      ? '控制端正常'
                      : diagnosis.running
                        ? '控制端不可用'
                        : '代理未启动'}{' '}
                    ·{' '}
                    {diagnosis.route === 'proxy'
                      ? diagnosis.policy === 'DIRECT'
                        ? '内核直连'
                        : diagnosis.policy === 'REJECT'
                          ? '内核拒绝'
                          : diagnosis.policy
                            ? '代理组 · ' + diagnosis.policy
                            : '按订阅分流'
                      : diagnosis.route === 'direct'
                        ? '直连'
                        : '尚未检查域名'}
                  </p>
                )}
              </details>
              <p>要为特定网站指定代理组，请前往设置中的「个人规则」。</p>
              <details>
                <summary>直连网站 · {settings.personal.proxyBypass.length}</summary>
                <p>每行一个域名，*.example.com 同时包含主域和子域。适用于普通与无痕标签。</p>
                <textarea
                  rows={4}
                  aria-label="直连网站列表"
                  value={bypass}
                  onChange={(e) => setBypass(e.target.value)}
                />
                <button onClick={saveBypass}>保存直连规则</button>
              </details>
              <details>
                <summary>端口与密钥</summary>
                {proxyStatus?.running && <p>请在断开代理后修改。</p>}
                <div className="settings-row proxy-ports-row">
                  <div className="settings-copy">
                    <label>端口与密钥</label>
                    <p>Mixed 端口供浏览器代理使用，API 端口供节点切换使用。</p>
                  </div>
                  <div className="proxy-port-grid">
                    {(['mixedPort', 'apiPort'] as const).map((key) => (
                      <label key={key + '-' + settings.proxy[key]}>
                        {key === 'mixedPort' ? '代理端口' : '控制端口'}
                        <input
                          type="number"
                          aria-label={key}
                          defaultValue={settings.proxy[key]}
                          min={1}
                          max={65535}
                          disabled={proxyStatus?.running}
                          onBlur={(e) => {
                            const port = e.target.valueAsNumber
                            if (
                              !Number.isInteger(port) ||
                              port < 1 ||
                              port > 65535 ||
                              port === settings.proxy[key === 'apiPort' ? 'mixedPort' : 'apiPort']
                            ) {
                              e.target.value = String(settings.proxy[key])
                              showToast('请选择不同的有效端口', 'error')
                              return
                            }
                            if (port !== settings.proxy[key])
                              handleUpdateSettings({ proxy: { [key]: port } })
                          }}
                        />
                      </label>
                    ))}
                    <label>
                      控制器密钥
                      <input
                        type="password"
                        disabled={proxyStatus?.running}
                        autoComplete="new-password"
                        placeholder={
                          settings.credentials.proxy ? '已设置 · 输入替换' : '控制器密钥'
                        }
                        onBlur={(e) => {
                          if (e.target.value)
                            handleUpdateSettings({ proxy: { secret: e.target.value } })
                          e.target.value = ''
                        }}
                      />
                    </label>
                  </div>
                </div>
              </details>
            </div>
            {proxyLogsVisible && (
              <div className="proxy-log-box">
                {proxyLogs.length === 0 ? (
                  <span>暂无日志</span>
                ) : (
                  proxyLogs.map((line, index) => <code key={`${line}-${index}`}>{line}</code>)
                )}
              </div>
            )}
          </>
        )}
      </div>
    </>
  )
}
