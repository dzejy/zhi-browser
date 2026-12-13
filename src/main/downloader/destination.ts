import { app, Notification, shell } from 'electron'
import { basename, dirname, extname, isAbsolute, join } from 'node:path'
import { existsSync, mkdirSync, statSync } from 'node:fs'
import { getPreferences } from '../settings'
import { readJSON, writeJSON } from '../storage'
import { getRule, hostname, recordRule } from '../rules/store'

const lastFolders = 'download-sites.json'
const reserved = new Map<string, string>()
export function reserveNative(id: string, file: string): void {
  if (file) reserved.set(id, file)
  else reserved.delete(id)
}
function extension(name: string): string {
  return extname(name).slice(1).toLowerCase()
}
export function sanitizeFilename(name: string): string {
  const safe = basename(name.replace(/\\/g, '/'))
    .replace(/[<>:"/\\|?*]/g, '_')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/[. ]+$/, '')
  if (!safe || safe === '.' || safe === '..') return 'download'
  const prefix = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\.|$)/i.test(safe) ? '_' : ''
  const ext = extname(safe).slice(0, 32)
  return prefix + (safe.length > 180 ? safe.slice(0, 180 - ext.length) + ext : safe)
}
function folderName(ext: string): string {
  if (/^(pdf|docx?|rtf|pptx?|xlsx?|csv|txt|md|epub|odt)$/.test(ext)) return '文档'
  if (/^(zip|7z|rar|bz2|tar|gz|xz|tgz)$/.test(ext)) return '压缩包'
  if (/^(mp4|mkv|mov|avi|flv|webm|m4v)$/.test(ext)) return '视频'
  if (/^(flac|mp3|wav|aac|ogg|m4a)$/.test(ext)) return '音频'
  if (/^(png|jpg|jpeg|webp|gif|avif|svg|bmp|tiff?)$/.test(ext)) return '图片'
  if (/^(msi|exe|dmg|apk|msix|deb|rpm)$/.test(ext)) return '软件'
  return '其他'
}
function stored(): [string, string][] {
  const input = readJSON<unknown>(lastFolders, [])
  return Array.isArray(input)
    ? input
        .filter(
          (x) =>
            Array.isArray(x) &&
            x.length === 2 &&
            typeof x[0] === 'string' &&
            typeof x[1] === 'string' &&
            isAbsolute(x[1])
        )
        .slice(0, 250)
    : []
}
export function rememberFolder(source: string, destination: string): void {
  const host = hostname(source)
  const settings = getPreferences()
  if (!host || !settings.personal.rememberPaths || !settings.advanced.saveDownloadsHistory) return
  const rows = stored().filter(([key]) => key !== host)
  writeJSON(lastFolders, [[host, dirname(destination)], ...rows].slice(0, 250))
}
export function clearRememberedFolders(): void {
  if (!writeJSON(lastFolders, [])) throw new Error('无法清除下载目录记录')
}
export function getDestination(
  source: string,
  name: string,
  other: string[] = [],
  remember = true
): string {
  const settings = getPreferences()
  const host = hostname(source)
  const filename = sanitizeFilename(name)
  const ext = extension(filename)
  const rule = getRule('folder', ext)
  const remembered =
    remember &&
    host &&
    settings.personal.rememberPaths &&
    settings.advanced.saveDownloadsHistory &&
    stored().find(([key]) => key === host)?.[1]
  let dir = settings.downloads.defaultDirectory || app.getPath('downloads')
  if (rule) dir = rule.value
  else if (remembered && existsSync(remembered)) dir = remembered
  else if (settings.personal.organize === 'type') dir = join(dir, folderName(ext))
  else if (settings.personal.organize === 'site' && host) dir = join(dir, sanitizeFilename(host))
  if (!isAbsolute(dir)) throw new Error('请指定完整的保存目录')
  try {
    if (!existsSync(dir)) mkdirSync(dir, { recursive: true })
    if (!statSync(dir).isDirectory()) throw new Error('保存位置不是目录')
  } catch {
    if (rule) recordRule(rule, '保存目录不可用', false)
    throw new Error('无法使用指定的下载目录，请检查磁盘或文件夹权限')
  }
  const taken = new Set([...reserved.values(), ...other].map((s) => s.toLowerCase()))
  const suffix = extname(filename)
  const base = filename.slice(0, filename.length - suffix.length)
  for (let i = 0; i < 10000; i++) {
    const file = join(dir, i ? base + ' (' + i + ')' + suffix : filename)
    if (!taken.has(file.toLowerCase()) && !existsSync(file)) {
      if (rule) recordRule(rule, '已选用指定目录')
      return file
    }
  }
  throw new Error('同名文件过多，请选择其他目录')
}
export function afterDownload(file: string): void {
  const rule = getRule('completed', extension(file))
  if (!rule) return
  try {
    if (rule.value === 'reveal') shell.showItemInFolder(file)
    else if (Notification.isSupported())
      new Notification({ title: '下载完成', body: basename(file) }).show()
    else throw new Error('通知不可用')
    recordRule(rule)
  } catch {
    recordRule(rule, '系统操作不可用', false)
  }
}
