import { ChromeIcon, type IconName } from '../components/ChromeTools'
import type { SuperMenuPage } from '../shell/surfaces'

type Destination = SuperMenuPage | 'appearance'
interface Props {
  current: SuperMenuPage
  proxy: boolean
  counts: Partial<Record<Destination, number | null>>
  select: (id: Destination) => void
}
const groups: { title: string; items: [Destination, string, IconName][] }[] = [
  {
    title: '常用',
    items: [
      ['settings', '设置', 'settings'],
      ['proxy', '网络代理', 'proxy'],
      ['notes', '笔记', 'note'],
      ['ai', 'AI 助手', 'ai']
    ]
  },
  {
    title: '资料',
    items: [
      ['bookmarks', '书签', 'bookmarks'],
      ['history', '历史记录', 'history'],
      ['downloads', '下载管理', 'downloads']
    ]
  },
  {
    title: '工具',
    items: [
      ['scripts', '用户脚本', 'code'],
      ['sniffer', '资源嗅探', 'media'],
      ['webpanel', '网页面板', 'panel'],
      ['shortcuts', '快捷键', 'keyboard'],
      ['commands', '命令', 'command'],
      ['extensions', '扩展', 'extension']
    ]
  },
  {
    title: '个性化',
    items: [
      ['themes', '主题中心', 'palette'],
      ['appearance', '配色与字体', 'layout'],
      ['about', '关于', 'info']
    ]
  }
]

export default function ManagementNav({
  current,
  proxy,
  counts,
  select
}: Props): React.JSX.Element {
  return (
    <aside className="all-menu-sidebar">
      <div className="all-menu-brand">
        <strong>超级菜单</strong>
      </div>
      <nav className="all-menu-nav" aria-label="超级菜单导航">
        {groups.map((group) => (
          <div className="all-menu-nav-group" key={group.title}>
            <div className="all-menu-nav-title">{group.title}</div>
            {group.items.map(([id, label, icon]) => (
              <button
                key={id}
                className={'all-menu-nav-item' + (current === id ? ' active' : '')}
                aria-current={current === id ? 'page' : undefined}
                onClick={() => select(id)}
              >
                <ChromeIcon name={icon} />
                <span>{label}</span>
                {counts[id] != null && <small>{counts[id]}</small>}
                {proxy && id === 'proxy' && <small>已启用</small>}
              </button>
            ))}
          </div>
        ))}
      </nav>
    </aside>
  )
}
