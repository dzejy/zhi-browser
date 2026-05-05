export const CWS_DETAIL_URL_PATTERN =
  /^https:\/\/(?:chromewebstore\.google\.com\/detail\/[^/]+\/|chrome\.google\.com\/webstore\/detail\/[^/]+\/)([a-z]{32})(?:[/?#].*)?$/i

export const CWS_INSTALL_BUTTON_SELECTORS = [
  'button[aria-label*="Add to Chrome"]',
  'button[aria-label*="添加至 Chrome"]',
  'button[aria-label*="添加到 Chrome"]',
  'button:has(span)',
  'div[role="button"]'
]

export function getCwsInjectedText(displayLanguage: DisplayLanguage, systemLanguage: string): {
  install: string
  installing: string
  installed: string
  failed: string
  subtitle: string
} {
  return t(getUiLanguage(displayLanguage, systemLanguage)).cws
}

export function getCwsTranslationMap(displayLanguage: DisplayLanguage, systemLanguage: string): Record<string, string> {
  if (getUiLanguage(displayLanguage, systemLanguage) !== 'zh') return {}
  return {
    'Add to Chrome': '安装到 Zhi',
    'Remove from Chrome': '从 Zhi 移除',
    Featured: '精选',
    Trending: '热门',
    Themes: '主题',
    Extensions: '扩展',
    Search: '搜索',
    Categories: '分类',
    Productivity: '效率',
    Accessibility: '无障碍',
    'Dark & Black Themes': '深色与黑色主题',
    'Minimalist Themes': '极简主题',
    'Published by': '发布者',
    Overview: '概览',
    Reviews: '评价',
    Support: '支持',
    Related: '相关'
  }
}
import { getUiLanguage, t } from '../../shared/i18n'
import type { DisplayLanguage } from '../../shared/i18n'
