import type { KeyboardEventHandler, MouseEventHandler, Ref } from 'react'
import type { TabState } from '../../../shared/types'
import { cleanAddress, type Layout } from '../../../shared/personalization'
import { ChromeIcon, type ToolAction } from '../components/ChromeTools'

interface Props {
  wrapper: Ref<HTMLDivElement>
  input: Ref<HTMLInputElement>
  tab?: TabState
  layout: Layout
  value: string
  selected: number
  suggestions: boolean
  bookmark?: ToolAction
  edit: (text: string) => void
  focus: () => void
  blur: () => void
  onKeyDown: KeyboardEventHandler<HTMLInputElement>
  onMouseDown: MouseEventHandler<HTMLInputElement>
  toast: (message: string, tone?: 'error') => void
}

export function AddressBar({
  wrapper,
  input,
  tab,
  layout,
  value,
  selected,
  suggestions,
  bookmark,
  edit,
  focus,
  blur,
  onKeyDown,
  onMouseDown,
  toast
}: Props): React.JSX.Element {
  const copy = async (): Promise<void> => {
    if (!tab) return
    try {
      await window.api.copyToClipboard(cleanAddress(tab.url))
      toast('已复制纯净网址')
    } catch {
      toast('复制失败', 'error')
    }
  }
  const paste = async (): Promise<void> => {
    if (!tab) return
    try {
      if (!(await window.api.pasteAndGo(tab.id))) toast('剪贴板中没有可直接访问的网址或搜索词')
    } catch {
      toast('暂时无法读取剪贴板', 'error')
    }
  }
  return (
    <div
      ref={wrapper}
      className={`address-bar address-bar-wrapper ${tab?.isLoading ? 'loading' : ''} ${tab?.error ? 'has-error' : ''}`}
    >
      <input
        ref={input}
        className="url-input"
        type="text"
        value={value}
        aria-label="地址栏"
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={suggestions}
        aria-controls={suggestions ? 'address-options' : undefined}
        aria-activedescendant={suggestions ? 'address-option-' + selected : undefined}
        onChange={(e) => edit(e.target.value)}
        onMouseDown={onMouseDown}
        onKeyDown={onKeyDown}
        onFocus={(e) => {
          focus()
          e.target.select()
        }}
        onBlur={blur}
        placeholder="搜索或输入网址"
        spellCheck={false}
      />
      {layout.addressActions && tab && (
        <>
          {tab.isNewTab && (
            <span className="address-search-icon" aria-hidden="true">
              <ChromeIcon name="search" />
            </span>
          )}
          <div className="address-actions">
            {layout.addressCopy && !tab.isNewTab && (
              <button className="address-clean" title="复制纯净网址" onClick={copy}>
                <ChromeIcon name="copy" />
              </button>
            )}
            {layout.addressPaste && (
              <button className="address-go" title="粘贴并访问 (Ctrl+Shift+V)" onClick={paste}>
                <ChromeIcon name="paste" />
              </button>
            )}
            {bookmark && (
              <button
                className="address-star"
                title={tab.isNewTab ? '打开网页后可收藏' : bookmark.title}
                aria-label={bookmark.label}
                disabled={tab.isNewTab}
                aria-pressed={bookmark.active}
                onClick={bookmark.onClick}
              >
                <ChromeIcon name="star" />
              </button>
            )}
          </div>
        </>
      )}
    </div>
  )
}
