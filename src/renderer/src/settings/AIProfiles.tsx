import { useEffect, useState } from 'react'
import { aiConfigured, type AIProfileSummary } from '../../../shared/aiTypes'
import type { BrowserSettings } from '../../../shared/types'

const templates = [
  ['OpenAI', 'https://api.openai.com/v1'],
  ['Gemini', 'https://generativelanguage.googleapis.com/v1beta/openai'],
  ['DeepSeek', 'https://api.deepseek.com/chat/completions'],
  ['Ollama · 本地', 'http://localhost:11434/v1']
] as const

export default function AIProfiles({
  settings,
  change
}: {
  settings: BrowserSettings
  change: (patch: Partial<BrowserSettings['ai']>) => void
}): React.JSX.Element {
  const [items, setItems] = useState<AIProfileSummary[]>([])
  const [name, setName] = useState('')
  const [template, setTemplate] = useState('')
  const [confirm, setConfirm] = useState('')
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState('')
  const [error, setError] = useState('')
  const selected = templates.find(([name]) => name === template)
  const valid = aiConfigured(settings.ai, settings.credentials.ai)
  useEffect(() => {
    let live = true
    void window.api
      .aiProfiles()
      .then((rows) => {
        if (live) setItems(rows)
      })
      .catch(() => {
        if (live) setError('无法读取已加密的模型配置，请检查系统凭据。')
      })
    return () => {
      live = false
    }
  }, [])
  async function action(op: () => Promise<void>): Promise<void> {
    if (busy) return
    setBusy(true)
    setNotice('')
    setError('')
    setConfirm('')
    try {
      await op()
    } catch (e) {
      setError(String(e).replace(/^.*Error: /, ''))
    } finally {
      setBusy(false)
    }
  }
  return (
    <details className="ai-profiles">
      <summary>切换模型配置 · {items.length}</summary>
      <p className="settings-desc">
        保存当前服务、密钥和请求选项的加密副本，仅此设备可用。切换时保留启用状态和笔记授权。
      </p>
      <fieldset disabled={busy}>
        {items.map((item) => (
          <div className="ai-profile-line" key={item.id}>
            <span title={item.name}>{item.name}</span>
            {confirm === item.id ? (
              <>
                <button onClick={() => setConfirm('')}>取消</button>
                <button
                  onClick={() =>
                    void action(async () => {
                      setItems(await window.api.aiDeleteProfile(item.id))
                      setNotice('已删除保存的副本，当前表单保持不变。')
                    })
                  }
                >
                  确认删除
                </button>
              </>
            ) : (
              <>
                <button
                  aria-label={'使用' + item.name}
                  onClick={() =>
                    void action(async () => {
                      await window.api.aiUseProfile(item.id)
                      setNotice('已切换到 ' + item.name)
                    })
                  }
                >
                  使用
                </button>
                <button aria-label={'删除' + item.name} onClick={() => setConfirm(item.id)}>
                  删除
                </button>
              </>
            )}
          </div>
        ))}
        <div className="ai-profile-line">
          <input
            aria-label="模型配置名称"
            maxLength={48}
            value={name}
            placeholder="配置名称"
            onChange={(e) => setName(e.target.value)}
          />
          <button
            disabled={!valid || !name.trim() || items.length >= 16}
            onClick={() =>
              void action(async () => {
                setItems(await window.api.aiSaveProfile(name.trim()))
                setName('')
                setNotice('已在本机加密保存')
              })
            }
          >
            保存当前配置
          </button>
        </div>
        {!valid && (
          <p className="settings-desc">
            填写服务地址、模型和所需的密钥后即可保存。最多保存 16 份。
          </p>
        )}
        <div className="ai-profile-line">
          <select
            aria-label="服务地址模板"
            value={template}
            onChange={(e) => setTemplate(e.target.value)}
          >
            <option value="">常用服务模板</option>
            {templates.map(([label]) => (
              <option key={label}>{label}</option>
            ))}
          </select>
          <button
            disabled={!selected}
            onClick={() => {
              if (!selected) return
              change({
                baseUrl: selected[1],
                providerName: selected[0],
                model: '',
                apiKey: '',
                searchMode: 'none'
              })
              setTemplate('')
              setError('')
              setNotice('')
            }}
          >
            应用模板
          </button>
        </div>
        {selected && (
          <p className="settings-desc">
            {selected[1]}
            <br />
            应用会清空当前表单的模型名和密钥。需要保留时请先保存当前配置。
          </p>
        )}
      </fieldset>
      {notice && <p role="status">{notice}</p>}
      {error && <p role="alert">{error}</p>}
    </details>
  )
}
