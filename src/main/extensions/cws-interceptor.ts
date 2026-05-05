import type { WebContents } from 'electron'
import { app } from 'electron'
import { getPreferences } from '../settings'
import {
  CWS_DETAIL_URL_PATTERN,
  getCwsInjectedText,
  getCwsTranslationMap,
  CWS_INSTALL_BUTTON_SELECTORS
} from './cws-interceptor.config'

export function parseCwsExtensionId(url: string): string | null {
  const match = url.match(CWS_DETAIL_URL_PATTERN)
  return match?.[1] || null
}

export function setupCwsInterceptor(webContents: WebContents): void {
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
  left: 50%;
  top: 16px;
  z-index: 2147483647;
  display: flex;
  align-items: center;
  gap: 14px;
  max-width: min(680px, calc(100vw - 32px));
  padding: 12px 14px 12px 16px;
  transform: translateX(-50%);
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
#zhi-cws-install-bar button {
  min-height: 34px;
  padding: 0 14px;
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

  function requestInstall(button) {
    if (button) button.textContent = text.installing;
    window.postMessage({ type: 'zhi-cws-install-request', extensionId }, '*');
  }

  window.addEventListener('message', (event) => {
    if (event.source !== window || !event.data || event.data.type !== 'zhi-cws-install-result') return;
    const button = document.querySelector('#zhi-cws-install-bar button');
    if (!button) return;
    button.textContent = event.data.success ? text.installed : text.failed;
  });

  function ensureBar() {
    if (document.getElementById('zhi-cws-install-bar')) return;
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
  }

  function patchNativeButtons() {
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
      button.addEventListener('click', (event) => {
        event.preventDefault();
        event.stopPropagation();
        requestInstall(button);
      }, true);
    }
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

  ensureBar();
  localizeStoreText();
  patchNativeButtons();
  const observer = new MutationObserver(() => { localizeStoreText(); patchNativeButtons(); });
  observer.observe(document.documentElement, { childList: true, subtree: true });
})();
`
}
