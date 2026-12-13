import { useEffect, useRef, useState } from 'react'
import type { TabState } from '../../../shared/types'
import type { Personalization } from '../../../shared/personalization'

type Options = {
  tabs: TabState[]
  active: string
  prefs: Personalization
  expanded: boolean
  expand: (show: boolean) => void
  close: (id: string, event?: React.MouseEvent) => void
  toast: (message: string, tone?: 'success' | 'error') => void
}
interface TabAttributes {
  'data-tab-id': string
  'data-lifecycle': TabState['lifecycle']
  'data-selected'?: boolean
  'data-duplicate'?: boolean
  title: string
  onClick: (event: React.MouseEvent) => void
  onDoubleClick: (event: React.MouseEvent) => void
}
interface TabTools {
  attributes: (tab: TabState) => TabAttributes
  wheel: (event: React.WheelEvent) => void
  bar: React.ReactNode
  selected: TabState[]
}
export function useTabTools({
  tabs,
  active,
  prefs,
  expanded,
  expand,
  close,
  toast
}: Options): TabTools {
  const [ids, setIds] = useState<string[]>([])
  const anchor = useRef('')
  const lastScroll = useRef(0)
  const selected = expanded ? tabs.filter((tab) => ids.includes(tab.id)) : []
  const urls = new Set<string>()
  const duplicate = new Set<string>()
  if (prefs.detectDuplicates) {
    for (const tab of tabs) {
      if (!/^https?:/i.test(tab.url)) continue
      const key = (tab.isIncognito ? 'private:' : '') + tab.url
      if (urls.has(key)) duplicate.add(tab.id)
      urls.add(key)
    }
  }
  useEffect(() => {
    if (expanded && !selected.length) expand(false)
  }, [expanded, selected.length, expand])
  function onClick(id: string, e: React.MouseEvent): void {
    if (e.shiftKey || e.ctrlKey || e.metaKey) {
      e.preventDefault()
      const next = new Set(expanded ? selected.map((t) => t.id) : [])
      if (e.shiftKey) {
        const from = tabs.findIndex((t) => t.id === (expanded ? anchor.current : active))
        const to = tabs.findIndex((t) => t.id === id)
        if (from < 0) next.add(id)
        else tabs.slice(Math.min(from, to), Math.max(from, to) + 1).forEach((t) => next.add(t.id))
      } else {
        if (next.has(id)) next.delete(id)
        else next.add(id)
        anchor.current = id
      }
      setIds([...next])
      expand(next.size > 0)
    } else {
      if (expanded) expand(false)
      window.api.switchTab(id)
    }
  }
  function attributes(tab: TabState): TabAttributes {
    return {
      'data-tab-id': tab.id,
      'data-lifecycle': tab.lifecycle,
      'data-selected': (expanded && ids.includes(tab.id)) || undefined,
      'data-duplicate': duplicate.has(tab.id) || undefined,
      title: (tab.title || tab.url) + (duplicate.has(tab.id) ? ' · 已有相同网址' : ''),
      onClick: (event: React.MouseEvent) => onClick(tab.id, event),
      onDoubleClick: (event: React.MouseEvent) => {
        if (prefs.doubleClose && !event.ctrlKey && !event.metaKey && !event.shiftKey)
          close(tab.id, event)
      }
    }
  }
  function wheel(event: React.WheelEvent): void {
    if (
      !prefs.wheel ||
      event.ctrlKey ||
      event.shiftKey ||
      event.metaKey ||
      !event.deltaY ||
      tabs.length < 2 ||
      Math.abs(event.deltaX) > Math.abs(event.deltaY)
    )
      return
    const now = performance.now()
    if (lastScroll.current && now - lastScroll.current < 100) return
    lastScroll.current = now
    const index = tabs.findIndex((t) => t.id === active)
    window.api.switchTab(tabs[(index + Math.sign(event.deltaY) + tabs.length) % tabs.length].id)
  }
  const pin = !selected.every((t) => t.isPinned)
  const mute = !selected.every((t) => t.isMuted)
  async function apply(action: 'pin' | 'mute' | 'close' | 'sleep'): Promise<void> {
    expand(false)
    const results = await Promise.allSettled(
      selected.map(async (tab) => {
        switch (action) {
          case 'pin':
            if (tab.isPinned !== pin) window.api.togglePin(tab.id)
            break
          case 'mute':
            if (tab.isMuted !== mute) await window.api.toggleMuteTab(tab.id)
            break
          case 'close':
            if (prefs.protectPinned && tab.isPinned) return false
            window.api.closeTab(tab.id)
            break
          case 'sleep':
            if (tab.isHibernated) return true
            if (tab.isAudible || tab.id === active || tab.isNewTab || tab.isIncognito) return false
            return (await window.api.hibernationHibernateTab(tab.id)).success
        }
        return true
      })
    )
    const skipped = results.filter((r) => r.status === 'rejected' || !r.value).length
    if (skipped) toast('已跳过 ' + skipped + ' 个受保护或不适用的标签')
  }
  const bar = expanded && selected.length > 0 && (
    <div className="tab-batch" role="group" aria-label="批量操作">
      <strong>已选 {selected.length} 项</strong>
      <button onClick={() => setIds(tabs.map((t) => t.id))}>全选</button>
      <button onClick={() => void apply('pin')}>{pin ? '固定' : '取消固定'}</button>
      <button onClick={() => void apply('mute')}>{mute ? '静音' : '取消静音'}</button>
      <button onClick={() => void apply('sleep')}>休眠</button>
      {selected.length >= 2 &&
        selected.length <= 12 &&
        selected.every(
          (tab) =>
            !tab.isIncognito && !tab.isHibernated && !tab.isLoading && /^https?:/i.test(tab.url)
        ) && (
          <button
            onClick={() => {
              expand(false)
              void window.api.aiPrepareCompare(selected.map((tab) => tab.id)).then((ok) => {
                if (!ok) toast('页面不可用，请重新选择', 'error')
              })
            }}
          >
            AI 对比
          </button>
        )}
      <button onClick={() => void apply('close')}>关闭所选</button>
      <button onClick={() => expand(false)}>取消</button>
    </div>
  )
  return { attributes, wheel, bar, selected }
}
