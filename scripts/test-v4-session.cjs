const { fixture, until, sleep } = require('./qa/harness.cjs')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const hits = []
const h = fixture('session', (req, res) => {
  hits.push(req.url)
  res.writeHead(200, { 'Content-Type': 'text/html;charset=utf-8', 'Cache-Control': 'no-store' })
  res.end(
    '<!DOCTYPE html><title>Reading</title><link rel="icon" href="data:,"><style>body{height:20000px; margin:0}</style><p>Reading ' +
      req.url +
      '</p>'
  )
})
const { api } = h
const file = path.join(h.data, 'session.json')
const read = () => JSON.parse(fs.readFileSync(file, 'utf8'))
const stored = (id) => fs.existsSync(file) && read().tabs.find((t) => t.id === id)
const page = (url) => h.find((p) => p.url() === url)
async function main() {
  await h.start()
  await h.launch()
  await api('updateSettings', { restoreSession: true, personal: { keepPinned: false } })
  const a = await h.open(h.base + '/background')
  const first = await page(a.url)
  await first.evaluate(() => {
    scrollTo(0, 450)
    requestAnimationFrame(() => scrollTo(0, 1733))
  })
  await until(() => first.evaluate(() => scrollY === 1733), 'first scroll')
  const b = await h.open(h.base + '/foreground')
  const active = await page(b.url)
  await active.evaluate(() => scrollTo(0, 982))
  await until(
    () => stored(b.id)?.scrollY === 982 && stored(a.id)?.scrollY === 1733,
    'live page checkpoint'
  )
  await active.evaluate(() => scrollTo(0, 1331))
  await until(() => stored(b.id)?.scrollY === 1331, 'standalone scroll checkpoint')
  assert.equal(read().tabs[read().activeIndex].id, b.id)
  h.mark('Both background and foreground positions checkpoint during use without navigation')
  await h.stop()
  hits.length = 0
  await h.launch()
  const live = await page(b.url)
  await until(() => live.evaluate(() => scrollY === 1331), 'foreground reading position')
  const state = await h.state()
  assert.equal(state.activeTabId, b.id)
  assert.equal(state.tabs.find((t) => t.id === a.id).webContentsId, -1)
  assert.ok(!hits.includes('/background'))
  await api('switchTab', a.id)
  const lazy = await page(a.url)
  await until(() => lazy.evaluate(() => scrollY === 1733), 'lazy reading position')
  assert.equal(hits.filter((p) => p === '/background').length, 1)
  h.mark('Cold startup restores active scroll and defers inactive pages until selection')
  await h.stop()
  hits.length = 0
  const external = h.base + '/external'
  await h.launch({ targets: [external] })
  await page(external)
  const withNew = await h.state()
  const added = withNew.tabs.find((t) => t.id === withNew.activeTabId)
  assert.equal(added.url, external)
  for (const old of [a, b])
    assert.equal(withNew.tabs.find((t) => t.id === old.id).webContentsId, -1)
  assert.ok(!hits.includes('/background') && !hits.includes('/foreground'))
  await h.stop()
  hits.length = 0
  await h.launch({ targets: [a.url] })
  const reused = await page(a.url)
  await until(() => reused.evaluate(() => scrollY === 1733), 'external reused position')
  const withReuse = await h.state()
  assert.equal(withReuse.activeTabId, a.id)
  assert.equal(withReuse.tabs.filter((t) => t.url === a.url).length, 1)
  assert.equal(withReuse.tabs.find((t) => t.id === added.id).webContentsId, -1)
  assert.equal(hits.filter((p) => p === '/background').length, 1)
  h.mark(
    'External launches focus the requested URL, preserve sleeping tabs and reuse an exact match'
  )
  await api('loadUrl', a.id, h.base + '/changed')
  await until(
    () => stored(a.id)?.url === h.base + '/changed' && stored(a.id).scrollY === 0,
    'navigation reset'
  )
  await api('togglePin', a.id)
  await api('updateSettings', { restoreSession: false, personal: { keepPinned: true } })
  await until(() => read().tabs.length === 1 && stored(a.id)?.isPinned, 'pinned-only checkpoint')
  await h.stop()
  assert.ok(!fs.readFileSync(file, 'utf8').includes(b.url))
  h.mark('Cross-document navigation resets position and opting out removes nonpinned URLs')
  await h.launch()
  await until(
    async () => (await h.state()).tabs.some((t) => t.id === a.id && t.isPinned),
    'pin survives restart'
  )
  await api('updateSettings', { personal: { keepPinned: false } })
  await until(() => read().tabs.length === 0, 'empty checkpoint')
  await h.stop()
  assert.equal(read().tabs.length, 0)
  h.mark('Disabling both restoration options clears the checkpoint including fixed tabs')
  const future = JSON.stringify({
    version: 500,
    activeIndex: 0,
    tabs: [{ url: h.base + '/future', isPinned: true }]
  })
  fs.writeFileSync(file, future)
  await h.launch()
  await api('updateSettings', { restoreSession: true })
  await h.stop()
  const hasBackup = (text) =>
    fs
      .readdirSync(h.data)
      .some(
        (n) =>
          n.startsWith('session.json.recovery-') &&
          fs.readFileSync(path.join(h.data, n), 'utf8') === text
      )
  assert.ok(hasBackup(future))
  assert.ok(!hits.includes('/future'))
  const invalid = JSON.stringify({
    version: 4,
    activeIndex: 0,
    tabs: [
      { url: h.base + '/safe', scrollY: '20);throw Error(123);(' },
      null,
      { url: h.base + '/private', isIncognito: true },
      { url: 'javascript:throw Error(123)' }
    ]
  })
  fs.writeFileSync(file, invalid)
  await h.launch()
  const safe = await page(h.base + '/safe')
  await sleep(300)
  assert.equal(await safe.evaluate(() => scrollY), 0)
  assert.ok(!hits.includes('/private'))
  assert.equal((await h.state()).tabs.length, 1)
  await h.stop()
  assert.ok(hasBackup(invalid))
  assert.equal(read().tabs[0].scrollY, 0)
  h.mark(
    'Unknown schema, invalid objects and private rows stay out of restored tabs and original files are preserved'
  )
}
main()
  .finally(() => h.finish())
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
