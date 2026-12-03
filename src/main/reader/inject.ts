// Used by extraction and translation so actions follow the article the user sees.
export const visibleDocument =
  "(document.querySelector('dialog#zhi-reader-dialog[open] > iframe')?.contentDocument || document)"

function escapeHtml(value: string): string {
  return value
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
}

export function createReaderInjectScript(
  article: {
    title: string
    content: string
    byline: string
    siteName: string
  },
  sourceUrl: string,
  timeOrigin: number
): string {
  const meta = [article.byline, article.siteName].filter(Boolean).map(escapeHtml).join(' · ')
  // The article sits in a scriptless frame. Keep the live page, its form values,
  // event listeners, iframes and scroll position intact underneath the modal.
  const documentHtml = `<!doctype html><html><head><meta charset="utf-8">
    <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src http: https: data:; form-action 'none'; frame-src 'none'">
    <style>
            * { margin: 0; padding: 0; box-sizing: border-box; }
            body {
              font-family: -apple-system, "Noto Sans SC", "Microsoft YaHei", sans-serif;
              line-height: 1.8;
              color: #2c2c2c;
              background: #fafafa;
              padding: 60px 20px;
              max-width: 720px;
              margin: 0 auto;
            }
            .reader-header { margin-bottom: 40px; border-bottom: 1px solid #eee; padding-bottom: 20px; }
            .reader-title { font-size: 28px; font-weight: 700; line-height: 1.3; margin-bottom: 12px; }
            .reader-meta { font-size: 14px; color: #626262; }
            .reader-content { font-size: 17px; overflow-wrap: anywhere; }
            .reader-content p { margin-bottom: 1.2em; }
            .reader-content h1, .reader-content h2, .reader-content h3 {
              margin-top: 1.5em; margin-bottom: 0.6em; font-weight: 600;
            }
            .reader-content img { max-width: 100%; height: auto; border-radius: 4px; margin: 16px 0; }
            .reader-content a { color: #205a98; text-decoration: underline; text-underline-offset: .15em; }
            .reader-content a:focus-visible { outline: 2px solid currentColor; outline-offset: 2px; }
            .reader-content blockquote {
              border-left: 3px solid #ddd; padding-left: 16px; margin: 16px 0; color: #555;
            }
            .reader-content pre, .reader-content code {
              font-family: "JetBrains Mono", "Fira Code", monospace;
              background: #f0f0f0; border-radius: 4px;
            }
            .reader-content pre { padding: 16px; overflow-x: auto; margin: 16px 0; }
            .reader-content code { padding: 2px 5px; font-size: 0.9em; }
            @media (prefers-color-scheme: dark) {
              body { background: #1a1a1a; color: #e0e0e0; }
              .reader-header { border-bottom-color: #333; }
              .reader-meta { color: #aaa; }
              .reader-content a { color: #6db3f8; }
              .reader-content blockquote { border-left-color: #444; color: #aaa; }
              .reader-content pre, .reader-content code { background: #2a2a2a; }
            }
          </style></head><body><article>
    <header class="reader-header"><h1 class="reader-title">${escapeHtml(article.title)}</h1><div class="reader-meta">${meta}</div></header>
    <main class="reader-content">${article.content}</main></article></body></html>`

  return `(() => {
    if (location.href !== ${JSON.stringify(sourceUrl)} || performance.timeOrigin !== ${JSON.stringify(timeOrigin)}) return false;
    if (document.getElementById('zhi-reader-dialog')?.open) return true;
    const dialog = document.createElement('dialog');
    dialog.id = 'zhi-reader-dialog';
    dialog.setAttribute('aria-label', '阅读模式');
    dialog.style.cssText = 'position:fixed;inset:0;width:100%;height:100%;max-width:none;max-height:none;border:0;padding:0;margin:0;background:#fafafa;color:#222;';
    const frame = document.createElement('iframe');
    frame.title = '文章正文';
    frame.setAttribute('sandbox','allow-same-origin');
    frame.style.cssText = 'border:0;width:100%;height:100%;display:block;';
    frame.addEventListener('load', () => {
      const doc = frame.contentDocument;
      if (!doc) return;
      doc.addEventListener('click', event => {
        const anchor = event.target.closest?.('a[href]');
        if (!anchor || event.button !== 0) return;
        event.preventDefault();
        const raw = anchor.getAttribute('href');
        if (!raw) return;
        let url;
        try { url = new URL(raw, ${JSON.stringify(sourceUrl)}); } catch { return; }
        const base = new URL(${JSON.stringify(sourceUrl)});
        if (url.hash && url.origin === base.origin && url.pathname === base.pathname && url.search === base.search) {
          try { doc.getElementById(decodeURIComponent(url.hash.slice(1)))?.scrollIntoView(); } catch {}
          return;
        }
        if (!['http:', 'https:'].includes(url.protocol) && !(base.protocol === 'file:' && url.protocol === 'file:')) return;
        if (event.ctrlKey || event.metaKey || event.shiftKey || anchor.target === '_blank') {
          window.open(url.href, '_blank', 'noopener');
        } else {
          window.location.assign(url.href);
        }
      });
    }, {once: true});
    frame.srcdoc = ${JSON.stringify(documentHtml)};
    const exit = document.createElement('button');
    exit.type = 'button';
    exit.textContent = '退出阅读';
    exit.style.cssText = 'position:absolute;top:16px;right:20px;padding:8px 16px;border:0;border-radius:6px;color:white;background:#333;cursor:pointer;';
    exit.addEventListener('click', () => dialog.close());
    dialog.addEventListener('close', () => {
      dialog.remove();
    }, {once:true});
    dialog.append(frame,exit);
    document.body.append(dialog);
    try { dialog.showModal(); } catch { dialog.remove(); return false; }
    return true;
  })()`
}

export const READER_EXIT_SCRIPT = `(() => {
  const dialog = document.getElementById('zhi-reader-dialog');
  if (!dialog?.open || typeof dialog.close !== 'function') return false;
  dialog.close();
  return true;
})()`
