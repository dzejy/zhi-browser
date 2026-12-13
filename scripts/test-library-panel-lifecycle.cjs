// Exercise the long-lived side panel with synthetic credentials in an isolated Electron profile.
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const assert = require('node:assert/strict')
const { _electron } = require('playwright')

const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-panel-lifecycle-'))
async function run() {
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1', NODE_ENV: 'production' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  const app = await _electron.launch({
    cwd: path.resolve(__dirname, '..'),
    args: ['--user-data-dir=' + profile, '.'],
    env
  })
  try {
    const shell = await app.firstWindow()
    await shell.locator('.browser-shell').waitFor()
    const about = await shell.evaluate(() => window.api.getAboutInfo())
    assert.equal(path.dirname(about.userDataPath), profile)
    const added = await shell.evaluate(() =>
      window.api.passwordsAdd({
        title: 'QA Fixture',
        url: 'https://library.test/',
        username: 'synthetic',
        password: 'throwaway-test-value'
      })
    )
    assert.equal(added.success, true)
    const show = (type) => shell.evaluate((type) => window.api.showPanel(type), type)
    await show('settings')
    const panel =
      app
        .context()
        .pages()
        .find((page) => page.url().includes('panel=true')) ||
      (await app
        .context()
        .waitForEvent('page', { predicate: (page) => page.url().includes('panel=true') }))
    panel.setDefaultTimeout(10000)
    await panel.getByRole('button',{name:'隐私与安全'}).click()
    const row = panel.locator('.password-item').filter({ hasText: 'QA Fixture' })
    const reveal = row.getByRole('button', { name: '查看', exact: true })
    const value = row.locator('code')
    await reveal.click()
    await value.waitFor()
    await show('history')
    await panel.locator('.history-page').waitFor()
    await show('settings')
    await row.waitFor()
    if (process.argv.includes('--baseline')) {
      await panel.waitForTimeout(3200)
      console.log(
        'plaintext still visible after switching away and back beyond expiry:',
        await value.count()
      )
      return
    }
    assert.equal(await value.count(), 0)
    console.log('PASS switching panels masks a revealed password')
    await reveal.click()
    await row.getByRole('button', { name: '隐藏', exact: true }).click()
    await value.waitFor({ state: 'detached' })
    console.log('PASS a second click immediately hides the revealed value')
    await reveal.click()
    await value.waitFor()
    await panel.evaluate(() => window.dispatchEvent(new Event('blur')))
    await value.waitFor({ state: 'detached' })
    console.log('PASS losing focus masks a revealed password')
    await reveal.click()
    await value.waitFor()
    await value.waitFor({ state: 'detached', timeout: 5500 })
    console.log('PASS a revealed password expires automatically')
    await show('bookmarks')
    await panel.getByRole('button', { name: '新增', exact: true }).click()
    await panel.getByRole('dialog').getByLabel('地址').fill('https://library.test/')
    await panel.getByRole('button', { name: '保存', exact: true }).click()
    await panel.getByText('书签已添加').waitFor()
    await show('history')
    await panel.locator('.history-page').waitFor()
    await panel.getByText('书签已添加').waitFor({ state: 'hidden', timeout: 5000 })
    console.log('PASS changing panels never leaves an indefinite toast')
  } finally {
    await app.close()
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 3 })
  }
}
run().catch((error) => {
  console.error(error)
  process.exitCode = 1
})
