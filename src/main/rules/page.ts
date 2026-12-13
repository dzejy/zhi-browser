import type { WebContents } from 'electron'
import { getRule, hostname, recordRule, enabledRules } from './store'
import { readArticle } from '../reader'
import { translatePage } from '../translate/orchestrator'
import { getPreferences } from '../settings'
import type { Rule } from '../../shared/rules'

interface PageTarget {
  active: () => boolean
  pin: () => void
  zoom: (factor: number) => void
  notify: () => void
}
const automaticZoom = new WeakSet<WebContents>()

export async function applyPageRules(wc: WebContents, target: PageTarget): Promise<void> {
  if (wc.isDestroyed() || (!automaticZoom.has(wc) && !enabledRules().length)) return
  const url = wc.getURL()
  const host = hostname(url)
  if (!host) return
  const frame = wc.mainFrame
  const current = (): boolean =>
    !wc.isDestroyed() && !wc.isLoadingMainFrame() && wc.mainFrame === frame && wc.getURL() === url
  if (!current()) return
  const zoom = getRule('zoom', host)
  if (zoom) {
    target.zoom(Number(zoom.value) / 100)
    automaticZoom.add(wc)
    recordRule(zoom)
  } else if (automaticZoom.delete(wc)) target.zoom(1)
  const pin = getRule('pin', host)
  if (pin) {
    target.pin()
    recordRule(pin)
  }
  // All values come through the same restrictive schema used by the import dialog.
  const run = async (
    rule: Rule | undefined,
    perform: (value: string) => Promise<unknown>
  ): Promise<void> => {
    if (!rule || !current() || rule.id !== getRule(rule.kind, host)?.id) return
    try {
      await perform(rule.value)
      if (current()) recordRule(rule)
    } catch {
      if (current()) recordRule(rule, '未能应用，页面或服务不可用', false)
    }
  }
  await run(getRule('hide', host), (value) =>
    wc.insertCSS(value + '{display:none!important}', { cssOrigin: 'user' })
  )
  await run(getRule('font', host), (value) =>
    wc.insertCSS(
      'body,article,main,p,li,blockquote,h1,h2,h3,h4{font-family:"' +
        value +
        '",sans-serif!important}',
      { cssOrigin: 'user' }
    )
  )
  for (const kind of ['volume', 'rate'] as const) {
    await run(getRule(kind, host), (value) => {
      const property = kind === 'volume' ? 'volume' : 'playbackRate'
      const number = Number(value) / (kind === 'volume' ? 100 : 1)
      return wc.executeJavaScriptInIsolatedWorld(750, [
        {
          code: `(()=>{
        const seen=new WeakSet()
        function apply(el){
          if(seen.has(el))return
          seen.add(el)
          el.${property}=${number}
        }
        const check=root=>{
          if(root.nodeType!==1)return
          if(root.matches("video,audio"))apply(root)
          root.querySelectorAll("video,audio").forEach(apply)
        }
        check(document.documentElement)
        new MutationObserver(records=>{
          for (const change of records) for (const node of change.addedNodes) check(node)
        }).observe(document.documentElement,{childList:true,subtree:true})
      })()`
        }
      ])
    })
  }
  await run(getRule('reader', host), async () => {
    const result = await readArticle(() => (current() ? wc : null), target.notify, true)
    if (!result.success) throw new Error('页面不可读')
  })
  await run(getRule('translate', host), async () => {
    const ai = getPreferences().ai
    if (!target.active() || !ai.enabled || !ai.baseUrl) throw new Error('仅在前台启用翻译')
    await translatePage(wc)
    if (current()) target.notify()
  })
}
