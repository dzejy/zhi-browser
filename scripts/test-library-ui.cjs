// Run after the Electron production build. All records belong to this disposable profile.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-library-'))
const data = path.join(profile, 'browser-data')
const output = path.join(
  root,
  'tmp-qa-ui',
  'library',
  process.argv.includes('--baseline') ? 'before' : 'after'
)
const historyFile = path.join(data, 'history.json')
const disk = (name) => JSON.parse(fs.readFileSync(path.join(data, name + '.json'), 'utf8'))
const now = Date.now()
const history = Array.from({ length: 243 }, (_, i) => ({
  id: 'visit-' + i,
  title: i === 242 ? 'Archive 2020' : '河流与城市 · 观察笔记 ' + i,
  url: 'https://library.test/p/' + i,
  visitedAt: now - i * 7200000
}))
history[3].id = history[2].id
history[4].id = history[5].url
const marks = ['阅读计划', '窗口设计', '日常资料'].map((title, i) => ({
  id: 'mark-' + i,
  title,
  folder: i < 2 ? '项目参考' : '个人',
  url: 'https://bookmark.test/' + i,
  createdAt: now - i * 3600000
}))
fs.mkdirSync(data)
fs.mkdirSync(output, { recursive: true })
fs.writeFileSync(historyFile, JSON.stringify(history))
fs.writeFileSync(path.join(data, 'bookmarks.json'), JSON.stringify(marks))
const button = (page, name) => page.getByRole('button', { name, exact: true })
const pass = (name) => console.log('PASS', name)

async function run() {
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  const app = await _electron.launch({ cwd: root, args: ['--user-data-dir=' + profile, '.'], env })
  try {
    const shell = await app.firstWindow()
    await shell.locator('.browser-shell').waitFor()
    const about = await shell.evaluate(() => window.api.getAboutInfo())
    assert.equal(path.dirname(about.userDataPath), profile)
    await shell.evaluate(() => window.api.showPanel('history'))
    const panel =
      app
        .context()
        .pages()
        .find((page) => page.url().includes('panel=true')) ||
      (await app
        .context()
        .waitForEvent('page', { predicate: (page) => page.url().includes('panel=true') }))
    panel.setDefaultTimeout(10000)
    const search = panel.getByPlaceholder('搜索历史记录')
    await panel.getByText(history[0].title, { exact: true }).waitFor()
    await panel.screenshot({ path: path.join(output, 'history.png') })
    if(!process.argv.includes('--baseline')) {
      assert.equal(await panel.locator('.panel-item input[type=checkbox]').count(),0)
      const row=panel.locator('.library-row').first()
      await row.locator('.library-link').focus()
      await row.locator('.library-actions').waitFor()
      await button(panel,'批量管理').click()
    }
    await panel.locator('.panel-item input[type=checkbox]').first().check()
    await search.fill('archive')
    if (process.argv.includes('--baseline')) {
      console.log(
        'old match count',
        await panel.getByText('Archive 2020').count(),
        'hidden delete enabled',
        await button(panel, '删除选中').isEnabled()
      )
      return
    }
    await panel.getByText('Archive 2020').waitFor()
    assert.equal(await panel.getByText('删除选中', { exact: false }).count(), 0)
    assert.equal(await button(panel, '清空全部').count(), 0)
    pass('search reaches older records and excludes hidden selections')
    await search.press('Escape')
    await panel.getByText(history[0].title, { exact: true }).waitFor()
    await button(panel, '下一页').click()
    await panel.getByText(history[60].title, { exact: true }).waitFor()
    await button(panel, '上一页').click()
    await panel.getByText(history[0].title, { exact: true }).waitFor()
    pass('history pages load and return in chronological order')
    const check = (entry) =>
      panel.getByRole('checkbox', { name: '选择 ' + entry.title, exact: true })
    await button(panel,'批量管理').click()
    for (const i of [2, 4]) await check(history[i]).check()
    await button(panel, '删除选中').click()
    await panel.getByRole('dialog').waitFor()
    await panel.keyboard.press('Escape')
    await panel.getByRole('dialog').waitFor({ state: 'hidden' })
    assert.equal(disk('history').length, 243)
    pass('Escape cancels batch deletion without changing disk')
    fs.renameSync(historyFile, historyFile + '.fixture')
    fs.mkdirSync(historyFile)
    try {
      await button(panel, '删除选中').click()
      await button(panel, '确认删除').click()
      await panel.getByText('删除失败，历史记录仍保留').waitFor()
      assert.equal(await check(history[2]).isChecked(), true)
    } finally {
      fs.rmdirSync(historyFile)
      fs.renameSync(historyFile + '.fixture', historyFile)
    }
    pass('disk failure retains records and selection')
    await button(panel, '删除选中').click()
    await button(panel, '确认删除').click()
    await check(history[2]).waitFor({ state: 'detached' })
    const saved = disk('history')
    assert.equal(saved.length, 241)
    for (const i of [3, 5]) assert.ok(saved.some((item) => item.url === history[i].url))
    pass('retry removes only chosen rows even with duplicate or ambiguous legacy IDs')
    await shell.evaluate(() => window.api.showPanel('bookmarks'))
    await button(panel, '新增').click()
    const dialog = panel.getByRole('dialog')
    await dialog.getByLabel('地址').fill('invalid url')
    await button(dialog, '保存').click()
    await dialog.getByText('请输入可打开的网址，例如 https://example.com').waitFor()
    assert.equal(disk('bookmarks').length, 3)
    pass('invalid addresses stay editable without creating a record')
    await dialog.getByLabel('地址').fill(marks[0].url)
    await button(dialog, '保存').click()
    await dialog.getByText('此地址已存在于书签中，请使用其他地址').waitFor()
    await dialog.getByLabel('地址').fill('https://docs.test/')
    await dialog.getByLabel('名称').fill('开发文档')
    await dialog.getByLabel('文件夹').fill('项目参考')
    await dialog.getByLabel('名称').press('Enter')
    await panel.getByText('开发文档', { exact: true }).waitFor()
    assert.equal(disk('bookmarks').length, 4)
    pass('duplicate input preserves draft and Enter saves corrected record')
    await panel.getByLabel('按文件夹筛选').selectOption({ label: '项目参考' })
    await button(panel,'批量管理').click()
    await panel.getByRole('checkbox', { name: '全选本页' }).check()
    await panel.screenshot({ path: path.join(output, 'bookmarks.png') })
    await button(panel, '删除选中').click()
    await button(panel, '确认删除').click()
    await panel.getByText('日常资料', { exact: true }).waitFor()
    assert.deepEqual(
      disk('bookmarks').map((item) => item.id),
      ['mark-2']
    )
    pass('batch deletion stays inside the active folder and resets an emptied filter')
    await shell.evaluate(() => {
      window.api.hidePanel()
      window.api.openUrl('zhi://history', true)
    })
    await shell.locator('.history-page .panel-item').first().waitFor()
    assert.ok(
      await shell
        .locator('.library-footer')
        .evaluate((footer) => footer.getBoundingClientRect().bottom <= window.innerHeight + 1)
    )
    await shell.screenshot({ path: path.join(output, 'full-history.png') })
    await button(shell, '下一页').click()
    await shell.getByText(history[62].title, { exact: true }).waitFor()
    pass('full-page pagination stays within the viewport')
    await shell.evaluate(() => window.api.openUrl('zhi://bookmarks', true))
    await shell.locator('.bookmarks-page .panel-item').first().waitFor()
    await shell.screenshot({ path: path.join(output, 'full-bookmarks.png') })
    pass('both full pages display persisted data')
    await shell.evaluate(async () => {
      const theme = await window.api.themesCreateCustom({
        name: 'Library daylight',
        colors: {
          frame: '#f2f4f7',
          toolbar: '#f5f7fa',
          tab_text: '#202631',
          tab_background_text: '#485767'
        }
      })
      await window.api.themesActivate(theme.id)
      await window.api.updateSettings({ appearance: { themeMode: 'light' } })
      window.api.showPanel('history')
    })
    await panel.locator('html[data-theme="light"] .library-row').first().waitFor()
    await panel.screenshot({ path: path.join(output, 'history-light.png') })
    assert.ok(
      await panel
        .locator('.library-scroll')
        .evaluate((list) => list.scrollWidth <= list.clientWidth + 1)
    )
    pass('light theme and narrow panel fit without horizontal scrolling')
  } finally {
    await app.close()
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 3 })
  }
}

run().catch((error) => {
  console.error(error)
  process.exitCode = 1
})
