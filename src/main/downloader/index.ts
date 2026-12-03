import { registerUIHandler } from '../trusted-renderer'
import { session, BaseWindow } from 'electron'
import { sendToDownloader, detectInstalledDownloaders } from './externalDownloader'
import { getPreferences } from '../settings'
import type { Preferences } from '../../shared/preferences'
import type { DownloaderType, DownloadTask, DownloadOptions } from './types'
import {
  initDownloadManager,
  startDownload,
  pauseDownload,
  resumeDownload,
  cancelDownload,
  removeTask,
  getTaskList,
  getTask,
  clearCompleted,
  openFile,
  openFolder,
  setProgressCallback
} from './download-manager'

export function registerDownloaderHandlers(): void {
  session.defaultSession.on('will-download', (event, item, webContents) => {
    const prefs = getPreferences()
    const downloaderPrefs = prefs.downloader

    if (!downloaderPrefs || !downloaderPrefs.enabled || downloaderPrefs.type === 'builtin') {
      return
    }

    const task: DownloadTask = {
      url: item.getURL(),
      filename: item.getFilename(),
      referer: webContents?.getURL() || ''
    }

    const handoff = sendToDownloader(
      downloaderPrefs.type as DownloaderType,
      {
        name: downloaderPrefs.type,
        enabled: true,
        path: downloaderPrefs.path
      },
      task
    )
    if (handoff.success) event.preventDefault()
  })

  registerUIHandler('downloader:send', async (task: DownloadTask) => {
    try {
      const prefs = getPreferences()
      const downloaderPrefs = prefs.downloader

      if (!downloaderPrefs || !downloaderPrefs.path || downloaderPrefs.type === 'builtin') {
        return { success: false, error: '未配置下载器' }
      }

      return sendToDownloader(
        downloaderPrefs.type as DownloaderType,
        {
          name: downloaderPrefs.type,
          enabled: true,
          path: downloaderPrefs.path
        },
        task
      )
    } catch (error) {
      return { success: false, error: String(error) }
    }
  })

  registerUIHandler('downloader:detect', async () => {
    try {
      return detectInstalledDownloaders()
    } catch {
      return {}
    }
  })

  registerUIHandler('downloader:getConfig', async () => {
    const prefs = getPreferences()
    return prefs.downloader || { enabled: false, type: 'builtin', path: '' }
  })
}

// 获取 preferences 的函数（由外部传入）
let getPrefs: () => Preferences
let mainWindowGetter: () => BaseWindow | null
let getWebContents: () => Electron.WebContents | null

export function registerBuiltinDownloaderHandlers(
  getPreferences: typeof getPrefs,
  getMainWindow: typeof mainWindowGetter,
  getWebContentsFn: typeof getWebContents
): void {
  getPrefs = getPreferences
  mainWindowGetter = getMainWindow
  getWebContents = getWebContentsFn

  initDownloadManager()

  // 设置进度回调 → 发送到渲染进程
  setProgressCallback((progress) => {
    const wc = getWebContents()
    if (wc && !wc.isDestroyed()) {
      wc.send('download:progress', progress)
    }
  })

  // 拦截浏览器默认下载
  session.defaultSession.on('will-download', (event, item, webContents) => {
    const prefs = getPrefs().downloader

    // 如果使用外部下载器，不走内置（已有逻辑处理）
    if (prefs.useExternalDownloader || prefs.type !== 'builtin') return

    // 如果内置下载器未启用，使用 Electron 默认行为
    if (!prefs.enabled) return

    const url = item.getURL()
    // Generated blobs and data URLs are only available to the originating Chromium session.
    if (!/^https?:\/\//i.test(url)) return
    const filename = item.getFilename()
    const referer = webContents?.getURL() || ''
    event.preventDefault()

    // 启动多线程下载
    startDownload(
      {
        url,
        filename,
        threads: prefs.defaultThreads,
        referer
      },
      mainWindowGetter()
    ).catch((err) => {
      console.error('内置下载器错误:', err)
    })
  })

  // IPC handlers
  registerUIHandler('builtin-download:start', async (options: DownloadOptions) => {
    try {
      const id = await startDownload(options, mainWindowGetter())
      return { success: true, id }
    } catch (err) {
      return { success: false, error: String(err) }
    }
  })

  registerUIHandler('builtin-download:pause', async (id: string) => {
    return { success: await pauseDownload(id) }
  })

  registerUIHandler('builtin-download:resume', async (id: string) => {
    return { success: await resumeDownload(id) }
  })

  registerUIHandler('builtin-download:cancel', async (id: string) => {
    return { success: await cancelDownload(id) }
  })

  registerUIHandler('builtin-download:remove', async (id: string) => {
    return { success: await removeTask(id) }
  })

  registerUIHandler('builtin-download:getList', () => {
    return getTaskList()
  })

  registerUIHandler('builtin-download:getTask', (id: string) => {
    return getTask(id)
  })

  registerUIHandler('builtin-download:clearCompleted', () => {
    clearCompleted()
    return { success: true }
  })

  registerUIHandler('builtin-download:openFile', (id: string) => {
    return { success: openFile(id) }
  })

  registerUIHandler('builtin-download:openFolder', (id: string) => {
    return { success: openFolder(id) }
  })
}
