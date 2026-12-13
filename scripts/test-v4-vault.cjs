// Only synthetic credentials in a temporary user-data-dir. Dialogs in this
// instance are redirected to the fixture, so the test never opens user files.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { fixture, until } = require('./qa/harness.cjs')
const h = fixture('vault')
const { api } = h
const backup = path.join(h.dir, 'portable.json')
const raw = (name) => fs.readFileSync(path.join(h.data, name + '.json'), 'utf8')
const credentials = [
  'fictional-api-x192837',
  'fictional-secret-y918273',
  'http://127.0.0.1:11990/mock-only'
]
const note = 'synthetic-project-id'
const passwords = ['synthetic-PW-A-90315', 'synthetic-PW-B-34211', 'synthetic-PW-C-4888']
const rejectsSecrets = (text, values) => {
  assert.ok(
    values.every((value) => !text.includes(value)),
    'unredacted fixture secret'
  )
}
async function main() {
  await h.start()
  await h.launch()
  await h.app.evaluate(({ dialog }, file) => {
    dialog.showSaveDialog = async () => ({ canceled: false, filePath: file })
    dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [file] })
  }, backup)
  const visible = await api('updateSettings', {
    ai: { enabled: false, baseUrl: h.base + '/v1', apiKey: credentials[0], model: 'test' },
    proxy: { secret: credentials[1], subscriptionUrl: credentials[2] },
    personal: { projectNote: note, localStats: false }
  })
  assert.deepEqual(visible.credentials, {
    ai: true,
    proxy: true,
    subscription: true,
    locked: false
  })
  rejectsSecrets(JSON.stringify(visible), credentials)
  rejectsSecrets(raw('preferences'), credentials)
  assert.equal((await api('exportSettings')).success, true)
  const data = fs.readFileSync(backup, 'utf8')
  rejectsSecrets(data, [...credentials, note, '_encrypted', 'blockHistory'])
  const portable = JSON.parse(data)
  assert.ok(portable.personal.layout)
  h.mark(
    'Public IPC, on-disk preferences and portable JSON contain no plaintext credentials or exported project reference'
  )
  const original = raw('preferences')
  for (const invalid of [
    '{',
    '{}',
    '[]',
    '{"_schemaVersion":1}',
    '{"_schemaVersion":0,"showBookmarkBar":true}',
    '{"_schemaVersion":200,"startup":{}}',
    '{"_schemaVersion":2,"ai":[]}',
    '{"_schemaVersion":2,"ai":{"baseUrl":"file:///invalid"}}',
    '{"_schemaVersion":2,"ai":{"baseUrl":"http://user:pass@invalid.test/"}}',
    'x'.repeat(8 * 1024 * 1024 + 1)
  ]) {
    fs.writeFileSync(backup, invalid)
    assert.equal((await api('importSettings')).success, false)
    assert.equal(raw('preferences'), original)
  }
  h.mark(
    'Ten damaged, unknown, unsafe or oversized imports leave existing preferences byte-for-byte intact'
  )
  portable.personal.projectNote = 'unknown-imported-id'
  portable.personal.localStats = true
  portable.ai.enabled = true
  portable._encryptedAiKey = 'foreign-cipher'
  fs.writeFileSync(backup, JSON.stringify(portable))
  const same = await api('importSettings')
  assert.equal(same.success, true)
  assert.deepEqual(same.prefs.credentials, visible.credentials)
  assert.equal(same.prefs.personal.localStats, false)
  assert.equal(same.prefs.personal.projectNote, note)
  assert.equal(same.prefs.ai.enabled, false)
  rejectsSecrets(raw('preferences'), [...credentials, 'foreign-cipher'])
  portable.ai.baseUrl = 'http://127.0.0.1:21041/v1'
  portable.proxy.apiPort = 21642
  fs.writeFileSync(backup, JSON.stringify(portable))
  const moved = await api('importSettings')
  assert.equal(moved.success, true)
  assert.equal(moved.prefs.ai.enabled, false)
  assert.deepEqual(moved.prefs.credentials, {
    ai: false,
    proxy: false,
    subscription: false,
    locked: false
  })
  h.mark(
    'Untrusted imports cannot opt in to telemetry, replace a project authorization or reuse keys at different endpoints'
  )
  await h.ui.evaluate(async () => {
    const { api } = window
    await Promise.all([
      api.updateSettings({ ai: { apiKey: 'synthetic-race-key', model: 'pending' } }),
      api.resetPreferenceGroup('ai'),
      api.updateSettings({ showBookmarkBar: true })
    ])
  })
  const settled = await api('getSettings')
  assert.equal(settled.credentials.ai, false)
  assert.equal(settled.ai.model, '')
  assert.equal(settled.showBookmarkBar, true)
  h.mark('An async key write, reset and unrelated edit finish in request order')
  await h.open('zhi://settings')
  const page = h.ui
  const section = (name) =>
    page.locator('.settings-sidebar').getByRole('button', { name, exact: true }).click()
  // File resources are not consistently present in Chromium Resource Timing.
  const probe = await h.app.context().newCDPSession(page)
  let loadedPrivacy = false
  probe.on('Debugger.scriptParsed', (evt) => {
    if (evt.url.includes('/PrivacySection-')) loadedPrivacy = true
  })
  await probe.send('Debugger.enable')
  await page.locator('.settings-list').waitFor()
  assert.equal(loadedPrivacy, false)
  await section('隐私与安全')
  const form = page.locator('.password-form-grid')
  await form.waitFor()
  await until(() => loadedPrivacy, 'lazy privacy chunk')
  await probe.detach()
  const rows = page.locator('.password-item')
  const save = async (i) => {
    const input = form.locator('input')
    for (const [ix, v] of [
      'test-' + i,
      h.base + '/site-' + i,
      'synthetic-user-' + i,
      passwords[i]
    ].entries()) {
      await input.nth(ix).fill(v)
    }
    await form.getByRole('button', { name: '新增' }).click()
    await until(async () => (await rows.count()) === i + 1, 'created password row')
  }
  await save(0)
  await save(1)
  rejectsSecrets(raw('passwords'), passwords)
  const entries = await api('passwordsGetAll')
  rejectsSecrets(JSON.stringify(entries), [...passwords, 'encryptedPassword'])
  const filter = page.locator('.password-toolbar input')
  await filter.fill('synthetic-user-0')
  await page.locator('.password-toolbar button').click()
  await until(async () => (await rows.count()) === 1, 'filtered')
  await filter.fill('')
  await until(async () => (await rows.count()) === 2, 'clear filter after refresh')
  h.mark(
    'Password manager loads on demand and filters metadata without exposing encrypted or raw passwords'
  )
  const row = rows.filter({ hasText: 'synthetic-user-0' })
  const reveal = row.getByRole('button', { name: '查看' })
  await reveal.click()
  await row.locator('code').waitFor()
  assert.ok((await row.locator('code').textContent()) === passwords[0])
  await row.locator('code').waitFor({ state: 'detached', timeout: 5200 })
  await reveal.click()
  await row.locator('code').waitFor()
  await section('常规')
  await section('隐私与安全')
  await row.waitFor()
  assert.equal(await row.locator('code').count(), 0)
  await row.getByRole('button', { name: '编辑' }).click()
  await form.locator('input[type=password]').fill(passwords[2])
  await form.getByRole('button', { name: '更新' }).click()
  await form.getByRole('button', { name: '新增' }).waitFor()
  const id = entries.find((e) => e.username === 'synthetic-user-0').id
  await h.stop()
  rejectsSecrets(raw('passwords'), passwords)
  await h.launch()
  assert.ok((await api('passwordsGetPassword', id)) === passwords[2])
  assert.equal((await api('passwordsDelete', id)).success, true)
  assert.equal(await api('passwordsGetPassword', id), null)
  assert.equal((await api('passwordsGetAll')).length, 1)
  h.mark(
    'Reveal auto-hides and resets on section change, updated Windows-encrypted data reopens and deletes independently'
  )
}
main()
  .finally(() => h.finish())
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
