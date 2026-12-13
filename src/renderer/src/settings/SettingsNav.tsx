import { ChromeIcon, type IconName } from '../components/ChromeTools'

export const categories = {
  startup: '常规',
  appearance: '外观',
  layout: '布局与工具',
  tabs: '标签与工作区',
  search: '搜索',
  downloads: '下载',
  ai: 'AI',
  proxy: '网络代理',
  privacy: '隐私与安全',
  gestures: '快捷键与手势',
  rules: '个人规则',
  advanced: '高级'
}
export type Section = keyof typeof categories
const icons: Record<Section, IconName> = {
  startup: 'home',
  appearance: 'palette',
  layout: 'layout',
  tabs: 'panel',
  search: 'search',
  downloads: 'downloads',
  ai: 'ai',
  proxy: 'proxy',
  privacy: 'shield',
  gestures: 'keyboard',
  rules: 'code',
  advanced: 'settings'
}
export function SettingsNav({
  section,
  select,
  full
}: {
  section: Section
  select: (section: Section) => void
  full?: boolean
}): React.JSX.Element {
  return (
    <nav className="sl-categories" aria-label="设置分类">
      {(Object.keys(categories) as Section[]).map((id) => (
        <button key={id} aria-pressed={section === id} onClick={() => select(id)}>
          {full && <ChromeIcon name={icons[id]} />}
          {categories[id]}
        </button>
      ))}
    </nav>
  )
}
