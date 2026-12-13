import { ipcMain } from '../ipc-transport'
import type { WebContents } from 'electron'
import { extractArticle, type ReaderArticle } from './extract'
import { createReaderInjectScript, READER_EXIT_SCRIPT, visibleDocument } from './inject'
import { cancelTranslation, removePageTranslation } from '../translate/orchestrator'
import { canCall, isTrustedUIEvent } from '../trusted-renderer'

const unavailable = { reader: false, translating: false, available: false }

async function readModes(wc: WebContents | null): Promise<typeof unavailable> {
  if (!wc || wc.isDestroyed() || wc.isLoadingMainFrame()) return unavailable
  return wc
    .executeJavaScript(
      `(() => {
    const doc = ${visibleDocument}
    const article = doc.querySelector('article, [role="main"], main, .post-content, .article-content, .entry-content')
    let length = 0
    if (!article || article.innerText.length <= 200) {
      for (const p of doc.querySelectorAll('p')) {
        length += p.innerText.length
        if (length > 500) break
      }
    }
    return {
      reader: !!document.querySelector('dialog#zhi-reader-dialog[open]'),
      translating: !!doc.defaultView.__zhiTranslateActive,
      available: (article?.innerText.length || 0) > 200 || length > 500
    }
  })()`
    )
    .catch(() => unavailable)
}

export function registerReaderHandlers(
  getActive: () => WebContents | null,
  notify: () => void
): void {
  const read = (open: boolean): ReturnType<typeof readArticle> =>
    readArticle(getActive, notify, open)
  ipcMain.handle('reader:extract', (event) => isTrustedUIEvent(event) && read(false))
  ipcMain.handle('reader:enter', (event) => canCall(event, 'reader:enter') && read(true))
  ipcMain.handle('reader:exit', (event) => {
    const wc = getActive()
    return isTrustedUIEvent(event) && wc && !wc.isDestroyed()
      ? wc.executeJavaScript(READER_EXIT_SCRIPT).catch(() => false)
      : false
  })
  ipcMain.handle('reader:state', (event) =>
    isTrustedUIEvent(event) ? readModes(getActive()) : unavailable
  )
  ipcMain.handle(
    'reader:canExtract',
    async (event) => isTrustedUIEvent(event) && (await readModes(getActive())).available
  )
  ipcMain.on('reader:closed', (event) => {
    if (event.senderFrame !== event.sender.mainFrame) return
    cancelTranslation(event.sender)
    if (event.sender === getActive()) notify()
  })
}

export async function readArticle(
  getActive: () => WebContents | null,
  notify: () => void,
  open: boolean
): Promise<{ success: boolean; error?: string; article?: ReaderArticle }> {
  const wc = getActive()
  if (!wc || wc.isDestroyed()) return { success: false, error: '无活跃标签页' }
  const url = wc.getURL()
  const current = (): boolean =>
    !wc.isDestroyed() && !wc.isLoadingMainFrame() && getActive() === wc && wc.getURL() === url
  try {
    const extracted = await extractArticle(wc, url)
    if (!current()) return { success: false, error: '页面已切换' }
    if (!extracted || extracted.length < 500)
      return { success: false, error: '当前页面不适合阅读模式' }
    const { timeOrigin, ...article } = extracted
    if ((await wc.executeJavaScript('performance.timeOrigin')) !== timeOrigin || !current())
      return { success: false, error: '页面已切换' }
    if (open) {
      const state = await readModes(wc)
      if (state.reader) return { success: true, article }
      if (state.translating) await removePageTranslation(wc)
      if (
        !current() ||
        !(await wc.executeJavaScript(createReaderInjectScript(article, url, timeOrigin)))
      ) {
        return { success: false, error: '页面已切换或无法打开阅读模式' }
      }
      notify()
    }
    return { success: true, article }
  } catch (error) {
    return { success: false, error: String(error) }
  }
}
