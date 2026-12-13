import type { WebContents } from 'electron'
import { visibleDocument } from '../reader/inject'

// Serialize the same document the reader shows. Do not collect form fields,
// hidden rows, editable drafts, or embedded frame contents.
export async function structuredText(
  wc: WebContents,
  kind: 'tables' | 'markdown',
  max: number
): Promise<string> {
  const extract = (doc: Document, tablesOnly: boolean, limit: number): string => {
    const result: string[] = []
    let budget = limit
    const skip =
      '[hidden],[aria-hidden="true"],[contenteditable],textarea,form,input,select,script,style,noscript,nav'
    function append(value: string): void {
      result.push(value.slice(0, budget))
      budget -= value.length + 2
    }
    const visible = (el: HTMLElement): boolean =>
      !!el.getClientRects().length &&
      !el.closest(skip) &&
      doc.defaultView?.getComputedStyle(el).visibility !== 'hidden'
    const plain = (el: HTMLElement): string => {
      if (!el.querySelector(skip)) return el.innerText.trim()
      const clone = el.cloneNode(true) as HTMLElement
      clone.querySelectorAll(skip).forEach((child) => child.remove())
      return (clone.textContent || '').trim()
    }
    const main = tablesOnly ? doc : doc.querySelector('article,main,[role="main"]') || doc.body
    if (!main) return ''
    const elements = main.querySelectorAll<HTMLElement>(
      tablesOnly ? 'table' : 'h1,h2,h3,h4,h5,h6,p,li,blockquote,pre,table'
    )
    for (const el of elements) {
      if (budget <= 0) break
      if (!visible(el) || el.parentElement?.closest('table,blockquote,li,pre')) continue
      const tag = el.tagName.toLowerCase()
      if (tag === 'table') {
        let n = 0
        for (const row of (el as HTMLTableElement).rows) {
          if (budget <= 0 || n >= 200) break
          if (!visible(row)) continue
          const cells = Array.from(row.cells)
            .filter(visible)
            .slice(0, 32)
            .map((cell) => plain(cell).slice(0, 1000).replace(/\s+/g, ' ').replaceAll('|', '\\|'))
          if (!cells.length) continue
          append('| ' + cells.join(' | ') + ' |')
          if (n++ === 0) append('| ' + cells.map(() => '---').join(' | ') + ' |')
        }
        if (budget > 0) append('')
        continue
      }
      const content = plain(el)
      if (!content) continue
      const prefix = /^h[1-6]$/.test(tag)
        ? '#'.repeat(Number(tag.slice(1))) + ' '
        : tag === 'li'
          ? '- '
          : tag === 'blockquote'
            ? '> '
            : ''
      append(tag === 'pre' ? '~~~\n' + content + '\n~~~\n' : prefix + content + '\n')
    }
    return result.join('\n').slice(0, limit).trim()
  }
  const limit = Math.max(1, Math.min(Math.floor(max), 100000))
  const code =
    '(' +
    extract.toString() +
    ')(' +
    visibleDocument +
    ',' +
    String(kind === 'tables') +
    ',' +
    limit +
    ')'
  const output = await wc.executeJavaScriptInIsolatedWorld(751, [{ code }])
  return typeof output === 'string' ? output.slice(0, limit) : ''
}
