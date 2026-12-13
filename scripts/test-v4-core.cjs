// Run from a built Zhi Browser checkout. No existing profiles or remote sites required.
const fs = require('node:fs')
const path = require('node:path')
const http = require('node:http')
const os = require('node:os')
const assert = require('node:assert/strict')
const root = process.cwd()
const { _electron } = require(require.resolve('playwright', { paths: [root] }))
const candidate = process.env.ZHI_QA_ELECTRON_EXE
const loader = path.join(
  root,
  'node_modules',
  'playwright-core',
  'lib',
  'server',
  'electron',
  'loader.js'
)
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-architect-'))
const data = path.join(dir, 'browser-data')
const hits = new Set()
const server = http.createServer((req, res) => {
  hits.add(req.url)
  res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' })
  res.end(
    '<title>' +
      req.url +
      '</title><link rel="icon" href="data:,"><a href="/from-menu" style="display:block;position:fixed;inset:0">local</a>'
  )
})
const wait = (ms) => new Promise((r) => setTimeout(r, ms))
const report = {}
let app, ui, origin
async function until(get, label, t = 9000) {
  const end = Date.now() + t
  do {
    const result = await get()
    if (result) return result
    await wait(50)
  } while (Date.now() < end)
  throw Error('Timed out: ' + label)
}
async function launch() {
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  app = await _electron.launch({
    ...(candidate ? { executablePath: candidate } : {}),
    args: [
      ...(candidate ? ['-r', loader] : []),
      '--user-data-dir=' + dir,
      '--no-proxy-server',
      '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1',
      '.'
    ],
    cwd: root,
    env,
    timeout: 25000
  })
  ui = await until(
    async () => {
      for (const p of app.context().pages()) {
        if (
          !p.isClosed() &&
          p.url().includes('/renderer/index.html') &&
          (await p.locator('.browser-shell').count())
        )
          return p
      }
    },
    'UI',
    18000
  )
  assert.equal(path.resolve((await api('getAboutInfo')).userDataPath), data)
  report.engine = await app.evaluate(() => ({
    electron: process.versions.electron,
    chromium: process.versions.chrome,
    node: process.versions.node
  }))
}
const api = (name, ...args) =>
  ui.evaluate(([name, args]) => window.api[name](...args), [name, args])
const state = () => api('getBrowserState')
const tabAt = async (url) => (await state()).tabs.find((t) => t.url === url && !t.isLoading)
const historyOf = async (url) => (await api('getHistory', 100)).find((h) => h.url === url)
async function title(tab, title) {
  await app.evaluate(
    ({ webContents }, [id, title]) =>
      webContents.fromId(id).executeJavaScript('document.title=' + JSON.stringify(title)),
    [tab.webContentsId, title]
  )
  await until(async () => (await tabAt(tab.url))?.title === title, 'new title')
  await wait(180)
}
async function sessionAt(url) {
  return await app.evaluate(({ webContents, session }, url) => {
    const wc = webContents.getAllWebContents().find((w) => !w.isDestroyed() && w.getURL() === url)
    return wc
      ? {
          defaultSession: wc.session === session.defaultSession,
          persistent: wc.session.isPersistent()
        }
      : null
  }, url)
}
// Intercept the native popup only in this QA instance. Use the real menu item handlers.
async function menuAction(tab, label) {
  return app.evaluate(
    async ({ Menu, webContents }, [id, label, linkURL]) => {
      const wc = webContents.fromId(id)
      const previous = Menu.prototype.popup
      let clicked = false
      try {
        Menu.prototype.popup = function () {
          const item = this.items.find((i) => i.label === label)
          if (item && item.enabled) {
            clicked = true
            item.click(item, undefined, {})
          }
        }
        wc.emit(
          'context-menu',
          {},
          { x: 12, y: 12, linkURL, selectionText: '', isEditable: false, hasImageContents: false }
        )
      } finally {
        Menu.prototype.popup = previous
      }
      return clicked
    },
    [tab.webContentsId, label, origin + '/from-menu']
  )
}
async function run() {
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  origin = 'http://127.0.0.1:' + server.address().port
  fs.mkdirSync(data, { recursive: true })
  const bad = '[{"id":"fake","url":"http://localhost/incomplete"'
  fs.writeFileSync(path.join(data, 'history.json'), bad)
  await launch()
  const a = origin + '/a',
    b = origin + '/b'
  await api('createTab', a, true)
  const first = await until(() => tabAt(a), 'A')
  await until(() => historyOf(a), 'A history')
  await wait(400)
  report.damagedFile = {
    originalReplaced: fs.readFileSync(path.join(data, 'history.json'), 'utf8') !== bad,
    historyFiles: fs.readdirSync(data).filter((n) => n.startsWith('history.'))
  }
  await api('createTab', b, true)
  await until(() => tabAt(b), 'B')
  await until(() => historyOf(b), 'B history')
  await wait(450)
  const before = await historyOf(a)
  report.orderBefore = (await api('getHistory', 5)).map((x) => new URL(x.url).pathname)
  await title(first, 'Test A changed')
  const after = await historyOf(a)
  report.titleChange = {
    idChanged: before.id !== after?.id,
    timeChanged: before.visitedAt !== after?.visitedAt,
    orderAfter: (await api('getHistory', 5)).map((x) => new URL(x.url).pathname)
  }
  report.deletePreviousId = {
    result: await api('historyDelete', [before.id]),
    stillExists: !!(await historyOf(a))
  }
  assert.equal((await api('historyDelete', [before.id])).success, false)
  const clear = await api('historyClear')
  const empty = !(await historyOf(a))
  await title(first, 'A new title after clear')
  report.afterClear = { clear, initiallyGone: empty, backWithoutNavigation: !!(await historyOf(a)) }
  assert.ok(
    (await menuAction(first, '在右侧分屏打开')) === false ||
      !(await api('splitViewGetState')).active
  )
  await api('switchTab', first.id)
  await menuAction(first, '在右侧分屏打开')
  await until(async () => (await api('splitViewGetState')).active, 'menu split')
  await ui.locator('.split-view-bar').waitFor({ timeout: 4000 })
  assert.equal((await api('splitViewGetState')).rightUrl, origin + '/from-menu')
  await api('splitViewClose')
  const p = origin + '/private'
  await api('incognitoNewTab', p)
  const priv = await until(() => tabAt(p), 'private')
  await wait(320)
  report.privateSource = {
    incognito: priv.isIncognito,
    session: await sessionAt(p),
    inHistory: !!(await historyOf(p))
  }
  assert.ok(priv.isIncognito)
  await api('duplicateTab', priv.id)
  await wait(800)
  const copy = (await state()).tabs.find((t) => t.id !== priv.id && t.url === p)
  report.duplicate = {
    opened: !!copy,
    incognito: copy?.isIncognito,
    inHistory: !!(await historyOf(p))
  }
  await api('switchTab', priv.id)
  await wait(250)
  const menuUrl = origin + '/from-menu'
  assert.equal((await api('splitViewOpen', menuUrl)).success, false)
  const splitClick = await menuAction(priv, '在右侧分屏打开')
  await wait(950)
  const split = await api('splitViewGetState')
  report.splitMenu = {
    clicked: splitClick,
    active: split.active,
    urlMatches: split.rightUrl === menuUrl,
    session: await sessionAt(menuUrl),
    toolbar: await ui.locator('.split-view-bar').count()
  }
  await api('splitViewClose')
  await wait(200)
  const linkClick = await menuAction(priv, '在新标签页打开')
  await wait(950)
  const target = await tabAt(menuUrl)
  report.newTabMenu = {
    clicked: linkClick,
    incognito: target?.isIncognito,
    session: await sessionAt(menuUrl),
    inHistory: !!(await historyOf(menuUrl))
  }
  await api('updateSettings', { restoreSession: true })
  await app.close()
  app = null
  const persisted = JSON.parse(fs.readFileSync(path.join(data, 'session.json'), 'utf8'))
  report.persisted = {
    sourceId: persisted.tabs.some((t) => t.id === priv.id),
    privateUrl: persisted.tabs.some((t) => t.url === p),
    menuUrl: persisted.tabs.some((t) => t.url === menuUrl)
  }
  for (const name of ['session.json', 'history.json', 'history.sqlite']) {
    const bytes = fs.readFileSync(path.join(data, name))
    for (const addr of [p, menuUrl]) assert.ok(!bytes.includes(addr), 'private URL in ' + name)
  }
  const workspaceBytes = fs.readFileSync(path.join(dir, 'workspaces.json'), { flag: 'a+' })
  for (const id of [priv.id, copy.id, target.id]) assert.ok(!workspaceBytes.includes(id))
  const tabs = Array.from({ length: 20 }, (_, i) => ({
    id: 'fixture' + i,
    url: origin + '/restore/' + i,
    isPinned: false
  }))
  fs.writeFileSync(path.join(data, 'session.json'), JSON.stringify({ tabs, activeIndex: 12 }))
  hits.clear()
  await launch()
  await until(async () => (await state()).tabs.length === tabs.length, 'restored tabs')
  await wait(2500)
  const restored = await state()
  report.restore = {
    tabs: restored.tabs.length,
    active: restored.activeTabId,
    uniquePagesRequested: [...hits].filter((s) => s.startsWith('/restore/')).length
  }
  await ui.evaluate(() => {
    window.__review = []
    window.__stopReview = window.api.onBrowserState((s) =>
      window.__review.push([s.tabs.length, new TextEncoder().encode(JSON.stringify(s)).length])
    )
  })
  const foreground = restored.tabs.find((t) => t.id === restored.activeTabId)
  for (let i = 0; i < 5; i++) await title(foreground, 'counter ' + i)
  report.broadcast = await ui.evaluate(() => {
    window.__stopReview()
    const a = window.__review
    return {
      events: a.length,
      tabEntries: a.reduce((n, t) => n + t[0], 0),
      equivalentJsonBytes: a.reduce((n, t) => n + t[1], 0)
    }
  })
  await ui.evaluate(() => {
    window.__keys = []
    window.__off = window.api.onBrowserState((s) => window.__keys.push(JSON.stringify(s)))
  })
  await app.evaluate(({ webContents }, id) => {
    const wc = webContents.fromId(id)
    wc.focus()
    for (let i = 0; i < 10; i++)
      for (const type of ['keyDown', 'keyUp']) wc.sendInputEvent({ type, keyCode: 'X' })
  }, foreground.webContentsId)
  await wait(700)
  report.keyboard = await ui.evaluate(() => {
    window.__off()
    const a = window.__keys
    return {
      keyPairs: 10,
      events: a.length,
      distinctSnapshots: new Set(a).size,
      totalTabEntries: a.reduce((n, s) => n + JSON.parse(s).tabs.length, 0)
    }
  })
  const sleeper = restored.tabs.find((t) => t.id !== restored.activeTabId)
  const slept = await api('hibernationHibernateTab', sleeper.id)
  await wait(250)
  const snapshot = (await state()).tabs.find((t) => t.id === sleeper.id)
  await api('duplicateTab', sleeper.id)
  await wait(600)
  const newTab = (await state()).tabs.find((t) => restored.tabs.every((x) => x.id !== t.id))
  report.duplicateSleeping = {
    slept,
    originalUrlShown: snapshot?.url === sleeper.url,
    copyOpened: !!newTab,
    copyIsNewTab: newTab?.isNewTab,
    copyMatchesOriginal: newTab?.url === sleeper.url
  }

  assert.equal(report.titleChange.idChanged, false)
  assert.equal(report.titleChange.timeChanged, false)
  assert.deepEqual(report.orderBefore, report.titleChange.orderAfter)
  assert.ok(report.damagedFile.historyFiles.some((v) => v.startsWith('history.json.recovery-')))
  assert.equal(report.deletePreviousId.stillExists, false)
  assert.ok(report.deletePreviousId.result.success)
  assert.equal(report.afterClear.backWithoutNavigation, false)
  assert.ok(report.duplicate.incognito && !report.duplicate.inHistory)
  assert.ok(report.newTabMenu.incognito && !report.newTabMenu.inHistory)
  assert.equal(report.newTabMenu.session.persistent, false)
  assert.equal(report.splitMenu.active, false)
  assert.equal(report.restore.uniquePagesRequested, 1)
  assert.equal(report.keyboard.events, 0)
  assert.ok(report.duplicateSleeping.copyMatchesOriginal && !report.duplicateSleeping.copyIsNewTab)
  console.log('PASS Snowline core regression')
}
run()
  .catch((e) => {
    report.error = String(e.stack)
    process.exitCode = 1
  })
  .finally(async () => {
    if (app) await app.close().catch(() => {})
    server.close()
    console.log(JSON.stringify(report, null, 2))
    const artifactDir = path.resolve(process.env.ZHI_QA_OUTPUT || 'tmp/v4')
    fs.mkdirSync(artifactDir, { recursive: true })
    fs.writeFileSync(path.join(artifactDir, 'core.json'), JSON.stringify(report, null, 2))
    if (
      path.dirname(dir) === path.resolve(os.tmpdir()) &&
      path.basename(dir).startsWith('zhi-architect-')
    )
      fs.rmSync(dir, { force: true, recursive: true, maxRetries: 4, retryDelay: 250 })
  })
