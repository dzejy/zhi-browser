export const ruleKinds = {
  zoom: '网页缩放',
  reader: '开启阅读',
  translate: '翻译页面',
  pin: '固定标签',
  font: '网页字体',
  hide: '隐藏页面元素',
  volume: '媒体音量',
  rate: '播放速度',
  script: '限定脚本运行网站',
  idle: '闲置后休眠',
  fullscreen: '视频全屏隐藏工具栏',
  route: '网站网络策略',
  folder: '按扩展名保存到目录',
  completed: '下载完成后',
  workspace: '进入工作区切换布局'
}
export type RuleKind = keyof typeof ruleKinds
export interface Rule {
  id: string
  kind: RuleKind
  match: string
  value: string
  enabled: boolean
}
export interface RuleBook {
  version: 1
  paused: boolean
  items: Rule[]
}
export interface RuleLog {
  time: number
  id: string
  kind: RuleKind
  message: string
  ok: boolean
}
export interface RuleState {
  book: RuleBook
  logs: RuleLog[]
  error?: string
}
export const ruleLimits: Partial<Record<RuleKind, [number, number, number, string]>> = {
  zoom: [30, 300, 110, '%'],
  volume: [0, 100, 50, '%'],
  rate: [0.25, 4, 1.5, '×'],
  idle: [1, 10080, 30, '分钟']
}
export const downloadKind = (kind: RuleKind): boolean => kind === 'folder' || kind === 'completed'
const bad = (text: string): never => {
  throw new Error(text)
}
export function normalizeSite(input: string): string {
  const raw = input.toLowerCase().trim()
  if (raw === '*') return '*'
  const wildcard = raw.startsWith('*.')
  const domain = wildcard ? raw.slice(2) : raw
  if (!domain || /[\s:/\\@%?#*]/.test(domain) || !URL.canParse('https://' + domain))
    return bad('请填写域名，如 example.com 或 *.example.com')
  const host = new URL('https://' + domain).hostname.replace(/\.$/, '')
  if (
    host.length > 253 ||
    !host.split('.').every((part) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(part))
  )
    return bad('域名格式不正确')
  return (wildcard ? '*.' : '') + host
}
export function validRouteTarget(value: string): boolean {
  return (
    typeof value === 'string' &&
    value.length > 0 &&
    value.length <= 128 &&
    value === value.trim() &&
    value !== 'GLOBAL' &&
    !/[,\p{Cc}]/u.test(value)
  )
}
export function validateRule(raw: unknown): Rule {
  if (!raw || typeof raw !== 'object') return bad('规则格式不正确')
  const item = raw as Rule
  if (
    typeof item.id !== 'string' ||
    !/^[\w-]{1,72}$/.test(item.id) ||
    typeof item.enabled !== 'boolean' ||
    typeof item.kind !== 'string' ||
    !Object.hasOwn(ruleKinds, item.kind) ||
    typeof item.match !== 'string' ||
    typeof item.value !== 'string' ||
    item.match.length > 512 ||
    item.value.length > 1024
  )
    return bad('规则字段不完整或过长')
  const { kind, id, enabled } = item
  let match = item.match.trim()
  let value = item.value.trim()
  if (kind === 'workspace') {
    if (!match || !value || value.length > 32) return bad('请选择工作区和布局')
  } else if (downloadKind(kind)) {
    const extensions = match
      .toLowerCase()
      .split(/[,，\s]+/)
      .map((ext) => ext.replace(/^\./, ''))
    if (match !== '*' && !extensions.every((ext) => /^[a-z0-9]{1,20}$/.test(ext)))
      return bad('扩展名可用逗号分隔，如 zip,7z,rar')
    match = [...new Set(extensions)].join(',')
    if (
      kind === 'folder' &&
      (!value || /[\0\r\n]/.test(value) || !/^(?:[a-z]:[\\/]|\/[^/])/i.test(value))
    )
      return bad('请选择本地保存目录')
    if (kind === 'completed' && !['notify', 'reveal'].includes(value))
      return bad('下载后只可通知或定位文件')
  } else {
    match = normalizeSite(match)
    const limits = ruleLimits[kind]
    if (limits) {
      const [min, max] = limits
      if (!value || !Number.isFinite(Number(value)) || Number(value) < min || Number(value) > max)
        return bad('请输入 ' + min + ' 到 ' + max + ' 之间的数值')
      value = String(Number(value))
    } else if (kind === 'route') {
      if (match === '*' || (match.startsWith('*.') && /^\d+(?:\.\d+){3}$/.test(match.slice(2))))
        return bad('请指定单一网站、子域或单个地址')
      if (!validRouteTarget(value)) return bad('请选择直连、拒绝或有效的代理组')
    } else if (kind === 'font') {
      if (!/^[\p{L}\p{N} _-]{1,64}$/u.test(value)) return bad('请输入一个字体名称')
    } else if (kind === 'hide') {
      if (
        value.length > 240 ||
        !value
          .split(',')
          .every((part) => /^(?:[a-z][a-z0-9-]*)?(?:[#.][a-z0-9_-]+)+$/i.test(part.trim()))
      )
        return bad('仅支持类名和 ID 选择器，如 .banner, #advert')
    } else if (kind === 'script') {
      if (!/^[\w-]{1,100}$/.test(value)) return bad('请指定已安装的脚本')
    } else {
      if (kind === 'translate' && (match === '*' || match.startsWith('*.')))
        return bad('自动翻译需要指定单一域名')
      value = ''
    }
  }
  return { id, kind, enabled, match, value }
}
export function validateRuleBook(raw: unknown): RuleBook {
  const book = raw as RuleBook
  if (
    !book ||
    book.version !== 1 ||
    typeof book.paused !== 'boolean' ||
    !Array.isArray(book.items) ||
    book.items.length > 256
  )
    return bad('仅支持 4.0 规则文件，至多 256 条')
  const items = book.items.map(validateRule)
  if (new Set(items.map((item) => item.id)).size !== items.length) return bad('存在重复的规则编号')
  return { version: 1, paused: book.paused, items }
}
export function matchesSite(match: string, host: string): boolean {
  return (
    match === '*' ||
    (match.startsWith('*.')
      ? host === match.slice(2) || host.endsWith(match.slice(1))
      : match === host)
  )
}
export function matchesRule(rule: Rule, key: string): boolean {
  if (rule.kind === 'workspace') return rule.match === key
  if (downloadKind(rule.kind))
    return rule.match === '*' || rule.match.split(',').includes(key.toLowerCase())
  return matchesSite(rule.match, key)
}
export function ruleOverlap(first: Rule, second: Rule): boolean {
  if (first.kind !== second.kind || !first.enabled || !second.enabled) return false
  if (first.kind === 'script' && first.value !== second.value) return false
  if (downloadKind(first.kind))
    return second.match === '*' || second.match.split(',').some((ext) => matchesRule(first, ext))
  return (
    matchesRule(first, second.match.replace(/^\*\./, '')) ||
    matchesRule(second, first.match.replace(/^\*\./, ''))
  )
}
