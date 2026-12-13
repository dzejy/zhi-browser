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

      // Read visible text nodes rather than detached innerText, which can
      // expose hidden draft fields. Stop collecting as soon as the budget fills.
      const limit = ${Math.max(1000, Math.min(100000, Math.floor(maxChars) || 12000))}
      const omit='script,style,noscript,nav,footer,aside,form,textarea,select,input,button,[contenteditable],[hidden],[aria-hidden="true"],[role="navigation"],[role="banner"],[role="contentinfo"],.sidebar,.menu,.ad,.ads,.advertisement'
      const read = roots=>{
        let text=''
        let previous=null
        for(const root of roots){
          if(!root)continue
          const walker=doc.createTreeWalker(root,NodeFilter.SHOW_TEXT)
          let node
          while((node=walker.nextNode()) && text.length<=limit) {
            const el=node.parentElement
            const value=node.textContent.trim()
            if(!value||!el||el.closest(omit)||!el.getClientRects().length||doc.defaultView.getComputedStyle(el).visibility==='hidden')continue
            const line=el.closest('p,li,div,pre,h1,h2,h3,h4,tr,section')
            text+=(line===previous?' ':'\\n')+value.slice(0,limit+1)
            previous=line
          }
          if(text.length>limit)break
        }
        return text.trim()
      }
      const selector='article, main, [role="main"]'
      const roots=[...doc.querySelectorAll(selector)].filter(el=>!el.parentElement?.closest(selector))
      let text=read(roots)
      if(text.length<100)text=read([doc.body])
      text = text.replace(/\\n{3,}/g, '\\n\\n').trim()
      return { title, url, text: truncate(text), selection: truncate(selection) }
    })()
  `

  try {
    const result = await webContents.executeJavaScriptInIsolatedWorld(751, [
      { code: extractScript }
    ])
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
    const result = await webContents.executeJavaScriptInIsolatedWorld(751, [{ code: script }])
    return typeof result === 'string' ? result : ''
  } catch {
    return ''
  }
}
