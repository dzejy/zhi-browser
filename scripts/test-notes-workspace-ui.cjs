// Exercises the built application's actual quick note window, with a disposable profile.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const http = require('node:http')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-notes-ui-'))
const notesFile = path.join(profile, 'quick-notes.json')
const output = path.join(root, 'tmp-qa-ui', 'notes-workspace')
const baseline = process.argv.includes('--baseline')
const appEntry = process.env.ZHI_NOTES_QA_ENTRY || '.'
fs.mkdirSync(output, { recursive: true })
const results = []
let app, shell, server

async function waitFor(read, timeout = 5000) {
  const until = Date.now() + timeout
  do {
    const value = await read()
    if (value) return value
    await new Promise((resolve) => setTimeout(resolve, 50))
  } while (Date.now() < until)
  throw new Error('timed out waiting for expected application state')
}

async function test(name, action) {
  try {
    await action()
    results.push({ name, ok: true })
  } catch (error) {
    results.push({ name, ok: false, error: String(error) })
  }
}

function disk(id) {
  return JSON.parse(fs.readFileSync(notesFile, 'utf8')).find((n) => n.id === id)?.content
}

async function launch() {
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1', NODE_ENV: 'production' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  app = await _electron.launch({ args: ['--user-data-dir=' + profile, appEntry], cwd: root, env })
  shell = await waitFor(async () => {
    for (const page of app.context().pages()) {
      if (page.isClosed() || !page.url().includes('index.html')) continue
      if (await page.locator('.browser-shell').count()) return page
    }
    return false
  }, 15000)
  shell.setDefaultTimeout(7000)
  const about = await shell.evaluate(() => window.api.getAboutInfo())
  assert.equal(path.dirname(about.userDataPath), profile)
}

async function openNote() {
  let page = app.windows().find((page) => page.url().endsWith('#quick-note'))
  if (!page) {
    await shell.evaluate(() => window.api.quickNoteToggle())
    page = await waitFor(() => app.windows().find((page) => page.url().endsWith('#quick-note')))
  }
  if (!page.listenerCount('dialog'))
    page.on('dialog', async (dialog) => {
      // Electron already cancels window closes vetoed by beforeunload.
      // A remote debugger may receive the dialog event after its native dismissal.
      await dialog.dismiss().catch(() => {})
    })
  await page.locator('.qn-content').waitFor()
  page.setDefaultTimeout(7000)
  return page
}

async function main() {
  fs.writeFileSync(
    notesFile,
    JSON.stringify(
      ['a', 'b'].map((id) => ({
        id,
        title: id.toUpperCase(),
        content: 'original ' + id,
        updatedAt: 1
      }))
    )
  )
  await launch()
  await test('rapid edits of two notes both reach disk', async () => {
    const page = await openNote()
    await page.getByRole('button', { name: 'A', exact: true }).click()
    await page.locator('.qn-content').fill('first draft')
    await page.getByRole('button', { name: 'B', exact: true }).click()
    await page.locator('.qn-content').fill('second draft')
    await waitFor(() => disk('b') === 'second draft')
    assert.equal(disk('a'), 'first draft')
  })
  await test('closing immediately saves the last edit', async () => {
    const page = await openNote()
    await page.getByRole('button', { name: 'B', exact: true }).click()
    await page.locator('.qn-content').fill('close immediately')
    await page.keyboard.press('Escape').catch((error) => {
      if (!page.isClosed()) throw error
    })
    await waitFor(() => page.isClosed())
    assert.equal(disk('b'), 'close immediately')
  })
  await test('a native close keeps the final edit through a process restart', async () => {
    const page = await openNote()
    await page.getByRole('button', { name: 'A', exact: true }).click()
    await page.locator('.qn-content').fill('native close and restart')
    await app.evaluate(({ BrowserWindow }) => {
      BrowserWindow.getAllWindows()
        .find((win) => win.webContents.getURL().endsWith('#quick-note'))
        .close()
    })
    await waitFor(() => page.isClosed())
    await app.close()
    app = null
    await launch()
    const reopened = await openNote()
    assert.equal(await reopened.locator('.qn-content').inputValue(), 'native close and restart')
  })
  await test('failed writes preserve draft, block close and recover on retry', async () => {
    const page = await openNote()
    const backup = path.join(profile, 'qa-test-backup.json')
    fs.renameSync(notesFile, backup)
    fs.mkdirSync(notesFile)
    try {
      await page.locator('.qn-content').fill('recover this draft')
      await page.getByRole('alert').waitFor({ timeout: 2500 })
      await page.keyboard.press('Escape')
      await page.getByRole('alert').waitFor()
      assert.equal(await page.locator('.qn-content').inputValue(), 'recover this draft')
      await page.screenshot({ path: path.join(output, 'note-save-error.png') })
      assert.equal(
        JSON.parse(fs.readFileSync(backup, 'utf8')).some((n) => n.content === 'recover this draft'),
        false
      )
    } finally {
      fs.rmdirSync(notesFile)
      fs.renameSync(backup, notesFile)
    }
    await page.getByRole('button', { name: '重试' }).click()
    await waitFor(() => disk('a') === 'recover this draft')
    await page.getByRole('alert').waitFor({ state: 'hidden' })
  })
  await test('permanent write failure allows explicit discard without changing old file', async () => {
    const page = await openNote()
    const backup = path.join(profile, 'qa-test-backup.json')
    const bytes = fs.readFileSync(notesFile, 'utf8')
    fs.renameSync(notesFile, backup)
    fs.mkdirSync(notesFile)
    try {
      await page.locator('.qn-content').fill('discarded changes')
      await app.evaluate(({ BrowserWindow }) => {
        BrowserWindow.getAllWindows()
          .find((win) => win.webContents.getURL().endsWith('#quick-note'))
          .close()
      })
      await page.getByRole('alert').waitFor()
      assert.equal(await page.locator('.qn-content').inputValue(), 'discarded changes')
      await page.getByRole('button', { name: '放弃修改' }).click()
      await page.getByRole('button', { name: '继续编辑' }).click()
      assert.equal(await page.locator('.qn-content').inputValue(), 'discarded changes')
      await page.getByRole('button', { name: '放弃修改' }).click()
      await page.getByRole('button', { name: '放弃并关闭' }).click()
      await waitFor(() => page.isClosed())
      assert.equal(fs.readFileSync(backup, 'utf8'), bytes)
    } finally {
      fs.rmdirSync(notesFile)
      fs.renameSync(backup, notesFile)
    }
  })
  await test('quitting the browser with a dirty note saves through restart', async () => {
    const page = await openNote()
    await page.getByRole('button', { name: 'A', exact: true }).click()
    await page.locator('.qn-content').fill('quit with dirty editor')
    await app.close()
    app = null
    assert.equal(disk('a'), 'quit with dirty editor')
    await launch()
    const reopened = await openNote()
    assert.equal(await reopened.locator('.qn-content').inputValue(), 'quit with dirty editor')
    await shell.evaluate(() => window.api.quickNoteClose())
  })

  server = http.createServer((req, res) => {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
    res.end(
      '<title>Workspace QA ' + (req.url === '/a' ? 'A' : 'B') + '</title><p>Test document</p>'
    )
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const origin = 'http://127.0.0.1:' + server.address().port
  await shell.evaluate(() =>
    window.api.updateSettings({
      startup: { behavior: 'restoreSession' },
      tabs: { newTabFocus: 'background' }
    })
  )
  const defaultTab = await shell.evaluate(async (url) => {
    const { activeTabId } = await window.api.getBrowserState()
    window.api.loadUrl(activeTabId, url)
    return activeTabId
  }, origin + '/a')
  await waitFor(() =>
    shell.evaluate(async () =>
      (await window.api.getBrowserState()).tabs.some((t) => t.title === 'Workspace QA A')
    )
  )
  await waitFor(() =>
    shell.evaluate(
      async (id) =>
        (await window.api.workspaceGetState()).workspaces
          .find((w) => w.id === 'default')
          .tabIds.includes(id),
      defaultTab
    )
  )
  await shell.locator('.workspace-picker').click()
  await shell.locator('.hbar-ws-add').click()
  await shell.getByPlaceholder('工作区名称').fill('QA Work')
  await shell.getByRole('button', { name: '创建', exact: true }).click()
  const workspaceId = await waitFor(() =>
    shell.evaluate(
      async () =>
        (await window.api.workspaceGetState()).workspaces.find((w) => w.name === 'QA Work')?.id
    )
  )
  await test('new workspace opens its own tab, leaving the default workspace page alone', async () => {
    await waitFor(
      () =>
        shell.evaluate(
          async ({ id, workspaceId }) => {
            const s = await window.api.getBrowserState(),
              w = await window.api.workspaceGetState()
            return (
              s.activeTabId !== id &&
              w.activeWorkspaceId === workspaceId &&
              w.workspaces.find((item) => item.id === workspaceId).tabIds.includes(s.activeTabId)
            )
          },
          { id: defaultTab, workspaceId }
        ),
      3500
    )
  })
  await test('two workspaces retain page membership, order and selected tab after restart', async () => {
    if ((await shell.evaluate(() => window.api.getBrowserState())).activeTabId === defaultTab) {
      await shell.evaluate(() => window.api.createTab(undefined, true))
    }
    const second = await waitFor(() =>
      shell.evaluate(async (id) => {
        const s = await window.api.getBrowserState()
        return s.activeTabId !== id ? s.activeTabId : false
      }, defaultTab)
    )
    await shell.evaluate(({ id, url }) => window.api.loadUrl(id, url), {
      id: second,
      url: origin + '/b'
    })
    await waitFor(() =>
      shell.evaluate(async () =>
        (await window.api.getBrowserState()).tabs.some((t) => t.title === 'Workspace QA B')
      )
    )
    await waitFor(() =>
      shell.evaluate(
        async ({ workspaceId, id }) =>
          (await window.api.workspaceGetState()).workspaces
            .find((w) => w.id === workspaceId)
            ?.tabIds.includes(id),
        { workspaceId, id: second }
      )
    )
    await app.close()
    app = null
    await launch()
    await waitFor(() =>
      shell.evaluate(async () =>
        (await window.api.getBrowserState()).tabs.some((t) => t.title === 'Workspace QA B')
      )
    )
    const state = await shell.evaluate(() => window.api.getBrowserState())
    const ws = await shell.evaluate(() => window.api.workspaceGetState())
    assert.deepEqual(
      state.tabs.filter((t) => [defaultTab, second].includes(t.id)).map((t) => t.url),
      [origin + '/a', origin + '/b']
    )
    assert.equal(state.activeTabId, second)
    assert.equal(ws.activeWorkspaceId, workspaceId)
    assert.ok(ws.workspaces.find((w) => w.id === workspaceId).tabIds.includes(second))
    assert.ok(ws.workspaces.find((w) => w.id === 'default').tabIds.includes(defaultTab))
    await shell.locator('.workspace-picker').click()
    await shell.locator('.hbar-ws-btn[title="默认"]').click()
    await waitFor(() =>
      shell.evaluate(
        async (id) => (await window.api.getBrowserState()).activeTabId === id,
        defaultTab
      )
    )
  })
  await test('failed workspace switch leaves active page and workspace unchanged; retry works', async () => {
    const wsFile = path.join(profile, 'workspaces.json')
    const backup = wsFile + '.fixture'
    const oldWs = await shell.evaluate(() => window.api.workspaceGetState())
    const oldTab = (await shell.evaluate(() => window.api.getBrowserState())).activeTabId
    const other = oldWs.activeWorkspaceId === 'default' ? 'QA Work' : '默认'
    fs.renameSync(wsFile, backup)
    fs.mkdirSync(wsFile)
    try {
      await shell.locator('.workspace-picker').click()
      await shell.locator('.hbar-ws-btn[title="' + other + '"]').click()
      await shell.getByText('工作区切换失败，请重试', { exact: true }).waitFor()
      assert.equal(
        (await shell.evaluate(() => window.api.workspaceGetState())).activeWorkspaceId,
        oldWs.activeWorkspaceId
      )
      assert.equal((await shell.evaluate(() => window.api.getBrowserState())).activeTabId, oldTab)
    } finally {
      fs.rmdirSync(wsFile)
      fs.renameSync(backup, wsFile)
    }
    await shell.locator('.workspace-picker').click()
    await shell.locator('.hbar-ws-btn[title="' + other + '"]').click()
    await waitFor(() =>
      shell.evaluate(
        async (old) => (await window.api.workspaceGetState()).activeWorkspaceId !== old,
        oldWs.activeWorkspaceId
      )
    )
  })
  await test('settings control retains its saved value after a write failure and recovers on retry', async () => {
    const settingsFile = path.join(profile, 'browser-data', 'preferences.json')
    const backup = settingsFile + '.fixture'
    // Open through the browser shell so the panel and the selected toolbar button stay in sync.
    const settings = shell.getByTitle('设置', { exact: true })
    await settings.click()
    await waitFor(async () => (await settings.getAttribute('aria-pressed')) === 'true')
    const panel = await waitFor(() =>
      app
        .context()
        .pages()
        .find((p) => !p.isClosed() && p.url().includes('panel=true'))
    )
    const select = panel
      .locator('.settings-row')
      .filter({ hasText: '启动时打开' })
      .locator('select')
    assert.equal(await select.inputValue(), 'restoreSession')
    fs.renameSync(settingsFile, backup)
    fs.mkdirSync(settingsFile)
    try {
      await select.selectOption('newtab')
      await panel.getByText('设置未保存，请检查本地存储后重试', { exact: true }).waitFor()
      assert.equal(await select.inputValue(), 'restoreSession')
      assert.equal(JSON.parse(fs.readFileSync(backup)).startup.behavior, 'restoreSession')
      await panel.waitForFunction((text) => {
        const element = document.querySelector('.panel-only-shell > .toast')
        if (element?.textContent !== text) return false
        const rect = element.getBoundingClientRect()
        return Number(getComputedStyle(element).opacity) >= 0.98
          && rect.width > 0 && rect.height > 0 && rect.top >= 0 && rect.bottom <= window.innerHeight
          && rect.left >= 0 && rect.right <= window.innerWidth
      }, '设置未保存，请检查本地存储后重试', { timeout: 5000 })
      const screenshot = await app.evaluate(async ({ webContents }, url) => {
        const view = webContents.getAllWebContents().find(item => item.getURL() === url)
        const image = await view.capturePage()
        if (image.isEmpty()) throw new Error('Electron returned an empty settings panel capture')
        return image.toPNG().toString('base64')
      }, panel.url())
      fs.writeFileSync(path.join(output, 'settings-save-error.png'), Buffer.from(screenshot, 'base64'))
    } finally {
      fs.rmdirSync(settingsFile)
      fs.renameSync(backup, settingsFile)
    }
    await select.selectOption('newtab')
    await waitFor(() => JSON.parse(fs.readFileSync(settingsFile)).startup.behavior === 'newtab')
    assert.equal(await select.inputValue(), 'newtab')
  })
}

main()
  .catch((error) => results.push({ name: 'runner', ok: false, error: String(error) }))
  .finally(async () => {
    try {
      if (app) await app.close()
    } finally {
      if (server) server.close()
      const report = {
        passed: results.filter((r) => r.ok).length,
        failed: results.filter((r) => !r.ok).length,
        results
      }
      fs.writeFileSync(
        path.join(output, baseline ? 'ui-before.json' : 'ui-after.json'),
        JSON.stringify(report, null, 2)
      )
      console.log(JSON.stringify(report, null, 2))
      if (
        path.dirname(profile) === path.resolve(os.tmpdir()) &&
        path.basename(profile).startsWith('zhi-notes-ui-')
      ) {
        fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
      }
      if (report.failed) process.exitCode = 1
    }
  })
