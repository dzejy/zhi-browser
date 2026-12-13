// Only captures this local page. Desktop capture, clipboard writes and the file dialog
// are replaced and checked in the disposable Electron instance before any screenshot.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const http = require('node:http')
const { _electron } = require('playwright')
const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-shot-fixture-'))
const artifacts = path.join(root, 'tmp-qa-ui', 'tab-lifecycle')
const reports = []
const delay = ms => new Promise(resolve => setTimeout(resolve, ms))
const server = http.createServer((_req, res) => {
  res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' })
  res.end('<!doctype html><title>网页截图回归测试</title><style>*{margin:0}body{background:#78bca8}section{height:100vh}</style><section style="background:#f4a550"></section><section style="background:#78bca8"></section><aside style="height:97px;background:#3e6396"></aside>')
})
let app, shell, guest, id, wcId
const call = (name, ...args) => shell.evaluate(([name, args]) => window.api[name](...args), [name, args])
async function until(read, message, timeout = 6000) {
  const end = Date.now() + timeout
  do {
    const value = await read()
    if (value) return value
    await delay(40)
  } while (Date.now() < end)
  throw new Error('Timed out: ' + message)
}
async function check(name, action) {
  try { await action(); reports.push({ name, pass: true }); console.log('PASS', name) }
  catch (error) { reports.push({ name, pass: false, error: String(error) }); console.log('FAIL', name, String(error)) }
}
async function main() {
  await new Promise(r => server.listen(0, '127.0.0.1', r))
  const url = 'http://127.0.0.1:' + server.address().port + '/fixture'
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  app = await _electron.launch({ args: ['--user-data-dir=' + profile, process.env.ZHI_TAB_QA_ENTRY || '.'], cwd: root, env })
  const isolated = await app.evaluate(({ clipboard, desktopCapturer, dialog }) => {
    globalThis.shotFixture = { writes: 0, screenCalls: 0, filename: undefined }
    const write = async items => {
      const png = await items[0].getType('image/png')
      if (!png.size || png.type !== 'image/png') throw Error('missing PNG')
      globalThis.shotFixture.writes++
    }
    const capture = async () => { globalThis.shotFixture.screenCalls++; throw new Error('fixture forbids real desktop capture') }
    const select = () => globalThis.shotFixture.filename
    clipboard.write = write
    desktopCapturer.getSources = capture
    dialog.showSaveDialogSync = select
    return clipboard.write === write && desktopCapturer.getSources === capture && dialog.showSaveDialogSync === select
  })
  assert.ok(isolated, 'fixture must intercept OS calls before tests')
  shell = await until(async () => {
    for (const page of app.context().pages()) {
      if (page.url().includes('/renderer/index.html') && await page.locator('.browser-shell').count()) return page
    }
  }, 'app shell', 15000)
  assert.equal(path.dirname((await call('getAboutInfo')).userDataPath), profile)
  await call('updateSettings', { newTabBehavior: 'newtab', webDarkMode: false })
  const state = await call('getBrowserState')
  id = state.activeTabId
  wcId = state.tabs.find(t => t.id === id).webContentsId
  await call('loadUrl', id, url)
  guest = await until(() => app.context().pages().find(p => p.url() === url), 'fixture page')
  await guest.waitForLoadState('load')
  const height = await guest.evaluate(() => innerHeight)
  const written = () => app.evaluate(() => globalThis.shotFixture.writes)
  await check('non-multiple page height and seam pixels match; initial scroll is restored', async () => {
    const initial = await guest.evaluate(() => { scrollTo(0, 71); return scrollY })
    const total = await guest.evaluate(() => document.scrollingElement.scrollHeight)
    const result = await call('screenshotLongCapture')
    assert.ok(result.success, result.error)
    assert.equal(await guest.evaluate(() => scrollY), initial)
    const image = await guest.evaluate(async ({ dataUrl, height, viewport }) => {
      const img = new Image()
      img.src = dataUrl
      await img.decode()
      const c = document.createElement('canvas')
      c.width = 2
      c.height = img.height
      const ctx = c.getContext('2d')
      ctx.drawImage(img, 0, 0)
      const scale = img.height / height
      return { height: img.height, colors: [viewport - 4, viewport + 4, 2 * viewport - 4, 2 * viewport + 4, height - 2]
        .map(y => [...ctx.getImageData(1, Math.floor(y * scale), 1, 1).data].slice(0, 3)) }
    }, { dataUrl: result.dataUrl, viewport: height, height: total })
    // Native image scale varies with the desktop. A single native slice defines its unit.
    const sliceHeight = await guest.evaluate(async (src) => { const img = new Image(); img.src=src; await img.decode(); return img.height }, result.slices[0].dataUrl)
    assert.equal(image.height, Math.round(total * sliceHeight / height))
    assert.deepEqual(image.colors, [[244,165,80],[120,188,168],[120,188,168],[62,99,150],[62,99,150]])
    assert.equal(await written(), 1)
    fs.mkdirSync(artifacts, { recursive: true })
    fs.writeFileSync(path.join(artifacts, 'screenshot-stitched-fixture.png'), Buffer.from(result.dataUrl.split(',')[1], 'base64'))
  })
  await check('a failed native capture restores the original position; a second request can succeed', async () => {
    const initial = await guest.evaluate(() => { scrollTo(0, 83); return scrollY })
    await app.evaluate(({ webContents }, id) => {
      const wc = webContents.fromId(id), capture = wc.capturePage
      wc.capturePage = async function () { wc.capturePage = capture; throw new Error('fixture capture interrupted') }
    }, wcId)
    const before = await written()
    assert.equal((await call('screenshotLongCapture')).success, false)
    assert.equal(await guest.evaluate(() => scrollY), initial)
    assert.equal(await written(), before)
    assert.equal((await call('screenshotLongCapture')).success, true)
  })
  await check('over-limit page stops before native capture and leaves scroll and clipboard alone', async () => {
    const initial = await guest.evaluate(() => { document.body.style.height = '1000000px'; scrollTo(0, 103); return scrollY })
    const before = await written()
    const result = await call('screenshotLongCapture')
    assert.equal(result.success, false)
    assert.match(result.error, /尺寸过大/)
    assert.equal(await guest.evaluate(() => scrollY), initial)
    assert.equal(await written(), before)
    await guest.evaluate(() => { document.body.style.height = '' })
  })
  await check('unresponsive native capture times out, restores the page and releases the busy flag', async () => {
    const initial = await guest.evaluate(() => { scrollTo(0, 103); return scrollY })
    await app.evaluate(({ webContents }, id) => {
      const wc = webContents.fromId(id), capture = wc.capturePage
      wc.capturePage = function () { wc.capturePage = capture; return new Promise(() => {}) }
    }, wcId)
    const before = await written()
    const result = await call('screenshotLongCapture')
    assert.equal(result.success, false)
    assert.match(result.error, /超时/)
    assert.equal(await written(), before)
    assert.equal(await guest.evaluate(() => scrollY), initial)
    assert.equal((await call('screenshotLongCapture')).success, true)
  })
  await check('a second capture is rejected and switching tabs cancels the first capture', async () => {
    const initial = await guest.evaluate(() => { document.body.style.height = ''; scrollTo(0, 91); return scrollY })
    const before = await written()
    const capture = call('screenshotLongCapture')
    await until(() => guest.evaluate(() => scrollY === 0), 'capture started')
    assert.equal((await call('screenshotLongCapture')).success, false)
    await call('createTab', url + '-other', true)
    assert.equal((await capture).success, false)
    assert.equal(await written(), before)
    await call('switchTab', id)
    await until(() => guest.evaluate(y => scrollY === y, initial), 'restored inactive tab scroll')
  })
  await check('cancel or write failure preserves editor selection; retry writes a valid PNG', async () => {
    await app.evaluate(({ BaseWindow, BrowserWindow }) => {
      const children = new Set(BrowserWindow.getAllWindows().map(w => w.id))
      BaseWindow.getAllWindows().find(w => !children.has(w.id)).setBounds({ x: 20, y: 20, width: 810, height: 610 })
    })
    await guest.evaluate(() => {
      scrollTo(0, 0)
      for (const el of document.body.children) el.style.background = 'transparent'
      document.body.style.background = 'repeating-linear-gradient(90deg, #f4a550 0 51px, #3e6396 51px 102px)'
    })
    await guest.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))))
    assert.equal((await call('screenshotOpen')).success, true)
    const editor = await until(() => app.context().pages().find(p => p.url().includes('#screenshot') || p.url().includes('#/screenshot')), 'editor')
    await editor.locator('.shot-bg').waitFor({ state: 'visible', timeout: 5000 })
    await editor.mouse.move(55, 62)
    await editor.mouse.down()
    await editor.mouse.move(355, 222, { steps: 8 })
    await editor.mouse.up()
    await check('selected pixels match the scaled screenshot shown in the editor', async () => {
      const pixels = await editor.evaluate(async () => {
        const source = new Image()
        source.src = getComputedStyle(document.querySelector('.shot-bg')).backgroundImage.slice(5, -2)
        await source.decode()
        const comparison = document.createElement('canvas')
        comparison.width = innerWidth
        comparison.height = innerHeight
        const ctx = comparison.getContext('2d')
        const scale = Math.max(innerWidth / source.naturalWidth, innerHeight / source.naturalHeight)
        const width = source.naturalWidth * scale, height = source.naturalHeight * scale
        ctx.drawImage(source, (innerWidth - width) / 2, (innerHeight - height) / 2, width, height)
        const canvas = document.querySelector('.shot-canvas'), output = canvas.getContext('2d')
        const rect = canvas.getBoundingClientRect()
        const differs = [], colors = new Set()
        for (let x = 12; x < 270; x += 11) {
          const expected = ctx.getImageData(rect.x + x, rect.y + 35, 1, 1).data
          const actual = output.getImageData(x, 35, 1, 1).data
          colors.add(expected[0])
          if (Math.abs(actual[0] - expected[0]) > 15) differs.push(x)
        }
        return { differs, count: colors.size }
      })
      assert.ok(pixels.count >= 2, 'selection includes multiple bands')
      assert.deepEqual(pixels.differs, [])
    })
    await check('mosaic samples pixels from the selected area', async () => {
      const canvas = editor.locator('.shot-canvas')
      const expected = await canvas.evaluate(c => [...c.getContext('2d').getImageData(96, 60, 1, 1).data])
      await editor.getByRole('button', { name: '▦', exact: true }).click()
      const rect = await canvas.boundingBox()
      await editor.mouse.click(rect.x + 100, rect.y + 68)
      await editor.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))))
      const actual = await canvas.evaluate(c => [...c.getContext('2d').getImageData(101, 65, 1, 1).data])
      assert.ok(actual.every((v, channel) => Math.abs(v - expected[channel]) <= 2), 'mosaic colors match the selected source')
    })
    const save = editor.getByRole('button', { name: '保存', exact: true })
    await save.click()
    assert.equal(await editor.locator('.shot-canvas').count(), 1)
    assert.equal(await editor.locator('[role=alert]').count(), 0)
    await app.evaluate((_, path) => { globalThis.shotFixture.filename = path }, profile)
    await save.click()
    await editor.locator('[role=alert]').waitFor({ state: 'visible', timeout: 4000 })
    fs.mkdirSync(artifacts, { recursive: true })
    await editor.screenshot({ path: path.join(artifacts, 'screenshot-save-retry.png') })
    const output = path.join(profile, 'fixture-result.png')
    await app.evaluate((_, path) => { globalThis.shotFixture.filename = path }, output)
    await save.click().catch(error => {
      // Electron may destroy the editor in the middle of Playwright's click acknowledgement.
      if (!fs.existsSync(output)) throw error
    })
    await until(() => editor.isClosed(), 'successful save closes editor')
    assert.equal(fs.readFileSync(output).subarray(1, 4).toString(), 'PNG')
    assert.equal(await app.evaluate(() => globalThis.shotFixture.screenCalls), 0)
  })
}
main().catch(error => reports.push({ name: 'fixture', pass: false, error: String(error) })).finally(async () => {
  if (app) await app.close().catch(() => {})
  server.closeAllConnections()
  await new Promise(resolve => server.close(resolve))
  if (path.dirname(profile) === path.resolve(os.tmpdir()) && path.basename(profile).startsWith('zhi-shot-fixture-')) {
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 6, retryDelay: 200 })
  }
  fs.mkdirSync(artifacts, { recursive: true })
  fs.writeFileSync(path.join(artifacts, 'screenshot-results.json'), JSON.stringify(reports, null, 2))
  console.log(JSON.stringify(reports, null, 2))
  if (reports.some(r => !r.pass)) process.exitCode = 1
})
