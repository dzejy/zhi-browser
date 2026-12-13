import { ipcMain } from '../ipc-transport'
import type { IpcMainEvent, WebContents, WebFrameMain } from 'electron'
import { randomUUID } from 'crypto'
import { addPassword, getAllPasswords, getPassword, updatePassword } from '../passwords/store'
import { isTrustedUIEvent } from '../trusted-renderer'
import { PASSWORD_DETECTOR_SCRIPT } from './detector'
import { performAutofill } from './autofill'

interface PageTarget {
  wc: WebContents
  active: () => boolean
  fill?: { origin: string; frame: WebFrameMain; ids: Set<string> }
}

interface DetectedPassword {
  url: string
  username: string
  password: string
  title: string
}

const pages = new Map<number, PageTarget>()
let savePrompt:
  | { saving?: boolean; token: string; page: PageTarget; data: DetectedPassword; createdAt: number }
  | undefined
let expiry: ReturnType<typeof setTimeout> | undefined
let sendPromptToUi: (channel: string, payload: unknown) => void = () => {}

function originOf(url: string): string | undefined {
  try {
    const u = new URL(url)
    if (u.protocol === 'https:' || u.protocol === 'http:') return u.origin
  } catch {
    /* unsupported document */
  }
  return undefined
}

function clearSavePrompt(): void {
  savePrompt = undefined
  if (expiry) clearTimeout(expiry)
  expiry = undefined
}

function matchesOrigin(page: PageTarget, origin: string): boolean {
  return !page.wc.isDestroyed() && page.active() && originOf(page.wc.getURL()) === origin
}

// Accept form events only from the current top-level document of a bound, visible tab.
function formPage(event: IpcMainEvent, origin: string): PageTarget | undefined {
  const page = pages.get(event.sender.id)
  if (
    !page ||
    !matchesOrigin(page, origin) ||
    event.senderFrame !== page.wc.mainFrame ||
    originOf(event.senderFrame.url) !== origin
  )
    return undefined
  return page
}

function matchingEntries(origin: string): Array<{ id: string; username: string }> {
  return getAllPasswords()
    .filter((entry) => {
      // Older manually added entries may contain just a hostname. Treat those as HTTPS.
      const savedOrigin =
        originOf(entry.url) ||
        (/^[\w.-]+(?::\d+)?$/.test(entry.url) && originOf('https://' + entry.url))
      return savedOrigin === origin
    })
    .map(({ id, username }) => ({ id, username }))
}

export function bindPasswordDetection(wc: WebContents, active: () => boolean): void {
  const page: PageTarget = { wc, active }
  const id = wc.id
  pages.set(id, page)
  wc.on('did-start-navigation', (_event, url, inPage, mainFrame) => {
    if (!mainFrame || inPage) return
    page.fill = undefined
    if (savePrompt?.page === page && originOf(url) !== savePrompt.data.url) clearSavePrompt()
  })
  wc.on('did-finish-load', () => {
    if (originOf(wc.getURL())) wc.executeJavaScript(PASSWORD_DETECTOR_SCRIPT, true).catch(() => {})
  })
  wc.on('destroyed', () => {
    if (savePrompt?.page === page) clearSavePrompt()
    pages.delete(id)
  })
}

export function registerPasswordHandlers(
  sendPrompt?: (channel: string, payload: unknown) => void
): void {
  if (sendPrompt) sendPromptToUi = sendPrompt
  ipcMain.handle('password:auto-check', (event, url: string) => {
    const origin = originOf(url)
    if (!isTrustedUIEvent(event) || !origin) return []
    try {
      return matchingEntries(origin)
    } catch {
      return []
    }
  })

  ipcMain.on('password:detect', async (event, input: DetectedPassword) => {
    if (
      typeof input?.url !== 'string' ||
      typeof input.username !== 'string' ||
      typeof input.password !== 'string' ||
      !input.password
    )
      return
    const origin = originOf(input.url)
    const page = origin && formPage(event, origin)
    if (!origin || !page) return
    const username = input.username.trim()
    if (
      savePrompt?.page === page &&
      Date.now() - savePrompt.createdAt < 150 &&
      savePrompt.data.url === origin &&
      savePrompt.data.username === username &&
      savePrompt.data.password === input.password
    )
      return
    let existing: { id: string; username: string } | undefined
    try {
      existing = matchingEntries(origin).find((entry) => entry.username === username)
      if (existing && (await getPassword(existing.id)) === input.password) return
    } catch {
      /* An explicit save may replace an unreadable legacy credential. */
    }
    if (formPage(event, origin) !== page) return
    clearSavePrompt()
    const token = randomUUID()
    savePrompt = {
      token,
      page,
      createdAt: Date.now(),
      data: { url: origin, username, password: input.password, title: page.wc.getTitle() || origin }
    }
    expiry = setTimeout(clearSavePrompt, 30000)
    expiry.unref()
    sendPromptToUi('password:save-prompt', {
      token,
      url: origin,
      username,
      existing: Boolean(existing)
    })
  })

  ipcMain.handle('password:auto-save', async (event, token: string) => {
    const pending = savePrompt
    if (!isTrustedUIEvent(event) || !pending || pending.saving || pending.token !== token)
      return { success: false }
    if (!matchesOrigin(pending.page, pending.data.url)) {
      clearSavePrompt()
      return { success: false, error: '网页已切换，请重新提交登录表单' }
    }
    pending.saving = true
    try {
      const data = pending.data
      const existing = matchingEntries(data.url).find((entry) => entry.username === data.username)
      if (existing) await updatePassword(existing.id, { password: data.password })
      else await addPassword(data)
      if (savePrompt === pending) clearSavePrompt()
      return { success: true }
    } catch {
      pending.saving = false
      return { success: false, error: '密码未保存，请检查系统密码保护和本地存储后重试' }
    }
  })

  ipcMain.on('password:check-autofill', (event, url: string) => {
    const origin = originOf(url)
    const page = origin && formPage(event, origin)
    if (!origin || !page) return
    try {
      const entries = matchingEntries(origin)
      if (!entries.length) return
      page.fill = {
        origin,
        frame: page.wc.mainFrame,
        ids: new Set(entries.map((entry) => entry.id))
      }
      sendPromptToUi('password:fill-prompt', { url: origin, webContentsId: page.wc.id, entries })
    } catch {
      /* A temporarily unreadable password file must not interrupt the page. */
    }
  })

  ipcMain.handle('password:auto-fill', async (event, id: string, webContentsId: number) => {
    if (!isTrustedUIEvent(event)) return { success: false }
    const page = pages.get(webContentsId)
    const request = page?.fill
    if (
      !request ||
      !page ||
      !request.ids.has(id) ||
      !matchesOrigin(page, request.origin) ||
      request.frame !== page.wc.mainFrame ||
      page.wc.isLoadingMainFrame()
    )
      return { success: false }
    page.fill = undefined
    try {
      const entry = matchingEntries(request.origin).find((item) => item.id === id)
      if (!entry) return { success: false }
      const plain = await getPassword(id)
      if (
        !plain ||
        !matchesOrigin(page, request.origin) ||
        request.frame !== page.wc.mainFrame ||
        page.wc.isLoadingMainFrame()
      )
        return { success: false }
      const success = await performAutofill(request.frame, request.origin, entry.username, plain)
      return { success }
    } catch {
      return { success: false }
    }
  })
}
