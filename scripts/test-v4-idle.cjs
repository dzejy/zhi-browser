// Exercise the real minute timer. No injected dates or accelerated clocks.
const assert = require('node:assert/strict')
const { fixture, until, sleep } = require('./qa/harness.cjs')
const h = fixture('idle', (req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/html;charset=utf-8', 'Cache-Control': 'no-store' })
  res.end(
    '<!doctype html><title>Idle</title><link rel="icon" href="data:,">' +
      '<button id=cinema onclick="document.querySelector(\'video\').requestFullscreen()">play</button><video></video>' +
      '<textarea></textarea><main style="height:10000px">Reading</main>'
  )
})
const { api } = h
const profile = () => api('rulesList')
const tab = async (id) => (await h.state()).tabs.find((t) => t.id === id)
const page = (url) => h.find((p) => p.url() === url)
const chrome = () => h.ui.locator('.browser-root.browser-fullscreen').count()
const t0 = performance.now()
const result = {}
async function main() {
  await h.start()
  await h.launch({ args: ['--mute-audio'] })
  await api('hibernationSetPrefs', { enabled: false, whitelist: [] })
  await api('rulesSave', {
    version: 1,
    paused: false,
    items: ['fullscreen', 'idle'].map((kind) => ({
      id: kind,
      kind,
      value: kind === 'idle' ? '1' : '',
      match: '127.0.0.1',
      enabled: true
    }))
  })
  const normal = await h.open(h.base + '/normal')
  const movie = await page(normal.url)
  await movie.locator('#cinema').click()
  await until(() => movie.evaluate(() => !!document.fullscreenElement), 'HTML fullscreen')
  await until(chrome, 'cinema layout')
  assert.ok((await profile()).logs.some((row) => row.kind === 'fullscreen' && row.ok))
  await movie.evaluate(() => document.exitFullscreen())
  await until(async () => !(await chrome()), 'return to windowed layout')
  h.mark('Video fullscreen applies the site rule, exits and restores browser chrome')
  if (process.argv.includes('--fullscreen-only')) return
  await movie.evaluate(() => scrollTo(0, 720))
  const edited = await h.open(h.base + '/edited')
  const draft = await page(edited.url)
  await draft.locator('textarea').fill('unsaved text')
  await draft.evaluate(() => {
    const box = document.querySelector('textarea')
    box.defaultValue = box.value
  })
  const pin = await h.open(h.base + '/pin')
  await api('togglePin', pin.id)
  await until(async () => (await tab(pin.id))?.isPinned, 'pin')
  await api('incognitoNewTab', h.base + '/private')
  const priv = await until(
    async () =>
      (await h.state()).tabs.find(
        (t) => t.url === h.base + '/private' && t.isIncognito && !t.isLoading
      ),
    'private'
  )
  await api('switchTab', pin.id)
  const foreground = await h.open(h.base + '/active')
  const started = performance.now()
  await until(async () => (await tab(normal.id))?.isHibernated, 'real idle scan', 142000)
  result.elapsedMs = Math.round(performance.now() - t0)
  result.idleMs = Math.round(performance.now() - started)
  assert.ok(result.elapsedMs >= 60000)
  await sleep(1500)
  assert.equal((await tab(normal.id)).webContentsId, -1)
  for (const entry of [edited, priv, pin, foreground]) {
    const item = await tab(entry.id)
    assert.equal(item?.isHibernated, false, entry.url)
    assert.equal(item.webContentsId, entry.webContentsId, entry.url)
  }
  assert.equal(await draft.locator('textarea').inputValue(), 'unsaved text')
  assert.equal((await profile()).logs.filter((r) => r.kind === 'idle' && r.ok).length, 1)
  h.mark(
    'Real timer releases one idle page and preserves active, edited, pinned and incognito views'
  )
  await api('switchTab', normal.id)
  const resumed = await page(normal.url)
  await until(() => resumed.evaluate(() => scrollY === 720), 'restored position')
  assert.notEqual((await tab(normal.id)).webContentsId, normal.webContentsId)
  h.mark('Waking the automatic sleeper restores reading position in a new view')
}
main()
  .finally(() => h.finish(result))
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
