"""UI regressions against a built Electron app, using an isolated disposable profile.

Run: npm run build; python scripts/verify-polish.py
Requires: pip install playwright (no separate browser download is needed).
"""
import json
import os
from pathlib import Path
import shutil
import sys
import socket
import subprocess
import tempfile
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Event, Thread

from playwright.sync_api import sync_playwright, expect

ROOT = Path(__file__).resolve().parents[1]
ui_only = '--ui-only' in sys.argv
OUT = ROOT / 'tmp-qa-ui' / ('audit-polish' if ui_only else 'polish')
OUT.mkdir(parents=True, exist_ok=True)
PROFILE = Path(tempfile.mkdtemp(prefix='zhi-polish-'))
checks = []
request_started = Event()
release_request = Event()
request_finished = Event()


class TestServer(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_GET(self):
        if self.path.startswith('/updated'):
            request_started.set()
            release_request.wait(15)
            self.close_connection = True
            request_finished.set()
            return
        body = b'<html><title>Navigation fixture</title><body>Local test page</body></html>'
        self.send_response(200)
        self.send_header('Content-Type', 'text/html')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


server = ThreadingHTTPServer(('127.0.0.1', 0), TestServer)
Thread(target=server.serve_forever, daemon=True).start()
engine_url = f'http://127.0.0.1:{server.server_port}/updated?q='


def check(name, condition):
    checks.append({'name': name, 'ok': bool(condition)})
    assert condition, name


entries = []
for index, name in enumerate(['阅读助手', '标签整理']):
    folder = PROFILE / f'fixture-{index}'
    folder.mkdir()
    (folder / 'manifest.json').write_text(json.dumps({
        'manifest_version': 3, 'name': name, 'version': '1.0.0',
        'description': '用于界面回归验证的本地测试扩展。',
        'icons': {'128': 'missing.png'}
    }), encoding='utf-8')
    entries.append({'id': chr(97 + index) * 32, 'path': str(folder),
                    'enabled': False, 'installedAt': 1793059200000, 'source': 'local'})
(PROFILE / 'extension-registry.json').write_text(json.dumps(entries), encoding='utf-8')
(PROFILE / 'browser-data').mkdir()
for filename in ['bookmarks.json', 'history.json']:
    (PROFILE / 'browser-data' / filename).write_text(json.dumps([None, 42, {'url': 'https://keep.test', 'title': 'Preserved fixture'}]), encoding='utf-8')
with socket.socket() as sock:
    sock.bind(('127.0.0.1', 0))
    port = sock.getsockname()[1]
env = dict(os.environ, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA='1', NODE_ENV='production')
env.pop('ELECTRON_RUN_AS_NODE', None)
env.pop('ELECTRON_RENDERER_URL', None)
log = (OUT / 'electron.log').open('w', encoding='utf-8')
proc = subprocess.Popen([
    str(ROOT / 'node_modules/electron/dist/electron.exe'),
    f'--remote-debugging-port={port}', f'--user-data-dir={PROFILE}', '.'
], cwd=ROOT, env=env, stdout=log, stderr=log, creationflags=subprocess.CREATE_NO_WINDOW)
try:
    for _ in range(120):
        try:
            urllib.request.urlopen(f'http://127.0.0.1:{port}/json/version', timeout=1).close()
            break
        except OSError:
            time.sleep(0.25)
    with sync_playwright() as p:
        browser = p.chromium.connect_over_cdp(f'http://127.0.0.1:{port}')
        context = browser.contexts[0]
        page = next(page for page in context.pages if 'index.html' in page.url and 'panel=true' not in page.url and '#' not in page.url)
        page.wait_for_load_state('networkidle')
        page.set_viewport_size({'width': 1440, 'height': 1000})
        errors = []
        page.on('pageerror', lambda error: errors.append(str(error)))
        about = page.evaluate('window.api.getAboutInfo()')
        check('explicit test profile is honored', Path(about['userDataPath']).resolve() == (PROFILE / 'browser-data').resolve())

        def navigate(route, selector):
            page.evaluate('async url => { const s = await window.api.getBrowserState(); await window.api.loadUrl(s.activeTabId, url) }', route)
            page.locator(selector).first.wait_for(state='visible')

        def no_overflow(selector):
            return page.locator(selector).evaluate('(el) => el.scrollWidth <= el.clientWidth + 2')

        navigate('zhi://newtab', '.newtab-page')
        check('malformed bookmark entries do not break startup', page.evaluate('async () => (await window.api.getBookmarks()).some(item => item.url === "https://keep.test")'))
        page.evaluate('() => { localStorage.setItem("zhi-nav-links", "null"); localStorage.setItem("zhi-nav-engines", "{}"); }')
        page.reload(wait_until='networkidle')
        page.locator('.newtab-page .search-input').wait_for()
        check('new tab recovers invalid stored shapes', page.locator('.nav-area').inner_text().find('生活') >= 0)
        search = page.locator('.newtab-page .search-input')
        search.fill('中文测试')
        search.evaluate("el => el.dispatchEvent(new KeyboardEvent('keydown', {key:'Enter', code:'Enter', bubbles:true, isComposing:true}))")
        check('IME confirmation does not navigate', page.evaluate('async () => { const s = await window.api.getBrowserState(); return s.tabs.find(t => t.id === s.activeTabId).url }') == 'zhi://newtab')

        def engine_dialog():
            page.locator('.engine-selector').click()
            page.locator('.engine-item.manage-btn').click()
            page.locator('.engine-list-item .url').first.wait_for()

        engine_dialog()
        page.locator('.engine-list-item .url').first.fill(engine_url)
        page.evaluate('''() => {
          const original = Storage.prototype.setItem;
          window.restoreTestStorage = () => { Storage.prototype.setItem = original };
          Storage.prototype.setItem = function(key, value) {
            if (key === 'zhi-nav-engines') throw new DOMException('Test quota exceeded', 'QuotaExceededError');
            return original.call(this, key, value);
          };
        }''')
        page.locator('.engine-manage-dialog .btn-save').click()
        expect(page.locator('.newtab-storage-error')).to_contain_text('修改尚未保存')
        expect(page.locator('.engine-manage-dialog')).to_be_visible()
        check('failed new tab save preserves disk data and edit dialog', page.evaluate('localStorage.getItem("zhi-nav-engines")') == '{}')
        page.screenshot(path=str(OUT / 'newtab-save-error.png'))
        page.evaluate('window.restoreTestStorage()')
        page.locator('.engine-manage-dialog .btn-save').click()
        expect(page.locator('.newtab-storage-error')).to_have_count(0)
        check('new tab saving recovers after storage becomes writable', True)
        engine_dialog()
        page.locator('.engine-manage-dialog .btn-reset').click()
        page.locator('.engine-manage-dialog .btn-cancel').click()
        check('reset followed by cancel preserves saved engines', page.evaluate("JSON.parse(localStorage.getItem('zhi-nav-engines'))[0].url") == engine_url)
        search.press('Enter')
        check('edited engine URL is used immediately', request_started.wait(5))

        navigate('zhi://extensions', '.ext-card')
        release_request.set()
        check('pending request completes after internal navigation', request_finished.wait(5))
        page.wait_for_timeout(800)
        check('old load failure cannot replace internal page', page.evaluate('async () => { const s = await window.api.getBrowserState(); const t = s.tabs.find(t => t.id === s.activeTabId); return t.url === "zhi://extensions" && !t.error && !t.isLoading }'))
        expect(page.locator('.ext-card')).to_have_count(2)
        expect(page.locator('.ext-card-icon img')).to_have_count(0)
        check('broken extension icons show initials', page.locator('.ext-card-icon span').count() == 2)
        page.get_by_label('搜索已安装扩展').fill('阅读')
        expect(page.locator('.ext-card')).to_have_count(1)
        page.get_by_label('搜索已安装扩展').fill('不存在')
        expect(page.get_by_text('没有符合条件的扩展')).to_be_visible()
        page.get_by_role('button', name='显示全部扩展', exact=True).click()
        expect(page.locator('.ext-card')).to_have_count(2)
        check('extension search and clear filters work', True)
        page.locator('.ext-card-open').first.focus()
        page.keyboard.press('Enter')
        expect(page.locator('.ext-detail')).to_be_visible()
        check('extension details open by keyboard', True)
        page.get_by_label('扩展商店链接或 ID').fill('invalid-id')
        page.get_by_role('button', name='从商店安装', exact=True).click()
        expect(page.locator('.ext-error')).to_contain_text('安装失败')
        expect(page.get_by_role('button', name='从商店安装', exact=True)).to_be_enabled()
        check('failed installation is visible and retryable', True)
        page.get_by_label('关闭错误提示').click()
        page.get_by_label('扩展商店链接或 ID').fill('')
        for mode in ['lumen', 'elegant']:
            page.evaluate("mode => document.documentElement.setAttribute('data-ui-variant', mode)", mode)
            page.screenshot(path=str(OUT / f'extensions-{mode}.png'))
            check(f'extensions {mode} desktop layout fits', no_overflow('.ext-page'))
        page.set_viewport_size({'width': 900, 'height': 800})
        page.screenshot(path=str(OUT / 'extensions-narrow.png'))
        check('extension details fit a narrow window', no_overflow('.ext-page') and no_overflow('.ext-body') and no_overflow('.ext-detail'))
        check('install field keeps a compact height', page.locator('.ext-search').bounding_box()['height'] <= 50)

        page.set_viewport_size({'width': 1440, 'height': 1000})
        navigate('zhi://themes', '.themes-page')
        page.locator('.themes-tabs').get_by_role('button', name='创建', exact=True).click()
        page.get_by_placeholder('我的 Zhi 主题').fill('雾蓝 · 测试主题')
        page.get_by_role('button', name='创建并应用', exact=True).click()
        expect(page.locator('.theme-tile.active')).to_contain_text('雾蓝')
        check('custom theme is created and active', True)
        for mode in ['lumen', 'elegant']:
            page.evaluate("mode => document.documentElement.setAttribute('data-ui-variant', mode)", mode)
            page.screenshot(path=str(OUT / f'themes-{mode}.png'))
            check(f'themes {mode} layout fits', no_overflow('.themes-page'))
        page.locator('.themes-tabs').get_by_role('button', name='商店', exact=True).click()
        page.locator('.themes-store-toolbar input').fill('invalid-id')
        page.get_by_role('button', name='安装并应用', exact=True).click()
        expect(page.locator('.themes-error')).to_contain_text('安装失败')
        expect(page.get_by_role('button', name='安装并应用', exact=True)).to_be_enabled()
        check('theme install errors are visible and retryable', True)
        page.get_by_label('关闭错误提示').click()
        page.locator('.themes-tabs').get_by_role('button', name='创建', exact=True).click()
        page.set_viewport_size({'width': 900, 'height': 800})
        page.screenshot(path=str(OUT / 'theme-editor-narrow.png'))
        check('theme editor fits a narrow window', no_overflow('.themes-page') and no_overflow('.themes-create'))

        def wait_for_document(url):
            page.wait_for_function('async url => { const s = await window.api.getBrowserState(); const t = s.tabs.find(t => t.id === s.activeTabId); return t.url === url && !t.isLoading && t.title === "Navigation fixture" && !t.error }', arg=url)
            for _ in range(100):
                targets = json.load(urllib.request.urlopen(f'http://127.0.0.1:{port}/json/list'))
                if any(item['url'] == url and item['title'] == 'Navigation fixture' for item in targets):
                    return
                page.wait_for_timeout(100)
            raise AssertionError(f'Native document did not navigate to {url}')

        for route in ['/first', '/second']:
            url = f'http://127.0.0.1:{server.server_port}{route}'
            page.evaluate('async url => { const s = await window.api.getBrowserState(); window.api.loadUrl(s.activeTabId, url) }', url)
            wait_for_document(url)
        check('normal pages still load after internal navigation', True)
        navigate('zhi://extensions', '.ext-page')
        page.evaluate('async () => { const s = await window.api.getBrowserState(); window.api.goBack(s.activeTabId) }')
        wait_for_document(f'http://127.0.0.1:{server.server_port}/first')
        check('back exits an internal page correctly', True)
        navigate('zhi://newtab', '.newtab-page')
        page.evaluate('async () => { const s = await window.api.getBrowserState(); window.api.goForward(s.activeTabId) }')
        wait_for_document(f'http://127.0.0.1:{server.server_port}/second')
        check('forward exits the new tab page correctly', True)
        if not ui_only:
            bridge_result = json.loads(subprocess.check_output(['node', str(ROOT / 'scripts/check-native-bridge.cjs'), f'http://127.0.0.1:{port}', f'http://127.0.0.1:{server.server_port}/second'], encoding='utf-8', timeout=10))
            check('real webpage cannot use postMessage to read bookmarks', bool(bridge_result.get('error')) and not bridge_result.get('result'))
        request_started.clear()
        release_request.clear()
        request_finished.clear()
        page.evaluate('async url => { const s = await window.api.getBrowserState(); window.api.loadUrl(s.activeTabId, url) }', engine_url)
        check('slow navigation starts before returning home', request_started.wait(5))
        navigate('zhi://newtab', '.newtab-page')
        release_request.set()
        check('cancelled home navigation request completes', request_finished.wait(5))
        page.wait_for_timeout(800)
        check('new tab remains idle after cancelled load fails', page.evaluate('async () => { const s = await window.api.getBrowserState(); const t = s.tabs.find(t => t.id === s.activeTabId); return t.url === "zhi://newtab" && t.isNewTab && !t.isLoading && !t.error }'))
        check('no renderer exceptions', not errors)
        print(json.dumps({'ok': True, 'checks': len(checks), 'output': str(OUT)}, ensure_ascii=False))
finally:
    release_request.set()
    server.shutdown()
    server.server_close()
    (OUT / 'result.json').write_text(json.dumps({'checks': checks, 'profile': str(PROFILE)}, ensure_ascii=False, indent=2), encoding='utf-8')
    if proc.poll() is None:
        subprocess.run(['taskkill', '/PID', str(proc.pid), '/T', '/F'], capture_output=True)
        proc.wait(timeout=10)
    log.close()

    if PROFILE.parent == Path(tempfile.gettempdir()) and PROFILE.name.startswith('zhi-polish-'):
        shutil.rmtree(PROFILE, ignore_errors=True)
