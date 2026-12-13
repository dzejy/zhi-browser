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
