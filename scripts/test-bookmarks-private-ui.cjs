// Real Electron IPC, browser sessions and bookmark panel. All data belongs to a disposable profile.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-bookmarks-private-'))
const bookmarksFile = path.join(profile, 'browser-data', 'bookmarks.json')
const output = path.join(root, 'tmp-qa-ui', 'bookmarks-private')
const results = []
const baseline = process.argv.includes('--baseline')
let server, app, shell, origin

async function until(read, timeout = 6500) {
  const deadline = Date.now() + timeout
  do {
    const result = await read()
    if (result) return result
    await new Promise((resolve) => setTimeout(resolve, 40))
  } while (Date.now() < deadline)
  throw new Error('Timed out waiting for browser state')
}

async function test(name, act) {
  try {
    await act()
    results.push({ name, ok: true })
  } catch (error) {
    results.push({ name, ok: false, error: String(error) })
  }
}

async function launch() {
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  app = await _electron.launch({
    args: ['--user-data-dir=' + profile, process.env.ZHI_NOTES_QA_ENTRY || '.'],
    cwd: root,
    env
  })
  shell = await until(async () => {
    for (const page of app.context().pages()) {
      if (
        !page.isClosed() &&
        page.url().includes('index.html') &&
        (await page.locator('.browser-shell').count())
      )
        return page
    }
  }, 15000)
  assert.equal(
    path.dirname((await shell.evaluate(() => window.api.getAboutInfo())).userDataPath),
    profile
  )
}

async function bookmarkPanel() {
  await shell.evaluate(() => window.api.showPanel('bookmarks'))
  const panel = await until(() =>
    app
      .context()
      .pages()
      .find((page) => !page.isClosed() && page.url().includes('panel=true'))
  )
  panel.setDefaultTimeout(4000)
  await panel.getByRole('button', { name: '新增', exact: true }).waitFor()
  return panel
}

const bookmarks = () => shell.evaluate(() => window.api.getBookmarks())
const state = () => shell.evaluate(() => window.api.getBrowserState())
const readDisk = () => JSON.parse(fs.readFileSync(bookmarksFile, 'utf8'))
const row = (panel, title) =>
  panel.locator('.panel-item').filter({ has: panel.getByText(title, { exact: true }) })

async function bookmarksChecks() {
  await test('legacy duplicate rows remain independently selectable across a restart', async () => {
    const initial = await bookmarks()
    const first = initial.find((item) => item.title === 'Legacy A')
    const second = initial.find((item) => item.title === 'Legacy B')
    assert.notEqual(first.id, second.id)
    assert.equal(
      (
        await shell.evaluate(
          (id) => window.api.bookmarksUpdate(id, { title: 'Legacy renamed' }),
          second.id
        )
      ).success,
      true
    )
    const panel = await bookmarkPanel()
    await row(panel, 'Legacy renamed').hover()
    await row(panel, 'Legacy renamed').getByRole('button', { name: '删除', exact: true }).click()
    await panel.getByRole('button', { name: '确认删除' }).click()
    await until(async () => !(await bookmarks()).some((item) => item.title === 'Legacy renamed'))
    assert.ok(readDisk().find((item) => item.title === 'Legacy A'))
    const sibling = fs
      .readdirSync(path.dirname(bookmarksFile))
      .find((name) => name.startsWith('bookmarks.json.recovery-'))
    assert.ok(sibling)
    assert.equal(
      JSON.parse(fs.readFileSync(path.join(path.dirname(bookmarksFile), sibling))).length,
      2
    )
    await app.close()
    app = null
    await launch()
    assert.deepEqual(
      (await bookmarks()).map((item) => item.title),
      ['Legacy A']
    )
  })
  const a = origin + '/bookmark-a',
    b = origin + '/bookmark-b',
    c = origin + '/bookmark-c'
  await shell.evaluate(
    async ({ a, b }) => {
      await window.api.addBookmark(a, 'QA Alpha', '')
      await window.api.bookmarksAdd({ url: b, title: 'QA Beta' })
    },
    { a, b }
  )
  await test('legacy array and modern result APIs reject editing one URL onto another', async () => {
    const before = fs.readFileSync(bookmarksFile, 'utf8')
    const result = await shell.evaluate(({ a, b }) => window.api.updateBookmark(a, 'QA Alpha', b), {
      a,
      b
    })
    assert.ok(Array.isArray(result))
    assert.deepEqual(
      result.map((item) => item.url),
      readDisk().map((item) => item.url)
    )
    assert.equal(fs.readFileSync(bookmarksFile, 'utf8'), before)
    const missing = await shell.evaluate(() =>
      window.api.bookmarksUpdate('missing-item', { title: 'Missing' })
    )
    assert.equal(missing.success, false)
  })
  await test('bookmark editor keeps both rows and entered fields on a conflict; a different URL saves', async () => {
    // Re-seed the source only for independent baseline checks if an older build merged it.
    await shell.evaluate((a) => window.api.bookmarksAdd({ url: a, title: 'QA Editor' }), a)
    const panel = await bookmarkPanel()
    const records = await bookmarks()
    const original = records.find((item) => item.url === a)
    await row(panel, original.title).last().hover()
    await row(panel, original.title)
      .last()
      .getByRole('button', { name: '编辑', exact: true })
      .click()
    const dialog = panel.locator('.panel-modal')
    await dialog.getByLabel('地址').fill(b)
    await dialog.getByRole('button', { name: '保存' }).click()
    await dialog.getByText('此地址已存在于书签中，请使用其他地址').waitFor()
    assert.equal(await dialog.getByLabel('地址').inputValue(), b)
    assert.ok(readDisk().find((item) => item.url === a))
    assert.ok(readDisk().find((item) => item.url === b))
    await panel.screenshot({ path: path.join(output, 'bookmark-conflict.png') })
    await dialog.getByLabel('地址').fill(c)
    await dialog.getByRole('button', { name: '保存' }).click()
    await until(async () => (await bookmarks()).some((item) => item.url === c))
    assert.ok(readDisk().find((item) => item.url === b))
  })
  await test('bookmark clear reports disk errors, preserves records and retries successfully', async () => {
    const panel = await bookmarkPanel()
    const before = await bookmarks()
    fs.renameSync(bookmarksFile, bookmarksFile + '.fixture')
    fs.mkdirSync(bookmarksFile)
    try {
      await panel.getByRole('button', { name: '清空全部' }).click()
      await panel.getByRole('button', { name: '确认删除' }).click()
      await panel.getByText('书签未清空，请检查本地存储后重试').waitFor()
      assert.deepEqual(await bookmarks(), before)
    } finally {
      fs.rmdirSync(bookmarksFile)
      fs.renameSync(bookmarksFile + '.fixture', bookmarksFile)
    }
    assert.equal(readDisk().length, before.length)
    await panel.getByRole('button', { name: '清空全部' }).click()
    await panel.getByRole('button', { name: '确认删除' }).click()
    await until(() => !readDisk().length)
  })
  await shell.evaluate(() => window.api.hidePanel())
}

async function openPrivate(suffix) {
  const url = origin + suffix
  assert.equal((await shell.evaluate((url) => window.api.incognitoNewTab(url), url)).success, true)
  const tab = await until(async () =>
    (await state()).tabs.find((t) => t.url === url && t.title === suffix)
  )
  await shell.evaluate((id) => window.api.switchTab(id), tab.id)
  await until(async () => (await state()).activeTabId === tab.id)
  return tab
}

async function pauseClear(url) {
  await app.evaluate(({ webContents }, url) => {
    const target = webContents.getAllWebContents().find((wc) => wc.getURL() === url).session
    const clear = target.clearStorageData
    globalThis.privateTest = { target, finished: false }
    target.clearStorageData = function (...args) {
      return new Promise((resolve, reject) => {
        globalThis.privateTest.release = () => {
          target.clearStorageData = clear
          return clear.apply(target, args).then(() => {
            globalThis.privateTest.finished = true
            resolve()
          }, reject)
        }
      })
    }
  }, url)
}

async function releaseClear() {
  await app.evaluate(async () => {
    const test = globalThis.privateTest
    if (test?.release && !test.finished) await test.release()
  })
}

async function cookie(url, value) {
  return app.evaluate(
    async ({ webContents }, { url, value }) => {
      const cookies = webContents.getAllWebContents().find((wc) => wc.getURL() === url)
        .session.cookies
      if (value) await cookies.set({ url, name: 'qa_private', value })
      return (await cookies.get({ url, name: 'qa_private' }))[0]?.value ?? null
    },
    { url, value }
  )
}

async function privateChecks() {
  const normalId = (await state()).activeTabId
  const normalUrl = origin + '/normal'
  await shell.evaluate(({ id, url }) => window.api.loadUrl(id, url), {
    id: normalId,
    url: normalUrl
  })
  await until(async () => (await state()).tabs.some((t) => t.title === '/normal'))
  await cookie(normalUrl, 'normal-only')
  const first = await openPrivate('/private-one')
  await cookie(first.url, 'private-only')
  const second = await openPrivate('/private-two')
  await test('parallel private tabs share temporary cookies, normal browsing remains separate', async () => {
    assert.equal(await cookie(second.url), 'private-only')
    assert.equal(await cookie(normalUrl), 'normal-only')
    assert.equal(await shell.evaluate(() => window.api.incognitoIsActive()), true)
    await shell.evaluate((id) => window.api.switchTab(id), normalId)
    await until(async () => (await state()).activeTabId === normalId)
    assert.equal(await shell.evaluate(() => window.api.incognitoIsActive()), false)
  })
  await shell.evaluate((id) => window.api.closeTab(id), second.id)
  await until(async () => !(await state()).tabs.some((t) => t.id === second.id))
  await test('manual clear waits for storage, clears private cookies and leaves normal cookies intact', async () => {
    await pauseClear(first.url)
    try {
      await shell.evaluate(() => {
        window.qaClear = null
        window.api.incognitoClearData().then((r) => {
          window.qaClear = r
        })
      })
      await until(() => app.evaluate(() => !!globalThis.privateTest.release))
      assert.equal(await shell.evaluate(() => window.qaClear), null)
      await releaseClear()
      assert.equal((await until(() => shell.evaluate(() => window.qaClear))).success, true)
      assert.equal(await cookie(first.url), null)
      assert.equal(await cookie(normalUrl), 'normal-only')
    } finally {
      await releaseClear()
    }
  })
  await test('manual clear returns failure if Chromium fails; retry succeeds', async () => {
    await app.evaluate(({ webContents }, url) => {
      const ses = webContents.getAllWebContents().find((wc) => wc.getURL() === url).session
      const clear = ses.clearCache
      ses.clearCache = () => {
        ses.clearCache = clear
        return Promise.reject(new Error('simulated cache failure'))
      }
    }, first.url)
    assert.equal((await shell.evaluate(() => window.api.incognitoClearData())).success, false)
    assert.equal((await shell.evaluate(() => window.api.incognitoClearData())).success, true)
  })
  await test('closing the last private tab and reopening during cleanup isolates both cookie stores', async () => {
    await cookie(first.url, 'closed-session')
    await pauseClear(first.url)
    try {
      await shell.evaluate((id) => window.api.closeTab(id), first.id)
      await until(() => app.evaluate(() => !!globalThis.privateTest.release))
      const fresh = await openPrivate('/private-new')
      assert.equal(await cookie(fresh.url), null)
      await cookie(fresh.url, 'new-session')
      await releaseClear()
      assert.equal(await cookie(fresh.url), 'new-session')
      assert.equal(await cookie(normalUrl), 'normal-only')
    } finally {
      await releaseClear()
    }
  })
}

async function main() {
  fs.mkdirSync(output, { recursive: true })
  server = http.createServer((req, res) => {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
    res.end('<!doctype html><title>' + new URL(req.url, 'http://localhost').pathname + '</title>')
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  origin = 'http://127.0.0.1:' + server.address().port
  fs.mkdirSync(path.dirname(bookmarksFile), { recursive: true })
  fs.writeFileSync(
    bookmarksFile,
    JSON.stringify(
      ['A', 'B'].map((suffix) => ({
        id: origin + '/legacy',
        url: origin + '/legacy',
        title: 'Legacy ' + suffix,
        favicon: '',
        createdAt: 1
      }))
    )
  )
  await launch()
  await bookmarksChecks()
  await privateChecks()
}

main()
  .catch((error) => results.push({ name: 'runner', ok: false, error: String(error) }))
  .finally(async () => {
    if (app) await app.close()
    if (server) server.close()
    const report = {
      passed: results.filter((r) => r.ok).length,
      failed: results.filter((r) => !r.ok).length,
      results
    }
    fs.writeFileSync(
      path.join(output, baseline ? 'before.json' : 'after.json'),
      JSON.stringify(report, null, 2)
    )
    console.log(JSON.stringify(report, null, 2))
    if (
      path.dirname(profile) === path.resolve(os.tmpdir()) &&
      path.basename(profile).startsWith('zhi-bookmarks-private-')
    ) {
      fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
    }
    if (report.failed) process.exitCode = 1
  })
