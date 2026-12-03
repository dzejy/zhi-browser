import { gmNames, hasGrant } from './grants'

export function generateGMApiScript(
  scriptId: string,
  meta: {
    grant: string[]
    name: string
    version: string
    description: string
    author: string
    namespace: string
  },
  resources: Record<string, { text: string; dataUrl: string }> = {}
): string {
  if (meta.grant.includes('none') || !meta.grant.length) return ''
  const exposed = Object.entries(gmNames).filter(([method]) => hasGrant(meta.grant, method))
  const exports = exposed.map(([, [legacy, modern]]) =>
    'window.' + legacy + ' = ' + legacy + '; GM.' + modern + ' = ' + legacy + ';'
  ).join('\n')

  return `
(function() {
  const __scriptId = ${JSON.stringify(scriptId)};
  const __scriptMeta = ${JSON.stringify({
    name: meta.name,
    version: meta.version,
    description: meta.description,
    author: meta.author,
    namespace: meta.namespace
  })};

  const __sendGM = window.__zhiGM.call;
  let __requestId = 0;

  const GM_info = {
    script: __scriptMeta,
    scriptHandler: 'Zhi Browser',
    version: '1.0.0'
  };
  const __resources = ${JSON.stringify(resources)};

  function GM_addStyle(css) {
    const style = document.createElement('style');
    style.textContent = css;
    (document.head || document.documentElement).appendChild(style);
    return style;
  }

  function GM_addElement(parentOrTag, tagOrAttributes, maybeAttributes) {
    const parent = typeof parentOrTag === 'string' ? document.body : parentOrTag;
    const tag = typeof parentOrTag === 'string' ? parentOrTag : tagOrAttributes;
    const attrs = (typeof parentOrTag === 'string' ? tagOrAttributes : maybeAttributes) || {};
    const element = document.createElement(tag || 'div');
    Object.keys(attrs).forEach((key) => {
      if (key === 'textContent') element.textContent = attrs[key];
      else element.setAttribute(key, String(attrs[key]));
    });
    (parent || document.body || document.documentElement).appendChild(element);
    return element;
  }

  function GM_getResourceText(name) {
    return (__resources[name] && __resources[name].text) || '';
  }

  function GM_getResourceURL(name) {
    return (__resources[name] && __resources[name].dataUrl) || '';
  }

  async function GM_getValue(key, defaultValue) {
    const result = await __sendGM('getValue', { key, defaultValue });
    return result;
  }

  async function GM_setValue(key, value) {
    await __sendGM('setValue', { key, value });
  }

  async function GM_deleteValue(key) {
    await __sendGM('deleteValue', { key });
  }

  async function GM_listValues() {
    return await __sendGM('listValues', {});
  }

  function GM_xmlhttpRequest(details) {
    const requestId = String(++__requestId);
    let aborted = false;
    const promise = __sendGM('xmlhttpRequest', {
      requestId,
      url: details.url,
      method: details.method || 'GET',
      headers: details.headers || {},
      data: details.data || null,
      responseType: details.responseType || '',
      timeout: details.timeout || 30000
    });

    promise.then((response) => {
      if (!aborted && details.onload) details.onload(response);
    }).catch((error) => {
      if (!aborted && details.onerror) details.onerror({ error: error.message });
    });

    return { abort: () => {
      if (aborted) return;
      aborted = true;
      __sendGM('abortRequest', { requestId }).catch(() => {});
      if (details.onabort) details.onabort();
    } };
  }

  function GM_download(detailsOrUrl, filename) {
    const details = typeof detailsOrUrl === 'string'
      ? { url: detailsOrUrl, name: filename || '' }
      : (detailsOrUrl || {});
    __sendGM('download', { url: details.url, name: details.name || details.filename || '' })
      .then(() => { if (details.onload) details.onload(); })
      .catch((error) => { if (details.onerror) details.onerror({ error: error.message }); });
  }

  function GM_cookie(action, details, callback) {
    const promise = __sendGM('cookie', { action, details: details || {} });
    if (callback) promise.then(callback).catch(() => callback(null));
    return promise;
  }

  function GM_notification(textOrDetails, title, image, onclick) {
    let details;
    if (typeof textOrDetails === 'string') {
      details = { text: textOrDetails, title: title || '', image: image || '' };
    } else {
      details = textOrDetails;
    }
    __sendGM('notification', details).then(() => {
      if (onclick) onclick();
    }).catch(() => {});
  }

  function GM_setClipboard(text, type) {
    __sendGM('setClipboard', { text, type: type || 'text/plain' });
  }

  function GM_openInTab(url, options) {
    const opts = typeof options === 'boolean' ? { active: !options } : (options || {});
    __sendGM('openInTab', { url, active: opts.active !== false });
    return { close: () => {} };
  }

  function GM_registerMenuCommand(name, callback, accessKey) {
    const cmdId = __scriptId + '_cmd_' + name;
    __sendGM('registerMenuCommand', { name, cmdId });
  }

  function GM_log(message) {
    console.log('[UserScript ' + __scriptMeta.name + ']', message);
  }

  const GM = { info: GM_info };
  window.GM_info = GM_info;
  ${exports}
  window.GM = GM;
  ${meta.grant.includes('unsafeWindow') ? 'window.unsafeWindow = window;' : ''}
})();
`
}
