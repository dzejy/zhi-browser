export const tools = {
  proxy: '代理',
  downloads: '下载',
  media: '资源嗅探',
  note: '快捷笔记',
  ai: 'AI 助手',
  screenshot: '截图',
  history: '历史',
  star: '收藏',
  bookmarks: '书签',
  translate: '翻译',
  reader: '阅读',
  moon: '网页暗色',
  split: '分屏',
  shield: '广告拦截',
  command: '命令面板',
  panel: '网页面板',
  code: '用户脚本'
}
export type ToolKey = keyof typeof tools
export const toolIds = Object.keys(tools) as ToolKey[]
export const titleItems = {
  private: '无痕',
  theme: '主题',
  extensions: '扩展',
  variant: '炫 / 雅',
  settings: '设置'
}
export const menuActions = {
  goBack: '后退',
  goForward: '前进',
  refresh: '刷新',
  stopLoad: '停止加载',
  newTab: '新建标签页',
  closeTab: '关闭标签页',
  reopenTab: '恢复关闭的标签',
  scrollTop: '回到顶部',
  scrollBottom: '到底部',
  duplicate: '复制标签页',
  mute: '静音或取消静音',
  clean: '复制纯净网址',
  pin: '固定或取消固定',
  none: '无操作'
}
export type ActionId = keyof typeof menuActions
export const defaultGestures: Record<string, ActionId> = {
  L: 'goBack',
  R: 'goForward',
  D: 'newTab',
  U: 'scrollTop',
  DR: 'closeTab',
  UD: 'refresh',
  DU: 'stopLoad',
  LR: 'reopenTab',
  RD: 'scrollBottom',
  X1: 'goBack',
  X2: 'goForward',
  blank: 'none'
}
export const defaultAliases = [
  { word: 'g', template: 'https://www.google.com/search?q=%s' },
  { word: 'b', template: 'https://www.baidu.com/s?wd=%s' },
  { word: 'gh', template: 'https://github.com/search?q=%s' }
]
export interface Layout {
  name: string
  home: 'snowline' | 'classic'
  wallpaper: 'default' | 'custom' | 'solid'
  quickSearch: boolean
  pins: ToolKey[]
  hidden: ToolKey[]
  order: ToolKey[]
  titleOrder: string[]
  titleHidden: string[]
  addressSide: 'left' | 'right'
  addressWidth: number
  addressActions: boolean
  addressBookmark: boolean
  addressCopy: boolean
  addressPaste: boolean
  toolLimit: number
  hideEmptyBookmarks: boolean
  tabWidth: number
  tabShape: 'joined' | 'round' | 'square'
  tabHeight: number
  bookmarkSize: number
  bookmarkGap: number
  bookmarkLabels: 'all' | 'icon' | 'text'
  sidebarSide: 'left' | 'right'
  panelWidth: number
  panelSide: 'left' | 'right'
  aiWidth: number
  aiSide: 'left' | 'right'
  aiDock: boolean
  showClock: boolean
  showLinks: boolean
  showSearch: boolean
}
const base: Layout = {
  name: '我的日常',
  home: 'snowline',
  wallpaper: 'default',
  quickSearch: true,
  pins: ['proxy', 'downloads', 'media'],
  hidden: [],
  order: [
    'proxy',
    'downloads',
    'media',
    'note',
    'ai',
    'screenshot',
    'history',
    'split',
    ...toolIds.slice(7).filter((id) => id !== 'split')
  ],
  titleOrder: Object.keys(titleItems),
  titleHidden: [],
  addressSide: 'left',
  addressWidth: 0,
  addressActions: true,
  addressBookmark: true,
  addressCopy: true,
  addressPaste: true,
  toolLimit: 8,
  hideEmptyBookmarks: true,
  tabWidth: 210,
  tabShape: 'joined',
  tabHeight: 0,
  bookmarkSize: 30,
  bookmarkGap: 4,
  bookmarkLabels: 'all',
  sidebarSide: 'left',
  panelWidth: 400,
  panelSide: 'right',
  aiWidth: 400,
  aiSide: 'right',
  aiDock: false,
  showClock: true,
  showLinks: true,
  showSearch: true
}
export const classicLayout: Layout = {
  ...base,
  name: '经典 3.4',
  home: 'classic',
  pins: [],
  order: [],
  tabShape: 'round',
  tabWidth: 230,
  addressActions: false,
  toolLimit: 0,
  hideEmptyBookmarks: false
}
export const layoutPresets: Layout[] = [
  base,
  {
    ...base,
    name: '工作',
    pins: ['note', 'screenshot', 'downloads', 'bookmarks'],
    quickSearch: false,
    tabWidth: 176
  },
  {
    ...base,
    name: '娱乐',
    pins: ['media', 'downloads', 'split'],
    quickSearch: false,
    hidden: ['code', 'reader', 'note']
  },
  {
    ...base,
    name: 'AI 研究',
    pins: ['ai', 'translate', 'reader', 'note'],
    aiDock: true,
    aiWidth: 444
  },
  {
    ...base,
    name: '极简阅读',
    pins: ['reader', 'star'],
    hidden: toolIds.filter((id) => !['reader', 'star'].includes(id)),
    quickSearch: false,
    titleHidden: ['private', 'theme', 'extensions', 'variant'],
    addressActions: false,
    showLinks: false
  },
  classicLayout
]
export interface Personalization {
  layout: Layout
  layouts: Layout[]
  wheel: boolean
  doubleClose: boolean
  rightClose: boolean
  protectPinned: boolean
  keepPinned: boolean
  detectDuplicates: boolean
  hoverPreview: boolean
  superDrag: boolean
  gestures: Record<string, ActionId>
  menu: ActionId[]
  aliases: typeof defaultAliases
  suggestions: { tabs: boolean; history: boolean; bookmarks: boolean }
  favorites: string[]
  localStats: boolean
  aiStream: boolean
  aiImages: boolean
  projectNote: string
  bandwidth: number
  retries: number
  rememberPaths: boolean
  organize: 'none' | 'type' | 'site'
  proxyBypass: string[]
}
export const defaultPersonalization: Personalization = {
  layout: { ...base, home: 'classic' },
  layouts: layoutPresets,
  wheel: true,
  doubleClose: false,
  rightClose: false,
  protectPinned: true,
  keepPinned: true,
  detectDuplicates: true,
  hoverPreview: true,
  superDrag: false,
  gestures: defaultGestures,
  menu: ['goBack', 'goForward', 'refresh', 'clean'],
  aliases: defaultAliases,
  suggestions: { tabs: true, history: true, bookmarks: true },
  favorites: [],
  localStats: false,
  aiStream: false,
  aiImages: true,
  projectNote: '',
  bandwidth: 0,
  retries: 2,
  rememberPaths: false,
  organize: 'none',
  proxyBypass: []
}
const record = (v: unknown): Record<string, unknown> =>
  v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : {}
const list = (v: unknown): string[] =>
  Array.isArray(v)
    ? [
        ...new Set(
          v.filter((x): x is string => typeof x === 'string' && x.length > 0 && x.length <= 256)
        )
      ].slice(0, 128)
    : []
const bounded = (v: unknown, min: number, max: number, fallback: number): number =>
  typeof v === 'number' && Number.isFinite(v)
    ? Math.min(max, Math.max(min, Math.round(v)))
    : fallback
const validTools = (v: unknown): ToolKey[] =>
  list(v).filter((id): id is ToolKey => Object.hasOwn(tools, id))
export function normalizeLayout(value: unknown): Layout {
  const v = record(value)
  const result = { ...base }
  for (const key of Object.keys(base) as Array<keyof Layout>) {
    if (typeof base[key] === 'boolean' && typeof v[key] === 'boolean')
      Object.assign(result, { [key]: v[key] })
  }
  const order = validTools(v.order)
  const names = Object.keys(titleItems)
  return {
    ...result,
    name: typeof v.name === 'string' && v.name.trim() ? v.name.trim().slice(0, 32) : base.name,
    wallpaper: v.wallpaper === 'custom' || v.wallpaper === 'solid' ? v.wallpaper : 'default',
    home: v.home === 'snowline' ? 'snowline' : 'classic',
    pins: Array.isArray(v.pins) ? validTools(v.pins) : base.pins,
    hidden: validTools(v.hidden),
    order:
      Array.isArray(v.order) && !v.order.length
        ? []
        : [...new Set([...(order.length ? order : base.order), ...toolIds])],
    titleOrder: [...new Set([...list(v.titleOrder).filter((x) => names.includes(x)), ...names])],
    titleHidden: list(v.titleHidden).filter((x) => names.includes(x)),
    addressSide: v.addressSide === 'right' ? 'right' : 'left',
    addressWidth: v.addressWidth ? bounded(v.addressWidth, 220, 1600, 0) : 0,
    toolLimit: bounded(v.toolLimit, 0, toolIds.length, base.toolLimit),
    tabWidth: bounded(v.tabWidth, 110, 360, 210),
    tabHeight: v.tabHeight ? bounded(v.tabHeight, 36, 56, 0) : 0,
    tabShape: v.tabShape === 'square' || v.tabShape === 'round' ? v.tabShape : 'joined',
    bookmarkSize: bounded(v.bookmarkSize, 24, 44, 30),
    bookmarkGap: bounded(v.bookmarkGap, 0, 24, 4),
    bookmarkLabels:
      v.bookmarkLabels === 'text' || v.bookmarkLabels === 'icon' ? v.bookmarkLabels : 'all',
    sidebarSide: v.sidebarSide === 'right' ? 'right' : 'left',
    panelSide: v.panelSide === 'left' ? 'left' : 'right',
    panelWidth: bounded(v.panelWidth, 340, 780, 400),
    aiWidth: bounded(v.aiWidth, 340, 900, 400),
    aiSide: v.aiSide === 'left' ? 'left' : 'right'
  }
}
export function normalizePersonalization(value: unknown): Personalization {
  const v = record(value)
  const result = { ...defaultPersonalization }
  for (const key of Object.keys(result) as Array<keyof Personalization>) {
    if (typeof result[key] === 'boolean' && typeof v[key] === 'boolean')
      Object.assign(result, { [key]: v[key] })
  }
  const gestures: Record<string, ActionId> = {}
  for (const [key, action] of Object.entries(record(v.gestures))) {
    if (
      /^(?:[UDLR]{1,8}|X[12]|blank)$/.test(key) &&
      typeof action === 'string' &&
      Object.hasOwn(menuActions, action)
    )
      gestures[key] = action as ActionId
  }
  const aliases = Array.isArray(v.aliases)
    ? v.aliases
        .map(record)
        .flatMap(({ word, template }) =>
          typeof word === 'string' &&
          /^[-a-z0-9_]{1,20}$/i.test(word) &&
          typeof template === 'string' &&
          /^https?:\/\//i.test(template) &&
          template.length < 4096 &&
          template.includes('%s') &&
          URL.canParse(template)
            ? [{ word: word.toLowerCase(), template }]
            : []
        )
        .slice(0, 60)
    : defaultAliases
  const suggestions = record(v.suggestions)
  return {
    ...result,
    layout: normalizeLayout(v.layout),
    layouts: Array.isArray(v.layouts) ? v.layouts.slice(0, 32).map(normalizeLayout) : layoutPresets,
    menu: Array.isArray(v.menu)
      ? list(v.menu).filter((a): a is ActionId => Object.hasOwn(menuActions, a) && a !== 'none')
      : result.menu,
    gestures: v.gestures ? gestures : defaultGestures,
    aliases,
    suggestions: {
      history: suggestions.history !== false,
      tabs: suggestions.tabs !== false,
      bookmarks: suggestions.bookmarks !== false
    },
    projectNote: typeof v.projectNote === 'string' ? v.projectNote.slice(0, 128) : '',
    favorites: list(v.favorites),
    bandwidth: bounded(v.bandwidth, 0, 1048576, 0),
    retries: bounded(v.retries, 0, 8, 2),
    organize: v.organize === 'site' || v.organize === 'type' ? v.organize : 'none',
    proxyBypass: list(v.proxyBypass).filter((host) => /^(?:\*\.)?[a-z0-9.-]+$/i.test(host))
  }
}

export function cleanAddress(value: string): string {
  try {
    const url = new URL(value)
    if (!['http:', 'https:'].includes(url.protocol)) return value
    // Preserve original escaping, order, duplicates and fragments, including signed links.
    if (
      [...url.searchParams.keys()].some((k) =>
        /^(x-amz-signature|signature|sig|x-goog-signature)$/i.test(k)
      )
    )
      return value
    const [beforeHash, ...hash] = value.split('#')
    const i = beforeHash.indexOf('?')
    if (i < 0) return value
    const query = beforeHash
      .slice(i + 1)
      .split('&')
      .filter(
        (pair) =>
          !/^(utm_[^=]*|fbclid|gclid|dclid|msclkid|mc_cid|mc_eid|spm|igshid|twclid)(=|$)/i.test(
            pair
          )
      )
      .join('&')
    return (
      beforeHash.slice(0, i) +
      (query ? '?' + query : '') +
      (hash.length ? '#' + hash.join('#') : '')
    )
  } catch {
    return value
  }
}

export function aliasUrl(value: string, aliases: typeof defaultAliases): string | undefined {
  const match = /^(\S+)\s+(.+)$/s.exec(value.trim())
  if (!match) return
  return aliases
    .find((a) => a.word === match[1].toLowerCase())
    ?.template.replaceAll('%s', encodeURIComponent(match[2].trim()))
}
