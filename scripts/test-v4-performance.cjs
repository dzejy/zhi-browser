const os = require('node:os')
const assert = require('node:assert/strict')
const { fixture } = require('./qa/harness.cjs')
const { memory, range, seed, switchTime, sleep } = require('./qa/measure.cjs')
const data = []
const hits = []
const h = fixture('performance', (req, res) => {
  if (req.url.startsWith('/item/')) hits.push(req.url)
  res.writeHead(200, { 'Content-Type': 'text/html;charset=utf-8', 'Cache-Control': 'no-store' })
  res.end(
    '<!doctype html><title>页面 ' +
      req.url +
      '</title><link rel=icon href="data:,"><article>' +
      '<h1>山间的雪线</h1>' +
      '<p>加载基准 · 本地文章，用于测试恢复和滚动。</p>'.repeat(55) +
      '</article>'
  )
})
async function collectDeltas() {
  await h.ui.evaluate(() => {
    window.__deltaSample = []
    window.__deltaStop = window.api.onBrowserDelta((change) => {
      window.__deltaSample.push({
        revision: change.revision,
        tabs: change.tabs?.changed?.length || 0,
        order: !!change.tabs?.order,
        bytes: new TextEncoder().encode(JSON.stringify(change)).length
      })
    })
  })
  const state = await h.state()
  const wc = state.tabs.find((t) => t.id === state.activeTabId).webContentsId
  for (let i = 0; i < 8; i++) {
    await h.app.evaluate(
      ({ webContents }, [id, i]) =>
        webContents.fromId(id).executeJavaScript('document.title="批次 "+' + i),
      [wc, i]
    )
    await h.ui.waitForFunction((i) => window.__deltaSample.length > i, i, { timeout: 5000 })
  }
  const changes = await h.ui.evaluate(() => {
    window.__deltaStop()
    return window.__deltaSample
  })
  assert.equal(changes.length, 8)
  assert(
    changes.every(
      (v, i) => v.tabs === 1 && !v.order && (!i || v.revision === changes[i - 1].revision + 1)
    )
  )
  return {
    events: changes.length,
    rows: changes.reduce((a, m) => a + m.tabs, 0),
    bytes: changes.reduce((a, m) => a + m.bytes, 0),
    fullSnapshotBytes: Buffer.byteLength(JSON.stringify(state))
  }
}
async function benchmark(n) {
  hits.length = 0
  const rows = seed(h, n)
  const start = performance.now()
  await h.launch()
  await h.ui.waitForFunction((n) => {
    const field = document.querySelector('.url-input')
    return document.querySelectorAll('.tab[data-tab-id]').length === n && field && !field.disabled
  }, n)
  const interactiveMs = Math.round(performance.now() - start)
  await h.until(
    async () => (await h.state()).tabs.some((t) => t.lifecycle === 'active' && !t.isLoading),
    'active tab'
  )
  await sleep(700)
  const state = await h.state()
  assert.equal(state.tabs.length, n)
  assert.equal(state.activeTabId, rows.at(-1).id)
  assert.equal(state.tabs.filter((t) => t.lifecycle === 'deferred').length, n - 1)
  assert.deepEqual(hits, ['/item/' + (n - 1)])
  const initial = await memory(h)
  const result = {
    n,
    shellMs: h.startup,
    interactiveMs,
    initial,
    initialRequests: hits.length,
    delta: await collectDeltas()
  }
  const visited = [rows.at(-1).id],
    first = [],
    warm = []
  let peak = initial
  let maxLive = 1
  const cold = async (i) => {
    const id = rows[i].id
    first.push(await switchTime(h, id, true))
    visited.push(id)
    if (i % 5 === 0 || i === n - 2) {
      const m = await memory(h)
      if (m.privateMiB > peak.privateMiB) peak = m
      maxLive = Math.max(visited.length, maxLive)
      if (os.freemem() < 3 * 1024 ** 3 && visited.length > 12) {
        await h.api('hibernationHibernateOthers')
        visited.splice(0, visited.length - 1)
        await sleep(500)
      }
    }
  }
  for (let i = 0; i < n - 1; i++) await cold(i)
  await sleep(400)
  assert.equal(new Set(hits).size, n, 'every restored URL should load on demand')
  for (let j = 0; j < 40 && visited.length > 1; j++) {
    const next = visited[(j * 7) % visited.length]
    if (j === 0 || visited[((j - 1) * 7) % visited.length] !== next)
      warm.push(await switchTime(h, next, false))
    await sleep(12)
  }
  const live = await memory(h)
  if (live.privateMiB > peak.privateMiB) peak = live
  result.firstLoadMs = range(first)
  result.warmSwitchMs = range(warm)
  result.peak = peak
  result.maxLive = maxLive
  if (n > 1) {
    const active = (await h.state()).activeTabId
    const begin = performance.now()
    if (n === 50) {
      const sleeping = await h.api('hibernationHibernateOthers')
      assert(sleeping.success)
      await h.until(
        async () => (await h.state()).tabs.filter((t) => !t.isHibernated).length === 1,
        'suspend survivors',
        12000
      )
      result.suspendMs = Math.round(performance.now() - begin)
      await sleep(1800)
      result.afterSuspend = await memory(h)
      assert(
        result.afterSuspend.views <= initial.views + 1,
        'sleepers cannot retain hidden renderers'
      )
    }
    const closeAt = performance.now()
    await h.api('closeOtherTabs', active)
    await h.until(async () => (await h.state()).tabs.length === 1, 'close all but one')
    result.closeMs = Math.round(performance.now() - closeAt)
    await sleep(2100)
    result.afterClose = await memory(h)
    assert(result.afterClose.views <= initial.views + 1, 'native pages remain after close')
    assert(result.afterClose.privateMiB < peak.privateMiB)
    assert.equal((await h.state()).activeTabId, active)
  }
  data.push(result)
  console.log(JSON.stringify(result))
  await h.stop()
  h.mark(n + ' restored tab(s), foreground-only request, per-row deltas, lazy load and release')
}
async function run() {
  await h.start()
  for (const n of [1, 20, 50, 100]) await benchmark(n)
}
run()
  .finally(() => h.finish({ data }))
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
