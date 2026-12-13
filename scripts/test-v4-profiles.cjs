const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { fixture } = require('./qa/harness.cjs')
const h = fixture('profiles')
const { api, until } = h
const stats = path.join(h.data, 'local-metrics.json')
const urlToken = 'profile-check-never-a-metric'
const privateToken = 'private-check-never-a-metric'
async function test() {
  await h.start()
  await h.launch()
  const initial = (await h.state()).activeTabId
  await h.ui.locator('.newtab-page').waitFor()
  assert.equal((await api('getSettings')).publicProfile, false)
  assert.equal(await api('readMetrics'), null)
  assert(!fs.existsSync(stats))
  const sample = await h.ui.screenshot({ clip: { x: 10, y: 140, width: 320, height: 250 } })
  await h.ui.locator('.newtab-page .settings-btn').click()
  const picker = h.ui.locator('input[aria-label="选择本地背景"]')
  await picker.setInputFiles({
    name: 'invalid.png',
    mimeType: 'image/png',
    buffer: Buffer.from('not an image')
  })
  await h.ui.locator('.settings-drawer [role="alert"]').waitFor()
  assert.equal((await api('getSettings')).personal.layout.wallpaper, 'default')
  await picker.setInputFiles({
    name: 'wallpaper-file-private.png',
    mimeType: 'image/png',
    buffer: sample
  })
  const checkPhoto = () =>
    h.ui.waitForFunction(() =>
      document.querySelector('.bg-layer')?.style.backgroundImage.includes('blob:')
    )
  await checkPhoto()
  await h.ui.locator('.drawer-close').click()
  h.mark('Local wallpaper decodes a real PNG, rejects a corrupt file, and uses a profile blob')
  const prefs = await api('updateSettings', {
    personal: { localStats: true },
    ai: { apiKey: 'PROFILE-ONLY-TEST-KEY', enabled: false },
    restoreSession: false
  })
  assert.equal(prefs.personal.localStats, true)
  assert.equal(prefs.credentials.ai, true)
  assert.equal(prefs.ai.apiKey, '')
  await h.ui.locator('.settings-btn').first().click()
  await h.ui.locator('.drawer-close').click()
  const normal = await h.open(h.base + '/' + urlToken + '?q=never-written')
  await until(async () => (await api('readMetrics')).loads > 0, 'local page load measured')
  await api('addBookmark', normal.url, 'profile-specific title', '')
  const before = await api('readMetrics')
  assert.equal(before.use.newTab, 1)
  assert(before.clicks >= 2)
  assert(before.lastMemoryMiB > 0)
  await api('incognitoNewTab', h.base + '/' + privateToken)
  await until(async () => {
    const s = await h.state()
    return s.tabs.some((t) => t.id === s.activeTabId && t.isIncognito && !t.isLoading)
  }, 'private')
  assert.equal(await api('readMetrics'), null)
  await api('countInterfaceClick')
  const second = await h.open(h.base + '/second-' + privateToken)
  assert.equal(second.isIncognito, true)
  await api('switchTab', initial)
  await until(async () => (await h.state()).activeTabId === initial)
  const after = await api('readMetrics')
  assert.equal(after.clicks, before.clicks)
  assert.equal(after.loads, before.loads)
  assert.deepEqual(after.use, before.use)
  await checkPhoto()
  await h.stop()
  const stored = fs.readFileSync(stats, 'utf8')
  assert(
    !stored.includes('http') && !stored.includes('private') && !stored.includes('PROFILE-ONLY')
  )
  const serialized = fs.readFileSync(path.join(h.data, 'preferences.json'), 'utf8')
  assert(!/wallpaper-file-private|data:image|PROFILE-ONLY-TEST-KEY/.test(serialized))
  h.mark('Opt-in counters contain only aggregate numbers and exclude both private tabs')
  await h.launch({ args: ['--public-profile'] })
  const pub = await api('getSettings')
  assert.equal(pub.publicProfile, true)
  assert.equal(pub.credentials.ai, false)
  assert.equal(pub.personal.localStats, false)
  assert.equal(pub.personal.layout.quickSearch, false)
  assert.equal(pub.showBookmarkBar, false)
  assert.equal(pub.personal.layout.wallpaper, 'default')
  assert.equal(
    (await api('getBookmarks')).some((b) => b.url === normal.url),
    false
  )
  assert.equal((await api('historyGetAll', {})).total, 0)
  await h.ui.locator('.sl-welcome').waitFor()
  await h.ui.screenshot({ path: path.join(h.artifactDir, 'public.png') })
  await h.ui.locator('.welcome-start').click()
  await h.stop()
  await h.launch({ args: ['--public-profile'] })
  await h.ui.locator('.newtab-page').waitFor()
  assert.equal(await h.ui.locator('.sl-welcome').count(), 0)
  await h.stop()
  h.mark('Public profile isolates data, credentials, wallpaper, settings and first-run guidance')
  await h.launch()
  await checkPhoto()
  assert.equal((await api('getSettings')).credentials.ai, true)
  assert((await api('getBookmarks')).some((b) => b.url === normal.url))
  const metrics = await api('readMetrics')
  assert(metrics.starts > 0 && metrics.startupMs > 0)
  await h.ui.locator('.newtab-page .settings-btn').click()
  await h.ui.getByText('移除本地图片', { exact: true }).click()
  await h.ui.locator('.newtab-page[data-background="default"]').waitFor()
  await h.ui.locator('.drawer-close').click()
  const panel = await h.panel('settings')
  await panel.getByRole('button', { name: '隐私与安全', exact: true }).click()
  const toggle = panel.getByRole('switch', { name: '仅在本机统计' })
  await toggle.waitFor()
  assert(await toggle.isChecked())
  await toggle.click()
  await until(async () => !(await api('getSettings')).personal.localStats)
  await panel.getByText('清空统计', { exact: true }).click()
  await panel.getByText('统计已清空', { exact: true }).waitFor()
  await h.stop()
  assert(!fs.existsSync(stats))
  h.mark('Personal profile survives both launches and supports UI removal, disable and clear')
}
test()
  .finally(() => h.finish())
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
