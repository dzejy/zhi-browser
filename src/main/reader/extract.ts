import { readFileSync } from 'node:fs'
import type { WebContents } from 'electron'

export interface ReaderArticle {
  title: string
  content: string
  textContent: string
  excerpt: string
  byline: string
  siteName: string
  length: number
}

let readabilitySource: string | undefined
// Isolated from the website, the preload (999) and user scripts (1000+).
const READER_WORLD = 410

export async function extractArticle(
  page: WebContents,
  url: string
): Promise<(ReaderArticle & { timeOrigin: number }) | null> {
  readabilitySource ??= readFileSync(require.resolve('@mozilla/readability/Readability.js'), 'utf8')
  const code = `(() => {
    if (location.href !== ${JSON.stringify(url)}) return null
    ${readabilitySource}
    const clone = document.cloneNode(true)
    clone.querySelectorAll('.zhi-translate-block').forEach(element => element.remove())
    const article = new Readability(clone).parse()
    if (!article) return null
    return {
      timeOrigin: performance.timeOrigin,
      title: article.title || '', content: article.content || '',
      textContent: article.textContent || '', excerpt: article.excerpt || '',
      byline: article.byline || '', siteName: article.siteName || '', length: article.length || 0
    }
  })()`
  return page.executeJavaScriptInIsolatedWorld(READER_WORLD, [{ code }])
}
