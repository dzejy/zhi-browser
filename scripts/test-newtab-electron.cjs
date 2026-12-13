// Run after npm run build. All navigation stays on a loopback fixture.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const http = require('node:http')
const { once } = require('node:events')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const output = path.join(root, 'tmp-qa-ui', 'newtab')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-newtab-qa-'))
const requests = []
const server = http.createServer((req, res) => {
  requests.push(req.url)
  res.end('New tab test')
})
const verified = []

async function main() {
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const base = 'http://127.0.0.1:' + server.address().port
  fs.mkdirSync(output, { recursive: true })
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1', NODE_ENV: 'production' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  const app = await _electron.launch({
    cwd: root,
    args: ['--user-data-dir=' + profile, '.'],
    env,
    timeout: 45000
  })
  try {
    const ui = await app.firstWindow()
    await ui.locator('.browser-shell').waitFor()
    ui.setDefaultTimeout(12000)
    const page = ui.locator('.newtab-page')
    const click = (selector) => page.locator(selector).first().click()
    const screenshot = async (name) => {
      await ui.evaluate(() => document.fonts.ready)
      await ui.screenshot({ path: path.join(output, name + '.png') })
    }
    const saved = () => ui.evaluate(() => JSON.parse(localStorage.getItem('zhi-nav-links')))
    await page.waitFor()
    await app.evaluate(({ BaseWindow }) => BaseWindow.getAllWindows()[0].setSize(1280, 800))
    await ui.waitForFunction(() => window.innerWidth === 1280)
    await screenshot('overview')
    assert.equal(await page.getAttribute('data-home'), 'classic')
    assert.equal(await page.locator('.nav-card').count(), 6)
    assert.equal(await page.locator('.card-link').count(), 54)
    assert.equal(await page.locator('.z-btn').innerText(), 'Z')
    assert.ok(await page.locator('.time').evaluate((el) =>
      getComputedStyle(el).fontSize === getComputedStyle(el.querySelector('span')).fontSize
    ))
    assert.ok(await page.locator('.nav-area').evaluate((grid) => {
      const cards = [...grid.children].map(card => card.getBoundingClientRect())
      return cards[0].right < cards[1].left && cards[2].bottom < cards[3].top
    }))
    assert.deepEqual(await page.locator('.nt-footer span').allTextContents(), [
      'Tips：雪太多的时候点击Z清理雪吧',
      '@Dzejy — 2026 — Zhi导航',
      '孤舟蓑笠翁，独钓寒江雪。'
    ])
    assert.ok(await page.locator('.nt-footer').evaluate((el) =>
      el.getBoundingClientRect().bottom <= innerHeight + 1
    ))
    await ui.emulateMedia({ reducedMotion: 'no-preference' })
    const motion = await page.locator('.bg-layer').evaluate((el) => {
      const animation = el.getAnimations().find((a) => a.animationName === 'bgBreath')
      return [
        animation.effect.getTiming().duration,
        animation.effect.getKeyframes().map((f) => f.transform)
      ]
    })
    assert.deepEqual(motion, [25000, ['scale(1)', 'scale(1.05)', 'scale(1)']])
    verified.push('Classic clock, Z, six cards, footer and slow wallpaper zoom')
    const scrollable = await page
      .locator('.main-container')
      .evaluate((el) => getComputedStyle(el).overflowY)
    assert.ok(['auto', 'scroll'].includes(scrollable))
    await page.locator('.card-link').last().scrollIntoViewIfNeeded()
    assert.ok(
      await page
        .locator('.card-link')
        .last()
        .evaluate((el) => el.getBoundingClientRect().bottom <= window.innerHeight)
    )
    verified.push('All categories reachable')
    await click('.settings-btn')
    await screenshot('drawer')
    for (const [name,flag] of [['时间与日期','showClock'],['搜索框','showSearch'],['快捷导航','showLinks']]) {
      const toggle = page.getByRole('switch', {name,exact:true})
      for (const value of [false,true]) {
        await toggle.setChecked(value)
        await ui.waitForFunction(async ([flag, value]) => (await window.api.getSettings()).personal.layout[flag] === value,[flag,value])
      }
    }
    verified.push('Home components persist independently')
    const pauseSnow = page.getByRole('switch', {name:'暂停雪花'})
    if (await pauseSnow.isChecked()) await pauseSnow.uncheck()
    await ui.waitForFunction(() => document.querySelector('.snow-canvas')?.width > 300)
    await pauseSnow.check()
    await page.locator('.snow-canvas').waitFor({ state: 'detached' })
    await ui.keyboard.press('Escape')
    await page.locator('.settings-drawer').waitFor({ state: 'detached' })
    assert.equal(await ui.evaluate(() => localStorage.getItem('zhi-snow-paused')), 'true')
    await click('.z-btn')
    assert.equal(await page.locator('.nav-area').count(), 0)
    await ui.keyboard.press('Escape')
    await page.locator('.nav-area').waitFor()
    verified.push('Drawer, pause setting, focus mode and Escape')
    await click('.settings-btn')
    await page.getByRole('button', { name: '整理快捷导航' }).click()
    await click('.add-category')
    await page.getByPlaceholder('输入名称').fill('本地资料')
    await page.getByLabel('排列位置').selectOption('0')
    await page.getByPlaceholder('输入名称').press('Enter')
    assert.equal((await saved())[0].name, '本地资料')
    await click('.add-link')
    await page.getByPlaceholder('输入名称').fill('资料 A')
    const url = page.getByPlaceholder('https://example.com')
    await url.fill('://bad')
    await click('.btn-save')
    await page.locator('[role="alert"]').waitFor()
    assert.equal((await saved())[0].links.length, 0)
    await url.fill(base + '/a')
    await ui.evaluate(() => {
      const save = Storage.prototype.setItem
      Storage.prototype.setItem = function (key, value) {
        if (key === 'zhi-nav-links') {
          Storage.prototype.setItem = save
          throw new DOMException('Quota exceeded', 'QuotaExceededError')
        }
        return save.call(this, key, value)
      }
    })
    await url.press('Enter')
    await page.locator('.newtab-storage-error').waitFor()
    assert.equal((await saved())[0].links.length, 0)
    assert.equal(await url.inputValue(), base + '/a')
    await click('.btn-save')
    assert.equal((await saved())[0].links[0].url, base + '/a')
    verified.push('Add category and link, invalid URL and recovery')
    verified.push('Failed write preserves shortcut draft and retries without duplication')
    await page.getByText('资料 A', { exact: true }).click()
    await page.getByLabel('所在分类').selectOption('1')
    await page.getByLabel('排列位置').selectOption('0')
    await screenshot('move')
    await click('.btn-save')
    assert.equal((await saved())[0].links.length, 0)
    assert.equal((await saved())[1].links[0].name, '资料 A')
    await page.getByText('资料 A', { exact: true }).click()
    await click('.dialog-actions .nt-danger')
    assert.ok(!(await saved())[1].links.some((item) => item.name === '资料 A'))
    await page.getByText('撤销', { exact: true }).click()
    assert.equal((await saved())[1].links[0].name, '资料 A')
    await click('.nt-edit')
    verified.push('Reorder, move between categories, remove and undo')
    await click('.engine-selector')
    await click('.engine-item.manage-btn')
    await click('.add-engine-btn')
    await page.locator('.engine-list-item .name').last().fill('本地搜索')
    await page
      .locator('.engine-list-item .url')
      .last()
      .fill(base + '/search?q=%s&fixture=1')
    await click('.btn-save')
    await page.locator('.engine-selector').press('ArrowDown')
    await page.locator('.engine-item.active').waitFor()
    await ui.keyboard.press('End')
    await ui.keyboard.press('ArrowLeft')
    await ui.keyboard.press('Enter')
    assert.equal(await page.locator('.engine-selector').innerText(), '本地搜索')
    await ui.reload({ waitUntil: 'networkidle' })
    assert.equal(await page.locator('.engine-selector').innerText(), '本地搜索')
    verified.push('Ninth engine available by keyboard and persisted after reload')
    await app.evaluate(({ BaseWindow }) => {
      const win = BaseWindow.getAllWindows()[0]
      win.setMinimumSize(420, 410)
      win.setSize(510, 580)
    })
    await ui.waitForFunction(() => window.innerWidth === 510)
    await ui.evaluate(() => {
      document.documentElement.dataset.theme = 'light'
      document.documentElement.dataset.uiVariant = 'elegant'
    })
    await click('.engine-selector')
    await screenshot('narrow-menu')
    const menu = await page.locator('.engine-dropdown').boundingBox()
    assert.ok(menu.x >= 0 && menu.x + menu.width <= 510 && menu.y + menu.height <= 580)
    await ui.keyboard.press('Escape')
    await click('.settings-btn')
    await click('.drawer-section button:nth-child(2)')
    await screenshot('narrow-editor')
    const colors = await page.locator('.engine-manage-dialog').evaluate((el) => {
      const style = getComputedStyle(el)
      return [style.color, style.backgroundColor]
    })
    const luminance = colors.map((value) => {
      const rgb = value.match(/\d+/g).map((channel) => Number(channel) / 255)
      assert.equal(rgb.length, 3)
      const [red, green, blue] = rgb.map((v) =>
        v < 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
      )
      return 0.2126 * red + 0.7152 * green + 0.0722 * blue
    })
    assert.ok((luminance[1] + 0.05) / (luminance[0] + 0.05) >= 4.5)
    assert.ok(
      await page.locator('.edit-dialog').evaluate((el) => el.scrollWidth <= el.clientWidth + 1)
    )
    await ui.keyboard.press('Escape')
    verified.push('Narrow light theme navigation and editor fit')
    await page.locator('.search-input').fill('资料 & text')
    await page.locator('.search-input').press('Enter')
    await ui.waitForFunction(
      async (expected) => {
        const state = await window.api.getBrowserState()
        return state.tabs.find((t) => t.id === state.activeTabId)?.url === expected
      },
      base + '/search?q=' + encodeURIComponent('资料 & text') + '&fixture=1'
    )
    verified.push('Custom engine template encodes keywords and retains extra query parameters')
    await ui.evaluate(() => window.api.createTab('zhi://newtab', true))
    await page.locator('.search-input').fill(base + '/direct')
    await page.locator('.search-input').press('Enter')
    await ui.waitForFunction(async (expected) => {
      const state = await window.api.getBrowserState()
      return state.tabs.some(
        (t) => t.id === state.activeTabId && t.url === expected && !t.isLoading
      )
    }, base + '/direct')
    assert.ok(requests.includes('/direct'))
    verified.push('Explicit site address opens directly instead of going to the search engine')
  } finally {
    await app.close()
  }
}
main()
  .catch((err) => {
    console.error(err)
    process.exitCode = 1
  })
  .finally(() => {
    server.close()
    fs.writeFileSync(path.join(output, 'results.json'), JSON.stringify({ verified }, null, 2))
    console.log(verified)
  })
