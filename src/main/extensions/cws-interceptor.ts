import type { WebContents } from 'electron'
import { app } from 'electron'
import { getWebRequestRouter } from '../web-request-router'
import { getPreferences } from '../settings'
import {
  CWS_DETAIL_URL_PATTERN,
  getCwsInjectedText,
  getCwsTranslationMap,
  CWS_INSTALL_BUTTON_SELECTORS
} from './cws-interceptor.config'

const CWS_HOST_RE = /^https:\/\/(?:chromewebstore\.google\.com|chrome\.google\.com)\//i
const CHROME_UA =
  'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36'
const CH_UA = '"Chromium";v="136", "Google Chrome";v="136", "Not.A/Brand";v="99"'
const CH_UA_PLATFORM = '"Windows"'
const CH_UA_MOBILE = '?0'
const appliedSessions = new WeakSet<Electron.Session>()

export function parseCwsExtensionId(url: string): string | null {
  const match = url.match(CWS_DETAIL_URL_PATTERN)
  return match?.[1] || null
}

export function setupCwsInterceptor(webContents: WebContents): void {
  installCwsRequestHeaderShim(webContents.session)

  const inject = (): void => {
    const url = webContents.getURL()
    const extensionId = parseCwsExtensionId(url)
    if (!extensionId || webContents.isDestroyed()) return

    webContents.insertCSS(createCwsInstallCss(), { cssOrigin: 'user' }).catch(() => {})
    webContents.executeJavaScript(createCwsInstallScript(extensionId), true).catch(() => {})
  }

  webContents.on('dom-ready', inject)
  webContents.on('did-finish-load', inject)
}

function createCwsInstallCss(): string {
  return `
:root {
  --ext-cws-bg: rgba(16, 18, 24, 0.92);
  --ext-cws-fg: #f6f8ff;
  --ext-cws-muted: rgba(246, 248, 255, 0.7);
  --ext-cws-accent: #7aa7ff;
  --ext-cws-border: rgba(255, 255, 255, 0.16);
  --ext-cws-radius: 12px;
  --ext-cws-shadow: 0 18px 48px rgba(0, 0, 0, 0.28);
}
#zhi-cws-install-bar {
  position: fixed;
  right: 20px;
  bottom: 20px;
  z-index: 2147483647;
  display: flex;
  align-items: center;
  gap: 14px;
  max-width: min(460px, calc(100vw - 32px));
  padding: 12px 14px 12px 16px;
  border: 1px solid var(--ext-cws-border);
  border-radius: var(--ext-cws-radius);
  background: var(--ext-cws-bg);
  color: var(--ext-cws-fg);
  box-shadow: var(--ext-cws-shadow);
  backdrop-filter: blur(20px);
  font: 13px system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
}
#zhi-cws-install-bar strong {
  display: block;
  font-size: 14px;
}
#zhi-cws-install-bar span {
  display: block;
  color: var(--ext-cws-muted);
  font-size: 12px;
}
#zhi-cws-install-bar button,
.zhi-cws-install-button {
  border: 1px solid var(--ext-cws-accent) !important;
  border-radius: calc(var(--ext-cws-radius) - 4px) !important;
  background: var(--ext-cws-accent) !important;
  color: var(--ext-cws-fg) !important;
  cursor: pointer !important;
  font: 600 13px system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif !important;
}
.zhi-cws-install-button[data-zhi-cws-state="pending"] {
  opacity: 0.75;
  pointer-events: none;
}
#zhi-cws-install-bar button {
  min-height: 34px;
  padding: 0 14px;
}
.zhi-cws-compat-hidden {
  display: none !important;
}
`
}

function createCwsInstallScript(extensionId: string): string {
  const text = getCwsInjectedText(getPreferences().displayLanguage, app.getLocale())
  const translationMap = getCwsTranslationMap(getPreferences().displayLanguage, app.getLocale())
  return `
(() => {
  const extensionId = ${JSON.stringify(extensionId)};
  const text = ${JSON.stringify(text)};
  const translationMap = ${JSON.stringify(translationMap)};
  const selectors = ${JSON.stringify(CWS_INSTALL_BUTTON_SELECTORS)};
  if (window.__zhiCwsInstallInjected === extensionId) return;
  window.__zhiCwsInstallInjected = extensionId;
  let fallbackBar = null;

  function setInstallState(success, error) {
    const all = Array.from(document.querySelectorAll('.zhi-cws-install-button, #zhi-cws-install-bar button'));
    for (const button of all) {
      if (!(button instanceof HTMLElement)) continue;
      if (success === null) {
        button.dataset.zhiCwsState = 'pending';
        button.textContent = text.installing;
      } else {
        button.dataset.zhiCwsState = success ? 'done' : 'failed';
        button.textContent = success ? text.installed : text.failed;
        if (!success) button.title = error || '';
      }
    }
  }

  function requestInstall(button) {
    if (button instanceof HTMLElement) button.dataset.zhiCwsState = 'pending';
    setInstallState(null, '');
    window.postMessage({ type: 'zhi-cws-install-request', extensionId }, '*');
  }

  window.addEventListener('message', (event) => {
    if (event.source !== window || !event.data || event.data.type !== 'zhi-cws-install-result') return;
    setInstallState(Boolean(event.data.success), typeof event.data.error === 'string' ? event.data.error : '');
  });

  function ensureBar() {
    if (document.getElementById('zhi-cws-install-bar') || fallbackBar) return;
    const bar = document.createElement('div');
    bar.id = 'zhi-cws-install-bar';
    const copy = document.createElement('div');
    const title = document.createElement('strong');
    title.textContent = text.install;
    const subtitle = document.createElement('span');
    subtitle.textContent = text.subtitle;
    copy.append(title, subtitle);
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = text.install;
    button.addEventListener('click', () => requestInstall(button));
    bar.append(copy, button);
    (document.body || document.documentElement).appendChild(bar);
    fallbackBar = bar;
  }

  function removeFallbackBar() {
    if (fallbackBar && fallbackBar.parentNode) {
      fallbackBar.parentNode.removeChild(fallbackBar);
    }
    fallbackBar = null;
  }

  function hideCompatPrompts() {
    const selectors = [
      '[data-test-id*="browser"]',
      '[class*="unsupported"]',
      '[class*="browser-warning"]'
    ];
    for (const selector of selectors) {
      const nodes = Array.from(document.querySelectorAll(selector));
      for (const node of nodes) {
        const textValue = (node.textContent || '').trim();
        if (/切换到\\s*Chrome|Switch to Chrome|安装\\s*Chrome|Install Chrome/i.test(textValue)) {
          node.classList.add('zhi-cws-compat-hidden');
        }
      }
    }
  }

  function patchNativeButtons() {
    let patchedCount = 0;
    const candidates = selectors.flatMap((selector) => {
      try { return Array.from(document.querySelectorAll(selector)); } catch (_) { return []; }
    });
    for (const element of candidates) {
      const button = element.closest('button,[role="button"]') || element;
      const label = (button.textContent || '').trim();
      if (!/Add to Chrome|添加至 Chrome|添加到 Chrome|安装到 Zhi/i.test(label)) continue;
      if (button.dataset.zhiCwsPatched === '1') continue;
      button.dataset.zhiCwsPatched = '1';
      button.classList.add('zhi-cws-install-button');
      button.textContent = text.install;
      patchedCount += 1;
      button.addEventListener('click', (event) => {
        event.preventDefault();
        event.stopPropagation();
        if (event.stopImmediatePropagation) event.stopImmediatePropagation();
        requestInstall(button);
      }, true);
    }
    if (patchedCount > 0) removeFallbackBar();
    return patchedCount;
  }

  function localizeStoreText() {
    if (!Object.keys(translationMap).length) return;
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT);
    const nodes = [];
    while (nodes.length < 300) {
      const node = walker.nextNode();
      if (!node) break;
      nodes.push(node);
    }
    for (const node of nodes) {
      const value = (node.nodeValue || '').trim();
      const replacement = translationMap[value];
      if (replacement) node.nodeValue = node.nodeValue.replace(value, replacement);
    }
  }

  const patched = patchNativeButtons();
  if (patched === 0) ensureBar();
  hideCompatPrompts();
  localizeStoreText();
  const observer = new MutationObserver(() => {
    hideCompatPrompts();
    localizeStoreText();
    const count = patchNativeButtons();
    if (count === 0) ensureBar();
  });
  observer.observe(document.documentElement, { childList: true, subtree: true });
})();
`
}

function installCwsRequestHeaderShim(session: Electron.Session): void {
  if (appliedSessions.has(session)) return
  appliedSessions.add(session)
  const router = getWebRequestRouter(session)
  router.addBeforeSendHeadersHandler((details) => {
    if (!CWS_HOST_RE.test(details.url)) return null
    const headers = { ...details.requestHeaders }
    setHeader(headers, 'User-Agent', CHROME_UA)
    setHeader(headers, 'Sec-CH-UA', CH_UA)
    setHeader(headers, 'Sec-CH-UA-Platform', CH_UA_PLATFORM)
    setHeader(headers, 'Sec-CH-UA-Mobile', CH_UA_MOBILE)
    return { cancel: false, requestHeaders: headers }
  })
}

function setHeader(headers: Record<string, string | string[]>, name: string, value: string): void {
  const matchKey = Object.keys(headers).find((key) => key.toLowerCase() === name.toLowerCase())
  if (matchKey) headers[matchKey] = value
  else headers[name] = value
}
