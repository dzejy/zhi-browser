import type { WebContents } from 'electron'

export function setupChromeApiBridge(webContents: WebContents): void {
  const inject = (): void => {
    if (webContents.isDestroyed() || !webContents.getURL().startsWith('chrome-extension:')) return
    webContents.executeJavaScript(createChromeApiBridgeScript(), true).catch(() => {})
  }
  webContents.on('dom-ready', inject)
}

export function createChromeApiBridgeScript(): string {
  return `
(() => {
  if (location.protocol !== 'chrome-extension:') return;
  if (window.__zhiChromeBridgeInstalled) return;
  window.__zhiChromeBridgeInstalled = true;
  const chromeObject = window.chrome || {};
  window.chrome = chromeObject;
  let seq = 0;
  const pending = new Map();

  function getExtensionId() {
    return location.protocol === 'chrome-extension:' ? location.hostname : '';
  }

  function call(method, args, callback) {
    const callId = 'chrome_' + (++seq) + '_' + Math.random().toString(36).slice(2);
    const promise = new Promise((resolve, reject) => {
      pending.set(callId, { resolve, reject });
      window.postMessage({
        type: 'zhi-chrome-api-call',
        callId,
        method,
        extensionId: getExtensionId(),
        args
      }, '*');
      setTimeout(() => {
        if (!pending.has(callId)) return;
        pending.delete(callId);
        reject(new Error('chrome bridge timeout: ' + method));
      }, 30000);
    });
    if (typeof callback === 'function') {
      promise.then((value) => callback(value)).catch(() => callback());
    }
    return promise;
  }

  window.addEventListener('message', (event) => {
    if (event.source !== window || !event.data || event.data.type !== 'zhi-chrome-api-result') return;
    const item = pending.get(event.data.callId);
    if (!item) return;
    pending.delete(event.data.callId);
    if (event.data.error) item.reject(new Error(event.data.error));
    else item.resolve(event.data.result);
  });

  function bindNamespace(name, methods) {
    chromeObject[name] = chromeObject[name] || {};
    for (const [method, bridgeMethod] of Object.entries(methods)) {
      if (typeof chromeObject[name][method] === 'function') continue;
      chromeObject[name][method] = (...args) => {
        const callback = typeof args[args.length - 1] === 'function' ? args.pop() : undefined;
        return call(bridgeMethod, args, callback);
      };
    }
  }

  bindNamespace('bookmarks', {
    getTree: 'bookmarks.getTree',
    search: 'bookmarks.search',
    create: 'bookmarks.create',
    remove: 'bookmarks.remove',
    update: 'bookmarks.update'
  });
  bindNamespace('history', {
    search: 'history.search',
    deleteUrl: 'history.deleteUrl',
    deleteAll: 'history.deleteAll'
  });
  bindNamespace('tabs', {
    query: 'tabs.query',
    create: 'tabs.create',
    remove: 'tabs.remove'
  });
  bindNamespace('i18n', {
    getMessage: 'i18n.getMessage'
  });
  bindNamespace('theme', {
    getCurrent: 'theme.getCurrent'
  });
  bindNamespace('declarativeNetRequest', {
    getDynamicRules: 'declarativeNetRequest.getDynamicRules',
    updateDynamicRules: 'declarativeNetRequest.updateDynamicRules'
  });
})();
`
}
