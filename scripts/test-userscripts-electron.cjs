const assert = require('node:assert/strict')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { once } = require('node:events')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-userscript-qa-'))
const profile = path.join(temp, 'profile')
fs.mkdirSync(profile)
const checks = []
const delay = ms => new Promise(resolve => setTimeout(resolve, ms))
let endedHeldRequest = 0
let updatePayload = ''
let updateStatus = 200
let holdUpdate = false
let pendingUpdate
const server = http.createServer((req, res) => {
  if (req.url === '/script-update') {
    if (holdUpdate) { pendingUpdate = res; return }
    res.writeHead(updateStatus, { 'Content-Type': 'text/javascript' })
    res.end(updatePayload)
    return
  }
  if (req.url === '/request') { res.end('fixture body'); return }
  if (req.url === '/hold') {
    res.write('waiting')
    res.once('close', () => endedHeldRequest++)
    return
  }
  res.setHeader('Content-Type', 'text/html; charset=utf-8')
  res.end('<!doctype html><html><head><title>Fixture</title><script>document.dispatchEvent(new Event("fixture-first-script"))</script></head><body>local userscript test</body></html>')
})
function script(name, timing, grants, body) {
  return ['// ==UserScript==', '// @name ' + name, '// @namespace local.fixture', '// @version 1.0',
    '// @match http://127.0.0.1/*', '// @exclude */excluded*', '// @run-at ' + timing,
    ...grants.map(grant => '// @grant ' + grant), '// ==/UserScript==', body].join('\n')
}
async function until(action, label) {
  let last
  for (let i = 0; i < 125; i++) {
    try { last = await action(); if (last) return last } catch (e) { last = e.message }
    await delay(70)
  }
  throw new Error('Timed out waiting for ' + label + '; last = ' + JSON.stringify(last))
}
async function main() {
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const origin = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1', NODE_ENV: 'production' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  const app = await _electron.launch({ args: ['--user-data-dir=' + profile, process.env.ZHI_QA_MAIN || '.'], env, cwd: root })
  try {
    const page = await app.firstWindow()
    await page.waitForFunction(() => !!window.api?.userscriptInstall)
    assert.equal(path.dirname((await page.evaluate(() => window.api.getAboutInfo())).userDataPath), profile)
    const scripts = [
      script("Private author's storage", 'document-end', ['GM.setValue', 'GM.getValue', 'GM_cookie', 'GM_xmlhttpRequest'],
        `window.sharedFixtureFlag = 'storage';
         (async () => {
           const value = (await GM.getValue('counter', 0)) + 1;
           await GM.setValue('counter', value);
           await GM_cookie('set', {name: 'fixture', value: 'local-cookie'});
           const cookies = await GM_cookie('list', {name: 'fixture'});
           document.body.dataset.cookie = cookies[0].value;
           document.body.dataset.counter = String(await GM.getValue('counter', 0));
           GM_xmlhttpRequest({ url: '/request', onload: r => { document.body.dataset.result = r.responseText } });
           const held = GM_xmlhttpRequest({url: '/hold', onabort: () => { document.body.dataset.aborted = 'yes' }});
           setTimeout(() => held.abort(), 450);
         })().catch(error => { document.body.dataset.error = String(error) });`),
      script('Parallel fixture', 'document-idle', ['GM_getValue', 'GM_setValue'],
        `(async () => {
           const independent = await GM_getValue('counter', 'empty');
           document.body.dataset.other = String(independent);
           document.body.dataset.world = String(window.sharedFixtureFlag === undefined);
           await GM_setValue('otherValue', 1);
         })().catch(error => { document.body.dataset.otherError = String(error) });`),
      script('Plain marker', 'document-start', ['none'],
        `let beforeInline = false;
          document.addEventListener('fixture-first-script', () => { beforeInline = true }, {once: true});
          const mark = () => { document.body.dataset.started = 'yes'; document.body.dataset.early = String(beforeInline) };
          if (document.body) mark(); else document.addEventListener('DOMContentLoaded', mark, {once: true});`)
    ]
    const installed = []
    for (const code of scripts) {
      const item = await page.evaluate(code => window.api.userscriptInstall(code), code)
      assert.ok(item.id, JSON.stringify(item)); installed.push(item.id)
    }
    assert.equal((await page.evaluate(() => window.api.userscriptGetAll())).length, 3)
    checks.push('three normal installs from the management UI')
    const open = async (suffix, reuseTab = false) => {
      const url = origin + suffix
      await page.evaluate(([url, sameTab]) => {
        if (sameTab) window.api.openUrl(url, false)
        else window.api.createTab(url)
      }, [url, reuseTab])
      const read = () => app.evaluate(async ({webContents}, url) => {
        const contents = webContents.getAllWebContents().find(item => item.getURL() === url)
        return contents && contents.executeJavaScript("JSON.stringify({ready:document.readyState, ...document.body?.dataset})")
      }, url).then(raw => raw && JSON.parse(raw))
      await until(async () => (await read())?.ready === 'complete', url)
      return read
    }
    const first = await open('/first')
    await until(async () => {
      const d = await first()
      if (d.error || d.otherError) throw new Error(JSON.stringify(d))
      return d.aborted === 'yes' && d.result === 'fixture body' && d.started === 'yes' && d.counter === '1' &&
        d.cookie === 'local-cookie' && d.world === 'true' && d.other === 'empty'
    }, 'allowed APIs, cookie, script-specific storage, independent worlds and all timings')
    assert.equal((await first()).early, 'true', 'document-start must precede the first inline page script')
    await until(() => endedHeldRequest > 0, 'request socket closed after abort')
    checks.push('three lifecycle phases, independent worlds and separate per-script storage',
      'allowed same-origin cookie set/list and real Chromium request success and abort')
    const second = await open('/second', true)
    await until(async () => (await second()).counter === '2', 'another document preserved script storage')
    checks.push('new document receives a fresh script context and retains its storage')
    await page.evaluate(id => window.api.userscriptToggle(id, false), installed[0])
    const third = await open('/third')
    await until(async () => (await third()).other === 'empty', 'remaining script still executes')
    assert.equal((await third()).counter, undefined)
    const excluded = await open('/excluded')
    await delay(150)
    assert.equal((await excluded()).started, undefined)
    checks.push('disabling one script leaves the other enabled; exclude suppresses injection')
    await page.evaluate(id => window.api.userscriptToggle(id, true), installed[0])
    const recovery = await open('/recovered')
    await until(async () => (await recovery()).counter === '3', 'restored script')
    checks.push('re-enable restores injection and prior data')
    const limit=async(match,paused)=>page.evaluate(([value,match,paused])=>window.api.rulesSave({
      version:1,paused,items:[{id:'script-scope',kind:'script',value,match,enabled:true}]
    }),[installed[0],match,paused])
    await limit('other.example',false)
    const outside=await open('/scope-outside')
    await until(async()=>(await outside()).other==='empty','other scripts stay available')
    assert.equal((await outside()).counter,undefined)
    await limit('127.0.0.1',true)
    const paused=await open('/scope-paused')
    await until(async()=>(await paused()).other==='empty','unrestricted script still runs')
    assert.equal((await paused()).counter,undefined)
    await limit('127.0.0.1',false)
    const inside=await open('/scope-enabled')
    await until(async()=>(await inside()).counter==='4','resume scoped automation')
    const exception=await open('/excluded-again')
    await delay(130)
    assert.equal((await exception()).counter,undefined)
    checks.push('site scope, rule pause, resume and original script exclusions compose without widening access')
    const v1 = script('Installed update fixture', 'document-idle', ['none'], '')
      .replace('// @version 1.0', '// @version 1.0\n// @updateURL ' + origin + '/script-update')
    updatePayload = v1
    const updatable = await page.evaluate(url => window.api.userscriptInstallFromUrl(url), origin + '/script-update')
    assert.ok(updatable.success, updatable.error)
    await page.evaluate(id => window.api.userscriptToggle(id, false), updatable.id)
    updatePayload = v1.replace('@version 1.0', '@version 2.0')
    const update = () => page.evaluate(id => window.api.userscriptUpdate(id), updatable.id)
    assert.equal((await update()).newVersion, '2.0')
    const get = () => page.evaluate(id => window.api.userscriptGetAll().then(all => all.find(s => s.id === id)), updatable.id)
    assert.equal((await get()).enabled, false)
    updateStatus = 503
    assert.equal((await update()).success, false)
    assert.equal((await get()).meta.version, '2.0')
    checks.push('update preserves disable state and failed HTTP response retains previous installed code')
    holdUpdate = true
    const updating = update()
    await until(() => pendingUpdate, 'delayed update')
    assert.equal(await page.evaluate(id => window.api.userscriptRemove(id), updatable.id), true)
    pendingUpdate.end(v1.replace('@version 1.0', '@version 3.0'))
    assert.equal((await updating).success, false)
    assert.equal(await get(), undefined)
    checks.push('removal during a delayed update leaves the script removed')
  } finally {
    await app.close()
  }
}
main().catch(error => { console.error(error); process.exitCode = 1 }).finally(() => {
  server.close()
  server.closeAllConnections()
  if (path.dirname(temp) === path.resolve(os.tmpdir()) && path.basename(temp).startsWith('zhi-userscript-qa-')) {
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 4, retryDelay: 150 })
  }
  console.log(JSON.stringify({ passed: checks.length, checks }))
})
