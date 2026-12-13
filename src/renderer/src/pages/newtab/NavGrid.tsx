import type { Category } from './defaultLinks'
import { shortcutUrl } from './urls'

export type EditTarget =
  | { type: 'link'; category: number; index: number | null }
  | { type: 'category'; index: number | null }
  | { type: 'engines' }

interface NavGridProps {
  categories: Category[]
  isEditMode: boolean
  onEdit: (target: EditTarget) => void
  onNavigate: (url: string) => void
}

const categoryIcons: Record<string, string> = {
  '生活·常用': 'M3 10 12 3l9 7v10H3z M9 20v-7h6v7',
  '社区·互动': 'M20 11a8 8 0 0 1-8 8H8l-5 2 1.6-5A8.4 8.4 0 1 1 20 11Z M8 11h.1M12 11h.1M16 11h.1',
  '影音·娱乐':
    'M4 5h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2Z M10 9l5 3-5 3Z',
  '资讯·新闻': 'M3 4h14v14a2 2 0 0 0 4 0V8h-4M3 4v14a2 2 0 0 0 2 2h14M7 8h6M7 12h6M7 16h3',
  '在线·工具': 'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM17.5 14v7M14 17.5h7',
  '资源·发现': 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0Z M16 8l-2.5 5.5L8 16l2.5-5.5z'
}

export function NavGrid({
  categories,
  isEditMode,
  onEdit,
  onNavigate
}: NavGridProps): React.JSX.Element {
  return (
    <nav className="nav-area" aria-label="快捷导航">
      {categories.map((category, ci) => (
        <section key={ci} className="nav-card">
          <h3 className="card-title">
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d={categoryIcons[category.name] ?? 'M3 5h7l2 2h9v12H3Z'} />
            </svg>
            {isEditMode ? (
              <button title="编辑分类" onClick={() => onEdit({ type: 'category', index: ci })}>
                {category.name}
              </button>
            ) : (
              <span title={category.name}>{category.name}</span>
            )}
          </h3>
          <div className="card-links">
            {category.links.map((link, li) => {
              const url = shortcutUrl(link.url)
              const edit = (): void => onEdit({ type: 'link', category: ci, index: li })
              return isEditMode || !url ? (
                <button
                  key={li}
                  className="card-link"
                  title={url ? '编辑 ' + link.name : '网址无效，点击修正'}
                  onClick={edit}
                >
                  {link.name}
                </button>
              ) : (
                <a
                  key={li}
                  className="card-link"
                  data-marked={
                    ['翻译', '知乎', '哔哩哔哩', '少数派', 'GitHub', '图片素材'].includes(
                      link.name
                    ) || undefined
                  }
                  href={url}
                  title={link.name + ' · ' + url}
                  onClick={(event) => {
                    event.preventDefault()
                    onNavigate(url)
                  }}
                >
                  {link.name}
                </a>
              )
            })}
            {isEditMode && (
              <button
                className="card-link add-link"
                onClick={() => onEdit({ type: 'link', category: ci, index: null })}
              >
                ＋ 添加
              </button>
            )}
          </div>
        </section>
      ))}
      {isEditMode && (
        <button className="add-category" onClick={() => onEdit({ type: 'category', index: null })}>
          ＋ 添加分类
        </button>
      )}
    </nav>
  )
}
