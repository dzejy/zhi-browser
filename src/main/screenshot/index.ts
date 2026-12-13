import { canCall, registerAppRenderer, rendererArgsFor } from '../trusted-renderer'
import { ipcMain } from '../ipc-transport'
import { app, BrowserWindow, clipboard, ClipboardItem, nativeImage, dialog, screen } from 'electron'
import { join } from 'path'
import * as path from 'path'
import * as fs from 'fs'
import { randomUUID } from 'crypto'
import { is } from '@electron-toolkit/utils'
import { captureFullScreen, withCaptureTimeout } from './capture'
import { captureLongPage, MAX_CAPTURE_EDGE, MAX_CAPTURE_PIXELS } from './longCapture'
import type { LongCaptureSlice } from './longCapture'
import type { ScreenshotData } from './types'
import { createPinWindow, getPinImageData } from './pinWindow'

let askImage: ((wc: Electron.WebContents, image: Electron.NativeImage) => boolean) | undefined
let captureOrigin:
  | { wc: Electron.WebContents; frame: Electron.WebFrameMain; url: string }
  | undefined
let captureWindow: BrowserWindow | null = null
let getActiveWebContentsRef: (() => Electron.WebContents | null) | null = null
let latestScreenshotSource: ScreenshotData | null = null
let longCaptureRunning = false
let opening: Promise<boolean> | null = null

async function stitchLongCaptureSlices(slices: LongCaptureSlice[]): Promise<string> {
  if (slices.length === 0) throw new Error('no-slices')

  const stitchWindow = new BrowserWindow({
    show: false,
    width: 800,
    height: 600,
    webPreferences: {
      sandbox: true,
      contextIsolation: true
    }
  })

  try {
    await stitchWindow.loadURL('data:text/html,<html><body></body></html>')
    const script = `
      (async () => {
        const slices = ${JSON.stringify(slices)}
        const loadImage = (slice) => new Promise((resolve, reject) => {
          const img = new Image()
          img.onload = () => resolve(img)
          img.onerror = reject
          img.src = slice.dataUrl
        })
        const first = await loadImage(slices[0])
        const width = first.naturalWidth
        const scale = first.naturalHeight / slices[0].height
        const last = slices[slices.length - 1]
        const height = Math.round((last.scrollY + last.height) * scale)
        if (!width || !height || width > ${MAX_CAPTURE_EDGE} || height > ${MAX_CAPTURE_EDGE} ||
            width * height > ${MAX_CAPTURE_PIXELS}) throw new Error('网页尺寸过大，无法生成长截图')
        const canvas = document.createElement('canvas')
        canvas.width = width
        canvas.height = height
        const ctx = canvas.getContext('2d')
        let bottom = 0
        for (let i = 0; i < slices.length; i++) {
          const image = i === 0 ? first : await loadImage(slices[i])
          if (image.naturalWidth !== width || image.naturalHeight !== first.naturalHeight) throw new Error('截图尺寸已变化')
          const top = Math.round(slices[i].scrollY * scale)
          const crop = Math.max(0, bottom - top)
          const rows = image.naturalHeight - crop
          if (rows > 0) ctx.drawImage(image, 0, crop, width, rows, 0, top + crop, width, rows)
          bottom = top + image.naturalHeight
        }
        return canvas.toDataURL('image/png')
      })()
    `
    return await withCaptureTimeout(stitchWindow.webContents.executeJavaScript(script, true), 15000)
  } finally {
    if (!stitchWindow.isDestroyed()) stitchWindow.close()
  }
}

export async function captureLongScreenshotToClipboard(
  wc: Electron.WebContents | null
): Promise<{ success: boolean; error?: string; slices?: LongCaptureSlice[]; dataUrl?: string }> {
  if (!wc) return { success: false, error: '请打开网页后再使用长截图' }
  if (longCaptureRunning) return { success: false, error: '长截图正在进行' }
  if (wc.isDestroyed() || wc.isLoadingMainFrame()) return { success: false, error: '网页尚未就绪' }
  longCaptureRunning = true
  let navigated = false
  const navigation = (_e: unknown, _url: string, inPage: boolean, mainFrame: boolean): void => {
    if (mainFrame && !inPage) navigated = true
  }
  const isCurrent = (): boolean =>
    !navigated && !wc.isDestroyed() && getActiveWebContentsRef?.() === wc
  wc.on('did-start-navigation', navigation)
  try {
    const slices = await captureLongPage(wc, isCurrent)
    if (!isCurrent()) throw new Error('网页已切换，长截图已取消')
    const dataUrl = await stitchLongCaptureSlices(slices)
    if (!isCurrent()) throw new Error('网页已切换，长截图已取消')
    const image = nativeImage.createFromDataURL(dataUrl)
    if (image.isEmpty()) throw new Error('无法生成长截图')
    await clipboard.write([
      new ClipboardItem({
        'image/png': new Blob([new Uint8Array(image.toPNG())], { type: 'image/png' })
      })
    ])
    return { success: true, slices, dataUrl }
  } catch (e) {
    return { success: false, error: e instanceof Error ? e.message : '长截图失败，请重试' }
  } finally {
    wc.removeListener('did-start-navigation', navigation)
    longCaptureRunning = false
  }
}

export async function openScreenshotWindow(): Promise<boolean> {
  if (captureWindow && !captureWindow.isDestroyed()) {
    captureWindow.focus()
    return true
  }
  if (!opening)
    opening = createScreenshotWindow().finally(() => {
      opening = null
    })
  return opening
}

async function createScreenshotWindow(): Promise<boolean> {
  const wc = getActiveWebContentsRef?.()
  const origin = wc && !wc.isDestroyed() ? { wc, frame: wc.mainFrame, url: wc.getURL() } : undefined
  const data = await captureFullScreen(wc)
  if (!data) return false
  if (
    !askImage ||
    !origin ||
    wc?.isDestroyed() ||
    wc?.mainFrame !== origin.frame ||
    wc?.getURL() !== origin.url
  )
    data.canAsk = false
  captureOrigin = data.canAsk ? origin : undefined
  latestScreenshotSource = data

  const display = screen.getPrimaryDisplay()
  const { x, y, width, height } = display.bounds

  captureWindow = new BrowserWindow({
    x,
    y,
    width,
    height,
    frame: false,
    transparent: true,
    alwaysOnTop: true,
    skipTaskbar: true,
    resizable: false,
    movable: false,
    fullscreenable: false,
    hasShadow: false,
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      additionalArguments: rendererArgsFor('capture'),
      sandbox: true,
      contextIsolation: true
    }
  })
  registerAppRenderer(captureWindow.webContents, 'capture')

  captureWindow.setMenu(null)
  captureWindow.setAlwaysOnTop(true, 'screen-saver')

  captureWindow.on('closed', () => {
    captureWindow = null
    latestScreenshotSource = null
    captureOrigin = undefined
  })

  const window = captureWindow
  try {
    if (is.dev && process.env['ELECTRON_RENDERER_URL']) {
      await window.loadURL(`${process.env['ELECTRON_RENDERER_URL']}/#/screenshot`)
    } else {
      await window.loadFile(join(__dirname, '../renderer/index.html'), { hash: 'screenshot' })
    }
    if (window.isDestroyed()) return false
    window.webContents.send('screenshot:source', data)
    return true
  } catch {
    if (!window.isDestroyed()) window.destroy()
    return false
  }
}

export function registerScreenshotHandlers(
  getActiveWebContents: () => Electron.WebContents | null,
  prepareImage?: typeof askImage
): void {
  askImage = prepareImage
  getActiveWebContentsRef = getActiveWebContents

  ipcMain.handle('screenshot:open', async (event) => {
    return { success: canCall(event, 'screenshot:open') && (await openScreenshotWindow()) }
  })

  ipcMain.handle('screenshot:get-source', (event) =>
    canCall(event, 'screenshot:get-source') && event.sender === captureWindow?.webContents
      ? latestScreenshotSource
      : null
  )

  ipcMain.handle(
    'screenshot:complete',
    async (
      event,
      payload: {
        action: 'copy' | 'save' | 'pin' | 'ask'
        dataUrl: string
        rect?: { x: number; y: number; width: number; height: number }
      }
    ) => {
      if (
        !canCall(event, 'screenshot:complete') ||
        !captureWindow ||
        event.sender !== captureWindow.webContents
      )
        return { success: false }
      const { action, dataUrl, rect } = payload
      const image = nativeImage.createFromDataURL(dataUrl)
      if (image.isEmpty()) return { success: false, error: '截图图像无效，请重新选区' }
      try {
        if (action === 'copy') {
          await clipboard.write([
            new ClipboardItem({
              'image/png': new Blob([new Uint8Array(image.toPNG())], { type: 'image/png' })
            })
          ])
        } else if (action === 'save') {
          const fp = dialog.showSaveDialogSync({
            title: '保存截图',
            defaultPath: path.join(app.getPath('pictures'), `screenshot-${Date.now()}.png`),
            filters: [{ name: 'PNG', extensions: ['png'] }]
          })
          if (!fp) return { success: false, canceled: true }
          const temp = path.join(path.dirname(fp), '.' + randomUUID() + '.tmp')
          try {
            fs.writeFileSync(temp, image.toPNG(), { flag: 'wx', mode: 0o600 })
            fs.renameSync(temp, fp)
          } finally {
            try {
              fs.rmSync(temp, { force: true })
            } catch {
              /* best-effort cleanup */
            }
          }
        } else if (action === 'ask') {
          const source = captureOrigin
          if (
            !source ||
            source.wc.isDestroyed() ||
            getActiveWebContents() !== source.wc ||
            source.wc.getURL() !== source.url ||
            source.wc.mainFrame !== source.frame ||
            !askImage?.(source.wc, image)
          )
            return { success: false, error: '页面已切换、AI 未配置或截图来源不可用' }
        } else if (action === 'pin' && rect) {
          createPinWindow({ dataUrl, ...rect })
        } else return { success: false, error: '无效的截图操作' }
      } catch {
        return { success: false, error: '截图操作失败，请检查保存位置或稍后重试' }
      }
      if (captureWindow && !captureWindow.isDestroyed()) {
        captureWindow.close()
      }
      return { success: true }
    }
  )

  ipcMain.handle('screenshot:cancel', (event) => {
    if (!canCall(event, 'screenshot:cancel') || event.sender !== captureWindow?.webContents)
      return { success: false }
    if (captureWindow && !captureWindow.isDestroyed()) {
      captureWindow.close()
    }
    return { success: true }
  })

  ipcMain.handle('screenshot:long-capture', async (event) => {
    if (!canCall(event, 'screenshot:long-capture')) return { success: false }
    const wc = getActiveWebContents()
    return captureLongScreenshotToClipboard(wc)
  })

  ipcMain.handle('pin-image:close', (e) => {
    if (!canCall(e, 'pin-image:close') || !getPinImageData(e.sender.id)) return { success: false }
    const win = BrowserWindow.fromWebContents(e.sender)
    if (win && !win.isDestroyed()) win.close()
    return { success: true }
  })

  ipcMain.handle('pin-image:get-data', (e) =>
    canCall(e, 'pin-image:get-data') ? getPinImageData(e.sender.id) : null
  )
}
