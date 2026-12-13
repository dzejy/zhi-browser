import { isIPv4 } from 'node:net'
import YAML from 'yaml'
import type { RuleBook } from '../../shared/rules'

export function siteRoutes(book: RuleBook): string[] {
  if (book.paused) return []
  return book.items
    .filter((r) => r.kind === 'route' && r.enabled)
    .map(({ match, value }) => {
      if (isIPv4(match)) return 'IP-CIDR,' + match + '/32,' + value + ',no-resolve'
      return match.startsWith('*.')
        ? 'DOMAIN-SUFFIX,' + match.slice(2) + ',' + value
        : 'DOMAIN,' + match + ',' + value
    })
}

// A subscription remains independent of user choices. Compose rules only for
// the current native process so edits, pauses and rollback never duplicate them.
export function withSiteRoutes(yaml: string, book: RuleBook): string {
  const routes = siteRoutes(book)
  if (!routes.length) return yaml
  const data = YAML.parse(yaml) as Record<string, unknown>
  const groups = data['proxy-groups']
  const targets = new Set(['DIRECT', 'REJECT'])
  if (Array.isArray(groups)) {
    for (const group of groups) if (group && typeof group.name === 'string') targets.add(group.name)
  }
  for (const rule of book.items) {
    if (rule.kind === 'route' && rule.enabled && !targets.has(rule.value))
      throw new Error('订阅缺少规则指定的代理组，请先修改或暂停网站网络策略')
  }
  data.rules = [...routes, ...(Array.isArray(data.rules) ? data.rules : [])]
  return YAML.stringify(data)
}
