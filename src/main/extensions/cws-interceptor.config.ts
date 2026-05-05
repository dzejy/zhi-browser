export const CWS_DETAIL_URL_PATTERN =
  /^https:\/\/(?:chromewebstore\.google\.com\/detail\/[^/]+\/|chrome\.google\.com\/webstore\/detail\/[^/]+\/)([a-z]{32})(?:[/?#].*)?$/i

export const CWS_INSTALL_BUTTON_SELECTORS = [
  'button[aria-label*="Add to Chrome"]',
  'button[aria-label*="添加至 Chrome"]',
  'button[aria-label*="添加到 Chrome"]',
  'button:has(span)',
  'div[role="button"]'
]

export const CWS_INJECTED_TEXT = {
  install: '安装到 Zhi',
  installing: '正在安装...',
  installed: '已安装到 Zhi',
  failed: '安装失败，打开扩展页重试',
  subtitle: 'Zhi 已接管 Chrome Web Store 安装流程'
}
