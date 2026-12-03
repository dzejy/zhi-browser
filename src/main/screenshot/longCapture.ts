import type { WebContents } from 'electron'
import { withCaptureTimeout } from './capture'

export interface LongCaptureSlice {
  dataUrl: string
  scrollY: number
  height: number
}

// Keep decoded canvas data within about 128 MiB even on long or high-DPI pages.
export const MAX_CAPTURE_PIXELS = 32 * 1024 * 1024
export const MAX_CAPTURE_EDGE = 32767
const MAX_SLICES = 64

export async function captureLongPage(wc: WebContents, isActive: () => boolean): Promise<LongCaptureSlice[]> {
  const frame = wc.mainFrame
  const read = (script: string): Promise<unknown> => withCaptureTimeout(frame.executeJavaScript(script), 3000)
  let navigated = false
  const navigation = (_e: unknown, _url: string, inPage: boolean, mainFrame: boolean): void => {
    if (!inPage && mainFrame) navigated = true
  }
  wc.on('did-start-navigation', navigation)
  const sameDocument = (): boolean => !navigated && !wc.isDestroyed() && wc.mainFrame === frame
  const check = (): void => {
    if (!sameDocument() || !isActive()) throw new Error('网页已切换，长截图已取消')
  }
  let start: { x: number; y: number } | undefined
  try {
    check()
    const dims = await read('({ x: scrollX, y: scrollY, width: innerWidth, viewport: innerHeight, total: Math.max(innerHeight, document.scrollingElement.scrollHeight), scale: devicePixelRatio })') as {
      x: number; y: number; width: number; viewport: number; total: number; scale: number
    }
    const { width, viewport, total, scale } = dims
    if (![width, viewport, total, scale].every(n => Number.isFinite(n) && n > 0) ||
      ![dims.x, dims.y].every(Number.isFinite) || Math.ceil(total / viewport) > MAX_SLICES ||
      total * scale > MAX_CAPTURE_EDGE || width * scale > MAX_CAPTURE_EDGE ||
      width * total * scale * scale > MAX_CAPTURE_PIXELS) throw new Error('网页尺寸过大，无法生成长截图')
    const slices: LongCaptureSlice[] = []
    start = { x: dims.x, y: dims.y }
    for (let offset = 0; offset < total; offset += viewport) {
      check()
      const targetY = Math.min(offset, total - viewport)
      await read(`window.scrollTo({ left: 0, top: ${targetY}, behavior: 'instant' })`)
      await new Promise(resolve => setTimeout(resolve, 150))
      check()
      const position = await read('({ y: scrollY, viewport: innerHeight, width: innerWidth })') as {
        y: number; viewport: number; width: number
      }
      if (Math.abs(position.y - targetY) > 1 || position.viewport !== viewport || position.width !== width) {
        throw new Error('网页布局已变化，请重试长截图')
      }
      const image = await withCaptureTimeout(wc.capturePage(), 3000)
      check()
      if (image.isEmpty()) throw new Error('无法读取网页图像')
      slices.push({ dataUrl: image.toDataURL(), scrollY: targetY, height: viewport })
    }
    return slices
  } finally {
    wc.removeListener('did-start-navigation', navigation)
    if (start && sameDocument()) {
      await read(`window.scrollTo({ left: ${start.x}, top: ${start.y}, behavior: 'instant' })`).catch(() => {})
    }
  }
}
