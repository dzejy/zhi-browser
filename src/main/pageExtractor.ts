import type { WebContents } from 'electron'
import type { ExtractedPageContent } from '../shared/aiTypes'

import { visibleDocument } from './reader/inject'

function truncationScript(maxChars: number): string {
  const limit = Number.isFinite(maxChars)
    ? Math.max(1000, Math.min(100000, Math.floor(maxChars)))
    : 12000
  return `value => value.length > ${limit} ? value.slice(0, ${limit}) + '\\n\\n[内容已截断]' : value`
}

export async function extractPageContent(
  webContents: WebContents,
  maxChars: number
): Promise<ExtractedPageContent> {
  const extractScript = `
    (() => {
      const doc = ${visibleDocument}
      const truncate = ${truncationScript(maxChars)}
      const title = document.title || ''
      const url = location.href || ''

      let selection = ''
      try {
        selection = (doc.getSelection() || '').toString().trim()
      } catch {
        selection = ''
      }

      let text = ''
      try {
        const containers = doc.querySelectorAll('article, main, [role="main"]')
        if (containers.length > 0) {
          const parts = []
          for (const el of containers) {
            if (!el.parentElement?.closest('article, main, [role="main"]')) parts.push(el.innerText || '')
          }
          text = parts.join('\\n\\n')
        }

        if (!text || text.length < 100) {
          const clone = doc.body ? doc.body.cloneNode(true) : null
          if (clone) {
            const removes = clone.querySelectorAll(
              'script, style, noscript, nav, footer, header, aside, ' +
                '[role="navigation"], [role="banner"], [role="contentinfo"], ' +
                '.sidebar, .nav, .footer, .header, .menu, .ad, .ads, .advertisement'
            )
            removes.forEach((el) => el.remove())
            text = (clone.innerText || '').trim()
          }
        }
      } catch {
        text = (doc.body && doc.body.innerText) || ''
      }

      text = text.replace(/\\n{3,}/g, '\\n\\n').trim()
      return { title, url, text: truncate(text), selection: truncate(selection) }
    })()
  `

  try {
    const result = await webContents.executeJavaScript(extractScript, true)
    const title = typeof result?.title === 'string' ? result.title : ''
    const url = typeof result?.url === 'string' ? result.url : ''
    const selection = typeof result?.selection === 'string' ? result.selection : ''
    const text = typeof result?.text === 'string' ? result.text : ''

    return {
      title,
      url,
      text,
      selection,
      excerpt: text.slice(0, 500)
    }
  } catch {
    return { title: '', url: '', text: '', selection: '', excerpt: '' }
  }
}

export async function extractSelection(
  webContents: WebContents,
  maxChars: number
): Promise<string> {
  const script = `
    (() => {
      try {
        const doc = ${visibleDocument}
        const truncate = ${truncationScript(maxChars)}
        return truncate((doc.getSelection() || '').toString().trim())
      } catch {
        return ''
      }
    })()
  `

  try {
    const result = await webContents.executeJavaScript(script, true)
    return typeof result === 'string' ? result : ''
  } catch {
    return ''
  }
}
