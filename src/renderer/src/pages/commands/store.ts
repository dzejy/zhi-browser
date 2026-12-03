export type CommandType = 'quick' | 'search' | 'system'
type CommandSource = 'builtin' | 'custom'

export interface CommandItem {
  id: string
  name: string
  description: string
  target: string
  type: CommandType
  source: CommandSource
  locked: boolean
}

export interface CommandStore {
  builtins: CommandItem[]
  custom: CommandItem[]
}

export interface DraftCommand {
  name: string
  description: string
  target: string
  type: CommandType
}

const STORAGE_KEY = 'zhi-commands'

const builtInCommands: CommandItem[] = [
  createBuiltin('gg', '谷歌搜索', 'https://www.google.com/search?q=%s', 'search'),
  createBuiltin('bd', '百度搜索', 'https://www.baidu.com/s?wd=%s', 'search'),
  createBuiltin('bi', '必应搜索', 'https://www.bing.com/search?q=%s', 'search'),
  createBuiltin('zh', '知乎搜索', 'https://www.zhihu.com/search?type=content&q=%s', 'search'),
  createBuiltin('bl', 'B站搜索', 'https://search.bilibili.com/all?keyword=%s', 'search'),
  createBuiltin('gh', 'GitHub', 'https://github.com', 'quick'),
  createBuiltin('ghs', 'GitHub 搜索', 'https://github.com/search?q=%s', 'search'),
  createBuiltin('bm', '书签页', 'zhi://bookmarks', 'system'),
  createBuiltin('hs', '历史记录', 'zhi://history', 'system'),
  createBuiltin('dl', '下载页', 'zhi://downloads', 'system'),
  createBuiltin('all', '超级菜单', 'zhi://all', 'system'),
  createBuiltin('st', '设置页', 'zhi://settings', 'system'),
  createBuiltin('th', '主题中心', 'zhi://themes', 'system'),
  createBuiltin('kb', '快捷键页', 'zhi://shortcuts', 'system')
]

function createBuiltin(
  name: string,
  description: string,
  target: string,
  type: CommandType
): CommandItem {
  return {
    id: `builtin-${name}`,
    name,
    description,
    target,
    type,
    source: 'builtin',
    locked: true
  }
}

export function createCustom(draft: DraftCommand): CommandItem {
  return {
    id: `custom-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
    name: normalizeCommandName(draft.name),
    description: draft.description.trim(),
    target: draft.target.trim(),
    type: draft.type,
    source: 'custom',
    locked: false
  }
}

export function normalizeCommandName(value: string): string {
  return value.replace(/^\/+/, '').replace(/\s+/g, '').trim().toLowerCase()
}

function mergeBuiltins(stored?: CommandItem[]): CommandItem[] {
  return builtInCommands.map((command) => {
    const existing = Array.isArray(stored)
      ? stored.find((item) => item?.name === command.name && typeof item.description === 'string')
      : undefined
    return existing
      ? { ...command, description: existing.description || command.description }
      : command
  })
}

export function loadCommands(): CommandStore {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return { builtins: builtInCommands, custom: [] }
    const parsed = JSON.parse(raw) as Partial<CommandStore>
    return {
      builtins: mergeBuiltins(parsed.builtins),
      custom: Array.isArray(parsed?.custom)
        ? parsed.custom.filter(
            (item) =>
              item &&
              typeof item.id === 'string' &&
              typeof item.name === 'string' &&
              typeof item.description === 'string' &&
              typeof item.target === 'string' &&
              ['quick', 'system', 'search'].includes(item.type)
          )
        : []
    }
  } catch {
    return { builtins: builtInCommands, custom: [] }
  }
}

export function saveCommands(store: CommandStore): void {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(store))
}

export function resolveAddressCommand(input: string): { url: string; label: string } | null {
  const match = /^\/([^\s/\\]+)(?:\s+([\s\S]*))?$/.exec(input)
  if (!match) return null
  const store = loadCommands()
  const command = [...store.builtins, ...store.custom].find(
    (item) => item.name === match[1].toLowerCase()
  )
  if (!command) return null
  const url =
    command.type === 'search'
      ? command.target.replaceAll('%s', encodeURIComponent((match[2] || '').trim()))
      : command.target
  return { url, label: command.description || command.name }
}
