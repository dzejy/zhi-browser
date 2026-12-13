// Verify Chromium's computed page colors and real request interception in a fresh profile.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { _electron } = require('playwright')
const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-display-qa-'))
const output = path.join(root, 'tmp-qa-ui', 'page-display')
const prefs = path.join(profile, 'browser-data', 'preferences.json')
const baseline = process.argv.includes('--baseline')
const results = []
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const white = 'rgb(255, 255, 255)',
  forced = 'rgb(27, 26, 25)',
  native = 'rgb(32, 19, 55)'
let server,
  app,
  shell,
  origin,
  tabId,
  sequence = 0

async function until(check, timeout = 5000) {
  const deadline = Date.now() + timeout
  do {
    const value = await check()
    if (value) return value
    await sleep(50)
  } while (Date.now() < deadline)
  throw new Error('Timed out waiting for browser state')
}

async function test(name, fn) {
  try {
    await fn()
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

async function navigate(route) {
  const url = origin + route + '?page=' + ++sequence
  await shell.evaluate(({ id, url }) => window.api.loadUrl(id, url), { id: tabId, url })
  await until(() =>
    shell.evaluate(
      async ({ id, url }) =>
        (await window.api.getBrowserState()).tabs.some(
          (t) => t.id === id && t.url === url && !t.isLoading && t.title === url
        ),
      { id: tabId, url }
    )
  )
  return until(() =>
    app
      .context()
      .pages()
      .find((page) => page.url() === url)
  )
}

async function setDark(enabled) {
  if ((await shell.evaluate(() => window.api.getDarkMode())) !== enabled) {
    await shell.evaluate(() => window.api.toggleDarkMode())
  }
}
const color = (page) => page.evaluate(() => getComputedStyle(document.body).backgroundColor)
const history = () => shell.evaluate(() => window.api.getAdBlockBlockHistory())
const count = () => shell.evaluate(async () => (await window.api.getAdBlockState()).blockedCount)
const fetchAd = (page) =>
  page.evaluate(async (n) => {
    try {
      return (await fetch('/ads.js?item=' + n)).ok
    } catch {
      return false
    }
  }, ++sequence)

async function main() {
  fs.mkdirSync(output, { recursive: true })
  server = http.createServer((req, res) => {
    const url = new URL(req.url, origin)
    if (url.pathname === '/ads.js') {
      res.writeHead(200, { 'Content-Type': 'text/plain', 'Cache-Control': 'no-store' })
      res.end('local fixture')
      return
    }
    const dark = url.pathname === '/native-dark'
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' })
    res.end(
      '<!doctype html><title>' +
        url.href +
        '</title><style>body{margin:0;padding:40px;font-family:system-ui;background:' +
        (dark ? 'rgb(32,19,55);color:#f5d5ac' : 'white;color:#112233') +
        '}article{padding:24px}</style><article><h1>网页显示测试</h1><p>本地静态页 · ' +
        (dark ? '站点自己的深色配色' : '默认浅色配色') +
        '</p></article>'
    )
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  origin = 'http://127.0.0.1:' + server.address().port
  await launch()
  tabId = await shell.evaluate(async () => (await window.api.getBrowserState()).activeTabId)
  const light = await navigate('/light')
  if (!baseline) {
    await test('display controls are reachable through More tools and remain visible when pinned', async () => {
      const dark = 'button[title*="暗色模式"][aria-pressed]'
      const shield = '.adblock-quick-button'
      if (!await shell.locator('.toolbar '+dark).count() || !await shell.locator('.toolbar '+shield).count()) {
        await shell.locator('.tools-trigger').click()
        await shell.locator(dark).first().waitFor({timeout:5000})
        await shell.locator(shield).first().waitFor({timeout:5000})
        await shell.locator('.tools-trigger').click()
      }
      await shell.evaluate(()=>window.api.updateSettings({personal:{layout:{pins:['moon','shield']}}}))
      await shell.locator('.toolbar '+dark).waitFor({timeout:5000})
      await shell.locator('.toolbar '+shield).waitFor({timeout:5000})
    })
  }
  await test('toggling an existing light page applies dark colors; disabling restores site CSS', async () => {
    await setDark(false)
    assert.equal(await color(light), white)
    await setDark(true)
    assert.equal(await color(light), forced)
    await setDark(false)
    assert.equal(await color(light), white)
  })
  await test('navigation while enabled recolors a light site, preserves a naturally dark site, and returns cleanly', async () => {
    await setDark(true)
    const bright = await navigate('/light')
    await until(async () => (await color(bright)) === forced)
    await sleep(250)
    assert.equal(await color(bright), forced)
    if (!baseline)
      await bright.screenshot({ path: path.join(output, 'light-page-in-dark-mode.png') })
    const night = await navigate('/native-dark')
    await until(async () => (await color(night)) === native)
    await sleep(250)
    assert.equal(await color(night), native)
    assert.equal(
      await night.evaluate(() => getComputedStyle(document.body).color),
      'rgb(245, 213, 172)'
    )
    if (!baseline) await night.screenshot({ path: path.join(output, 'site-native-dark.png') })
    const back = await navigate('/light')
    await until(async () => (await color(back)) === forced)
    await setDark(false)
    assert.equal(await color(back), white)
  })
  const page = await navigate('/light')
  await test('rapid toggles keep actual colors, stored state and toolbar aligned', async () => {
    await setDark(false)
    await shell.evaluate(() =>
      Promise.all(Array.from({ length: 7 }, () => window.api.toggleDarkMode()))
    )
    assert.equal(await shell.evaluate(() => window.api.getDarkMode()), true)
    assert.equal(await color(page), forced)
    await shell.evaluate(() =>
      Promise.all(Array.from({ length: 5 }, () => window.api.toggleDarkMode()))
    )
    assert.equal(await shell.evaluate(() => window.api.getDarkMode()), false)
    assert.equal(await color(page), white)
    assert.equal(
      await shell
        .locator('button[title*="暗色模式"][aria-pressed]')
        .first()
        .getAttribute('aria-pressed'),
      'false'
    )
  })
  await test('editing the dark preference also changes the open document; reset restores site style', async () => {
    await setDark(false)
    await shell.evaluate(() => window.api.updateSettings({ webDarkMode: true }))
    await until(async () => (await color(page)) === forced)
    await shell.evaluate(() => window.api.resetSettings())
    const mode = await shell.evaluate(() => window.api.getDarkMode())
    await until(async () => (await color(page)) === (mode ? forced : white))
  })
  await test('a tab can close during color detection without blocking the remaining page', async () => {
    await setDark(false)
    const temporaryUrl = origin + '/close-during-style'
    await shell.evaluate((url) => window.api.createTab(url, true), temporaryUrl)
    const temporaryId = await until(() =>
      shell.evaluate(
        async (url) =>
          (await window.api.getBrowserState()).tabs.find(
            (t) => t.url === url && t.title === url && !t.isLoading
          )?.id,
        temporaryUrl
      )
    )
    await app.evaluate(({ webContents }, url) => {
      const contents = webContents.getAllWebContents().find((wc) => wc.getURL() === url)
      const execute = contents.executeJavaScript
      contents.executeJavaScript = function (script, ...args) {
        if (!script.includes('bodyLum')) return execute.call(this, script, ...args)
        return new Promise((_resolve, reject) => {
          globalThis.releaseColorTest = () => reject(new Error('test document closed'))
        })
      }
    }, temporaryUrl)
    await shell.evaluate(() => {
      window.qaDarkDone = null
      window.api.toggleDarkMode().then((v) => {
        window.qaDarkDone = v
      })
    })
    await until(() => app.evaluate(() => !!globalThis.releaseColorTest))
    try {
      await shell.evaluate((id) => window.api.closeTab(id), temporaryId)
      await until(() =>
        shell.evaluate(
          async (id) => !(await window.api.getBrowserState()).tabs.some((t) => t.id === id),
          temporaryId
        )
      )
    } finally {
      await app.evaluate(() => globalThis.releaseColorTest())
    }
    await until(() => shell.evaluate(() => window.qaDarkDone === true))
    assert.equal(await color(page), forced)
    await setDark(false)
  })
  await test('local ad rule blocks once, respects rapid enable and site whitelist toggles', async () => {
    await shell.evaluate(async () => {
      await window.api.setAdBlockEnabled(true)
      await window.api.clearAdBlockCount()
      await window.api.clearAdBlockBlockHistory()
    })
    assert.equal(await fetchAd(page), false)
    await until(async () => (await count()) === 1)
    assert.equal((await history()).length, 1)
    await shell.evaluate(() =>
      Promise.all([false, true, false].map((v) => window.api.setAdBlockEnabled(v)))
    )
    assert.equal(await fetchAd(page), true)
    await shell.evaluate(async () => {
      await window.api.setAdBlockEnabled(true)
      await window.api.toggleCurrentSiteAdBlockWhitelist()
    })
    assert.equal(await fetchAd(page), true)
    await shell.evaluate(() => window.api.toggleCurrentSiteAdBlockWhitelist())
    assert.equal(await fetchAd(page), false)
    await until(async () => (await count()) === 2)
    assert.equal((await history()).length, 2)
  })
  await test('two immediate toolbar clicks toggle ad blocking twice', async () => {
    // A narrow window moves this control into the one-shot More menu.
    await app.evaluate(({ BaseWindow }, url) => {
      const win = BaseWindow.getAllWindows().find((w) =>
        w.contentView.children.some((view) => view.webContents?.getURL() === url)
      )
      win.unmaximize()
      win.setContentSize(1440, 780)
    }, shell.url())
    // The reset case above deliberately removed the earlier toolbar pins.
    if(!baseline)await shell.evaluate(()=>window.api.updateSettings({personal:{layout:{pins:['shield']}}}))
    await shell.waitForFunction(() => !!document.querySelector('.toolbar .adblock-quick-button'))
    await shell.evaluate(() => window.api.setAdBlockEnabled(false))
    try {
      const button = shell.locator('.toolbar .adblock-quick-button')
      await until(async () => (await button.getAttribute('title')).includes('已关闭'))
      await button.evaluate((el) => {
        el.click()
        el.click()
      })
      await sleep(250)
      assert.equal((await shell.evaluate(() => window.api.getAdBlockState())).enabled, false)
      assert.equal(await button.getAttribute('aria-pressed'), 'false')
    } finally {
      await shell.evaluate(() => window.api.setAdBlockEnabled(true))
    }
  })
  await test('a failed site whitelist write reports the error and permits a retry', async () => {
    fs.renameSync(prefs, prefs + '.fixture')
    fs.mkdirSync(prefs)
    try {
      await assert.rejects(
        shell.evaluate(() => window.api.toggleCurrentSiteAdBlockWhitelist()),
        /未保存/
      )
      assert.equal(
        (await shell.evaluate(() => window.api.getAdBlockState())).whitelist.includes('127.0.0.1'),
        false
      )
    } finally {
      fs.rmdirSync(prefs)
      fs.renameSync(prefs + '.fixture', prefs)
    }
    assert.ok(
      (
        await shell.evaluate(() => window.api.toggleCurrentSiteAdBlockWhitelist())
      ).whitelist.includes('127.0.0.1')
    )
    assert.equal(
      (
        await shell.evaluate(() => window.api.toggleCurrentSiteAdBlockWhitelist())
      ).whitelist.includes('127.0.0.1'),
      false
    )
  })
  await test('clearing a count does not lose the history entry buffered for the same request', async () => {
    await shell.evaluate(() => window.api.clearAdBlockBlockHistory())
    assert.equal(await fetchAd(page), false)
    await shell.evaluate(() => window.api.clearAdBlockCount())
    await sleep(750)
    assert.equal(await count(), 0)
    assert.equal((await history()).length, 1)
  })
  await test('failed counter reset preserves both the blocked request and its metadata for retry', async () => {
    await shell.evaluate(async () => {
      await window.api.clearAdBlockCount()
      await window.api.clearAdBlockBlockHistory()
    })
    fs.renameSync(prefs, prefs + '.fixture')
    fs.mkdirSync(prefs)
    try {
      assert.equal(await fetchAd(page), false)
      await assert.rejects(shell.evaluate(() => window.api.clearAdBlockCount()))
    } finally {
      fs.rmdirSync(prefs)
      fs.renameSync(prefs + '.fixture', prefs)
    }
    assert.equal(await fetchAd(page), false)
    await until(async () => (await count()) === 2)
    assert.equal((await history()).length, 2)
  })
  await test('exiting immediately after a block persists its count and record across restart', async () => {
    await shell.evaluate(async () => {
      await window.api.clearAdBlockCount()
      await window.api.clearAdBlockBlockHistory()
    })
    assert.equal(await fetchAd(page), false)
    await app.close()
    app = null
    await launch()
    assert.equal(await count(), 1)
    assert.equal((await history()).length, 1)
  })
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
      path.basename(profile).startsWith('zhi-display-qa-')
    ) {
      fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
    }
    if (report.failed) process.exitCode = 1
  })
