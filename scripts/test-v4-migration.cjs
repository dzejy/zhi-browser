const fs = require('node:fs')
const path = require('node:path')
const assert = require('node:assert/strict')
const { once } = require('node:events')
const { fixture } = require('./qa/harness.cjs')
const previous = path.resolve(
  process.env.ZHI_QA_PREVIOUS || 'dist/2026-12-12/win-unpacked/zhi-browser.exe'
)
const h = fixture('migration')
const { api, until } = h
const file = (name) => path.join(h.data, name)
const read = (name) => fs.readFileSync(file(name), 'utf8')
const item = async (url) =>
  (await api('historyGetAll', { limit: 200 })).items.find((r) => r.url === url)
const visits = async () =>
  new Set((await api('historyGetAll', { limit: 200 })).items.map((r) => r.url))
const key = 'fixture-ai-credential'
const proxy = 'fixture-proxy-credential'
const subscription = 'https://localhost/subscription?token=fixture-only'
const details = {}
async function old() {
  assert(fs.existsSync(previous), 'previous version missing, supply ZHI_QA_PREVIOUS')
  await h.launch({ executablePath: previous, direct: true })
  details.previous = h.versions
  assert.equal(h.versions.app, '3.4.0')
  assert(h.versions.packaged)
}
async function current() {
  await h.launch({ direct: true })
  details.current = h.versions
  assert.equal(h.versions.app, '4.0.0')
}
async function test() {
  await h.start()
  const [a, b, c, d, lost, privateUrl] = [
    'before-upgrade',
    'before-delete',
    'after-upgrade',
    'after-rollback',
    'wal-only',
    'private-wal-exclusion'
  ].map((s) => h.base + '/' + s)
  await old()
  await api('updateSettings', {
    restoreSession: false,
    showBookmarkBar: false,
    ai: { enabled: false, apiKey: key, baseUrl: h.base + '/v1' },
    proxy: { enabled: false, secret: proxy, subscriptionUrl: subscription }
  })
  await h.open(a)
  await api('addBookmark', a, 'Saved in 3.4', '')
  await h.open(b)
  await until(() => item(b), '3.4 navigation')
  await h.ui.evaluate(() =>
    localStorage.setItem(
      'zhi-nav-links',
      JSON.stringify([
        { name: '旧版导航', links: [{ name: '文档', url: 'https://example.test/' }] }
      ])
    )
  )
  await h.stop()
  const v3 = JSON.parse(read('preferences.json'))
  assert(v3._encryptedAiKey && !read('preferences.json').includes(key))
  const rows = JSON.parse(read('history.json'))
  assert(rows.some((r) => r.url === a) && rows.some((r) => r.url === b))
  h.mark('Actual packaged 3.4 profile with visits, bookmark, credential and navigation group')
  await current()
  const prefs = await api('getSettings')
  assert.equal(prefs.personal.layout.home, 'classic')
  assert.equal(prefs.showBookmarkBar, false)
  assert.equal(prefs.credentials.ai, true)
  assert(!prefs.credentials.locked)
  assert.equal(prefs.credentials.subscription, true)
  assert(!(key in prefs))
  assert.equal(prefs.credentials.proxy, true)
  assert(![key, proxy, subscription].some((s) => JSON.stringify(prefs).includes(s)))
  assert(![key, proxy, subscription].some((s) => read('preferences.json').includes(s)))
  assert((await api('getBookmarks')).some((r) => r.url === a))
  assert.equal((await item(a)).id, rows.find((r) => r.url === a).id)
  assert((await h.ui.evaluate(() => localStorage.getItem('zhi-nav-links'))).includes('旧版导航'))
  await api('updateSettings', {
    personal: { layout: { name: '我的自用位置', aiWidth: 690 } },
    showBookmarkBar: true
  })
  assert((await api('historyDelete', [(await item(b)).id])).success)
  await h.open(c)
  await until(() => item(c), '4.0 navigation')
  await h.stop()
  assert(!JSON.parse(read('history.json')).some((r) => r.url === b))
  assert(fs.existsSync(file('history.sqlite')))
  h.mark(
    '4.0 preserves identifiers, familiar layout and local navigation, migrates secrets and exports a 3.4 snapshot'
  )
  await old()
  assert((await visits()).has(a))
  assert((await visits()).has(c))
  assert(!(await visits()).has(b))
  assert.equal((await api('getSettings')).ai.apiKey, key)
  await api('updateSettings', { showBookmarkBar: false })
  await api('historyDelete', [(await item(a)).id])
  await h.open(d)
  await until(() => item(d), '3.4 downgrade visit')
  await h.stop()
  h.mark('3.4 reads the 4.0 snapshot and can edit preferences and delete visits')
  await current()
  const updated = await api('getSettings')
  assert.equal(updated.showBookmarkBar, false)
  assert.deepEqual(await visits(), new Set([d, c]))
  assert.equal(updated.credentials.ai, true)
  assert.equal(updated.personal.layout.name, '我的自用位置')
  assert.equal(updated.personal.layout.aiWidth, 690)
  assert.equal(updated.credentials.subscription, true)
  assert.equal(updated.credentials.proxy, true)
  assert((await api('getBookmarks')).some((r) => r.url === a))
  h.mark(
    'Re-upgrade merges legacy changes while retaining 4.0-only preferences and encrypted references'
  )
  await api('updateSettings', { restoreSession: true })
  await h.open(lost)
  await until(() => item(lost), 'WAL visit')
  await until(
    () => fs.existsSync(file('session.json')) && read('session.json').includes(lost),
    'session checkpoint'
  )
  await api('incognitoNewTab', privateUrl)
  await until(async () =>
    (await h.state()).tabs.some((t) => t.isIncognito && t.url === privateUrl && !t.isLoading)
  )
  assert(!read('history.json').includes(lost))
  assert(!read('session.json').includes(privateUrl))
  const proc = h.app.process()
  const exited = once(proc, 'exit')
  const childPid = await h.app.evaluate(() => process.pid)
  assert(childPid > 0 && childPid !== process.pid)
  process.kill(childPid, 'SIGKILL')
  await exited
  h.app = null
  await h.sleep(650)
  assert(!read('history.json').includes(lost))
  assert(fs.existsSync(file('history.sqlite-wal')))
  await current()
  await until(
    async () => (await h.state()).tabs.some((t) => t.url === lost && !t.isLoading),
    'restored session'
  )
  const recovered = await visits()
  assert(recovered.has(lost) && recovered.has(d) && recovered.has(c))
  assert(!recovered.has(a) && !recovered.has(b) && !recovered.has(privateUrl))
  assert(!(await h.state()).tabs.some((t) => t.isIncognito || t.url === privateUrl))
  assert((await api('historyClear')).success)
  await h.stop()
  assert.equal(JSON.parse(read('history.json')).length, 0)
  for (const name of ['history.json', 'history.sqlite', 'session.json']) {
    const body = fs.readFileSync(file(name))
    assert(!body.includes(Buffer.from(privateUrl)), name + ' private URL')
  }
  h.mark(
    'Forced process termination recovers the WAL and session, excludes private URLs and respects deletions'
  )
}
test()
  .finally(() => h.finish(details))
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
