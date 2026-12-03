// Only a detail page on the two official HTTPS origins identifies a store install.
export function storePageExtensionId(address: string): string | null {
  try {
    const url = new URL(address)
    if (url.username || url.password) return null
    const path = url.origin === 'https://chromewebstore.google.com'
      ? /^\/detail\/(?:[^/]+\/)?([a-p]{32})\/?$/
      : url.origin === 'https://chrome.google.com'
        ? /^\/webstore\/detail\/(?:[^/]+\/)?([a-p]{32})\/?$/ : null
    return path?.exec(url.pathname)?.[1] || null
  } catch {
    return null
  }
}
