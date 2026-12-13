const { _electron } = require('playwright')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const assert = require('node:assert/strict')
const http = require('node:http')
const root = path.resolve(__dirname, '..')
const before = process.argv.includes('--before')
const dest = path.join(root, 'tmp-qa-ui', 'chrome-upgrade', before ? 'before' : 'after')
fs.mkdirSync(dest, { recursive: true })
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-chrome-'))
let pendingSplit
let firstSplitPage = true
const server = http.createServer((req, res) => {
  if (req.url === '/slow-split') {
    if (!firstSplitPage) {
      pendingSplit = res
      return
    }
    firstSplitPage = false
  }
  res.writeHead(200, { 'content-type': 'text/html;charset=utf-8' })
  res.end('<title>研究资料 ' + req.url.slice(1) + '</title><p>River river River</p><input>')
})
let app, ui
const api = (name, ...args) =>
  ui.evaluate(({ name, args }) => window.api[name](...args), { name, args })
async function resize(width) {
  await app.evaluate(({ BaseWindow }, width) => {
    const main = BaseWindow.getAllWindows().find((w) => w.contentView.children.length >= 2)
    main.unmaximize()
    main.setContentSize(width, 780)
  }, width)
  await ui.waitForFunction((w) => Math.abs(innerWidth - w) < 3, width, { timeout: 4000 })
  await ui.evaluate(() => document.fonts.ready)
  await ui.waitForTimeout(220)
}
async function snapshot(name) {
  const metrics = await ui.evaluate(() => {
    const rect = (el) => {
      const { x, y, width, height } = el.getBoundingClientRect()
      return [x, y, width, height].map(Math.round)
    }
    const tools = Array.from(document.querySelectorAll('.toolbar button')).filter(
      (b) => b.offsetWidth
    )
    const clipped = tools
      .filter((el) => {
        const box = el.getBoundingClientRect()
        const target = document.elementFromPoint(box.right - 3, box.top + box.height / 2)
        return !el.contains(target)
      })
      .map((el) => el.title)
    return {
      width: innerWidth,
      height: innerHeight,
      zoom: getComputedStyle(document.documentElement).zoom,
      clipped,
      boxes: Object.fromEntries(
        [
          '.tab-bar',
          '.toolbar',
          '.url-input',
          '.quick-search-wrapper',
          '.toolbar-ai-btn',
          '.tools-trigger',
          '[data-proxy-btn]',
          '.bookmark-bar',
          '.browser-shell',
          '.tabs-container'
        ].map((s) => [s, document.querySelector(s) ? rect(document.querySelector(s)) : null])
      )
    }
  })
  console.log(name, JSON.stringify(metrics))
  await ui.screenshot({ path: path.join(dest, name + '.png'), timeout: 9000 })
  if (!before) {
    assert.deepEqual(metrics.clipped, [])
    assert.ok(metrics.boxes['.url-input'][2] >= 120)
    if (name.startsWith('vertical')) {
      const last = metrics.boxes['.tools-trigger'] || metrics.boxes['.toolbar-ai-btn']
      assert.ok(metrics.boxes['[data-proxy-btn]'], 'first pinned action missing')
      assert.ok(last[0] + last[2] < metrics.width - 138, 'native window controls overlap toolbar')
    }
  }
}
async function main() {
  await new Promise((r) => server.listen(0, '127.0.0.1', r))
  const origin = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  app = await _electron.launch({ args: ['--user-data-dir=' + profile, '.'], cwd: root, env })
  ui = await app.firstWindow()
  await ui.waitForSelector('.url-input')
  ui.setDefaultTimeout(6500)
  assert.equal(path.dirname((await api('getAboutInfo')).userDataPath), profile)
  for (const width of [1280, 900, 600, 1440]) {
    await resize(width)
    await snapshot('window-' + width)
  }
  if (before) return
  const state = () => api('getBrowserState')
  const until = async (condition, description) => {
    const end = Date.now() + 8000
    while (Date.now() < end) {
      if (await condition()) return
      await ui.waitForTimeout(60)
    }
    const snap = await state()
    console.error(
      description,
      JSON.stringify({
        active: snap.activeTabId,
        opened: snap.tabs.map((t) => [t.id, t.url, t.isLoading]),
        closed: snap.recentlyClosed.map((t) => [t.id, t.url]),
        find: snap.findState,
        focus: await ui.evaluate(() => [
          document.hasFocus(),
          document.activeElement?.className,
          document.querySelector('.chrome-drawer')?.innerText
        ])
      })
    )
    throw new Error(description)
  }
  const goto = async (slug) => {
    const url = origin + '/' + slug
    await api('createTab', url, true)
    await until(async () => {
      const snap = await state()
      return snap.tabs.some(
        (t) => t.id === snap.activeTabId && t.url === url && t.title.includes(slug) && !t.isLoading
      )
    }, 'open ' + slug)
    return (await state()).activeTabId
  }
  await ui.getByRole('button', { name: '分屏浏览', exact: true }).click()
  const rightInput = ui.locator('.split-view-url')
  await rightInput.waitFor()
  assert.equal((await api('splitViewGetState')).rightUrl, 'about:blank')
  assert.ok((await ui.locator('.newtab-page').boundingBox()).width <= 720)
  await rightInput.fill(origin.slice('http://'.length) + '/split')
  await rightInput.press('Enter')
  await until(async () => (await api('splitViewGetState')).rightUrl === origin + '/split', 'split address')
  await ui.getByTitle('关闭分屏').click()
  await rightInput.waitFor({ state: 'hidden' })
  assert.equal((await api('splitViewGetState')).active, false)
  assert.ok((await ui.locator('.newtab-page').boundingBox()).width > 1400)
  console.log('PASS open split from new tab, navigate by host, close and restore width')
  const split = ui.getByRole('button', { name: '分屏浏览', exact: true })
  const slowTab = await goto('slow-split')
  await split.click()
  await until(() => !!pendingSplit, 'second page started')
  await ui.getByTitle('取消打开分屏').click()
  await until(() => pendingSplit.destroyed, 'cancelled split stopped the request')
  assert.equal((await api('splitViewGetState')).active, false)
  await api('closeTab', slowTab)
  await until(async () => !(await state()).tabs.some((t) => t.id === slowTab), 'close split fixture')
  console.log('PASS cancelling a pending split stops the request and keeps the original view')
  assert.equal((await api('incognitoNewTab', origin + '/private')).success, true)
  await until(async () => {
    const snap = await state()
    return snap.tabs.some((t) => t.id === snap.activeTabId && t.isIncognito && !t.isLoading)
  }, 'private tab ready')
  await ui.locator('.toolbar [aria-label="分屏浏览"]:disabled').waitFor()
  await api('closeTab', (await state()).activeTabId)
  await until(() => split.isEnabled(), 'normal split button restored')
  console.log('PASS private page cannot be copied into a regular split')
  const a = await goto('alpha')
  const b = await goto('beta')
  const c = await goto('gamma')
  const tabBox = ui.getByRole('combobox', { name: '搜索标签页' })
  await ui.locator('.tab-search-btn').click()
  await tabBox.fill('alpha')
  await ui.waitForFunction(() => document.querySelectorAll('#tab-search-list button').length === 1)
  await tabBox.press('Enter')
  await until(async () => (await state()).activeTabId === a, 'switch to searched tab')
  console.log('PASS search open tab')
  await api('closeTab', b)
  await api('closeTab', c)
  await until(async () => (await state()).recentlyClosed.length === 3, 'record recently closed')
  assert.ok(!(await state()).recentlyClosed.some((t) => t.url === origin + '/private'))
  const nativeKey = async (keyCode, modifiers = ['control']) => {
    const snap = await state()
    const id = snap.tabs.find((t) => t.id === snap.activeTabId).webContentsId
    await app.evaluate(
      ({ webContents }, { id, keyCode, modifiers }) => {
        const wc = webContents.fromId(id)
        wc.focus()
        for (const type of ['keyDown', 'keyUp']) wc.sendInputEvent({ type, keyCode, modifiers })
      },
      { id, keyCode, modifiers }
    )
  }
  await nativeKey('A', ['control', 'shift'])
  await tabBox.waitFor()
  await ui.screenshot({ path: path.join(dest, 'tabs.png') })
  await tabBox.fill('beta')
  await ui.waitForFunction(() => document.querySelectorAll('#tab-search-list button').length === 1)
  await tabBox.press('Enter')
  await until(async () => {
    const snap = await state()
    return (
      snap.tabs.some(
        (t) => t.id === snap.activeTabId && t.url === origin + '/beta' && !t.isLoading
      ) &&
      snap.recentlyClosed.length === 2 &&
      snap.recentlyClosed[0].url === origin + '/gamma'
    )
  }, 'restore a specific closed page')
  await api('restoreClosed', b)
  assert.equal((await state()).recentlyClosed.length, 2)
  console.log('PASS restore exact closed tab, ignore stale restore')
  const address = ui.locator('.url-input')
  await address.fill('alpha')
  await ui.locator('#address-option-1').waitFor()
  await address.press('ArrowDown')
  await address.fill(origin + '/delta')
  await address.press('Enter')
  await until(
    async () => (await state()).tabs.some((t) => t.url === origin + '/delta' && !t.isLoading),
    'new query must never activate stale history'
  )
  console.log('PASS address stale suggestion')
  await nativeKey('F')
  const find = ui.locator('.find-input')
  await find.fill('River')
  await until(async () => (await state()).findState?.matches === 3, 'find all variants')
  await ui.locator('.find-case').click()
  await until(async () => (await state()).findState?.matches === 2, 'case-sensitive search')
  const initialMatch = (await state()).findState.activeMatchOrdinal
  assert.ok(initialMatch === 1 || initialMatch === 2)
  await find.press('Enter')
  await until(
    async () => (await state()).findState?.activeMatchOrdinal === 3 - initialMatch,
    'next exact match'
  )
  assert.equal((await state()).findState.matches, 2)
  await find.press('Escape')
  console.log('PASS case-sensitive find and next')
  await resize(600)
  await ui.locator('.tools-trigger').click()
  await ui.locator('.tools-drawer').waitFor()
  await ui.screenshot({ path: path.join(dest, 'tools.png') })
  const originalEnabled = (await api('getAdBlockState')).enabled
  for (const enabled of [!originalEnabled, originalEnabled]) {
    await ui.getByRole('button', { name: '广告拦截', exact: true }).click()
    await until(async () => (await api('getAdBlockState')).enabled === enabled, 'toggle from overflow')
    await ui.locator('.tools-trigger').click()
  }
  console.log('PASS narrow toolbar can toggle ad blocking off and back on')
  await ui.getByTitle('历史', { exact: true }).click()
  await until(
    async () =>
      app.evaluate(({ BaseWindow }) =>
        BaseWindow.getAllWindows().some((w) =>
          w.contentView.children.some(
            (v) => v.webContents?.getURL().includes('panel=true') && v.getBounds().width > 0
          )
        )
      ),
    'history panel not opened from overflow'
  )
  await api('hidePanel')
  await ui.locator('.extensions-manage-btn').click()
  await ui.locator('.extensions-toolbar-manage').waitFor()
  await ui.keyboard.press('Escape')
  await ui.locator('.chrome-drawer').waitFor({ state: 'hidden' })
  console.log('PASS overflow controls and Escape')
  await ui.getByTitle('切换为垂直标签栏').click()
  await ui.locator('.browser-layout-vertical').waitFor()
  await ui.waitForTimeout(350)
  await snapshot('vertical-600')
  assert.equal(await ui.locator('.vsidebar-tab-icon img').evaluateAll((items) =>
    items.some((img) => img.complete && !img.naturalWidth)
  ), false, 'broken favicon in vertical sidebar')
  await ui.getByTitle('切换为水平标签栏').first().click()
  await ui.locator('.browser-layout-horizontal').waitFor()
  await resize(1280)
  await api('updateSettings', { appearance: { themeMode: 'light', density: 'compact' } })
  await ui.locator('.ui-visual-mode-btn').click()
  await ui.waitForTimeout(400)
  await snapshot('elegant-compact')
  await ui.locator('.toolbar-ai-btn').click()
  await ui.waitForTimeout(700)
  const panel = app
    .context()
    .pages()
    .find((p) => p.url().includes('panel=true'))
  await panel.waitForSelector('.ai-input')
  await panel.waitForFunction(
    () =>
      document.documentElement.dataset.uiVariant === 'elegant' &&
      document.documentElement.dataset.theme === 'light'
  )
  for (const page of [ui, panel]) {
    const colors = await page.evaluate(() => {
      const css = getComputedStyle(document.documentElement)
      return [
        css.getPropertyValue('--bg-toolbar').trim(),
        css.getPropertyValue('--text-primary').trim()
      ]
    })
    assert.deepEqual(colors.map(color=>color.toLowerCase()), ['#f9fcfe', '#1f3041'])
  }
  await panel.screenshot({ path: path.join(dest, 'ai.png') })
  console.log('PASS vertical, compact, light and AI panel')
}
main()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(async () => {
    await app?.close()
    server.closeAllConnections()
    server.close()
  })
