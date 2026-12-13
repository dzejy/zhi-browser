// Run against the current build with an isolated profile, HTTP fixture and no real downloads.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const http = require('node:http')
const { once } = require('node:events')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-download-ui-'))
const profile = path.join(tmp, 'profile')
const evidence = path.join(root, 'tmp-qa-ui', 'download-ui')
fs.mkdirSync(profile)
fs.mkdirSync(evidence, { recursive: true })
const checks = []
const passed = (name) => {
  checks.push(name)
  console.log('PASS', name)
}
const wait = async (fn, message) => {
  const deadline = Date.now() + 15000
  while (Date.now() < deadline) {
    const value = await fn()
    if (value) return value
    await new Promise((resolve) => setTimeout(resolve, 80))
  }
  throw new Error('Timed out: ' + message)
}

const held = new Map()
const body = Buffer.alloc(16384, 80)
let offline = true
const server = http.createServer((req, res) => {
  const route = req.url.split('?')[0]
  res.setHeader('Cache-Control', 'no-store')
  res.setHeader('Content-Type', 'application/octet-stream')
  res.setHeader('Content-Disposition', 'attachment; filename="native.bin"')
  if (req.method !== 'HEAD' && route === '/retry' && offline) {
    res.writeHead(503)
    res.end('offline')
    return
  }
  res.setHeader('Content-Length', body.length)
  if (req.method === 'HEAD' && route === '/probe-private') {
    held.set(route, res)
    return
  }
  if (req.method === 'HEAD') return res.end()
  if (route.startsWith('/hold')) {
    res.write(body.subarray(0, 4096))
    held.set(route, res)
    return
  }
  res.end(body)
})

let app
async function main() {
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const base = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  app = await _electron.launch({
    args: ['--user-data-dir=' + profile, '.'],
    env,
    cwd: root,
    timeout: 60000
  })
  const ui = await app.firstWindow()
  ui.setDefaultTimeout(17000)
  await ui.waitForFunction(() => !!window.api?.getAboutInfo)
  const api = (method, arg) =>
    ui.evaluate(([method, arg]) => window.api[method](arg), [method, arg])
  assert.equal(path.dirname((await api('getAboutInfo')).userDataPath), profile)
  await api('updateSettings', {
    downloadPath: tmp,
    askWhereToSaveBeforeDownloading: false,
    saveDownloadsHistory: true
  })
  await api('createTab', 'zhi://downloads')
  const page = ui.locator('.downloads-page')
  const row = (name) => page.getByRole('article', { name, exact: true })
  const button = (loc, name) => loc.getByRole('button', { name, exact: true })
  const start = async (route, name) => {
    const result = await api('builtinDownloadStart', {
      url: base + route,
      savePath: path.join(tmp, name),
      threads: 1
    })
    assert.ok(result.success, result.error)
    return result.id
  }
  await page.getByText('暂无下载记录').waitFor()
  passed('empty list is real and contains no sample tasks')
  await app.evaluate(
    ({ session }, url) => session.defaultSession.downloadURL(url),
    base + '/hold-native'
  )
  const native = row('native.bin')
  await button(native, '暂停').click()
  await button(native, '继续').click()
  await button(native, '暂停').waitFor()
  held.get('/hold-native').end(body.subarray(4096))
  await button(native, '打开').waitFor()
  assert.deepEqual(fs.readFileSync(path.join(tmp, 'native.bin')), body)
  passed('native task pauses, resumes, and preserves exact bytes')
  await start('/retry', '年度计划.pdf')
  await row('年度计划.pdf')
    .getByText(/HTTP 503/)
    .waitFor()
  await ui.locator('.browser-shell > .toast').waitFor()
  assert.ok(await ui.evaluate(() => {
    const top = document.querySelector('.all-menu-page').getBoundingClientRect().top
    const bar = document.querySelector('.bookmark-bar')
    return Math.abs(top - bar.getBoundingClientRect().bottom) < 2
  }), 'failure toast shifted the download list')
  passed('failure toast keeps the download list in place')
  await start('/hold-a', '课程笔记.zip')
  await start('/hold-b', '调研资料.zip')
  await button(page, '全部暂停 (2)').click()
  await button(page, '全部继续 (2)').click()
  await button(page, '全部暂停 (2)').waitFor()
  await wait(
    () =>
      ['a', 'b'].every(
        (k) => held.get('/hold-' + k)?.writable && !held.get('/hold-' + k).destroyed
      ),
    'resumed responses'
  )
  passed('two real built-in tasks support batch pause and resume')
  await api('showPanel', 'downloads')
  const panel = await wait(
    () =>
      app
        .context()
        .pages()
        .find((p) => p.url().includes('panel=true')),
    'download panel'
  )
  await panel.locator('.downloads-page .dl-total').getByText('4').waitFor()
  const capture = async (page, name) => {
    const width = await page
      .locator('.downloads-page')
      .evaluate((el) => el.scrollWidth - el.clientWidth)
    assert.ok(width <= 1, 'page overflow: ' + width)
    const bytes = await app.evaluate(async ({ webContents }, url) => {
      const view = webContents.getAllWebContents().find((w) => w.getURL() === url)
      return (await view.capturePage()).toPNG().toString('base64')
    }, page.url())
    fs.writeFileSync(path.join(evidence, name + '.png'), Buffer.from(bytes, 'base64'))
  }
  await capture(panel, 'panel')
  const firstDetail=panel.locator('.dl-item').first()
  assert.equal(await panel.locator('.dl-details').count(),0)
  await firstDetail.getByRole('button',{name:'详情',exact:true}).click()
  await firstDetail.locator('.dl-details time').waitFor()
  await firstDetail.getByRole('button',{name:'复制链接',exact:true}).waitFor()
  await capture(panel,'details')
  await firstDetail.getByRole('button',{name:'收起',exact:true}).click()
  assert.equal(await panel.locator('.dl-details').count(),0)
  passed('path, time and link controls are available on demand')
  await api('hidePanel')
  await capture(ui, 'full')
  const checkHeader = await ui.locator('.downloads-page .panel-header').boundingBox()
  assert.ok(checkHeader.y > 0, 'download header scrolled behind the browser toolbar')
  const originalTheme = await api('themesGetActive')
  const light = await api('themesCreateCustom', {
    name: 'Download UI test',
    colors: {
      frame: '#f2f4f7',
      toolbar: '#f5f7fa',
      tab_text: '#202631',
      tab_background_text: '#485767'
    }
  })
  await api('themesActivate', light.id)
  await api('updateSettings', { appearance: { themeMode: 'light' } })
  await ui.locator('html[data-theme="light"]').waitFor()
  await ui.waitForFunction(
    (id) => document.documentElement.getAttribute('data-active-zhi-theme') === id,
    light.id
  )
  await capture(ui, 'light')
  await api('themesActivate', originalTheme.id)
  await api('updateSettings', { appearance: { themeMode: 'dark' } })
  passed('side panel and full page show the same four tasks without horizontal overflow')
  const search = page.getByRole('searchbox')
  await search.fill('native')
  assert.equal(await page.getByRole('article').count(), 1)
  await search.press('Escape')
  await button(page, '未完成').click()
  assert.equal(await page.getByRole('article').count(), 1)
  await button(page, '全部').click()
  passed('search, keyboard reset and status filter work together')
  await button(row('课程笔记.zip'), '取消').click()
  await ui.getByRole('button', { name: '取消下载', exact: true }).click()
  await row('课程笔记.zip').getByText('已取消').waitFor()
  assert.equal(fs.existsSync(path.join(tmp, '课程笔记.zip')), false)
  passed('cancel confirmation leaves no destination file')
  await search.fill('课程笔记')
  await button(page, '移除已结束记录 (1)').click()
  await ui.getByRole('button', { name: '移除记录', exact: true }).click()
  await page.getByText('没有匹配的下载记录').waitFor()
  await button(page, '清除筛选').click()
  assert.equal((await api('getDownloads')).length, 3)
  passed('filtered removal preserves unrelated jobs and completed files')
  held.get('/hold-b').end(body.subarray(4096))
  await button(row('调研资料.zip'), '打开').waitFor()
  offline = false
  await app.evaluate(
    ({ dialog }, destination) => {
      dialog.showSaveDialog = async () => ({ canceled: false, filePath: destination })
    },
    path.join(tmp, 'retry-ok.pdf')
  )
  await button(row('年度计划.pdf'), '重新下载').click()
  await button(row('retry-ok.pdf'), '打开').waitFor()
  assert.deepEqual(fs.readFileSync(path.join(tmp, 'retry-ok.pdf')), body)
  passed('retry after HTTP 503 uses a newly chosen destination and exact bytes')
  fs.unlinkSync(path.join(tmp, 'retry-ok.pdf'))
  await button(row('retry-ok.pdf'), '打开').click()
  await page.getByRole('alert').waitFor()
  passed('missing file reports an actionable error')
  await api('updateSettings', { saveDownloadsHistory: false })
  await start('/private', 'no-history.txt')
  await wait(
    () => fs.existsSync(path.join(tmp, 'no-history.txt')),
    'no history transfer completion'
  )
  assert.ok(!fs.readFileSync(path.join(profile, 'downloads.json'), 'utf8').includes('no-history'))
  assert.ok(!(await api('getDownloads')).some((d) => d.filename === 'no-history.txt'))
  passed('disabled history excludes new built-in transfers from memory and disk')
  const probing = start('/probe-private', 'probe-private.bin')
  await wait(() => held.has('/probe-private'), 'built-in metadata probe')
  await app.evaluate(
    ({ session }, url) => session.defaultSession.downloadURL(url),
    base + '/hold-private'
  )
  const hidden = await wait(
    async () =>
      (await api('getDownloads')).find(
        (item) => item.url.endsWith('/hold-private') && item.phase === 'downloading'
      ),
    'new native transfer'
  )
  await api('updateSettings', { saveDownloadsHistory: true })
  held.get('/probe-private').end()
  held.get('/hold-private').end(body.subarray(4096))
  const privateId = await probing
  const privateFile = path.join(tmp, 'probe-private.bin')
  await wait(() => fs.existsSync(privateFile), 'built-in private file')
  assert.deepEqual(fs.readFileSync(privateFile), body)
  assert.ok(!fs.readFileSync(path.join(profile, 'downloads.json'), 'utf8').includes('probe-private'))
  assert.ok(!(await api('getDownloads')).some((item) => item.id === privateId))
  passed('re-enabling history during a pending HEAD request keeps the built-in download private')
  await wait(() => fs.existsSync(hidden.savePath), 'native private file')
  await wait(
    async () => !(await api('getDownloads')).some((item) => item.id === hidden.id),
    'native private record removed'
  )
  assert.ok(
    !fs
      .readFileSync(path.join(profile, 'browser-data', 'downloads.json'), 'utf8')
      .includes('hold-private')
  )
  passed('native transfer started with history disabled stays private after the preference changes')
  await api('clearDownloads')
  await page.getByText('暂无下载记录').waitFor()
  assert.ok(fs.existsSync(path.join(tmp, 'native.bin')))
  assert.ok(fs.existsSync(path.join(tmp, '调研资料.zip')))
  passed('clear downloads removes both histories without deleting files')
}

main()
  .catch((error) => {
    console.error(error)
    process.exitCode = 1
  })
  .finally(async () => {
    server.close()
    server.closeAllConnections()
    await app?.close()
    fs.writeFileSync(
      path.join(evidence, 'checks.json'),
      JSON.stringify({ checks, ok: !process.exitCode }, null, 2)
    )
    if (
      path.dirname(tmp) === path.resolve(os.tmpdir()) &&
      path.basename(tmp).startsWith('zhi-download-ui-')
    ) {
      fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 4, retryDelay: 150 })
    }
  })
