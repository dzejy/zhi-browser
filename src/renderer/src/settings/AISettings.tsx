import type { BrowserSettings } from '../../../shared/types'
import type { AISearchMode } from '../../../shared/preferences'
import AIProfiles from './AIProfiles'

interface Props {
  settings: BrowserSettings
  handleUpdateSettings: (partial: { personal: { aiStream?: boolean; aiImages?: boolean } }) => void
  handleUpdateAISettings: (patch: Partial<BrowserSettings['ai']>) => void
  handleTestAIConnection: () => Promise<void>
}
export default function AISettings({
  settings,
  handleUpdateSettings,
  handleUpdateAISettings,
  handleTestAIConnection
}: Props): React.JSX.Element {
  return (
    <div className="ai-settings-section">
      <label className="settings-item">
        <div className="settings-item-info">
          <span className="settings-label">启用 AI 功能</span>
          <span className="settings-desc">控制 AI 请求和右键选中文字 AI 操作是否可用。</span>
        </div>
        <input
          type="checkbox"
          checked={settings.ai.enabled}
          onChange={(e) => handleUpdateAISettings({ enabled: e.target.checked })}
        />
      </label>
      <AIProfiles settings={settings} change={handleUpdateAISettings} />
      <label className="settings-item">
        <div className="settings-item-info">
          <span className="settings-label">允许截图输入</span>
          <span className="settings-desc">仅在确认预览后发送。文本模型可关闭此项。</span>
        </div>
        <input
          type="checkbox"
          checked={settings.personal.aiImages}
          onChange={(e) => handleUpdateSettings({ personal: { aiImages: e.target.checked } })}
        />
      </label>
      <label className="settings-item">
        <div className="settings-item-info">
          <span className="settings-label">流式显示回答</span>
          <span className="settings-desc">适用于支持 SSE 的服务，普通 JSON 响应也可显示。</span>
        </div>
        <input
          type="checkbox"
          checked={settings.personal.aiStream}
          onChange={(e) => handleUpdateSettings({ personal: { aiStream: e.target.checked } })}
        />
      </label>
      <div className="settings-item">
        <div className="settings-item-info">
          <label className="settings-label">Provider 名称</label>
          <span className="settings-desc">用于标记当前 OpenAI-compatible 服务。</span>
        </div>
        <input
          className="settings-input"
          aria-label="服务名称"
          key={`ai-provider-${settings.ai.providerName}`}
          type="text"
          defaultValue={settings.ai.providerName}
          placeholder="OpenAI Compatible"
          onBlur={(e) => {
            if (e.target.value !== settings.ai.providerName) {
              handleUpdateAISettings({ providerName: e.target.value })
            }
          }}
        />
      </div>
      <div className="settings-item">
        <div className="settings-item-info">
          <label className="settings-label">Base URL</label>
          <span className="settings-desc">使用兼容的 HTTPS 服务或本地地址。回环地址可免密钥。</span>
        </div>
        <input
          className="settings-input"
          aria-label="服务地址"
          key={`ai-base-url-${settings.ai.baseUrl}`}
          type="text"
          defaultValue={settings.ai.baseUrl}
          placeholder="https://api.openai.com/v1"
          onBlur={(e) => {
            if (e.target.value !== settings.ai.baseUrl) {
              const url = e.target.value.trim()
              e.target.value = settings.ai.baseUrl
              handleUpdateAISettings({ baseUrl: url })
            }
          }}
        />
      </div>
      <div className="settings-item">
        <div className="settings-item-info">
          <label className="settings-label">API Key</label>
          <span className="settings-desc">
            使用系统凭据保护在本机保存。更换服务来源后需重新输入。
          </span>
        </div>
        <input
          className="settings-input"
          type="password"
          aria-label="模型密钥"
          autoComplete="new-password"
          placeholder={settings.credentials.ai ? '已加密保存 · 输入替换' : 'sk-...'}
          onBlur={(e) => {
            if (e.target.value) handleUpdateAISettings({ apiKey: e.target.value })
            e.target.value = ''
          }}
        />
        {settings.credentials.ai && (
          <button
            type="button"
            className="settings-btn"
            onClick={() => handleUpdateAISettings({ apiKey: '' })}
          >
            清除密钥
          </button>
        )}
      </div>
      <div className="settings-item">
        <div className="settings-item-info">
          <label className="settings-label">模型名称</label>
          <span className="settings-desc">填写服务支持的 chat completions 模型。</span>
        </div>
        <input
          className="settings-input"
          aria-label="模型名称"
          key={`ai-model-${settings.ai.model}`}
          type="text"
          defaultValue={settings.ai.model}
          placeholder="gpt-4o-mini"
          onBlur={(e) => {
            if (e.target.value !== settings.ai.model) {
              handleUpdateAISettings({ model: e.target.value })
            }
          }}
        />
      </div>
      <div className="settings-item">
        <div className="settings-item-info">
          <label className="settings-label">Temperature</label>
          <span className="settings-desc">数值越低越稳定，范围 0 到 2。</span>
        </div>
        <input
          className="settings-input settings-input-narrow"
          type="number"
          min={0}
          max={2}
          step={0.1}
          key={settings.ai.temperature}
          defaultValue={settings.ai.temperature}
          aria-label="温度"
          onBlur={(e) => {
            const value = e.target.valueAsNumber
            e.target.value = String(settings.ai.temperature)
            if (
              Number.isFinite(value) &&
              value >= 0 &&
              value <= 2 &&
              value !== settings.ai.temperature
            ) {
              handleUpdateAISettings({ temperature: value })
            }
          }}
        />
      </div>
      <div className="settings-item">
        <div className="settings-item-info">
          <label className="settings-label">最大页面输入长度</label>
          <span className="settings-desc">长网页会在这个字符数后截断。</span>
        </div>
        <input
          className="settings-input settings-input-narrow"
          type="number"
          min={1000}
          max={100000}
          step={1000}
          key={settings.ai.maxInputChars}
          defaultValue={settings.ai.maxInputChars}
          aria-label="最大页面输入长度"
          onBlur={(e) => {
            const value = e.target.valueAsNumber
            e.target.value = String(settings.ai.maxInputChars)
            if (
              Number.isFinite(value) &&
              value >= 1000 &&
              value <= 100000 &&
              value !== settings.ai.maxInputChars
            ) {
              handleUpdateAISettings({ maxInputChars: value })
            }
          }}
        />
      </div>
      <div className="settings-item">
        <div className="settings-item-info">
          <label className="settings-label">联网搜索模式</label>
          <span className="settings-desc">
            请按当前服务支持的工具选择。DeepSeek 配置将跳过联网工具。
          </span>
        </div>
        <select
          className="settings-input"
          value={settings.ai.searchMode ?? 'none'}
          onChange={(e) => handleUpdateAISettings({ searchMode: e.target.value as AISearchMode })}
        >
          <option value="none">不使用联网搜索</option>
          <option value="xiaomi_web_search">小米 MiMo Web Search</option>
          <option value="gemini_google_search">Google Gemini Grounding</option>
        </select>
      </div>
      <div className="settings-item">
        <div className="settings-item-info">
          <label className="settings-label">连接测试</label>
          <span className="settings-desc">使用当前配置发送一次非流式测试请求。</span>
        </div>
        <button onClick={() => handleTestAIConnection().catch(() => undefined)}>测试连接</button>
      </div>
    </div>
  )
}
