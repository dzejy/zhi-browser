// Exercises a built Electron app through its normal renderer API with a fresh profile.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-tab-lifecycle-'))
const reportDir = path.join(root, 'tmp-qa-ui', 'tab-lifecycle')
const checks = []
const samples = []
const soakMinutes = Number(process.argv.find(arg => arg.startsWith('--soak-minutes='))?.split('=')[1] || 0)
if (!Number.isFinite(soakMinutes) || soakMinutes < 0 || soakMinutes > 90) throw new Error('Invalid soak duration')
const checkpoints = []
const slowDocuments = []
const hits = new Map()
const held = new Map()
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const server = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://localhost')
  hits.set(url.pathname, (hits.get(url.pathname) || 0) + 1)
  if (url.pathname.startsWith('/hold/')) {
    held.set(url.pathname, res)
    return
  }
  if (url.pathname === '/offline' || (url.pathname === '/retry' && !retryOnline)) { res.destroy(); return }
  res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' })
  if (url.pathname === '/login') {
    res.end('<!doctype html><title>本机测试站</title><form onsubmit="event.preventDefault()"><label>账户<input name="user"></label><label>密码<input name="pass" type="password"></label><button>登录</button></form>')
    return
  }
  if (url.pathname === '/draft') {
    res.end('<!doctype html><title>草稿测试</title><textarea aria-label="草稿"></textarea><iframe title="子草稿" src="/draft-frame"></iframe>')
    return
  }
  if (url.pathname === '/draft-frame') {
    res.end('<!doctype html><textarea aria-label="子草稿"></textarea>')
    return
  }
  res.end('<html><head><title>' + url.pathname + '</title></head><body style="height:4000px">Article fixture</body></html>')
})

let app, page
let warnings = []
let retryOnline = false
const active = () => page.evaluate(async () => {
  const s = await window.api.getBrowserState()
  return s.tabs.find(t => t.id === s.activeTabId)
})
const invoke = (name, ...args) => page.evaluate(([name, args]) => window.api[name](...args), [name, args])
const native = (id) => app.evaluate(({ webContents }, id) => {
  const wc = webContents.fromId(id)
  if (!wc || wc.isDestroyed()) return null
  return { url: wc.getURL(), loading: wc.isLoadingMainFrame(), listeners: wc.listenerCount('did-stop-loading') }
}, id)
async function waitFor(read, description, timeoutMs = 6000) {
  const deadline = Date.now() + timeoutMs
  do {
    if (await read()) return
    await delay(50)
  } while (Date.now() < deadline)
  throw new Error('Timed out: ' + description)
}
async function check(name, action) {
  try { await action(); checks.push({ name, pass: true }) }
  catch (error) { checks.push({ name, pass: false, error: String(error) }) }
  const outcome = checks.at(-1)
  console.log(outcome.pass ? 'PASS' : 'FAIL', name, outcome.error || '')
}
async function launch() {
  if (app) {
    await app.close()
    app = null
  }
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  app = await _electron.launch({
    args: ['--trace-warnings', '--user-data-dir=' + dir, ...(process.argv.includes('--https-retry-only')
      ? ['--no-proxy-server', '--host-resolver-rules=MAP example.net ~NOTFOUND,MAP www.example.net ~NOTFOUND,MAP * 127.0.0.1']
      : []), process.env.ZHI_TAB_QA_ENTRY || '.'], cwd: root, env, timeout: 25000
  })
  await waitFor(async () => {
    for (const candidate of app.context().pages()) {
      if (!candidate.isClosed() && candidate.url().includes('/renderer/index.html') &&
        await candidate.locator('.browser-shell').count()) {
        page = candidate
        return true
      }
    }
    return false
  }, 'browser shell loaded', 15000)
  page.setDefaultTimeout(6000)
  const about = await invoke('getAboutInfo')
  assert.equal(path.resolve(about.userDataPath), path.join(dir, 'browser-data'))
  await app.evaluate(() => {
    globalThis.tabQaWarnings = []
    process.on('warning', warning => {
      if (warning.name === 'MaxListenersExceededWarning') globalThis.tabQaWarnings.push(warning.stack)
    })
  })
}
async function documentAt(tab, url) {
  let snapshot
  const started = Date.now()
  const requestPath = new URL(url).pathname
  const requestsAtStart = hits.get(requestPath) || 0
  let slow = null
  try {
    await waitFor(async () => {
      const n = await native(tab.webContentsId)
      const state = await invoke('getBrowserState')
      const s = state.tabs.find(t => t.id === tab.id)
      snapshot = { native: n, tab: s, active: state.activeTabId }
      if (soakMinutes && !slow && Date.now() - started > 6000) {
        const metrics = await app.evaluate(({ app, webContents }, id) => {
          const wc = webContents.fromId(id)
          const pid = wc?.getOSProcessId()
          const processes = app.getAppMetrics()
          const processInfo = processes.find(p => p.pid === pid)
          return {pid, processCount: processes.length, workingSetKB: processInfo?.memory?.workingSetSize,
            crashed: wc?.isCrashed()}
        }, tab.webContentsId)
        slow = {pathname:requestPath, round:samples.length+1, initial:snapshot, metrics,
          requestsAtStart, requestsAtDetection:hits.get(requestPath)||0}
        slowDocuments.push(slow)
      }
      return n && n.url === url && !n.loading && s?.url === url && !s.isLoading && !s.error
    }, 'tab and native document at ' + url, soakMinutes ? 30000 : 12000)
  } catch (error) { throw new Error(error.message + ' ' + JSON.stringify(snapshot)) }
  finally {
    if (slow) {
      slow.elapsedMs = Date.now()-started
      slow.final = snapshot
      slow.requestsAtEnd = hits.get(requestPath)||0
    }
  }
}

async function checkpointRecovery(url) {
  await launch()
  await invoke('updateSettings', { restoreSession: true })
  await invoke('createTab', url + '/checkpoint', true)
  await waitFor(async () => (await active())?.url === url + '/checkpoint', 'checkpoint fixture active')
  const retained = await active()
  await documentAt(retained, url + '/checkpoint')
  await invoke('incognitoNewTab', url + '/private-fixture')
  await waitFor(async () => (await active())?.isIncognito, 'private fixture active')
  await invoke('switchTab', retained.id)
  // Exit without close or before-quit callbacks, like a stopped browser process.
  await delay(2300)
  const proc = app.process()
  await app.evaluate(({ app }) => { setTimeout(() => app.exit(0), 0) })
  await waitFor(() => proc.exitCode !== null, 'isolated process stopped')
  app = null
  await launch()
  await waitFor(async () => (await active())?.id === retained.id, 'unsaved session restored')
  const tabs = (await invoke('getBrowserState')).tabs
  assert.ok(!tabs.some(t => t.url === url + '/private-fixture'))
  await documentAt(await active(), url + '/checkpoint')
}

async function protectDraft(url, framed) {
  await launch()
  const first = await active()
  const target = url + '/draft'
  await invoke('loadUrl', first.id, target)
  await documentAt(first, target)
  const guest = app.context().pages().find(p => p.url() === target)
  const field = framed ? guest.frameLocator('iframe').getByLabel('子草稿') : guest.getByLabel('草稿', { exact: true })
  await field.fill('虚构的未提交草稿')
  await invoke('createTab', url + '/other', true)
  await waitFor(async () => (await active()).id !== first.id, 'other tab active')
  await invoke('hibernationHibernateOthers')
  assert.equal((await native(first.webContentsId)).url, target)
  assert.equal(await field.inputValue(), '虚构的未提交草稿')
  await invoke('switchTab', first.id)
  await invoke('loadUrl', first.id, url + '/clean')
  await documentAt(first, url + '/clean')
  await invoke('createTab', url + '/last', true)
  await waitFor(async () => (await active()).id !== first.id, 'last tab active')
  assert.equal((await invoke('hibernationHibernateTab', first.id)).success, true)
}

async function main() {
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve))
  const url = 'http://127.0.0.1:' + server.address().port
  if (process.argv.includes('--https-retry-only')) {
    await check('www rules accept bare public apex names and reject private, scoped and non-DNS cases offline', () => {
      const ts = require('typescript')
      const vm = require('node:vm')
      const source = fs.readFileSync(path.join(root, 'src/main/navigation.ts'), 'utf8')
      const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText
      const sandbox = { URL, exports: {}, require: name => name.startsWith('.') ? {} : require(name) }
      vm.runInNewContext(compiled, sandbox)
      const fallback = sandbox.exports.getWwwFallbackUrl
      assert.equal(fallback('https://example.com/', -105), 'https://www.example.com/')
      assert.equal(fallback('https://example.co.uk:443', -105), 'https://www.example.co.uk/')
      for (const url of ['http://example.com/', 'https://www.example.com/', 'https://api.example.com/',
        'https://example.com:8443/', 'https://fixture-user@example.com/', 'https://example.com/path',
        'https://example.com/?x=1', 'https://example.com/#fixture', 'https://example.com/?', 'https://example.com/#',
        'https://localhost/', 'https://127.0.0.1/', 'https://[::1]/', 'https://printer/', 'https://printer.lan/',
        'https://service.internal/', 'https://host.local/', 'https://service.onion/', 'https://home.arpa/',
        'https://tenant.github.io/', 'https://co.uk/']) assert.equal(fallback(url, -105), null, url)
      for (const code of [-3, -101, -102, -118, -202]) assert.equal(fallback('https://example.com/', code), null)
    })
    await launch()
    const tab = await active()
    await app.evaluate(({ webContents }, id) => {
      globalThis.tabQaHttps = []
      globalThis.tabQaNetErrors = []
      const wc = webContents.fromId(id)
      wc.on('did-fail-load', (_event, code, reason, url, main) => {
        if (main) globalThis.tabQaNetErrors.push({ code, reason, url: url.slice(0, 120) })
      })
      wc.on('did-start-navigation', (_event, url, inPlace, main) => {
        if (main && !inPlace && url.startsWith('https:')) globalThis.tabQaHttps.push(url)
      })
    }, tab.webContentsId)
    const errors = async () => {
      const state = await active()
      const n = await native(tab.webContentsId)
      return state.error && n.url.startsWith('data:text/html') && !n.loading
    }
    const attempts = () => app.evaluate(() => globalThis.tabQaHttps)
    const waitForError = async (description, count) => {
      try { await waitFor(async () => (await attempts()).length >= count && await errors(), description, 12000) }
      catch (error) {
        const state = await active(), guest = await native(tab.webContentsId)
        const failures = await app.evaluate(() => globalThis.tabQaNetErrors)
        throw new Error(error.message + ' ' + JSON.stringify({ state: state.url, error: state.error,
          guest: guest?.url.slice(0, 120), loading: guest?.loading, attempts: await attempts(), failures }))
      }
    }
    const f5 = () => app.evaluate(({ webContents }, id) => {
      const wc = webContents.fromId(id)
      wc.focus()
      wc.sendInputEvent({ type: 'keyDown', keyCode: 'F5' })
      wc.sendInputEvent({ type: 'keyUp', keyCode: 'F5' })
    }, tab.webContentsId)
    const closed = http.createServer()
    await new Promise(r => closed.listen(0, '127.0.0.1', r))
    const port = closed.address().port
    await new Promise(r => closed.close(r))
    const local = 'https://localhost:' + port + '/fixture?mode=qa'
    await check('a refused local HTTPS endpoint keeps its complete address, and F5 retries only that endpoint', async () => {
      await invoke('loadUrl', tab.id, local)
      await waitForError('local connection refusal', 1)
      assert.equal((await active()).error.url, local)
      assert.equal((await active()).error.errorCode, -102)
      assert.deepEqual(await attempts(), [local])
      await f5()
      await waitForError('second connection refusal', 2)
      assert.deepEqual(await attempts(), [local, local])
    })
    await check('simulated apex DNS errors try www once and leave the original address available to retry', async () => {
      await app.evaluate(() => { globalThis.tabQaHttps = [] })
      const apex = 'https://example.net/', www = 'https://www.example.net/'
      await invoke('loadUrl', tab.id, apex)
      await waitForError('simulated DNS failure', 1)
      assert.deepEqual(await attempts(), [apex, www])
      assert.equal((await active()).error.url, apex)
      await f5()
      await waitForError('second DNS failure', 4)
      assert.deepEqual(await attempts(), [apex, www, apex, www])
      assert.equal((await active()).error.url, apex)
    })
    return
  }
  if (process.argv.includes('--checkpoint-only')) {
    await check('live session survives an exit without close hooks and excludes private pages', () => checkpointRecovery(url))
    return
  }
  if (process.argv.includes('--draft-only')) {
    await check('hibernating other tabs preserves a typed draft until navigation', () => protectDraft(url, false))
    await check('a draft inside a child frame also prevents hibernation', () => protectDraft(url, true))
    return
  }
  if (process.argv.includes('--renderer-crash-only')) {
    await check('a stopped web renderer shows a recovery page and reloads the original address', async () => {
      await launch()
      const tab = await active()
      const target = url + '/renderer-recovery'
      await invoke('loadUrl', tab.id, target)
      await documentAt(tab, target)
      await app.evaluate(({ webContents }, id) => {
        const wc = webContents.fromId(id)
        wc.once('render-process-gone', (_event, details) => { globalThis.tabQaCrashReason = details.reason })
        wc.forcefullyCrashRenderer()
      }, tab.webContentsId)
      await waitFor(() => app.evaluate(() => Boolean(globalThis.tabQaCrashReason)), 'test page process stopped')
      await waitFor(async () => (await active())?.error?.url === target && (await native(tab.webContentsId)).url.startsWith('data:text/html'), 'recovery page')
      await waitFor(async () => !(await native(tab.webContentsId)).loading, 'recovery document ready')
      const png = await app.evaluate(async ({ webContents }, id) => (await webContents.fromId(id).capturePage()).toPNG().toString('base64'), tab.webContentsId)
      fs.mkdirSync(reportDir, { recursive: true })
      fs.writeFileSync(path.join(reportDir, 'renderer-crash-recovery.png'), Buffer.from(png, 'base64'))
      await invoke('reload', tab.id)
      await documentAt(tab, target)
    })
    return
  }
  const oldSleep = { enabled: false, timeoutMinutes: 18, whitelist: ['fixture.invalid'] }
  const oldSleepRaw = JSON.stringify(oldSleep)
  fs.writeFileSync(path.join(dir, 'hibernation.json'), oldSleepRaw)
  await launch()
  await check('legacy hibernation settings migrate, disk failure is reported, reset survives restart', async () => {
    assert.deepEqual(await invoke('hibernationGetPrefs'), oldSleep)
    assert.deepEqual((await invoke('getSettings')).hibernation, oldSleep)
    const file = path.join(dir, 'browser-data', 'preferences.json')
    fs.renameSync(file, file + '.fixture')
    fs.mkdirSync(file)
    try {
      await assert.rejects(invoke('updateSettings', { hibernation: { timeoutMinutes: 22 } }))
      assert.deepEqual(await invoke('hibernationGetPrefs'), oldSleep)
    } finally {
      fs.rmdirSync(file)
      fs.renameSync(file + '.fixture', file)
    }
    await invoke('updateSettings', { hibernation: { timeoutMinutes: 22 } })
    assert.equal((await invoke('hibernationGetPrefs')).timeoutMinutes, 22)
    await invoke('resetPreferenceGroup', 'hibernation')
    await launch()
    assert.deepEqual(await invoke('hibernationGetPrefs'), (await invoke('getSettings')).hibernation)
    assert.equal((await invoke('hibernationGetPrefs')).timeoutMinutes, 30)
    assert.equal(fs.readFileSync(path.join(dir, 'hibernation.json'), 'utf8'), oldSleepRaw)
  })
  const tab = await active()
  await invoke('loadUrl', tab.id, url + '/first')
  await documentAt(tab, url + '/first')
  const firstURL = url + '/first'
  await check('reload of new tab does not request the hidden previous document', async () => {
    await invoke('loadUrl', tab.id, 'zhi://newtab')
    await waitFor(async () => (await active()).isNewTab, 'new tab active')
    const before = hits.get('/first')
    await invoke('reload', tab.id)
    await delay(400)
    assert.equal(hits.get('/first'), before)
  })
  await check('stopped navigation cannot overwrite new tab or settings', async () => {
    for (const [index, route] of ['zhi://newtab', 'zhi://settings'].entries()) {
      const path = '/hold/' + index
      await invoke('loadUrl', tab.id, url + path)
      await waitFor(() => held.has(path), 'slow request arrived')
      await invoke('loadUrl', tab.id, route)
      held.get(path).destroy()
      await delay(160)
      const s = await active()
      assert.equal(s.url, route)
      assert.equal(s.isLoading, false)
      assert.equal(s.error, null)
    }
  })
  await check('back and forward still load the targeted native documents', async () => {
    await invoke('loadUrl', tab.id, firstURL)
    await documentAt(tab, firstURL)
    await invoke('loadUrl', tab.id, url + '/second')
    await documentAt(tab, url + '/second')
    await invoke('goBack', tab.id)
    await documentAt(tab, firstURL)
    await invoke('goForward', tab.id)
    await documentAt(tab, url + '/second')
  })
  await check('retry button in the native error document opens the recovered page', async () => {
    const target = url + '/retry'
    await invoke('loadUrl', tab.id, target)
    await waitFor(async () => {
      const view = await native(tab.webContentsId)
      if (!view?.url.startsWith('data:text/html') || view.loading) return false
      const retryUrl = await app.evaluate(({ webContents }, id) => webContents.fromId(id).mainFrame.executeJavaScript(
        "document.querySelector('.actions .primary')?.dataset.retryUrl"), tab.webContentsId)
      return retryUrl === target
    }, 'rendered retry button for the failed document')
    retryOnline = true
    await app.evaluate(({ webContents }, id) => webContents.fromId(id).mainFrame.executeJavaScript(
      "document.querySelector('.actions .primary').click()"), tab.webContentsId)
    await documentAt(tab, target)
  })

  const views = () => app.evaluate(({ webContents }) => webContents.getAllWebContents().length)
  await check('failed first split open releases its hidden page and allows recovery', async () => {
    const before = await views()
    assert.equal((await invoke('splitViewOpen', url + '/offline')).success, false)
    const state = await invoke('splitViewGetState')
    const count = await views()
    assert.deepEqual({ active: state.active, rightUrl: state.rightUrl, views: count }, { active: false, rightUrl: null, views: before })
  })
  await invoke('splitViewClose')
  await check('split navigation and close return to the original number of pages', async () => {
    const before = await views()
    assert.equal((await invoke('splitViewOpen', url + '/right')).success, true)
    assert.equal(await invoke('splitViewNavigate', url + '/right2'), true)
    assert.equal((await invoke('splitViewGetState')).rightUrl, url + '/right2')
    assert.equal(await invoke('splitViewClose'), true)
    await waitFor(async () => await views() === before, 'right page released')
  })
  await check('rapid preview show and hide does not reopen its hidden window', async () => {
    await page.evaluate(async () => {
      const show = window.api.tabPreviewShow({ x: 400, y: 150, kind: 'newtab' })
      await window.api.tabPreviewHide()
      await show
    })
    assert.equal(await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows().some(w =>
      w.webContents.getURL().startsWith('data:text/html') && w.isVisible())), false)
  })
  await check('moving off a tab during screenshot capture does not show a late preview', async () => {
    await invoke('tabPreviewClear', tab.webContentsId)
    await app.evaluate(({ webContents, BrowserWindow }, id) => {
      const wc = webContents.fromId(id)
      const capture = wc.capturePage.bind(wc)
      globalThis.tabQaPreviewShows = 0
      const win = BrowserWindow.getAllWindows().find(w => w.webContents.getURL().startsWith('data:text/html'))
      win.on('show', () => globalThis.tabQaPreviewShows++)
      wc.capturePage = async () => {
        wc.capturePage = capture
        await new Promise(resolve => { globalThis.tabQaReleaseCapture = resolve })
        return capture()
      }
    }, tab.webContentsId)
    await page.mouse.move(1, 1)
    await page.locator('.tab.active').hover()
    await waitFor(() => app.evaluate(() => Boolean(globalThis.tabQaReleaseCapture)), 'capture started')
    await page.locator('.zhi-logo-btn').hover()
    await app.evaluate(() => globalThis.tabQaReleaseCapture())
    await delay(700)
    assert.equal(await app.evaluate(() => globalThis.tabQaPreviewShows), 0)
  })
  await check('navigation and tab churn release pages and return listener counts to baseline', async () => {
    const before = await views()
    const began = Date.now()
    for (let i = 0; i < 18 || Date.now() - began < soakMinutes * 60000; i++) {
      await invoke('loadUrl', tab.id, url + '/round-' + i)
      await documentAt(tab, url + '/round-' + i)
      await invoke('createTab', url + '/aux')
      await waitFor(async () => (await active()).id !== tab.id, 'aux tab active')
      const temp = await active()
      await documentAt(temp, url + '/aux')
      await invoke('switchTab', tab.id)
      await invoke('closeTab', temp.id)
      await waitFor(async () => !(await native(temp.webContentsId)), 'closed native page destroyed')
      samples.push((await native(tab.webContentsId)).listeners)
      if (soakMinutes && (i===0 || (i+1)%25===0)) {
        const live=await views()
        checkpoints.push({round:i+1,seconds:Math.round((Date.now()-began)/1000),views:live,listeners:samples.at(-1)})
        assert.equal(live,before)
        assert.equal(samples.at(-1),samples[0])
        fs.mkdirSync(reportDir,{recursive:true})
        fs.writeFileSync(path.join(reportDir,'soak-progress.json'),JSON.stringify(checkpoints,null,2))
      }
      if (soakMinutes) await delay(550)
    }
    assert.equal(await views(), before)
    assert.equal(samples.at(-1), samples[0])
    warnings = await app.evaluate(() => globalThis.tabQaWarnings)
    assert.deepEqual(warnings, [])
  })
  await check('hibernation unloads the native document and restores it on selection', async () => {
    await invoke('createTab', url + '/sleeping')
    await waitFor(async () => (await active()).id !== tab.id, 'second tab')
    const second = await active()
    await documentAt(second, url + '/sleeping')
    await app.evaluate(({ webContents }, id) => webContents.fromId(id).executeJavaScript('scrollTo(0,600)'), second.webContentsId)
    await invoke('switchTab', tab.id)
    assert.equal((await invoke('hibernationHibernateTab', second.id)).success, true)
    await waitFor(async () => (await native(second.webContentsId)) === null, 'released native renderer')
    const frozen = (await invoke('getBrowserState')).tabs.find(t => t.id === second.id)
    assert.equal(frozen.webContentsId, -1)
    assert.equal(frozen.lifecycle, 'sleeping')
    await invoke('switchTab', second.id)
    await waitFor(async () => (await active())?.id === second.id && (await active()).webContentsId > 0, 'new renderer')
    const resumed = await active()
    assert.notEqual(resumed.webContentsId,second.webContentsId)
    await documentAt(resumed, url + '/sleeping')
    await waitFor(() => app.evaluate(({ webContents }, id) => webContents.fromId(id).executeJavaScript('scrollY === 600'), resumed.webContentsId), 'scroll restored')
    await invoke('switchTab', tab.id)
  })
  await check('session persists a hibernated tab across a full restart', async () => {
    const list = (await invoke('getBrowserState')).tabs
    const sleeping = list.find(t => t.url === url + '/sleeping')
    assert.ok(sleeping)
    await invoke('switchTab', tab.id)
    await invoke('updateSettings', { restoreSession: true })
    await invoke('hibernationHibernateTab', sleeping.id)
    await app.close()
    app = null
    const session = JSON.parse(fs.readFileSync(path.join(dir, 'browser-data', 'session.json'), 'utf8'))
    assert.ok(session.tabs.some(t => t.url === url + '/sleeping'), 'hibernated document missing on disk')
    await launch()
    await waitFor(async () => (await invoke('getBrowserState')).tabs.some(t => t.url === url + '/sleeping'), 'restored session')
    const restored = (await invoke('getBrowserState')).tabs.find(t => t.url === url + '/sleeping')
    assert.equal(restored.id, sleeping.id)
    assert.equal((await active()).id, tab.id)
  })
  await check('damaged session rows retain valid pages, active index, and recoverable disk contents', async () => {
    if (app) await app.close()
    app = null
    const data = path.join(dir, 'browser-data')
    const raw = JSON.stringify({ tabs: [null, { url: 2 }, { url: 'http://' }, { url: url + '/legacy', isPinned: true },
      { id: 'restored42', url: url + '/kept' }], activeIndex: 4 })
    fs.writeFileSync(path.join(data, 'session.json'), raw)
    await launch()
    await waitFor(async () => (await active())?.id === 'restored42', 'original active tab')
    const tabs = (await invoke('getBrowserState')).tabs
    assert.equal(tabs.length, 2)
    assert.ok(tabs.some(t => t.url === url + '/legacy' && t.isPinned && t.id))
    await app.close()
    app = null
    const originalPreserved = fs.readdirSync(data).some(name => name.startsWith('session.json.recovery-') &&
      fs.readFileSync(path.join(data, name), 'utf8') === raw)
    assert.ok(originalPreserved)
  })
  await launch()
  await check('a local login shows its origin and can save and fill a disposable credential', async () => {
    const loginTab = await active()
    const target = url + '/login'
    await invoke('loadUrl', loginTab.id, target)
    await documentAt(loginTab, target)
    const login = app.context().pages().find(p => p.url() === target)
    assert.ok(login)
    await login.locator('[name=user]').fill('fixture-user')
    await login.locator('[name=pass]').fill('fixture-password')
    await login.getByRole('button', { name: '登录', exact: true }).click()
    const save = page.locator('.password-save-prompt')
    await save.waitFor({ state: 'visible', timeout: 4000 })
    assert.ok((await save.textContent()).includes(url))
    fs.mkdirSync(reportDir, { recursive: true })
    await page.screenshot({ path: path.join(reportDir, 'password-save-prompt.png') })
    await save.getByRole('button', { name: '保存' }).click()
    await waitFor(async () => (await invoke('passwordsGetAll')).some(p => p.username === 'fixture-user'), 'password persisted')
    await invoke('reload', loginTab.id)
    await documentAt(loginTab, target)
    const fill = page.locator('.password-fill-prompt')
    await fill.waitFor({ state: 'visible', timeout: 4000 })
    assert.ok((await fill.textContent()).includes(url))
    await fill.locator('.primary').first().click()
    await waitFor(async () => (await login.locator('[name=pass]').inputValue()) === 'fixture-password', 'password filled')
    assert.equal(await login.locator('[name=user]').inputValue(), 'fixture-user')
  })
  await check('closing the main window disposes the hidden preview and active split and exits Electron', async () => {
    await invoke('tabPreviewShow', { x: 400, y: 150, kind: 'newtab' })
    await invoke('tabPreviewHide')
    assert.equal((await invoke('splitViewOpen', url + '/right')).success, true)
    const proc = app.process()
    await app.evaluate(({ BaseWindow, BrowserWindow }) => {
      const windows = new Set(BrowserWindow.getAllWindows().map(w => w.id))
      const mainWindow = BaseWindow.getAllWindows().find(w => !windows.has(w.id))
      if (!mainWindow) throw new Error('missing main window')
      setTimeout(() => mainWindow.close(), 0)
    })
    await waitFor(() => proc.exitCode !== null, 'clean desktop exit')
    assert.equal(proc.exitCode, 0)
    app = null
  })
}
main().catch(error => checks.push({ name: 'setup/runner', pass: false, error: String(error) })).finally(async () => {
  if (app) await app.close().catch(() => {})
  server.closeAllConnections()
  await new Promise(resolve => server.close(resolve))
  if (path.dirname(dir) === path.resolve(os.tmpdir()) && path.basename(dir).startsWith('zhi-tab-lifecycle-')) {
    try {
      fs.rmSync(dir, { recursive: true, force: true, maxRetries: 8, retryDelay: 300 })
    } catch (error) { checks.push({ name: 'temporary profile cleanup', pass: false, error: String(error) }) }
  }
  fs.mkdirSync(reportDir, { recursive: true })
  const report = { passed: checks.filter(x => x.pass).length, checks, samples, warnings, ...(soakMinutes ? {soakMinutes,checkpoints,slowDocuments} : {}) }
  const filename = process.argv.includes('--https-retry-only') ? 'https-retry.json'
    : process.argv.includes('--renderer-crash-only') ? 'renderer-crash.json'
    : process.argv.includes('--draft-only') ? 'hibernation-drafts.json'
    : process.argv.includes('--checkpoint-only') ? 'session-checkpoint.json'
    : soakMinutes ? 'audit-soak.json' : process.argv.includes('--before') ? 'before.json' : 'after.json'
  fs.writeFileSync(path.join(reportDir, filename), JSON.stringify(report, null, 2))
  console.log(JSON.stringify(report, null, 2))
  if (checks.some(x => !x.pass)) process.exitCode = 1
})
