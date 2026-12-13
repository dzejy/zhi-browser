import { useEffect, useState } from 'react'
import type { Layout } from '../../../shared/personalization'
import {
  ruleKinds,
  validRouteTarget,
  ruleOverlap,
  ruleLimits,
  validateRule,
  downloadKind,
  type RuleState,
  type Rule,
  type RuleKind
} from '../../../shared/rules'

const initial = (kind: RuleKind = 'zoom'): Rule => ({
  id: crypto.randomUUID(),
  kind,
  match: '',
  enabled: true,
  value: String(
    ruleLimits[kind]?.[2] ?? (kind === 'completed' ? 'notify' : kind === 'route' ? 'DIRECT' : '')
  )
})
function describe(rule: Rule): string {
  const value =
    rule.kind === 'completed'
      ? rule.value === 'notify'
        ? '通知'
        : '定位文件'
      : rule.kind === 'script'
        ? ''
        : rule.value
  return ruleKinds[rule.kind] + (value ? ' · ' + value + (ruleLimits[rule.kind]?.[3] ?? '') : '')
}

export default function RulesCenter({ layouts }: { layouts: Layout[] }): React.JSX.Element {
  const [state, setState] = useState<RuleState>()
  const [draft, setDraft] = useState<Rule>()
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState('')
  const [consent, setConsent] = useState(false)
  const [groups, setGroups] = useState<string[]>([])
  useEffect(() => {
    if (draft?.kind !== 'route') return
    let ignore = false
    setGroups([])
    window.api
      .proxyGetGroups()
      .then((items) => {
        if (!ignore)
          setGroups(
            items
              .map((group) => group.name)
              .filter((name) => validRouteTarget(name) && !['DIRECT', 'REJECT'].includes(name))
          )
      })
      .catch(() => {
        if (!ignore) setNotice('无法获取代理组')
      })
    return () => {
      ignore = true
    }
  }, [draft?.kind])
  const [workspaces, setWorkspaces] = useState<{ id: string; name: string }[]>([])
  const [scripts, setScripts] = useState<{ id: string; name: string }[]>([])
  useEffect(() => {
    let ignore = false
    Promise.all([
      window.api.rulesList(),
      window.api.workspaceGetAll(),
      window.api.userscriptGetAll()
    ])
      .then(([result, ws, list]) => {
        if (ignore) return
        setState(result)
        setWorkspaces(ws)
        setScripts(list.filter((x) => x.enabled).map((x) => ({ id: x.id, name: x.meta.name })))
      })
      .catch(() => setNotice('读取失败，请重新打开规则中心'))
    return () => {
      ignore = true
    }
  }, [])
  if (!state) return <p role="status">{notice || '读取规则…'}</p>
  const { book, logs } = state
  const items = book.items
  async function perform(operation: () => Promise<RuleState | null>, message = ''): Promise<void> {
    if (busy) return
    setBusy(true)
    setNotice('')
    try {
      const result = await operation()
      if (result) {
        setState(result)
        setNotice(message)
        setDraft(undefined)
      }
    } catch (error) {
      setNotice(String(error).replace(/^.*Error: /, ''))
    } finally {
      setBusy(false)
    }
  }
  const save = (next: Rule[], paused = book.paused): void => {
    void perform(() => window.api.rulesSave({ ...book, paused, items: next }), '更改已保存')
  }
  const move = (i: number, by: number): void => {
    const next = items.slice()
    const [item] = next.splice(i, 1)
    next.splice(i + by, 0, item)
    save(next)
  }
  const edit = (rule: Rule): void => {
    setNotice('')
    setDraft(rule)
    setConsent(false)
  }
  const apply = (rule: Rule): void => {
    try {
      const checked = validateRule(rule)
      save(
        items.some((r) => r.id === rule.id)
          ? items.map((r) => (r.id === rule.id ? checked : r))
          : [...items, checked]
      )
    } catch (e) {
      setNotice((e as Error).message)
    }
  }
  const limits = draft && ruleLimits[draft.kind]
  const names = (list: { id: string; name: string }[], id: string): string =>
    list.find((i) => i.id === id)?.name ?? id
  return (
    <section className="rule-center" aria-label="个人规则">
      <h4 className="settings-group-title">个人规则</h4>
      <p>同一操作优先执行靠前的匹配项。网页规则仅对普通页面生效。网络策略适用于所有窗口。</p>
      {state.error && <p role="alert">{state.error}</p>}
      <fieldset disabled={busy}>
        {!draft && (
          <div className="sl-line">
            <button onClick={() => edit(initial())}>新建规则</button>
            <button aria-pressed={book.paused} onClick={() => save(items, !book.paused)}>
              {book.paused ? '恢复执行' : '暂停全部'}
            </button>
            <button
              onClick={() =>
                void perform(
                  () => window.api.rulesImport(),
                  '已合并新规则，默认关闭，重复编号已跳过'
                )
              }
            >
              导入
            </button>
            <button
              onClick={() =>
                void perform(
                  async () => ((await window.api.rulesExport()) ? state : null),
                  '规则已导出'
                )
              }
            >
              导出
            </button>
          </div>
        )}
        {draft && (
          <div className="rule-form">
            <label>
              操作
              <select
                value={draft.kind}
                onChange={(e) => {
                  const next = initial(e.target.value as RuleKind)
                  edit({ ...next, id: draft.id, enabled: draft.enabled })
                }}
              >
                {Object.entries(ruleKinds).map(([k, name]) => (
                  <option key={k} value={k}>
                    {name}
                  </option>
                ))}
              </select>
            </label>
            {draft.kind === 'workspace' ? (
              <>
                <label>
                  工作区
                  <select
                    value={draft.match}
                    onChange={(e) => setDraft({ ...draft, match: e.target.value })}
                  >
                    <option value="">选择工作区</option>
                    {workspaces.map((ws) => (
                      <option key={ws.id} value={ws.id}>
                        {ws.name}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  工具布局
                  <select
                    value={draft.value}
                    onChange={(e) => setDraft({ ...draft, value: e.target.value })}
                  >
                    <option value="">选择布局</option>
                    {layouts.map((l) => (
                      <option key={l.name}>{l.name}</option>
                    ))}
                  </select>
                </label>
              </>
            ) : (
              <label>
                {downloadKind(draft.kind) ? '扩展名' : '域名'}
                <input
                  value={draft.match}
                  onChange={(e) => {
                    setConsent(false)
                    setDraft({ ...draft, match: e.target.value })
                  }}
                  placeholder={
                    downloadKind(draft.kind)
                      ? 'pdf 或 zip,7z,rar'
                      : draft.kind === 'translate'
                        ? 'docs.example.com'
                        : 'example.com 或 *.example.com'
                  }
                />
              </label>
            )}
            {limits && (
              <label>
                {ruleKinds[draft.kind]} · {limits[3]}
                <input
                  type="number"
                  min={limits[0]}
                  max={limits[1]}
                  step={draft.kind === 'rate' ? 0.25 : 1}
                  value={draft.value}
                  onChange={(e) => setDraft({ ...draft, value: e.target.value })}
                />
              </label>
            )}
            {draft.kind === 'route' && (
              <>
                <label>
                  网络策略
                  <select
                    value={draft.value}
                    onChange={(e) => setDraft({ ...draft, value: e.target.value })}
                  >
                    <option value="DIRECT">直连</option>
                    <option value="REJECT">拒绝连接</option>
                    {groups.map((name) => (
                      <option key={name} value={name}>
                        代理组 · {name}
                      </option>
                    ))}
                    {draft.value && !['DIRECT', 'REJECT', ...groups].includes(draft.value) && (
                      <option value={draft.value} disabled>
                        待确认 · {draft.value}
                      </option>
                    )}
                  </select>
                </label>
                <p>
                  开启代理后，普通和无痕窗口的新连接均生效。浏览器直连列表优先，其次是这些规则，最后是订阅规则。开启代理后可选择代理组。
                </p>
              </>
            )}
            {draft.kind === 'translate' && (
              <label className="rule-consent">
                <input
                  type="checkbox"
                  checked={consent}
                  onChange={(e) => setConsent(e.target.checked)}
                />
                允许在前台打开此域名时，将可见正文发送到配置的 AI 服务进行翻译。可能产生费用。
              </label>
            )}
            {(draft.kind === 'font' || draft.kind === 'hide') && (
              <label>
                {draft.kind === 'font' ? '字体名称' : '元素选择器'}
                <input
                  value={draft.value}
                  placeholder={draft.kind === 'font' ? 'Microsoft YaHei' : '.banner, #advert'}
                  onChange={(e) => setDraft({ ...draft, value: e.target.value })}
                />
              </label>
            )}
            {draft.kind === 'folder' && (
              <div className="sl-line">
                <button
                  onClick={() =>
                    void window.api
                      .selectDownloadPath()
                      .then((value) => {
                        if (value) setDraft({ ...draft, value })
                      })
                      .catch(() => setNotice('未能选择目录'))
                  }
                >
                  选择保存目录
                </button>
                <span title={draft.value}>{draft.value || '尚未选择'}</span>
              </div>
            )}
            {draft.kind === 'completed' && (
              <label>
                完成动作
                <select
                  value={draft.value}
                  onChange={(e) => setDraft({ ...draft, value: e.target.value })}
                >
                  <option value="notify">系统通知</option>
                  <option value="reveal">定位到所在文件夹</option>
                </select>
              </label>
            )}
            {draft.kind === 'script' && (
              <>
                <label>
                  已启用的用户脚本
                  <select
                    value={draft.value}
                    onChange={(e) => setDraft({ ...draft, value: e.target.value })}
                  >
                    <option value="">选择脚本</option>
                    {scripts.map((x) => (
                      <option key={x.id} value={x.id}>
                        {x.name}
                      </option>
                    ))}
                  </select>
                </label>
                <p>
                  仅在指定站点且符合脚本原有条件时运行。暂停全部会暂停受限脚本，关闭或删除最后一条限制会恢复脚本原有范围。
                </p>
              </>
            )}
            <div className="sl-line">
              <button
                disabled={draft.kind === 'translate' && !consent}
                onClick={() => apply(draft)}
              >
                保存规则
              </button>
              <button
                onClick={() => {
                  setDraft(undefined)
                  setNotice('')
                }}
              >
                取消
              </button>
            </div>
          </div>
        )}
        {notice && <p role="status">{notice}</p>}
        {!draft && !items.length && (
          <p className="sl-empty">还没有规则。可以先试试给常用网站单独设置缩放。</p>
        )}
        {!draft &&
          items.map((rule, i) => {
            const earlier = items.slice(0, i).findIndex((other) => ruleOverlap(other, rule))
            return (
              <article key={rule.id} className="rule-item">
                <label>
                  <input
                    type="checkbox"
                    role="switch"
                    checked={rule.enabled}
                    onChange={() => {
                      const next = { ...rule, enabled: !rule.enabled }
                      if (next.kind === 'translate' && next.enabled) edit(next)
                      else apply(next)
                    }}
                  />
                  <span>
                    {i + 1}. {describe(rule)}
                  </span>
                </label>
                <p>
                  {rule.kind === 'workspace' ? names(workspaces, rule.match) : rule.match}
                  {rule.kind === 'script' ? ' · ' + names(scripts, rule.value) : ''}
                </p>
                {earlier >= 0 && (
                  <p className="rule-conflict">
                    与第 {earlier + 1} 条部分重叠，匹配时优先执行前一条。
                  </p>
                )}
                <div className="sl-line">
                  <button onClick={() => edit(rule)}>编辑</button>
                  <button disabled={i === 0} onClick={() => move(i, -1)}>
                    上移
                  </button>
                  <button disabled={i === items.length - 1} onClick={() => move(i, 1)}>
                    下移
                  </button>
                  <button onClick={() => edit({ ...rule, id: crypto.randomUUID() })}>复制</button>
                  <button onClick={() => save(items.filter((r) => r.id !== rule.id))}>删除</button>
                </div>
              </article>
            )
          })}
        {!draft && (
          <details>
            <summary>本次运行记录 · 最多 100 条</summary>
            <div className="sl-line">
              <button onClick={() => void perform(() => window.api.rulesList())}>刷新记录</button>
              <button onClick={() => void perform(() => window.api.rulesClearLog())}>
                清空记录
              </button>
            </div>
            {logs.length === 0 && <p>尚无执行记录</p>}
            {logs.map((log, i) => (
              <p key={i}>
                {new Date(log.time).toLocaleTimeString()} · {ruleKinds[log.kind]} · {log.message}
              </p>
            ))}
          </details>
        )}
      </fieldset>
    </section>
  )
}
