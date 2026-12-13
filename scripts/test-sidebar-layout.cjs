const { _electron } = require('playwright')
const assert = require('node:assert/strict')
const http = require('node:http')
const path = require('node:path')
const os = require('node:os')
const fs = require('node:fs')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-sidebar-'))
const server = http.createServer((_, res) => {
  res.writeHead(200, { 'content-type': 'text/html;charset=utf-8' })
  res.end('<title>Layout check</title><input>')
})
let app

async function main() {
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const origin = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  app = await _electron.launch({ cwd: root, args: ['--user-data-dir=' + profile, '.'], env })
  const ui = await app.firstWindow()
  await ui.waitForSelector('.url-input')
  ui.setDefaultTimeout(8000)
  const api = (name, ...args) =>
    ui.evaluate(({ name, args }) => window.api[name](...args), { name, args })
  assert.equal(path.dirname((await api('getAboutInfo')).userDataPath), profile)
  await app.evaluate(({ BaseWindow }) => {
    const win = BaseWindow.getAllWindows().find((w) => w.contentView.children.length >= 2)
    win.unmaximize()
    win.setContentSize(1280, 780)
  })
  await ui.waitForFunction(() => innerWidth === 1280)
  await api('createTab', origin + '/site', true)
  await ui.waitForFunction(async () => {
    const { tabs, activeTabId } = await window.api.getBrowserState()
    return tabs.some((tab) => tab.id === activeTabId && tab.title === 'Layout check' && !tab.isLoading)
  })
  async function bounds() {
    return app.evaluate(({ BaseWindow }, origin) => {
      const views = BaseWindow.getAllWindows()
        .flatMap((w) => w.contentView.children)
        .filter((v) => v.webContents)
      const site = views.find((v) => v.webContents.getURL() === origin + '/site')
      const panel = views.find((v) => v.webContents.getURL() === origin + '/panel')
      return {
        page: site?.getBounds(),
        panel: panel?.getBounds(),
        front: views.at(-1)?.webContents.getURL()
      }
    }, origin)
  }
  const prefs = await api('workspaceGetState')
  await ui.getByTitle('切换为垂直标签栏').click()
  const sidebar = ui.locator('.vertical-sidebar')
  await sidebar.waitFor()
  async function checkSidebar(folded, rail = 0) {
    await ui.mouse.move(rail + 18, 160)
    if (folded) await ui.mouse.move(700, 29)
    await ui.waitForFunction((width) => {
      const el = document.querySelector('.vertical-sidebar')
      return el && Math.abs(el.getBoundingClientRect().width - width) < 0.1
    }, folded ? 48 : prefs.sidebarWidth)
    const box = await sidebar.boundingBox()
    const { page, panel } = await bounds()
    assert.equal(box.x, rail)
    assert.equal((panel || page).x, Math.round(box.x + box.width))
    if (panel) assert.equal(page.x, panel.x + panel.width)
    assert.equal(page.x + page.width, 1280)
    assert.equal((await api('workspaceGetState')).sidebarCollapsed, prefs.sidebarCollapsed)
  }
  await checkSidebar(false)
  await checkSidebar(true)
  await checkSidebar(false)
  console.log('PASS native page follows sidebar collapse and expansion without changing preferences')
  const saved = await api('webPanelAdd', { name: 'Local', url: origin + '/panel', icon: 'L' })
  await ui.locator('.left-icon-add').waitFor()
  await api('webPanelToggle', saved.id)
  await ui.waitForFunction(() => document.querySelector('.left-icon-btn.active'))
  await checkSidebar(true, 48)
  assert.ok((await bounds()).panel)
  await checkSidebar(false, 48)
  console.log('PASS native web panel and page stay aligned with the sidebar and icon rail')
  await api('webPanelHide')
  await ui.locator('.toolbar').getByTitle('切换为水平标签栏').click()
  await ui.locator('.browser-layout-horizontal').waitFor()
  await ui.locator('.left-icon-add').click()
  const dialog = ui.locator('.add-panel-dialog')
  await dialog.waitFor()
  assert.equal((await bounds()).front, ui.url())
  const save = dialog.locator('.dialog-btn-confirm')
  const rect = await save.boundingBox()
  assert.ok(rect.y > 0 && rect.y + rect.height < 780)
  await dialog.locator('input').first().fill('Second')
  await dialog.locator('input').last().fill(origin + '/second')
  await ui.keyboard.press('Escape')
  await dialog.waitFor({ state: 'hidden' })
  assert.equal((await api('webPanelGetAll')).length, 1)
  await ui.locator('.left-icon-add').click()
  await dialog.waitFor()
  assert.equal(await dialog.getByLabel('名称').inputValue(), 'Second')
  await ui.screenshot({
    path: path.join(root, 'tmp-qa-ui', 'chrome-upgrade', 'after', 'panel-dialog.png'),
    animations: 'disabled'
  })
  await save.click()
  await dialog.waitFor({ state: 'hidden' })
  assert.equal((await api('webPanelGetAll')).length, 2)
  assert.equal((await bounds()).front, origin + '/site')
  assert.equal((await bounds()).page.x, 48)
  console.log('PASS add-panel dialog opens over a real site and returns control after saving')
}

main()
  .catch((error) => {
    console.error(error)
    process.exitCode = 1
  })
  .finally(async () => {
    await app?.close()
    server.closeAllConnections()
    server.close()
  })
