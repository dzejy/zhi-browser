import { randomUUID } from 'node:crypto'
import type { WebContents } from 'electron'
import {
  buildBatchPrompt,
  buildTranslateBatches,
  normalizeTranslateSegments,
  parseNumberedTranslation,
  type TranslatePageSegment
} from './batcher'
import {
  createTranslateCollectScript,
  createTranslateRemoveScript,
  createTranslateApplyScript
} from './inject'
import { translateText } from './translateText'

const TRANSLATE_CONCURRENCY = 3

const jobs = new WeakMap<WebContents, AbortController>()

export async function translatePage(webContents: WebContents): Promise<void> {
  if (webContents.isDestroyed() || jobs.has(webContents)) return
  const runId = randomUUID()
  const controller = new AbortController()
  const { signal } = controller
  const abort = (): void => controller.abort()
  const onNavigation = (
    _event: Electron.Event,
    _url: string,
    inPlace: boolean,
    main: boolean
  ): void => {
    if (main && !inPlace) abort()
  }
  jobs.set(webContents, controller)
  webContents.once('destroyed', abort)
  webContents.on('did-start-navigation', onNavigation)
  try {
    const result = await webContents.executeJavaScript(createTranslateCollectScript(runId), true)
    const batches = buildTranslateBatches(normalizeTranslateSegments(result))
    let index = 0
    async function worker(): Promise<void> {
      while (index < batches.length && !signal.aborted) {
        const batch = batches[index++]
        let translations: string[] = []
        try {
          const response = await translateText(buildBatchPrompt(batch), '简体中文', signal)
          translations = parseNumberedTranslation(response, batch.length)
        } catch {
          // Keep failures local to this batch; other paragraphs can still finish.
        }
        for (const [position, segment] of batch.entries()) {
          if (signal.aborted) return
          await applyTranslation(webContents, segment, translations[position] || '⚠ 翻译失败')
        }
      }
    }
    await Promise.all(
      Array.from({ length: Math.min(TRANSLATE_CONCURRENCY, batches.length) }, worker)
    )
  } finally {
    webContents.removeListener('destroyed', abort)
    webContents.removeListener('did-start-navigation', onNavigation)
    if (jobs.get(webContents) === controller) jobs.delete(webContents)
    if (signal.aborted && !webContents.isDestroyed()) {
      await webContents.executeJavaScript(createTranslateRemoveScript(runId)).catch(() => {})
    }
  }
}

export function cancelTranslation(webContents: WebContents): void {
  jobs.get(webContents)?.abort()
  jobs.delete(webContents)
}

export async function removePageTranslation(webContents: WebContents): Promise<void> {
  cancelTranslation(webContents)
  if (!webContents.isDestroyed())
    await webContents.executeJavaScript(createTranslateRemoveScript(), true)
}

async function applyTranslation(
  webContents: WebContents,
  segment: TranslatePageSegment,
  translated: string
): Promise<void> {
  if (webContents.isDestroyed()) return
  await webContents
    .executeJavaScript(createTranslateApplyScript(segment.id, translated), true)
    .catch(() => {
      /* page may be unavailable */
    })
}
