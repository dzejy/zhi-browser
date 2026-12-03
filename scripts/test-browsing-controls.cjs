// Exercise only app-local controls, a disposable profile and a loopback test server.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-controls-qa-'))
const output = path.join(root, 'tmp-qa-ui', 'browsing-controls')
const keysFile = path.join(profile, 'shortcuts.json')
const results = []
let hotkeyObservation
const baseline = process.argv.includes('--baseline')
const globalOnly = process.argv.includes('--global-hotkey')
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
let app, shell, server, origin, tab

async function until(check, label, timeout = 4500) {
  const deadline = Date.now() + timeout
  do {
    const value = await check()
    if (value) return value
    await sleep(45)
  } while (Date.now() < deadline)
  throw new Error('Timed out: ' + label)
}
async function test(name, action) {
  try {
    await action()
    results.push({ name, ok: true })
  } catch (error) {
    results.push({ name, ok: false, error: String(error) })
  }
}
async function launch() {
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  let entry = process.env.ZHI_CONTROLS_QA_ENTRY || '.'
  if (globalOnly) {
    const mainFile = path.resolve(root, entry === '.' ? require('../package.json').main : entry)
    entry = path.join(profile, 'start-with-mock-hotkeys.cjs')
    fs.writeFileSync(
      entry,
      [
        "const { globalShortcut } = require('electron')",
        "const held = new Set(), denied = new Set(['Alt+A', 'Alt+N'])",
        'globalThis.qaHotkeys = { held, denied }',
        'globalShortcut.register = key => { if (denied.has(key) || held.has(key)) return false; held.add(key); return true }',
        'globalShortcut.unregister = key => held.delete(key)',
        'globalShortcut.unregisterAll = () => held.clear()',
        'globalShortcut.isRegistered = key => held.has(key)',
        'require(' + JSON.stringify(mainFile) + ')'
      ].join('\n')
    )
  }
  app = await _electron.launch({
    args: ['--user-data-dir=' + profile, entry],
    cwd: root,
    env
  })
  shell = await until(
    async () => {
      for (const p of app.context().pages())
        if (
          !p.isClosed() &&
          p.url().includes('index.html') &&
          (await p.locator('.browser-shell').count())
        )
          return p
    },
    'shell',
    15000
  )
  shell.setDefaultTimeout(4500)
  assert.equal(
    path.dirname((await shell.evaluate(() => window.api.getAboutInfo())).userDataPath),
    profile
  )
}
const api = (name, ...args) =>
  shell.evaluate(({ name, args }) => window.api[name](...args), { name, args })
const keyOf = async (id) => (await api('shortcutsGetAll')).find((item) => item.id === id)
const find = () => shell.locator('.find-input')
async function nativeKey(url, keyCode, modifiers = []) {
  await app.evaluate(
    ({ webContents }, { url, keyCode, modifiers }) => {
      const wc = webContents.getAllWebContents().find((w) => w.getURL() === url)
      wc.focus()
      wc.sendInputEvent({ type: 'keyDown', keyCode, modifiers })
      wc.sendInputEvent({ type: 'keyUp', keyCode, modifiers })
    },
    { url, keyCode, modifiers }
  )
}
async function popup() {
  await shell.locator('.search-engine-trigger').click()
  return until(async () => {
    for (const p of app.context().pages())
      if (!p.isClosed() && p.url().startsWith('data:') && (await p.title()) === 'QuickSearch')
        return p
  }, 'native quick-search menu')
}

async function globalHotkeyChecks() {
  const tabId = (await api('getBrowserState')).activeTabId
  await api('loadUrl', tabId, 'zhi://shortcuts')
  const editor = await until(async () => {
    for (const page of app.context().pages()) {
      if (!page.isClosed() && (await page.locator('.shortcuts-page').count())) return page
    }
  }, 'shortcut editor')
  editor.setDefaultTimeout(4000)
  await test('startup registration rejection is shown and can be retried without changing the saved binding', async () => {
    const noteRow = editor
      .locator('.shortcuts-row')
      .filter({ has: editor.getByText('快捷笔记', { exact: true }) })
    await noteRow.getByText(/系统未能注册/).waitFor()
    if (!baseline)
      await noteRow.screenshot({
        animations: 'disabled',
        path: path.join(output, 'global-shortcut-startup-retry.png')
      })
    assert.equal((await keyOf('quick-note:toggle')).enabled, true)
    await app.evaluate(() => globalThis.qaHotkeys.denied.delete('Alt+N'))
    await noteRow.getByRole('button', { name: '重试' }).click()
    await until(async () => !(await keyOf('quick-note:toggle')).registrationError, 'startup retry')
    assert.equal(await app.evaluate(() => globalThis.qaHotkeys.held.has('Alt+N')), true)
    assert.equal((await keyOf('quick-note:toggle')).currentKey, 'Alt+N')
  })
  await api('shortcutsToggle', 'quick-note:toggle', false)
  const item = 'screenshot:capture'
  const row = editor
    .locator('.shortcuts-row')
    .filter({ has: editor.getByText('截图', { exact: true }) })
  await test('OS registration refusal is visible, preserves the disabled preference and can be retried', async () => {
    const original = fs.readFileSync(keysFile, 'utf8')
    await row.getByTitle('已禁用，点击启用').click()
    await until(
      async () => (await row.getByText(/系统未能注册/).count()) || (await keyOf(item)).enabled,
      'registration result'
    )
    hotkeyObservation = {
      enabledOnDisk: JSON.parse(fs.readFileSync(keysFile, 'utf8')).shortcuts.find(
        (s) => s.id === item
      )?.enabled,
      enabledInRegistry: (await keyOf(item)).enabled,
      registeredWithOSAdapter: await app.evaluate(() => globalThis.qaHotkeys.held.has('Alt+A')),
      visibleButton: await row.locator('.is-toggle').getAttribute('title'),
      visibleDetail: await row.locator('.shortcuts-label-meta').innerText(),
      feedback: await editor.locator('.shortcuts-banner').allTextContents()
    }
    if (baseline)
      await row.screenshot({ path: path.join(output, 'global-shortcut-refused-before.png') })
    await row.getByText(/系统未能注册/).waitFor()
    assert.equal((await keyOf(item)).enabled, false)
    assert.equal(hotkeyObservation.feedback.includes('已启用'), false)
    assert.equal(
      await row
        .locator('.shortcuts-row-label')
        .evaluate((el) => getComputedStyle(el).textDecorationLine),
      'none'
    )
    assert.equal(fs.readFileSync(keysFile, 'utf8'), original)
    if (!baseline) await row.screenshot({ path: path.join(output, 'global-shortcut-refused.png') })
    await app.evaluate(() => globalThis.qaHotkeys.denied.clear())
    await row.getByTitle('已禁用，点击启用').click()
    await until(async () => (await keyOf(item)).enabled, 'successful retry')
    assert.equal(await app.evaluate(() => globalThis.qaHotkeys.held.has('Alt+A')), true)
  })
  await test('OS or disk rejection of a new global key keeps the old registration until a successful retry', async () => {
    await app.evaluate(() => globalThis.qaHotkeys.denied.clear())
    assert.equal((await api('shortcutsToggle', item, true)).success, true)
    await app.evaluate(() => globalThis.qaHotkeys.denied.add('Ctrl+Alt+F8'))
    const refused = await api('shortcutsUpdate', item, 'Ctrl+Alt+F8')
    assert.equal(refused.success, false)
    assert.match(refused.error, /系统未能注册/)
    assert.equal((await keyOf(item)).currentKey, 'Alt+A')
    assert.deepEqual(await app.evaluate(() => [...globalThis.qaHotkeys.held]), ['Alt+A'])
    await app.evaluate(() => globalThis.qaHotkeys.denied.clear())
    fs.renameSync(keysFile, keysFile + '.fixture')
    fs.mkdirSync(keysFile)
    try {
      assert.equal((await api('shortcutsUpdate', item, 'Ctrl+Alt+F8')).success, false)
      assert.deepEqual(await app.evaluate(() => [...globalThis.qaHotkeys.held]), ['Alt+A'])
    } finally {
      fs.rmdirSync(keysFile)
      fs.renameSync(keysFile + '.fixture', keysFile)
    }
    assert.equal((await api('shortcutsUpdate', item, 'Ctrl+Alt+F8')).success, true)
    assert.deepEqual(await app.evaluate(() => [...globalThis.qaHotkeys.held]), ['Ctrl+Alt+F8'])
    assert.equal((await keyOf(item)).currentKey, 'Ctrl+Alt+F8')
  })
  await api('shortcutsToggle', item, false)
}
async function main() {
  fs.mkdirSync(output, { recursive: true })
  const builtins = fs.readFileSync(path.join(root, 'src/main/shortcuts/defaults.ts'), 'utf8')
  const disabledGlobals = [...builtins.matchAll(/entry\('([^']+)',[^\n]+, 'global'\)/g)].map(
    (m) => ({ id: m[1], enabled: false })
  )
  assert.ok(disabledGlobals.length >= 10)
  if (globalOnly) disabledGlobals.find((item) => item.id === 'quick-note:toggle').enabled = true
  fs.writeFileSync(keysFile, JSON.stringify({ shortcuts: disabledGlobals }))
  server = http.createServer((req, res) => {
    const url = new URL(req.url, origin)
    res.writeHead(200, { 'Content-Type': 'text/html;charset=utf-8', 'Cache-Control': 'no-store' })
    res.end(
      '<!doctype html><title>Controls ' +
        url.pathname +
        '</title><body style="min-height:350vh"><p>violet violet violet</p><p>indigo</p></body>'
    )
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  origin = 'http://127.0.0.1:' + server.address().port
  await launch()
  if (globalOnly) return globalHotkeyChecks()
  tab = (await api('getBrowserState')).activeTabId
  const url = origin + '/controls'
  const address = shell.locator('input.url-input')
  await test('address bar opens the exact loopback URL', async () => {
    await address.fill(url)
    await address.press('Enter')
    await until(
      async () =>
        (await api('getBrowserState')).tabs.some(
          (t) => t.url === url && t.title === 'Controls /controls'
        ),
      'address navigation'
    )
  })
  if (!(await api('getBrowserState')).tabs.some((t) => t.id === tab && t.url === url))
    await api('loadUrl', tab, url)
  await until(
    async () =>
      (await api('getBrowserState')).tabs.some(
        (t) => t.id === tab && t.url === url && !t.isLoading
      ),
    'finished page'
  )
  const page = await until(
    () =>
      app
        .context()
        .pages()
        .find((p) => p.url() === url),
    'local page'
  )
  await test('real right-button drag creates the trail, scrolls to top and removes the trail', async () => {
    await app.evaluate(({ BrowserWindow, webContents }, url) => {
      const view = webContents.getAllWebContents().find(item => item.getURL() === url)
      BrowserWindow.getAllWindows().find(win => win.contentView.children.some(child => child.webContents === view))?.focus()
      view.focus()
    }, url)
    await page.evaluate(() => scrollTo(0, 1700))
    await until(() => page.evaluate(() => scrollY > 500), 'scrolled document')
    await page.mouse.move(280, 280)
    await page.mouse.down({ button: 'right' })
    try {
      await page.mouse.move(280, 160, { steps: 8 })
      assert.equal(await page.locator('#zhi-gesture-trail').count(), 1)
    } finally {
      await page.mouse.up({ button: 'right' })
    }
    try {
      await until(() => page.evaluate(() => scrollY < 2), 'gesture to top')
    } catch (error) {
      const state = await page.evaluate(() => ({
        scrollY, visibility: document.visibilityState, focused: document.hasFocus(),
        trail: Boolean(document.querySelector('#zhi-gesture-trail'))
      }))
      throw new Error(String(error) + ' ' + JSON.stringify(state))
    }
    assert.equal(await page.locator('#zhi-gesture-trail').count(), 0)
  })
  await test('fullscreen enters and leaves with original page and address bar available', async () => {
    assert.equal(await api('toggleFullscreen'), true)
    try {
      await until(() => api('isFullscreen'), 'full screen')
      assert.equal(await address.isVisible(), false)
    } finally {
      if (await api('isFullscreen')) await api('toggleFullscreen')
    }
    await until(
      async () => !(await api('isFullscreen')) && (await address.isVisible()),
      'restored chrome'
    )
    assert.equal((await api('getBrowserState')).activeTabId, tab)
  })
  await test('find counts matches, Enter/Shift+Enter move, and clearing text clears the selection', async () => {
    await nativeKey(url, 'F', ['control'])
    await find().waitFor()
    await find().fill('violet')
    const count = shell.locator('.find-count')
    await until(async () => (await count.textContent()) === '1/3', 'first match')
    await find().press('Enter')
    await until(async () => (await count.textContent()) === '2/3', 'next match')
    await find().press('Shift+Enter')
    await until(async () => (await count.textContent()) === '1/3', 'previous match')
    await find().fill('')
    await until(
      async () => !(await count.count()) && !(await api('getBrowserState')).findState,
      'cleared find state'
    )
  })
  await test('late find results never replace a new query or appear on a different tab', async () => {
    if (!(await find().count())) await nativeKey(url, 'F', ['control'])
    await find().fill('indigo')
    const count = shell.locator('.find-count')
    await until(async () => (await count.textContent()) === '1/1', 'unique match')
    await app.evaluate(({ webContents }, url) => {
      const wc = webContents.getAllWebContents().find((w) => w.getURL() === url)
      wc.emit(
        'found-in-page',
        {},
        { requestId: -1, activeMatchOrdinal: 9, matches: 99, finalUpdate: true }
      )
    }, url)
    await sleep(100)
    assert.equal(await count.textContent(), '1/1')
    await api('createTab', undefined, true)
    const fresh = await until(async () => {
      const next = (await api('getBrowserState')).activeTabId
      return next !== tab && next
    }, 'new tab')
    try {
      await until(async () => !(await find().count()), 'find bar hidden on the new tab')
      assert.equal((await api('getBrowserState')).findState, null)
    } finally {
      await api('switchTab', tab)
      await api('closeTab', fresh)
    }
  })
  if (await find().count()) await shell.locator('.find-bar button').last().click()
  await test('Escape closes the focused find bar and clears the page selection', async () => {
    await nativeKey(url, 'F', ['control'])
    await find().fill('indigo')
    await until(async () => (await api('getBrowserState')).findState?.matches === 1, 'active match')
    await find().focus()
    await nativeKey(shell.url(), 'Escape')
    await until(
      async () => !(await find().count()) && !(await api('getBrowserState')).findState,
      'find dismissed with Escape'
    )
  })
  if (await find().count()) await shell.locator('.find-bar button').last().click()
  await test('native search menu supports cancel and a custom search reaches only the loopback server', async () => {
    const original = await api('quickSearchGetEngine')
    const cancel = await popup()
    await cancel.keyboard.press('Escape').catch((error) => {
      if (!cancel.isClosed()) throw error
    })
    await until(() => cancel.isClosed(), 'cancelled menu')
    assert.equal(await api('quickSearchGetEngine'), original)
    await api('updateSettings', {
      search: { customEngine: { name: '本地测试', urlTemplate: origin + '/search?q={query}' } }
    })
    const menu = await popup()
    menu.setDefaultTimeout(3500)
    if (!baseline) await menu.screenshot({ path: path.join(output, 'quick-search-menu.png') })
    await menu
      .getByRole('button', { name: '自定义搜索引擎' })
      .click()
      .catch((error) => {
        if (!menu.isClosed()) throw error
      })
    await until(async () => (await api('quickSearchGetEngine')) === 'custom', 'custom engine')
    const input = shell.locator('.quick-search-input')
    await input.fill('字 与 & +')
    await input.press('Enter')
    await until(
      async () =>
        (await api('getBrowserState')).tabs.some((t) => {
          if (!t.url.startsWith(origin + '/search?')) return false
          return new URL(t.url).searchParams.get('q') === '字 与 & +'
        }),
      'correctly encoded local search'
    )
  })
  await test('quick-search selector opens with a keyboard and a failed selection preserves the previous engine', async () => {
    const trigger = shell.locator('.search-engine-trigger')
    const original = await api('quickSearchGetEngine')
    await trigger.focus()
    await trigger.press('Enter')
    const menu = await until(async () => {
      for (const p of app.context().pages())
        if (!p.isClosed() && p.url().startsWith('data:') && (await p.title()) === 'QuickSearch')
          return p
    }, 'keyboard-opened engine menu')
    const file = path.join(profile, 'browser-data', 'preferences.json')
    fs.renameSync(file, file + '.fixture')
    fs.mkdirSync(file)
    try {
      await menu
        .getByRole('button', { name: 'Bing' })
        .press('Enter')
        .catch((error) => {
          if (!menu.isClosed()) throw error
        })
      await shell.getByText('搜索引擎未保存，请检查本地存储后重试', { exact: true }).waitFor()
      assert.equal(await api('quickSearchGetEngine'), original)
      assert.equal((await trigger.getAttribute('title')).includes('Bing'), false)
    } finally {
      fs.rmdirSync(file)
      fs.renameSync(file + '.fixture', file)
    }
  })
  await api('loadUrl', tab, 'zhi://shortcuts')
  const editor = await until(async () => {
    for (const p of app.context().pages())
      if (!p.isClosed() && (await p.locator('.shortcuts-page').count())) return p
  }, 'keyboard editor')
  editor.setDefaultTimeout(4500)
  const findRow = editor
    .locator('.shortcuts-row')
    .filter({ has: editor.getByText('查找', { exact: true }) })
  const record = findRow.locator('.shortcuts-key-display')
  await test('shortcut editor saves a new key and single-item reset immediately updates the UI', async () => {
    await record.click()
    await record.press('Control+Alt+F8')
    await until(async () => (await keyOf('page:find')).currentKey === 'Ctrl+Alt+F8', 'recorded key')
    await until(
      async () => (await record.textContent()) === 'Ctrl+Alt+F8',
      'editor and registry agree'
    )
    await findRow.getByTitle('恢复默认').click()
    await until(async () => (await record.textContent()) === 'Ctrl+F', 'reset editor')
    assert.equal((await keyOf('page:find')).currentKey, 'Ctrl+F')
  })
  await test('recording an already bound key on the editor shows the conflicting command', async () => {
    const a = 'page:find',
      b = 'nav:home'
    assert.equal((await api('shortcutsUpdate', a, 'Ctrl+Alt+F8')).success, true)
    try {
      const homeRow = editor
        .locator('.shortcuts-row')
        .filter({ has: editor.getByText('回到主页', { exact: true }) })
      await homeRow.locator('.shortcuts-key-display').click()
      await nativeKey(editor.url(), 'F8', ['control', 'alt'])
      await homeRow.getByText(/与「查找」冲突/).waitFor()
      assert.equal((await keyOf(b)).currentKey, 'Alt+Home')
      if (!baseline) await homeRow.screenshot({ path: path.join(output, 'shortcut-conflict.png') })
    } finally {
      await api('shortcutsReset', a)
    }
  })
  await test('conflict detection covers equivalent modifiers, enabling a disabled key and resetting one key', async () => {
    const a = 'page:find',
      b = 'nav:home'
    assert.equal((await api('shortcutsUpdate', a, 'Ctrl+Alt+F8')).success, true)
    try {
      for (const key of ['Ctrl+Alt+F8', 'Alt+Control+F8']) {
        const conflict = await api('shortcutsUpdate', b, key)
        assert.equal(conflict.success, false)
        assert.equal(conflict.conflict.id, a)
      }
      assert.equal((await api('shortcutsUpdate', b, 'Ctrl+Plus')).conflict.id, 'page:zoom-in')
      assert.equal((await api('shortcutsToggle', a, false)).success, true)
      assert.equal((await api('shortcutsUpdate', b, 'Ctrl+Alt+F8')).success, true)
      assert.equal((await api('shortcutsToggle', a, true)).success, false)
      assert.equal((await keyOf(a)).enabled, false)
      assert.equal((await api('shortcutsUpdate', b, 'Ctrl+F')).success, true)
      assert.equal((await api('shortcutsReset', a)).success, false)
      assert.equal((await keyOf(a)).currentKey, 'Ctrl+Alt+F8')
    } finally {
      await api('shortcutsReset', b)
      await api('shortcutsReset', a)
    }
  })
  await test('failed shortcut saves preserve displayed and stored binding; retry survives restart', async () => {
    const previous = await keyOf('page:find')
    const original = fs.readFileSync(keysFile, 'utf8')
    fs.renameSync(keysFile, keysFile + '.fixture')
    fs.mkdirSync(keysFile)
    try {
      const result = await api('shortcutsUpdate', 'page:find', 'Ctrl+Alt+F8')
      assert.equal(result.success, false)
      assert.equal((await keyOf('page:find')).currentKey, previous.currentKey)
      assert.equal(fs.readFileSync(keysFile + '.fixture', 'utf8'), original)
    } finally {
      fs.rmdirSync(keysFile)
      fs.renameSync(keysFile + '.fixture', keysFile)
    }
    assert.equal((await api('shortcutsUpdate', 'page:find', 'Ctrl+Alt+F8')).success, true)
    await app.close()
    app = null
    await launch()
    assert.equal((await keyOf('page:find')).currentKey, 'Ctrl+Alt+F8')
    assert.equal((await api('shortcutsReset', 'page:find')).success, true)
    assert.equal((await keyOf('page:find')).currentKey, 'Ctrl+F')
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
      results,
      ...(hotkeyObservation ? { firstRejectedEnable: hotkeyObservation } : {})
    }
    fs.writeFileSync(
      path.join(
        output,
        (globalOnly ? 'global-hotkey-' : '') + (baseline ? 'before.json' : 'after.json')
      ),
      JSON.stringify(report, null, 2)
    )
    console.log(JSON.stringify(report, null, 2))
    if (
      path.dirname(profile) === path.resolve(os.tmpdir()) &&
      path.basename(profile).startsWith('zhi-controls-qa-')
    )
      fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
    if (report.failed) process.exitCode = 1
  })
