// Run with no flags for eight real hours. --pilot exercises the same workload
// at short intervals to check the fixture; it is never recorded as an eight-hour pass.
const fs = require('node:fs')
const path = require('node:path')
const assert = require('node:assert/strict')
const { createHash } = require('node:crypto')
const { fixture } = require('./qa/harness.cjs')
const { memory, range, seed, sleep } = require('./qa/measure.cjs')
const pilot = process.argv.includes('--pilot')
const duration = pilot ? 120000 : 8 * 60 * 60 * 1000
const interval = pilot ? 6000 : 60000
const name = pilot ? 'soak-pilot' : 'soak-8h'
let offline = false
let requests = 0
const h = fixture(name, (req, res) => {
  requests++
  if (offline && req.url === '/offline') {
    req.socket.destroy()
    return
  }
  res.writeHead(200, { 'Content-Type': 'text/html;charset=utf-8', 'Cache-Control': 'no-store' })
  res.end(
    '<!doctype html><title>测试页面 · ' +
      req.url +
      '</title><link rel=icon href="data:,"><main><h1>阅读测试</h1>' +
      '<p>本地页面切换、资源释放与恢复。</p>'.repeat(100) +
      '<input aria-label="字段"></main>'
  )
})
const report = {
  pilot,
  plannedSeconds: duration / 1000,
  cycles: 0,
  samples: [],
  networkRecoveries: 0,
  privateCycles: 0,
  panelCycles: 0,
  hibernated: 0,
  created: 0,
  requests: 0,
  complete: false
}
const log = path.join(h.artifactDir, name + '.ndjson')
const marker = path.join(h.artifactDir, name + '.progress.json')
const panels = [
  'history',
  'downloads',
  'settings',
  'bookmarks',
  'scripts',
  'ai',
  'sniffer',
  'proxy',
  'webpanel',
  'about'
]
function binaryHash() {
  if (!process.env.ZHI_QA_BINARY) return
  const bundle = path.join(path.dirname(process.env.ZHI_QA_BINARY), 'resources', 'app.asar')
  const digest = (file) => createHash('sha256').update(fs.readFileSync(file)).digest('hex')
  return { app: digest(bundle), exe: digest(process.env.ZHI_QA_BINARY) }
}
const times = []
function checkpoint(sample) {
  report.requests = requests
  if (sample) {
    report.samples.push(sample)
    fs.appendFileSync(log, JSON.stringify(sample) + '\n')
    if (pilot || !(sample.cycle % 15)) console.log('SAMPLE', JSON.stringify(sample))
  }
  const summary = {
    ...report,
    samples: report.samples.length,
    last: report.samples.at(-1),
    operationMs: range(times)
  }
  fs.writeFileSync(marker + '.tmp', JSON.stringify(summary, null, 2))
  fs.renameSync(marker + '.tmp', marker)
}
async function active(id) {
  return h.until(
    async () => {
      const s = await h.state()
      const t = s.tabs.find((t) => t.id === id)
      return s.activeTabId === id &&
        t &&
        !t.isLoading &&
        !t.isHibernated &&
        t.lifecycle === 'active' &&
        !t.error &&
        t.webContentsId > 0
        ? t
        : null
    },
    'activate ' + id,
    18000
  )
}
async function launch() {
  await h.start()
  const tabs = seed(h, 20)
  await h.launch({
    cwd: process.env.ZHI_QA_RUNTIME_ROOT,
    args: ['--disable-background-networking', '--disable-component-update'],
    direct: true
  })
  await active(tabs.at(-1).id)
  // Keep the working set deterministic. The user's default 'right' would
  // intentionally wake a second, previously deferred, neighbor on each close.
  const config = await h.api('updateSettings', { tabs: { closeTabActivate: 'recent' } })
  assert.equal(config.tabs.closeTabActivate, 'recent')
  report.closeBehavior = 'recent'
  report.startedAt = new Date().toISOString()
  report.platform = h.versions
  report.hash = binaryHash()
  report.panels = {}
  report.host = await h.app.evaluate(
    ({ BaseWindow, app, powerSaveBlocker, webContents }, pilot) => {
      const win = BaseWindow.getAllWindows().find((w) => w.contentView.children.length >= 2)
      win?.hide()
      globalThis.__soak = { renderGone: 0, unresponsive: 0, errors: 0 }
      app.on('render-process-gone', (_e, _c, d) => {
        if (d.reason !== 'clean-exit') globalThis.__soak.renderGone++
      })
      const observe = (w) => w.on('unresponsive', () => globalThis.__soak.unresponsive++)
      webContents.getAllWebContents().forEach(observe)
      app.on('web-contents-created', (_e, w) => observe(w))
      if (!pilot) globalThis.__soakBlock = powerSaveBlocker.start('prevent-app-suspension')
      return { pid: process.pid, hidden: !!win && !win.isVisible() }
    },
    pilot
  )
  await h.ui.evaluate(() => {
    window.__qaSoakProblems = 0
    window.addEventListener('error', (e) => {
      if (e.error) window.__qaSoakProblems++
    })
    window.addEventListener('unhandledrejection', () => window.__qaSoakProblems++)
  })
  return tabs
}
async function exercise(i, tabs) {
  const id = tabs[(i * 7) % tabs.length].id
  await h.api('switchTab', id)
  await active(id)
  const url = h.base + '/work/' + i
  const scratch = await h.open(url)
  await active(scratch.id)
  report.created++
  await h.api('toggleMuteTab', scratch.id)
  if (i % 5 === 0) {
    await h.api('loadUrl', scratch.id, h.base + '/offline')
    await h.until(
      async () => (await h.state()).tabs.find((t) => t.id === scratch.id)?.error,
      'offline error'
    )
    offline = false
    await h.api('retryLoad', scratch.id)
    await h.until(async () => {
      const t = (await h.state()).tabs.find((t) => t.id === scratch.id)
      return t && !t.error && !t.isLoading && t.url === h.base + '/offline'
    }, 'network recovery')
    report.networkRecoveries++
  }
  await h.api('closeTab', scratch.id)
  await h.until(async () => (await h.state()).activeTabId === id, 'return to last tab')
  await active(id)
  if (i % 3 === 0) {
    const privateUrl = h.base + '/private-soak/' + i
    await h.api('incognitoNewTab', privateUrl)
    const temp = await h.until(
      async () =>
        (await h.state()).tabs.find((t) => t.url === privateUrl && t.isIncognito && !t.isLoading),
      'private guest'
    )
    await h.api('closeTab', temp.id)
    await h.until(async () => (await h.state()).activeTabId === id, 'return from private tab')
    await active(id)
    assert.equal((await h.api('historyGetAll', { search: '/private-soak/' })).total, 0)
    assert(!fs.readFileSync(path.join(h.data, 'session.json'), 'utf8').includes('/private-soak/'))
    report.privateCycles++
  }
  const panel = panels[i % panels.length]
  await h.api('showPanel', panel)
  await h.until(
    async () =>
      h.app.evaluate(async ({ webContents }, type) => {
        const w = webContents
          .getAllWebContents()
          .find((w) => !w.isDestroyed() && w.getURL().includes('panel=true'))
        if (!w || w.isLoadingMainFrame()) return false
        const probe = (type) => {
          if (typeof window.__panelProblems === 'undefined') {
            window.__panelProblems = 0
            window.addEventListener('error', (e) => {
              if (e.error) window.__panelProblems++
            })
            window.addEventListener('unhandledrejection', () => window.__panelProblems++)
          }
          const node = document.querySelector('.panel-only-panel.' + type + '-panel')
          return {
            ready: !!node && node.textContent.trim().length > 1,
            errors: window.__panelProblems
          }
        }
        const result = await w.executeJavaScript(
          '(' + probe.toString() + ')(' + JSON.stringify(type) + ')'
        )
        if (result.errors) throw Error('Uncaught error in panel ' + type)
        return result.ready
      }, panel),
    'rendered ' + panel + ' panel',
    7000
  )
  report.panels[panel] = (report.panels[panel] || 0) + 1
  await sleep(140)
  await h.api('hidePanel')
  report.panelCycles++
  if (i % 4 === 3) {
    const result = await h.api('hibernationHibernateOthers')
    assert(result.success)
    report.hibernated += result.count
  }
  await sleep(260)
  const s = await h.state()
  assert.equal(s.tabs.length, 20)
  assert.equal(s.activeTabId, id)
  assert.equal(s.tabs.filter((t) => t.isIncognito).length, 0)
  assert.equal(s.tabs.filter((t) => t.error).length, 0)
  assert(s.tabs.filter((t) => !t.isHibernated).length <= 5)
  return s.tabs.filter((t) => !t.isHibernated).length
}
async function sample(cycle, awake, elapsed) {
  const metrics = await memory(h)
  const failures = await h.app.evaluate(() => ({ ...globalThis.__soak }))
  failures.errors = await h.ui.evaluate(() => window.__qaSoakProblems)
  assert.deepEqual(failures, { renderGone: 0, unresponsive: 0, errors: 0 })
  assert(metrics.views <= awake + 4, 'renderer count has grown unexpectedly')
  const visited = await h.api('historyGetAll', { limit: 1 })
  return {
    ...metrics,
    cycle,
    awake,
    elapsedSeconds: +(elapsed / 1000).toFixed(1),
    visits: visited.total,
    failures
  }
}
async function test() {
  fs.writeFileSync(log, '')
  const tabs = await launch()
  const start = performance.now()
  checkpoint(await sample(0, 1, 0))
  const end = start + duration
  let next = start
  for (let i = 0; performance.now() < end; i++) {
    const tick = performance.now()
    offline = i % 5 === 0
    const awake = await exercise(i, tabs)
    times.push(performance.now() - tick)
    report.cycles = i + 1
    checkpoint(await sample(i + 1, awake, performance.now() - start))
    next = Math.max(next + interval, performance.now())
    await sleep(Math.max(0, Math.min(end, next) - performance.now()))
  }
  report.elapsedSeconds = +((performance.now() - start) / 1000).toFixed(3)
  report.finishedAt = new Date().toISOString()
  assert(report.elapsedSeconds >= duration / 1000 - 0.01)
  assert(report.cycles >= (pilot ? 8 : 450), 'insufficient uninterrupted exercise')
  await h.api('hibernationHibernateOthers')
  await sleep(3000)
  const last = await sample(report.cycles + 1, 1, performance.now() - start)
  checkpoint(last)
  assert(last.views <= 4)
  const span = Math.min(30, Math.floor(report.cycles / 3))
  const privateSamples = report.samples.slice(1, -1).map((s) => s.privateMiB)
  const early = range(privateSamples.slice(0, span)).median
  const late = range(privateSamples.slice(-span)).median
  report.summary = {
    windowSamples: span,
    earlyMedianMiB: early,
    lateMedianMiB: late,
    deltaMiB: late - early,
    peakPrivateMiB: Math.max(...privateSamples),
    finalPrivateMiB: last.privateMiB,
    operationMs: range(times)
  }
  assert(
    late - early < Math.max(200, early * 0.35),
    'sustained memory growth requires investigation'
  )
  if (!pilot)
    await h.app.evaluate(({ powerSaveBlocker }) => powerSaveBlocker.stop(globalThis.__soakBlock))
  await h.stop()
  assert(!fs.readFileSync(path.join(h.data, 'history.json'), 'utf8').includes('/private-soak/'))
  assert.deepEqual(report.hash, binaryHash(), 'binary changed during soak')
  assert.equal(Object.keys(report.panels).length, panels.length)
  report.complete = true
  checkpoint()
  h.mark(
    pilot
      ? 'Short probe complete, excluded from eight-hour acceptance'
      : 'Eight real hours with switching, navigation, panels, hibernation, private tabs and network recovery'
  )
}
test()
  .catch((e) => {
    report.failure = e.message
    checkpoint()
    console.error(e)
    process.exitCode = 1
  })
  .finally(() => h.finish(report))
