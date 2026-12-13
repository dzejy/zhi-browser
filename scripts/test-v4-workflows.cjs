const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { fixture, until, sleep } = require('./qa/harness.cjs')
const h = fixture('workflows', (req, res) => {
  res.setHeader('Content-Type', 'text/html; charset=utf-8')
  res.end(
    '<title>' +
      req.url +
      '</title><link rel="icon" href="data:,"><article><div class="sponsor">Sponsored</div><h1>Example</h1><p>' +
      'One two three. '.repeat(60) +
      '</p><video></video></article>'
  )
})
const api = h.api
const rule = (id, kind, value = '', match = '127.0.0.1') => ({
  id,
  kind,
  match,
  value,
  enabled: true
})
const book = (items) => ({ version: 1, paused: false, items })
const page = (name) => h.find((p) => p.url() === h.base + name)
async function main() {
  await h.start()
  await h.launch()
  await h.size(1100, 760)
  const panel = await h.panel('settings')
  await panel.getByRole('button', { name: '个人规则', exact: true }).click()
  const center = panel.locator('.rule-center')
  await center.getByText('新建规则', { exact: true }).click()
  await center.getByLabel('域名').fill('127.0.0.1')
  await center.locator('input[type=number]').fill('125')
  await center.getByText('保存规则', { exact: true }).click()
  await center.locator('.rule-item').waitFor()
  assert.equal((await api('rulesList')).book.items[0].value, '125')
  await center.getByText('复制', { exact: true }).click()
  await center.locator('input[type=number]').fill('90')
  await center.getByText('保存规则', { exact: true }).click()
  await center.locator('.rule-conflict').waitFor()
  await panel.screenshot({ path: path.join(h.artifactDir, 'rules.png') })
  const { items } = (await api('rulesList')).book
  await api('hidePanel')
  h.mark('Rule editor persists a value, duplicates a rule and marks the overlap')
  const batch = [
    ...items,
    rule('hide', 'hide', '.sponsor'),
    rule('rate', 'rate', '1.75'),
    rule('sound', 'volume', '25'),
    rule('font', 'font', 'Arial'),
    rule('a', 'pin', '', '*.different.test')
  ]
  await api('rulesSave', book(batch))
  const first = await h.open(h.base + '/article')
  const article = await page('/article')
  await until(
    () => article.evaluate(() => document.querySelector('video').volume === 0.25),
    'volume',
    3200
  ).catch(async (e) => {
    console.log(
      (await api('rulesList')).logs,
      await article.evaluate(() => [
        document.readyState,
        document.querySelector('video').playbackRate
      ])
    )
    throw e
  })
  assert.equal(await article.locator('.sponsor').isVisible(), false)
  assert.equal(
    await article.locator('p').evaluate((el) => getComputedStyle(el).fontFamily),
    'Arial, sans-serif'
  )
  assert.equal((await h.state()).tabs.find((t) => t.id === first.id).zoomFactor, 1.25)
  assert.equal(await article.evaluate(() => document.querySelector('video').playbackRate), 1.75)
  await article.evaluate(() => document.body.append(document.createElement('audio')))
  await until(
    () => article.evaluate(() => document.querySelector('audio').volume === 0.25),
    'inserted media'
  )
  assert.equal((await api('rulesList')).logs.length, 5)
  h.mark('First-match priority, DOM suppression, font, zoom, playback and dynamic media')
  await api('rulesSave', { ...book(batch), paused: true })
  await h.open(h.base + '/paused')
  assert.equal(await (await page('/paused')).locator('.sponsor').isVisible(), true)
  assert.equal((await api('rulesList')).logs.length, 5)
  const bad = [
    rule('a', 'zoom', '999'),
    rule('b', 'font', '"}a{'),
    rule('c', 'hide', 'body{display:none}'),
    rule('d', 'translate', '', '*'),
    rule('e', 'script', 'not installed!'),
    rule('f', 'fake', ''),
    rule('g', 'completed', 'launch', 'bat'),
    rule('h', 'folder', '..', 'pdf')
  ]
  for (const item of bad) await assert.rejects(() => api('rulesSave', book([item])))
  assert.equal((await api('rulesList')).book.items.length, batch.length)
  h.mark('Pause and reject malformed, unsafe and out-of-range input atomically')
  await api('rulesSave', book(batch))
  await api('rulesClearLog')
  await api('incognitoNewTab', h.base + '/private')
  const secret = await page('/private')
  await secret.locator('.sponsor').waitFor()
  assert.equal((await api('rulesList')).logs.length, 0)
  const privateId = (await h.state()).activeTabId
  await api('closeTab', privateId)
  h.mark('Private mode bypasses personal rules and execution logging')
  const exported = path.join(h.dir, 'export.json')
  await h.app.evaluate(({ dialog }, file) => {
    dialog.showSaveDialog = async () => ({ filePath: file, canceled: false })
    dialog.showOpenDialog = async () => ({ filePaths: [file], canceled: false })
  }, exported)
  assert.equal(await api('rulesExport'), true)
  assert.deepEqual(JSON.parse(fs.readFileSync(exported, 'utf8')), book(batch))
  await api('rulesSave', book([]))
  const imported = await api('rulesImport')
  assert.ok(imported.book.items.every((it) => !it.enabled))
  assert.equal((await api('rulesImport')).book.items.length, batch.length)
  h.mark('Export and import preserve the ordering without enabling imported actions')
  const profile = await api('workspaceAdd', { name: '测试', icon: 'Z', color: '#3366ff' })
  const layout = (await api('getSettings')).personal.layouts[1]
  await api('rulesSave', book([rule('ws', 'workspace', layout.name, profile.id)]))
  await api('workspaceSwitch', profile.id)
  await until(async () => (await api('getSettings')).personal.layout.name === layout.name, 'layout')
  await api('workspaceSwitch', 'default')
  h.mark('Workspace entry selects the requested saved layout')
  const prior = (await h.state()).activeTabId
  const moved = await h.open(h.base + '/workspace-move')
  await api('switchTab', prior)
  assert.equal((await api('workspaceAddTab', profile.id, moved.id)).success, true)
  const owners = (await api('workspaceGetState')).workspaces.filter((w) =>
    w.tabIds.includes(moved.id)
  )
  assert.deepEqual(
    owners.map((row) => row.id),
    [profile.id]
  )
  await api('updateSettings', { personal: { layout: { name: '临时位' } } })
  await api('switchTab', moved.id)
  await until(
    async () => (await api('getSettings')).personal.layout.name === layout.name,
    'workspace on native switch'
  )
  assert.equal((await api('workspaceGetState')).activeWorkspaceId, profile.id)
  await api('switchTab', prior)
  await api('closeTab', moved.id)
  assert.equal((await api('workspaceAddTab', profile.id, moved.id)).success, false)
  h.mark('A moved tab has exactly one owner and direct activation applies that workspace layout')
  await api('updateSettings', {
    personal: {
      gestures: { UDR: 'mute', D: 'pin', blank: 'none' },
      protectPinned: true,
      keepPinned: true,
      doubleClose: true,
      rightClose: true
    },
    restoreSession: false
  })
  assert.deepEqual((await api('gestureGetConfig')).map((v) => v.pattern).sort(), ['D', 'UDR'])
  const demo = await h.open(h.base + '/demo')
  assert.equal(await api('gestureExecute', 'U', 0), false)
  assert.equal(await api('gestureExecute', 'D', 0), true)
  await api('closeTab', demo.id)
  await sleep(90)
  assert.ok((await h.state()).tabs.find((t) => t.id === demo.id).isPinned)
  await api('gestureExecute', 'UDR', 0)
  assert.ok((await h.state()).tabs.find((t) => t.id === demo.id).isMuted)
  h.mark('Custom gestures replace defaults and protected tabs survive an accidental close')
  const b = await h.open(h.base + '/batch')
  await api('duplicateTab', b.id)
  await h.ui.locator('.tab[data-duplicate]').waitFor()
  const tabs = h.ui.locator('.tabs-container .tab')
  const n = await tabs.count()
  await tabs.nth(n - 2).click({ modifiers: ['Control'] })
  await tabs.nth(n - 1).click({ modifiers: ['Control'] })
  await h.ui.locator('.tab-batch').getByText('已选 2 项').waitFor()
  await h.ui.locator('.tab-batch').getByText('静音', { exact: true }).click()
  await until(
    async () =>
      (await h.state()).tabs.filter((t) => t.url === h.base + '/batch' && t.isMuted).length === 2,
    'batch mute'
  )
  await tabs.last().click({ button: 'right' })
  await until(async () => (await h.state()).tabs.length === n - 1, 'right close')
  await tabs.last().dblclick()
  await until(async () => (await h.state()).tabs.length === n - 2, 'double close')
  h.mark('Multi-select, duplicate detection, mute, right-click and double-click close')
  await h.stop()
  await h.launch()
  const restored = (await h.state()).tabs
  assert.equal(restored.filter((t) => t.isPinned && t.url === demo.url).length, 1)
  assert.equal(restored.filter((t) => t.url === first.url).length, 0)
  assert.ok(restored.every((t) => !t.isIncognito))
  assert.equal((await api('rulesList')).book.items.length, 1)
  assert.equal((await api('rulesList')).logs.length, 0)
  h.mark(
    'Pinned tabs and settings survive restart without restoring unrelated tabs or private pages'
  )
}
main()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(() => h.finish())
