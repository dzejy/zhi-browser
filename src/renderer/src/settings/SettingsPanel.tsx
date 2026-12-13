import { lazy, Suspense, useEffect, useState } from 'react'
import { reportUIError } from '../reportError'
import { ChromeIcon } from '../components/ChromeTools'
import SkeletonRows from '../components/SkeletonRows'
import type { BrowserSettings, BrowserState } from '../../../shared/types'
import type { DeepPartial, SettingsActions } from './section-types'
import { categories, SettingsNav, type Section } from './SettingsNav'
import { PersonalSettings } from './PersonalSettings'

const PrivacySection = lazy(() => import('./PrivacySection'))
type ThemeColorId = 'indigo' | 'violet' | 'rose' | 'teal' | 'amber' | 'emerald' | 'sky' | 'crimson'
type UIFontId =
  | 'system'
  | 'wenkai'
  | 'harmony'
  | 'canger'
  | 'xiaxingkai'
  | 'datong'
  | 'dingtalk'
  | 'chillround'
  | 'smiley'
  | 'yozai'

const THEME_COLORS: Array<{ id: ThemeColorId; label: string; hue: number }> = [
  { id: 'indigo', label: '靛蓝', hue: 220 },
  { id: 'violet', label: '紫罗兰', hue: 262 },
  { id: 'rose', label: '玫瑰', hue: 340 },
  { id: 'teal', label: '松石绿', hue: 174 },
  { id: 'amber', label: '琥珀', hue: 36 },
  { id: 'emerald', label: '翡翠', hue: 152 },
  { id: 'sky', label: '天蓝', hue: 199 },
  { id: 'crimson', label: '绯红', hue: 4 }
]

const UI_FONTS: Array<{ id: UIFontId; label: string; preview: string }> = [
  { id: 'system', label: '系统默认', preview: '浏览世界，从这里开始' },
  { id: 'wenkai', label: '霞鹜文楷', preview: '浏览世界，从这里开始' },
  { id: 'harmony', label: '鸿蒙字体', preview: '浏览世界，从这里开始' },
  { id: 'canger', label: '仓耳舒圆', preview: '浏览世界，从这里开始' },
  { id: 'xiaxingkai', label: '演示夏行楷', preview: '浏览世界，从这里开始' },
  { id: 'datong', label: '智勇大同体', preview: '浏览世界，从这里开始' },
  { id: 'dingtalk', label: '钉钉进步体', preview: '浏览世界，从这里开始' },
  { id: 'chillround', label: '寒蝉全圆体', preview: '浏览世界，从这里开始' },
  { id: 'smiley', label: '得意黑', preview: '浏览世界，从这里开始' },
  { id: 'yozai', label: '悠哉字体', preview: '浏览世界，从这里开始' }
]

interface SettingsPanelProps extends SettingsActions {
  directSettings: boolean
  isAllMenu: boolean
  section: Section
  goSection: (id: Section) => void
  closePanel: () => void
  handleOpenUserDataFolder: () => Promise<void>
  handleToggleBookmarkBar: () => Promise<void>
  browserState: BrowserState
  setBrowserState: (next: BrowserState) => void
  setHistoryCount: (n: number) => void
}

export default function SettingsPanel(props: SettingsPanelProps): React.ReactElement {
  const {
    section,
    directSettings,
    isAllMenu,
    goSection,
    closePanel,
    settings,
    setSettings,
    showToast,
    requestConfirm,
    handleUpdateSettings,
    handleOpenUserDataFolder,
    handleToggleBookmarkBar,
    browserState,
    setBrowserState,
    setHistoryCount
  } = props
  const page = browserState.tabs.find((t) => t.id === browserState.activeTabId)
  const [detectedDownloaders, setDetectedDownloaders] = useState<Record<string, string | null>>({})
  const [toolbarSectionCollapsed, setToolbarSectionCollapsed] = useState(true)
  const [uiFontSectionCollapsed, setUiFontSectionCollapsed] = useState(true)

  const [webDarkMode, setWebDarkMode] = useState(settings.webDarkMode)
  useEffect(() => {
    setWebDarkMode(settings.webDarkMode)
  }, [settings.webDarkMode])
  useEffect(() => {
    if (section === 'appearance') window.api.getDarkMode().then(setWebDarkMode).catch(reportUIError)
    if (section === 'downloads')
      window.api.downloaderDetect().then(setDetectedDownloaders).catch(reportUIError)
  }, [section])
  async function handleToggleDarkMode(): Promise<void> {
    try {
      const newState = await window.api.toggleDarkMode()
      setWebDarkMode(newState)
      showToast(newState ? '网页暗色模式已开启' : '网页暗色模式已关闭')
    } catch {
      showToast('网页暗色模式未保存，请检查本地存储后重试', 'error')
    }
  }

  async function handleSelectDownloadPath(): Promise<void> {
    const selected = await window.api.selectDownloadPath()
    if (selected) {
      handleUpdateSettings({ downloadPath: selected })
    }
  }

  function handleResetSettings(): void {
    requestConfirm(
      '恢复默认设置？',
      '所有设置项会回到初始值。书签、历史、下载记录不受影响。',
      '恢复',
      async () => {
        try {
          const updated = await window.api.resetSettings()
          setSettings(updated)
          showToast('已恢复默认设置')
        } catch {
          showToast('设置未重置，请检查本地存储后重试', 'error')
        }
      },
      '算了'
    )
  }

  async function handleExportSettings(): Promise<void> {
    const result = await window.api.exportSettings()
    showToast(
      result.success ? '偏好设置已导出' : result.error || '已取消导出',
      result.success ? 'success' : 'info'
    )
  }

  async function handleImportSettings(): Promise<void> {
    const result = await window.api.importSettings()
    if (result.success && result.prefs) {
      setSettings(result.prefs)
      showToast('偏好设置已导入')
    } else {
      showToast(result.error || '已取消导入', result.error ? 'error' : 'info')
    }
  }

  return (
    <>
      <div className="panel-header">
        <h3>{directSettings ? categories[section] : '设置'}</h3>
        {!isAllMenu && (
          <button
            className="panel-header-btn"
            onClick={() => {
              window.api.openUrl('zhi://settings', true)
              closePanel()
            }}
          >
            完整设置
          </button>
        )}
        <button className="panel-close" aria-label="关闭设置" onClick={closePanel}>
          <ChromeIcon name="close" />
        </button>
      </div>
      <div className="sl-settings">
        {!directSettings && <SettingsNav section={section} select={goSection} />}
        <div className="panel-list settings-list" key={section}>
          {settings.credentials.locked && <p role="alert">系统凭据暂不可用，已保留原密文。</p>}
          {section === 'startup' && (
            <>
              <div className="settings-group-title" data-settings-anchor="startup">
                启动与主页
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>启动时打开</label>
                  <p>决定浏览器启动后的第一个页面组合。</p>
                </div>
                <select
                  value={settings.startup.behavior}
                  onChange={(e) =>
                    handleUpdateSettings({
                      startup: {
                        behavior: e.target.value as BrowserSettings['startup']['behavior']
                      }
                    })
                  }
                >
                  <option value="newtab">新标签页</option>
                  <option value="homepage">主页</option>
                  <option value="restoreSession">恢复上次会话</option>
                  <option value="specificPages">指定页面</option>
                </select>
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>主页 URL</label>
                  <p>主页按钮和启动主页模式使用这个地址。</p>
                </div>
                <input
                  key={`homepage-${settings.startup.homepageUrl}`}
                  type="text"
                  defaultValue={settings.startup.homepageUrl}
                  onBlur={(e) => handleUpdateSettings({ startup: { homepageUrl: e.target.value } })}
                />
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>新标签页 URL</label>
                  <p>留空时显示内置新标签页。</p>
                </div>
                <input
                  key={`newtab-${settings.startup.newTabUrl}`}
                  type="text"
                  defaultValue={settings.startup.newTabUrl}
                  onBlur={(e) => handleUpdateSettings({ startup: { newTabUrl: e.target.value } })}
                />
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>指定页面</label>
                  <p>每行一个 URL，用于指定页面启动模式。</p>
                </div>
                <textarea
                  className="settings-textarea"
                  key={`specific-${settings.startup.specificPages.join('\n')}`}
                  defaultValue={settings.startup.specificPages.join('\n')}
                  onBlur={(e) =>
                    handleUpdateSettings({
                      startup: {
                        specificPages: e.target.value
                          .split(/\r?\n/)
                          .map((line) => line.trim())
                          .filter(Boolean)
                      }
                    })
                  }
                />
              </div>
            </>
          )}
          {section === 'appearance' && (
            <>
              <div className="settings-group-title" data-settings-anchor="appearance">
                外观
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>主题</label>
                  <p>可固定深色、浅色，或跟随系统。</p>
                </div>
                <select
                  value={settings.appearance.themeMode}
                  onChange={(e) =>
                    handleUpdateSettings({
                      appearance: {
                        themeMode: e.target.value as BrowserSettings['appearance']['themeMode']
                      }
                    })
                  }
                >
                  <option value="dark">深色</option>
                  <option value="light">浅色</option>
                  <option value="system">跟随系统</option>
                </select>
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>显示语言</label>
                  <p>影响主题中心、商店注入文案和 Chrome 主题元数据。</p>
                </div>
                <select
                  value={settings.displayLanguage}
                  onChange={(e) =>
                    handleUpdateSettings({
                      displayLanguage: e.target.value as BrowserSettings['displayLanguage']
                    })
                  }
                >
                  <option value="system">跟随系统</option>
                  <option value="zh">中文</option>
                  <option value="en">English</option>
                </select>
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>主题色</label>
                  <p>影响强调色、发光边线和界面氛围。</p>
                </div>
                <div className="theme-color-picker" role="radiogroup" aria-label="主题色">
                  {THEME_COLORS.map((theme) => (
                    <button
                      key={theme.id}
                      className={`theme-color-dot ${
                        settings.themeColor === theme.id ? 'active' : ''
                      }`}
                      onClick={() =>
                        handleUpdateSettings({
                          themeColor: theme.id,
                          appearance: { accentColor: '#91cefa' }
                        })
                      }
                      title={theme.label}
                      aria-label={theme.label}
                      aria-pressed={settings.themeColor === theme.id}
                      style={{ '--dot-hue': theme.hue } as React.CSSProperties}
                    />
                  ))}
                </div>
              </div>
              <div className="settings-row settings-row-font-picker">
                <div className="settings-copy">
                  <label>界面字体</label>
                  <p>仅影响浏览器界面，不影响网页内容。</p>
                </div>
                <button onClick={() => setUiFontSectionCollapsed((v) => !v)}>
                  {uiFontSectionCollapsed ? '展开' : '折叠'}
                </button>
              </div>
              {!uiFontSectionCollapsed && (
                <div className="settings-row">
                  <div className="font-picker">
                    {UI_FONTS.map((font) => (
                      <button
                        key={font.id}
                        className={`font-picker-option ${
                          settings.uiFont === font.id ? 'active' : ''
                        }`}
                        data-font={font.id}
                        onClick={() => handleUpdateSettings({ uiFont: font.id })}
                        type="button"
                      >
                        <span className="font-picker-radio" />
                        <span className="font-picker-info">
                          <span className="font-picker-name">{font.label}</span>
                          <span className="font-picker-preview">{font.preview}</span>
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              )}
              <div className="settings-row">
                <div className="settings-copy">
                  <label>强调色</label>
                  <p>兼容旧设置；Beautiful 主题优先使用上方主题色。</p>
                </div>
                <input
                  className="settings-color-input"
                  type="color"
                  value={settings.appearance.accentColor}
                  onChange={(e) =>
                    handleUpdateSettings({ appearance: { accentColor: e.target.value } })
                  }
                />
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>界面密度</label>
                  <p>调整顶部 chrome 和控件高度。</p>
                </div>
                <select
                  value={settings.appearance.density}
                  onChange={(e) =>
                    handleUpdateSettings({
                      appearance: {
                        density: e.target.value as BrowserSettings['appearance']['density']
                      }
                    })
                  }
                >
                  <option value="compact">紧凑</option>
                  <option value="normal">标准</option>
                  <option value="spacious">宽松</option>
                </select>
              </div>
              <label className="settings-row settings-check">
                <div className="settings-copy">
                  <span>网页暗色模式</span>
                  <p>对网页内容强制暗色，不影响浏览器界面主题。</p>
                </div>
                <input
                  type="checkbox"
                  checked={webDarkMode}
                  onChange={() => handleToggleDarkMode().catch(reportUIError)}
                />
              </label>
            </>
          )}
          {section === 'search' && (
            <>
              <div className="settings-group-title">搜索引擎</div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>默认搜索引擎</label>
                  <p>地址栏输入非网址内容时用哪个搜索。</p>
                </div>
                <select
                  value={settings.search.defaultEngine}
                  onChange={(e) =>
                    handleUpdateSettings({
                      search: {
                        defaultEngine: e.target.value as BrowserSettings['search']['defaultEngine']
                      }
                    })
                  }
                >
                  <option value="google">Google</option>
                  <option value="bing">Bing</option>
                  <option value="baidu">百度</option>
                  <option value="duckduckgo">DuckDuckGo</option>
                  <option value="custom">自定义</option>
                </select>
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>自定义搜索名称</label>
                  <p>仅在选择自定义搜索引擎时使用。</p>
                </div>
                <input
                  key={`custom-name-${settings.search.customEngine?.name || ''}`}
                  type="text"
                  defaultValue={settings.search.customEngine?.name || ''}
                  onBlur={(e) =>
                    handleUpdateSettings({
                      search: {
                        customEngine: {
                          name: e.target.value,
                          urlTemplate: settings.search.customEngine?.urlTemplate || ''
                        }
                      }
                    })
                  }
                />
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>自定义搜索 URL 模板</label>
                  <p>必须包含 %s，模板无效时会回退到 Google。</p>
                </div>
                <input
                  key={`custom-url-${settings.search.customEngine?.urlTemplate || ''}`}
                  type="text"
                  defaultValue={settings.search.customEngine?.urlTemplate || ''}
                  onBlur={(e) =>
                    handleUpdateSettings({
                      search: {
                        customEngine: {
                          name: settings.search.customEngine?.name || '自定义',
                          urlTemplate: e.target.value
                        }
                      }
                    })
                  }
                />
              </div>
            </>
          )}
          {section === 'tabs' && (
            <>
              <div className="settings-group-title">标签页</div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>新标签插入位置</label>
                  <p>新标签页放在当前标签后，或追加到末尾。</p>
                </div>
                <select
                  value={settings.tabs.newTabPosition}
                  onChange={(e) =>
                    handleUpdateSettings({
                      tabs: {
                        newTabPosition: e.target.value as BrowserSettings['tabs']['newTabPosition']
                      }
                    })
                  }
                >
                  <option value="afterCurrent">当前标签后</option>
                  <option value="atEnd">末尾</option>
                </select>
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>新标签焦点</label>
                  <p>决定新标签默认在前台还是后台打开。</p>
                </div>
                <select
                  value={settings.tabs.newTabFocus}
                  onChange={(e) =>
                    handleUpdateSettings({
                      tabs: {
                        newTabFocus: e.target.value as BrowserSettings['tabs']['newTabFocus']
                      }
                    })
                  }
                >
                  <option value="foreground">前台</option>
                  <option value="background">后台</option>
                </select>
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>关闭标签后激活</label>
                  <p>关闭当前标签页后切到哪个标签。</p>
                </div>
                <select
                  value={settings.tabs.closeTabActivate}
                  onChange={(e) =>
                    handleUpdateSettings({
                      tabs: {
                        closeTabActivate: e.target
                          .value as BrowserSettings['tabs']['closeTabActivate']
                      }
                    })
                  }
                >
                  <option value="right">右侧标签</option>
                  <option value="left">左侧标签</option>
                  <option value="recent">最近访问</option>
                </select>
              </div>

              <div className="settings-group-title">标签页休眠</div>
              <label className="settings-row settings-check">
                <div className="settings-copy">
                  <span>自动休眠后台标签页</span>
                  <p>开启后，超过设定时间未访问的后台标签页会释放页面并显示休眠标识。</p>
                </div>
                <input
                  type="checkbox"
                  checked={settings.hibernation.enabled}
                  onChange={(e) =>
                    handleUpdateSettings({ hibernation: { enabled: e.target.checked } })
                  }
                />
              </label>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>休眠等待时间</label>
                  <p>后台标签页闲置多少分钟后自动休眠。</p>
                </div>
                <input
                  type="number"
                  min={1}
                  max={1440}
                  value={settings.hibernation.timeoutMinutes}
                  onChange={(e) =>
                    handleUpdateSettings({
                      hibernation: {
                        timeoutMinutes: Number.parseInt(e.target.value, 10) || 30
                      }
                    })
                  }
                />
              </div>
            </>
          )}
          {section === 'downloads' && (
            <>
              <div className="settings-group-title" data-settings-anchor="downloads">
                下载
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>下载路径</label>
                  <p>文件默认保存到这里。</p>
                </div>
                <div className="settings-path-row">
                  <input
                    key={`download-dir-${settings.downloads.defaultDirectory}`}
                    type="text"
                    defaultValue={settings.downloads.defaultDirectory}
                    onBlur={(e) =>
                      handleUpdateSettings({ downloads: { defaultDirectory: e.target.value } })
                    }
                  />
                  <button onClick={() => handleSelectDownloadPath().catch(reportUIError)}>
                    浏览
                  </button>
                </div>
              </div>
              <label className="settings-row settings-check">
                <div className="settings-copy">
                  <span>下载前询问位置</span>
                  <p>每次下载都弹窗问保存到哪。关掉就直接存到上面的路径。</p>
                </div>
                <input
                  type="checkbox"
                  checked={settings.downloads.askBeforeDownload}
                  onChange={(e) =>
                    handleUpdateSettings({
                      downloads: { askBeforeDownload: e.target.checked }
                    })
                  }
                />
              </label>

              <div className="settings-group-title">下载管理</div>
              <label className="settings-row settings-check">
                <div className="settings-copy">
                  <span>启用外部下载器</span>
                  <p>开启后浏览器下载会转发给已配置的 IDM/FDM/NDM。</p>
                </div>
                <input
                  type="checkbox"
                  checked={settings.downloader.enabled}
                  onChange={(e) =>
                    handleUpdateSettings({
                      downloader: { enabled: e.target.checked }
                    })
                  }
                />
              </label>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>默认下载器</label>
                  <p>未配置路径时仍使用内置下载。</p>
                </div>
                <select
                  value={settings.downloader.type}
                  onChange={(e) =>
                    handleUpdateSettings({
                      downloader: {
                        type: e.target.value as BrowserSettings['downloader']['type']
                      }
                    })
                  }
                >
                  <option value="builtin">内置下载</option>
                  <option value="idm">IDM</option>
                  <option value="fdm">FDM</option>
                  <option value="ndm">NDM</option>
                  <option value="custom">自定义</option>
                </select>
              </div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>下载器路径</label>
                  <p>外部下载器可执行文件路径。</p>
                </div>
                <input
                  key={`downloader-path-${settings.downloader.path}`}
                  type="text"
                  defaultValue={settings.downloader.path}
                  onBlur={(e) =>
                    handleUpdateSettings({
                      downloader: { path: e.target.value }
                    })
                  }
                />
              </div>
              <div className="settings-row external-downloader-detect">
                <div className="settings-copy">
                  <label>自动检测</label>
                  <p>检测本机常见安装路径。</p>
                </div>
                <div className="downloader-detect-list">
                  {(['idm', 'fdm', 'ndm'] as const).map((type) => (
                    <button
                      key={type}
                      disabled={!detectedDownloaders[type]}
                      onClick={() =>
                        handleUpdateSettings({
                          downloader: {
                            enabled: true,
                            type,
                            path: detectedDownloaders[type] || ''
                          }
                        })
                      }
                    >
                      {type.toUpperCase()}
                    </button>
                  ))}
                </div>
              </div>
            </>
          )}
          {section === 'gestures' && (
            <>
              <div className="settings-row settings-shortcuts">
                <div className="settings-copy">
                  <label>快捷键编辑</label>
                  <p>在完整页面中录制按键和检查冲突。</p>
                </div>
                <button
                  onClick={() => {
                    window.api.openUrl('zhi://shortcuts', true)
                    closePanel()
                  }}
                >
                  打开快捷键编辑
                </button>
              </div>
              <div className="settings-row settings-shortcuts">
                <div className="settings-copy">
                  <label>命令编辑</label>
                  <p>打开 `zhi://commands` 新标签页编辑命令。</p>
                </div>
                <button
                  onClick={() => {
                    window.api.openUrl('zhi://commands', true)
                    closePanel()
                  }}
                >
                  打开命令编辑
                </button>
              </div>
            </>
          )}

          {section === 'privacy' && (
            <Suspense fallback={<SkeletonRows />}>
              <PrivacySection
                settings={settings}
                setSettings={setSettings}
                showToast={showToast}
                requestConfirm={requestConfirm}
                handleUpdateSettings={handleUpdateSettings}
                pageKey={(page?.id ?? '') + ' ' + (page?.url ?? '')}
              />
            </Suspense>
          )}
          <PersonalSettings
            section={section}
            settings={settings}
            save={(personal) => handleUpdateSettings({ personal })}
            download={(downloader) => handleUpdateSettings({ downloader })}
          />
          {section === 'layout' && (
            <>
              <div className="settings-group-title">工具栏</div>
              <div className="settings-row settings-row-collapsible">
                <div className="settings-copy">
                  <label>工具栏按钮显示/隐藏</label>
                  <p>默认折叠，展开后再逐项开关。</p>
                </div>
                <button onClick={() => setToolbarSectionCollapsed((v) => !v)}>
                  {toolbarSectionCollapsed ? '展开' : '折叠'}
                </button>
              </div>
              {!toolbarSectionCollapsed &&
                [
                  ['backButton', '后退按钮'],
                  ['forwardButton', '前进按钮'],
                  ['reloadStopButton', '刷新/停止按钮'],
                  ['proxyButton', '代理按钮'],
                  ['homeButton', '主页按钮'],
                  ['adBlockButton', 'AdBlock 按钮'],
                  ['darkModeButton', '网页暗色按钮'],
                  ['translateButton', '翻译按钮'],
                  ['readerButton', '阅读模式按钮'],
                  ['bookmarkButton', '收藏当前页按钮'],
                  ['bookmarksButton', '书签面板按钮'],
                  ['historyButton', '历史面板按钮'],
                  ['downloadsButton', '下载按钮'],
                  ['snifferButton', '资源嗅探按钮'],
                  ['scriptsButton', '用户脚本按钮'],
                  ['webPanelButton', '网页面板按钮'],
                  ['splitViewButton', '分屏浏览按钮'],
                  ['aiButton', 'AI 助手按钮'],
                  ['settingsButton', '设置按钮']
                ].map(([key, label]) => (
                  <label className="settings-row settings-check" key={key}>
                    <div className="settings-copy">
                      <span>{label}</span>
                      <p>控制这个按钮是否显示在顶部工具栏。</p>
                    </div>
                    <input
                      type="checkbox"
                      checked={settings.toolbar[key as keyof BrowserSettings['toolbar']]}
                      onChange={(e) =>
                        handleUpdateSettings({
                          toolbar: {
                            [key]: e.target.checked
                          } as DeepPartial<BrowserSettings['toolbar']>
                        })
                      }
                    />
                  </label>
                ))}
            </>
          )}
          {section === 'advanced' && (
            <>
              <div className="settings-group-title">导入、导出与重置</div>
              <div className="settings-row">
                <div className="settings-copy">
                  <label>偏好设置文件</label>
                  <p>导出的 JSON 不含 AI 密钥、代理密钥、订阅地址和拦截记录。</p>
                </div>
                <div className="settings-actions-inline">
                  <button onClick={() => handleExportSettings().catch(reportUIError)}>导出</button>
                  <button onClick={() => handleImportSettings().catch(reportUIError)}>导入</button>
                </div>
              </div>

              <div className="settings-row">
                <div className="settings-copy">
                  <label>数据目录</label>
                  <p>书签、历史、设置都存在这里。</p>
                </div>
                <button onClick={() => handleOpenUserDataFolder().catch(reportUIError)}>
                  打开目录
                </button>
              </div>
              {isAllMenu && (
                <>
                  <div className="settings-group-title">经典菜单命令</div>
                  <div className="classic-command-grid">
                    {[
                      ['新标签页', () => window.api.createTab()],
                      ['新建无痕标签页', () => window.api.incognitoNewTab()],
                      [
                        '关闭当前标签页',
                        () => {
                          const tab = browserState.tabs.find(
                            (t) => t.id === browserState.activeTabId
                          )
                          if (tab) window.api.closeTab(tab.id)
                        }
                      ],
                      [
                        '刷新当前标签页',
                        () => {
                          const tab = browserState.tabs.find(
                            (t) => t.id === browserState.activeTabId
                          )
                          if (tab) window.api.reload(tab.id)
                        }
                      ],
                      ['恢复关闭的标签', () => window.api.restoreClosed()],
                      [
                        '收藏当前页',
                        () => {
                          const tab = browserState.tabs.find(
                            (t) => t.id === browserState.activeTabId
                          )
                          if (tab && !tab.isNewTab)
                            window.api.addBookmark(tab.url, tab.title, tab.favicon)
                        }
                      ],
                      ['显示/隐藏书签栏', () => handleToggleBookmarkBar()],
                      ['截图', () => window.api.screenshotOpen()],
                      ['快捷笔记', () => window.api.quickNoteToggle()],
                      ['休眠其他标签页', () => window.api.hibernationHibernateOthers()],
                      ['命令面板', () => window.api.commandPaletteToggle()],
                      ['打开数据目录', () => handleOpenUserDataFolder()],
                      [
                        '清除浏览数据',
                        () => {
                          requestConfirm(
                            '清除浏览数据？',
                            '将清空浏览历史和下载记录。书签和设置不受影响。',
                            '清除',
                            async () => {
                              if (!(await window.api.clearHistory()).success) {
                                showToast('历史记录未清除，请检查本地存储后重试', 'error')
                                return
                              }
                              setHistoryCount(0)
                              try {
                                await window.api.clearDownloads()
                              } catch {
                                showToast('历史已清除，下载记录未清除，请重试', 'error')
                                return
                              }
                              const freshState = await window.api.getBrowserState()
                              setBrowserState(freshState)
                              showToast('已清除')
                            },
                            '取消'
                          )
                        }
                      ],
                      ['设置默认浏览器', () => window.api.setDefaultBrowser()]
                    ].map(([label, action]) => (
                      <button
                        key={label as string}
                        onClick={() => {
                          Promise.resolve((action as () => unknown)()).catch(reportUIError)
                        }}
                      >
                        {label as string}
                      </button>
                    ))}
                  </div>
                </>
              )}
              <div className="panel-footer settings-danger-zone">
                <div className="settings-copy">
                  <span>危险区 · 恢复默认设置</span>
                  <p>把所有设置恢复成出厂状态。书签和历史不受影响。</p>
                </div>
                <button className="panel-action-btn" onClick={handleResetSettings}>
                  恢复默认
                </button>
              </div>
            </>
          )}
        </div>
      </div>
    </>
  )
}
