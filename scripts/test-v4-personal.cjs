const assert = require('node:assert/strict')
const { until, sleep } = require('./qa/harness.cjs')
const h = require('./qa/interaction.cjs')('personal')
const api = h.api
const set = (p) => api('updateSettings', { personal: p })
const configure = (layout) => set({ layout })
const current = async () => {
  const s = await h.state()
  return s.tabs.find((t) => t.id === s.activeTabId)
}
const selected = async (url) =>
  until(async () => {
    const t = await current()
    if (t.url === url && !t.isLoading && !t.error) return t
  }, 'selected ' + url)
async function address() {
  const ui = h.ui,
    url = ui.locator('.url-input')
  const fresh = await api('getSettings')
  assert.equal(fresh.personal.layouts.length, 6)
  const updated = await set({
    aliases: [
      { word: 'SN', template: h.base + '/search?q=%s' },
      { word: 'X', template: 'data:,%s' },
      { word: 'invalid', template: h.base }
    ]
  })
  assert.deepEqual(updated.personal.aliases, [{ word: 'sn', template: h.base + '/search?q=%s' }])
  const navigate = async (text, expected) => {
    await url.click()
    await url.fill(text)
    await url.press('Enter')
    await selected(expected)
  }
  await navigate('sn 山脉 & 气候', h.base + '/search?q=' + encodeURIComponent('山脉 & 气候'))
  await navigate('/hs', 'zhi://history')
  await ui.locator('.library-view').waitFor()
  const direct = h.base + '/clean?x=one%20two&utm_source=z&fbclid=foo&x=2#north'
  const signed = h.base + '/signed?sig=7&utm_source=must-keep#north'
  await navigate(direct, direct)
  const inputPageTop = () =>
    h.app.evaluate(({ BaseWindow }, url) => {
      const w = BaseWindow.getAllWindows().find((w) => w.contentView.children.length >= 2)
      return w.contentView.children.find((v) => v.webContents?.getURL() === url)?.getBounds().y
    }, direct)
  await until(async () => (await inputPageTop()) === 90, 'collapsed empty bar')
  const star = ui.locator('.address-star')
  await star.click()
  await until(
    async () =>
      (await star.getAttribute('aria-pressed')) === 'true' && (await inputPageTop()) === 120,
    'page aligned below first bookmark'
  )
  await star.click()
  await until(
    async () => (await inputPageTop()) === 90 && (await api('getBookmarks')).length === 0,
    'remove last bookmark'
  )
  await configure({
    hideEmptyBookmarks: false,
    toolLimit: 1,
    addressCopy: false,
    addressPaste: false,
    pins: ['proxy', 'downloads', 'media', 'star']
  })
  const tools = ui.locator('.toolbar .toolbar-right-actions .action-btn:not(.tools-trigger)')
  await until(
    async () => (await tools.count()) === 4 && (await inputPageTop()) === 120,
    'pinned items beat count cap'
  )
  assert.deepEqual(await tools.evaluateAll((els) => els.map((e) => e.getAttribute('aria-label'))), [
    '代理面板',
    '下载',
    '资源嗅探',
    '收藏'
  ])
  assert.equal(await ui.locator('.address-actions button').count(), 0)
  await configure({ toolLimit: 2, pins: [], addressBookmark: false, addressCopy: true })
  await until(
    async () => (await tools.count()) === 2 && (await ui.locator('.address-clean').count()) === 1,
    'copy only'
  )
  assert.equal(await ui.locator('.address-actions button').count(), 1)
  await configure(fresh.personal.layout)
  await until(
    async () => (await tools.count()) === 8 && (await inputPageTop()) === 90,
    'default toolbar restored'
  )
  h.mark(
    'Bookmark bar relayout matches native page, address controls switch independently, pinned tools beat toolbar count cap'
  )
  // A process-local clipboard double avoids reading or overwriting the host's clipboard.
  await h.app.evaluate(({ clipboard }) => {
    globalThis.__clip = ''
    clipboard.readText = async () => globalThis.__clip
    clipboard.writeText = async (value) => {
      globalThis.__clip = value
    }
  })
  const clipboard = async () => h.app.evaluate(() => globalThis.__clip)
  const put = async (text) =>
    h.app.evaluate((e, t) => {
      globalThis.__clip = t
    }, text)
  await ui.locator('.address-clean').click()
  await until(
    async () => (await clipboard()) === h.base + '/clean?x=one%20two&x=2#north',
    'copy without trackers'
  )
  await put(signed)
  await ui.locator('.address-go').click()
  await selected(signed)
  await put('')
  await ui.locator('.address-clean').click()
  await until(async () => (await clipboard()) === signed, 'preserve signature')
  await put(h.base + '/pick')
  await url.click()
  await url.press('Control+Shift+v')
  await selected(h.base + '/pick')
  const pick = await current()
  for (const text of [
    'file:///not-a-browser-url',
    '"C:\\Users\\qa\\Documents\\a test.txt"',
    '\\\\share\\secret',
    '//host/share',
    '/home/qa',
    '  "FILE:///C:/test.txt"  ',
    'data:text/plain,hi',
    'javascript:void(0)',
    'https://user:password@example.invalid',
    'a\nb',
    'x'.repeat(8193)
  ]) {
    await put(text)
    assert.equal(await api('pasteAndGo', pick.id), false)
    assert.equal((await current()).url, pick.url)
  }
  h.mark(
    'Paste shortcut rejects local paths, UNC, privileged URLs, credentials, oversized and multiline content'
  )
  await api('addBookmark', h.base + '/saved-fjord', 'Fjord bookmark', '')
  await h.open(h.base + '/old-fjord')
  await navigate(h.base + '/view', h.base + '/view')
  await h.open(h.base + '/open-fjord')
  await api('switchTab', pick.id)
  await selected(pick.url)
  const sources = () => ui.locator('.address-suggestion-source').allTextContents()
  await url.click()
  await url.fill('fjord')
  await until(async () => {
    const s = await sources()
    return ['历史', '书签', '切换标签'].every((v) => s.includes(v))
  }, 'all local suggestions')
  await ui.locator('.address-suggestion-item').filter({ hasText: '切换标签' }).click()
  await selected(h.base + '/open-fjord')
  await set({ suggestions: { history: false, tabs: false, bookmarks: false } })
  await url.click()
  await url.fill('fjord')
  await until(async () => (await sources()).length === 1, 'only entered suggestion')
  await sleep(240)
  assert.equal((await sources()).length, 1)
  await url.press('Escape')
  h.mark(
    'Alias validation, commands, clipboard shortcuts, clean and signed link preservation, suggestion switches'
  )
}
async function layouts() {
  const ui = h.ui
  await api('openUrl', 'zhi://settings', true)
  const nav = ui.locator('.sl-categories')
  await nav.getByText('布局与工具').click()
  const layoutPanel = ui.locator('.sl-settings')
  await layoutPanel.getByRole('button', { name: 'AI 研究', exact: true }).click()
  await until(async () => (await api('getSettings')).personal.layout.aiDock)
  await layoutPanel.getByRole('button', { name: '固定代理', exact: true }).click()
  await until(async () => (await api('getSettings')).personal.layout.pins.includes('proxy'))
  await layoutPanel.getByRole('button', { name: '隐藏历史', exact: true }).click()
  await until(async () => (await api('getSettings')).personal.layout.hidden.includes('history'))
  await layoutPanel.getByLabel('布局名称').fill('写作工作台')
  await layoutPanel.getByRole('button', { name: '另存为', exact: true }).click()
  await layoutPanel.getByRole('button', { name: '写作工作台', exact: true }).waitFor()
  await layoutPanel.getByRole('button', { name: '切回经典布局' }).click()
  await until(async () => (await api('getSettings')).personal.layout.home === 'classic')
  await layoutPanel.getByRole('button', { name: '写作工作台', exact: true }).click()
  await until(async () => (await api('getSettings')).personal.layout.hidden.includes('history'))
  const changed = await configure({
    pins: ['proxy', 'downloads', 'media'],
    quickSearch: false,
    order: ['proxy', 'downloads', 'media', 'ai'],
    titleOrder: ['settings', 'private', 'extensions'],
    titleHidden: ['theme', 'variant'],
    tabHeight: 50,
    bookmarkSize: 39,
    tabShape: 'square',
    bookmarkGap: 8,
    tabWidth: 172,
    aiWidth: 440,
    aiSide: 'right',
    addressWidth: 375,
    addressSide: 'right'
  })
  assert.equal(changed.personal.layout.name, '写作工作台')
  await until(
    async () => await ui.locator('.tab-bar').evaluate((b) => b.offsetHeight === 50),
    'tab height'
  )
  assert.equal(await ui.locator('.bookmark-bar').evaluate((b) => b.offsetHeight), 39)
  assert.equal(await ui.locator('.quick-search-wrapper:visible').count(), 0)
  assert.equal(await ui.locator('[data-title-item="theme"]:visible').count(), 0)
  const x = async (selector) => (await ui.locator(selector).first().boundingBox()).x
  assert.ok((await x('[data-title-item=settings]')) < (await x('[data-title-item=private]')))
  assert.ok((await x('[data-proxy-btn]')) < (await x('.url-input')))
  const input = await ui.locator('.url-input').boundingBox()
  assert.ok(input.width <= 376)
  for (const w of [600, 900, 1280]) {
    await h.size(w, 810)
    const tools = await ui
      .locator('.toolbar .action-btn')
      .evaluateAll((btns) =>
        btns.filter((b) => b.offsetWidth > 0).map((b) => b.getAttribute('aria-label'))
      )
    const pinned = tools.filter((v) => ['代理面板', '资源嗅探', '下载'].includes(v))
    assert.deepEqual(pinned, ['代理面板', '下载', '资源嗅探'], JSON.stringify(tools))
    assert.ok(!tools.includes('历史'))
    assert.ok((await ui.locator('.url-input').boundingBox()).width >= 120)
  }
  h.mark(
    'Save, reapply and customize a layout, pin and hide tools, title order and address position at 600/900/1280'
  )
}
async function nativeBounds() {
  const ui = h.ui
  const t = await h.open(h.base + '/bounds')
  const page = await h.find((p) => p.url() === t.url)
  const bounds = async () =>
    h.app.evaluate(({ BaseWindow }, id) => {
      const views = BaseWindow.getAllWindows()
        .flatMap((w) => w.contentView.children)
        .filter((v) => v.webContents)
      return {
        doc: views.find((v) => v.webContents.id === id)?.getBounds(),
        tools: views.find((v) => v.webContents.getURL().includes('panel=true'))?.getBounds(),
        web: views.find((v) => v.webContents.getURL().endsWith('/thin'))?.getBounds()
      }
    }, t.webContentsId)
  await api('workspaceSetAutoCollapse', false)
  await api('workspaceSetSidebarWidth', 176)
  await api('workspaceSetSidebarCollapsed', false)
  await configure({
    aiDock: true,
    aiSide: 'right',
    sidebarSide: 'right',
    aiWidth: 440,
    quickSearch: false,
    addressSide: 'left'
  })
  await api('workspaceSetLayout', 'vertical')
  await ui.locator('.vertical-sidebar').waitFor()
  await ui.locator('.toolbar-ai-btn').click()
  await until(async () => (await bounds()).tools?.width === 440, 'docked')
  await sleep(250)
  const sidebar = await ui.locator('.vertical-sidebar').boundingBox()
  const right = await bounds()
  assert.equal(right.doc.x, 0)
  assert.equal(right.doc.x + right.doc.width, right.tools.x)
  assert.ok(
    Math.abs(right.tools.x + right.tools.width + 8 - sidebar.x) <= 1,
    JSON.stringify({ right, sidebar })
  )
  await page.locator('input').click()
  await sleep(180)
  assert.equal((await bounds()).tools?.width, 440, 'assistant lost dock on document click')
  await configure({ sidebarSide: 'left', aiSide: 'left' })
  await sleep(250)
  const left = await bounds()
  const side = await ui.locator('.vertical-sidebar').boundingBox()
  assert.equal(left.tools.x, Math.round(side.width) + 8)
  assert.equal(left.doc.x, left.tools.x + left.tools.width)
  const saved = await api('webPanelAdd', { name: 'web', url: h.base + '/thin', icon: 'W' })
  await api('webPanelSetWidth', 230)
  await api('webPanelToggle', saved.id)
  await until(async () => !!(await bounds()).web, 'web panel alongside assistant')
  const three = await bounds()
  assert.equal(three.web.width, 230)
  assert.equal(three.web.x, 48 + Math.round(side.width))
  assert.equal(three.tools.x, three.web.x + three.web.width + 8)
  assert.equal(three.doc.x, three.tools.x + three.tools.width)
  assert.ok(three.doc.width >= 320)
  await api('webPanelSetWidth', 600)
  await h.size(600, 720)
  const small = await bounds()
  assert.ok(small.doc.width >= 300, JSON.stringify(small))
  assert.ok(small.tools.width >= 340 && small.tools.x + small.tools.width <= 600)
  await api('webPanelRemove', saved.id)
  await h.size(1280, 810)
  await ui.locator('.toolbar-ai-btn').click()
  await until(async () => !(await bounds()).tools)
  await api('workspaceSetLayout', 'horizontal')
  await ui.locator('.tabs-container').waitFor()
  h.mark(
    'Docked AI stays on page focus, opposite tab sides and web panels use non-overlapping native rectangles'
  )
}
async function main() {
  await h.start()
  await h.launch()
  await h.size(1280, 810)
  await address()
  await layouts()
  await nativeBounds()
  await h.stop()
  await h.launch()
  const p = (await api('getSettings')).personal
  assert.ok(p.layouts.find((x) => x.name === '写作工作台')?.pins.includes('proxy'))
  assert.equal(p.aliases[0].word, 'sn')
  h.mark('Named layouts and custom aliases survive restart')
}
main()
  .catch((err) => {
    console.error(err)
    process.exitCode = 1
  })
  .finally(() => h.finish())
