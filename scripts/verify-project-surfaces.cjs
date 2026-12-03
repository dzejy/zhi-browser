// Isolated product flows across actual renderer controls and native WebContents.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const http = require('node:http')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-surfaces-'))
const out = path.join(
  root,
  'tmp-qa-ui',
  'audit-surfaces',
  process.argv.includes('--before')
    ? 'before'
    : process.argv.includes('--editor-before')
      ? 'editor-before'
      : process.argv.includes('--startup-before')
        ? 'startup-before'
        : 'after'
)
fs.mkdirSync(out, { recursive: true })
const log = []
const received = []
let app, ui
const server = http.createServer((req, res) => {
  received.push(req.url)
  res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
  res.end('<!doctype html><title>Local panel</title><h1>Local panel</h1>')
})
async function check(name, test) {
  try {
    await test()
    log.push({ name, ok: true })
  } catch (e) {
    log.push({ name, ok: false, error: String(e.message).slice(0, 350) })
    if (app && ui) {
      const state = await appApi('getBrowserState').catch(()=>null)
      const pages = await app.evaluate(({webContents})=>webContents.getAllWebContents().map(w=>({
        url:w.getURL().slice(0,300),loading:w.isLoadingMainFrame(),crashed:w.isCrashed()
      }))).catch(()=>[])
      fs.writeFileSync(path.join(out,'failure-'+log.length+'.json'),JSON.stringify({received,state,pages},null,2))
    }
  }
  console.log(log.at(-1).ok ? 'PASS' : 'FAIL', name, log.at(-1).error || '')
}
async function wait(test, label, timeout = 4500) {
  const end = Date.now() + timeout
  do {
    if (await test()) return
    await new Promise((resolve) => setTimeout(resolve, 80))
  } while (Date.now() < end)
  throw new Error(label)
}
async function boot(args = []) {
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  app = await _electron.launch({
    cwd: root,
    args: ['--user-data-dir=' + profile, '.', ...args],
    env,
    timeout: 25000
  })
  await app.firstWindow()
  await wait(
    async () => {
      for (const page of app.context().pages()) {
        if (!page.url().includes('/out/renderer/index.html') || page.url().includes('panel=true'))
          continue
        if (await page.evaluate(() => !!window.api?.getAboutInfo).catch(() => false)) {
          ui = page
          return true
        }
      }
      return false
    },
    'main shell not ready',
    15000
  )
  assert.equal(
    path.dirname((await ui.evaluate(() => window.api.getAboutInfo())).userDataPath),
    profile
  )
}
async function close() {
  if (app) {
    await app.close()
    app = null
  }
}
async function appApi(method, ...args) {
  return ui.evaluate(({ method, args }) => window.api[method](...args), { method, args })
}
async function panelJS(source) {
  return app.evaluate(async ({ webContents }, source) => {
    const panel = webContents.getAllWebContents().find((w) => w.getURL().includes('panel=true'))
    return panel?.executeJavaScript(source)
  }, source)
}
async function hasPage(url) {
  return app.evaluate(
    ({ webContents }, url) =>
      webContents.getAllWebContents().some((w) => w.getURL() === url && !w.isLoadingMainFrame()),
    url
  )
}
async function withWriteFailure(filename, run) {
  const file = path.join(profile, filename)
  const exists = fs.existsSync(file)
  if (exists) fs.renameSync(file, file + '.test-backup')
  fs.mkdirSync(file)
  try {
    await run()
  } finally {
    fs.rmdirSync(file)
    if (exists) fs.renameSync(file + '.test-backup', file)
  }
}
async function main() {
  await new Promise((r) => server.listen(0, '127.0.0.1', r))
  const url = 'http://127.0.0.1:' + server.address().port
  if (process.argv.includes('--startup-before')) {
    await startupChecks()
    return
  }
  await boot()
  if (process.argv.includes('--theme-images')) {
    const data = await app.evaluate(({ nativeImage }) =>
      nativeImage
        .createFromBitmap(
          Buffer.from([110, 130, 35, 255, 110, 130, 35, 255, 110, 130, 35, 255, 110, 130, 35, 255]),
          { width: 2, height: 2 }
        )
        .toDataURL()
    )
    const theme = await appApi('themesCreateCustom', {
      name: 'Field guide',
      colors: { frame: '#304a58' },
      backgroundDataUrl: data
    })
    async function verifyWallpaper() {
      const snapshot = await appApi('themesActivate', theme.id)
      const css = snapshot.tokens['--theme-ntp-background-image']
      assert.ok(css.startsWith('url("'), 'theme asset missing from the applied style: ' + css)
      const src = css.slice(5, -2)
      const result = await ui.evaluate(async (src) => {
        const image = new Image()
        image.src = src
        try {
          await image.decode()
        } catch {
          return { loaded: false, url: src }
        }
        return { loaded: image.naturalWidth === 2, url: src }
      }, src)
      assert.ok(result.loaded, 'actual app renderer could not decode ' + result.url)
      await wait(
        () =>
          ui
            .locator('.newtab-page .bg-layer')
            .evaluate((el, id) => getComputedStyle(el).backgroundImage.includes(id), theme.id),
        'new tab did not apply image'
      )
    }
    await check('The app new tab accepts and displays a normal custom theme image', verifyWallpaper)
    await check(
      'Theme images with spaces, dots and a number sign decode from their original file',
      async () => {
        const dir = path.join(profile, 'themes', '_user', theme.id)
        const manifestPath = path.join(dir, 'manifest.json')
        const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'))
        const asset = 'covers/巡河 #2..final.png'
        fs.mkdirSync(path.join(dir, 'covers'))
        fs.renameSync(
          path.join(dir, manifest.theme.images.theme_ntp_background),
          path.join(dir, asset)
        )
        manifest.theme.images.theme_ntp_background = asset
        fs.writeFileSync(manifestPath, JSON.stringify(manifest))
        await appApi('themesList')
        await verifyWallpaper()
        await ui
          .locator('.newtab-page')
          .screenshot({ path: path.join(out, 'custom-image-newtab.png') })
      }
    )
    return
  }
  if (!process.argv.includes('--before')) {
    await check('Saved slash command runs from address bar with encoded search terms', async () => {
      const state = await appApi('getBrowserState')
      await appApi('loadUrl', state.activeTabId, 'zhi://commands')
      await ui.getByRole('button', { name: '新建命令' }).click()
      const dialog = ui.locator('.commands-modal')
      await dialog.getByPlaceholder('例如 gg').fill('zzqa')
      await dialog.getByPlaceholder('这条命令会做什么').fill('Local fixture')
      await dialog.locator('select').selectOption('search')
      await dialog.getByPlaceholder('https://example.com/search?q=%s').fill(url + '/query?q=%s')
      await dialog.getByRole('button', { name: '保存' }).click()
      const address = ui.locator('.url-input')
      await address.fill('/zzqa 河流 & 空格')
      await address.press('Enter')
      await wait(
        () => hasPage(url + '/query?q=' + encodeURIComponent('河流 & 空格')),
        'configured target did not open'
      )
    })
    await check('Command editor keeps draft through storage failure and retry', async () => {
      const state = await appApi('getBrowserState')
      await appApi('loadUrl', state.activeTabId, 'zhi://commands')
      await ui.getByRole('button', { name: '新建命令' }).click()
      const dialog = ui.locator('.commands-modal')
      await dialog.getByPlaceholder('例如 gg').fill('qaretry')
      await dialog.getByPlaceholder('这条命令会做什么').fill('Saved after retry')
      await dialog.getByPlaceholder('https://example.com', { exact: true }).fill(url + '/quick')
      await ui.evaluate(() => {
        const original = Storage.prototype.setItem
        window.restoreAuditStorage = () => {
          Storage.prototype.setItem = original
        }
        Storage.prototype.setItem = function (key, value) {
          if (key === 'zhi-commands') throw new DOMException('Test failure', 'QuotaExceededError')
          return original.call(this, key, value)
        }
      })
      try {
        await dialog.getByRole('button', { name: '保存' }).click()
        await dialog.getByRole('alert').waitFor({ timeout: 3000 })
        assert.equal(await dialog.getByPlaceholder('例如 gg').inputValue(), 'qaretry')
        const contrast = await dialog.getByRole('alert').evaluate((el) => {
          const ctx = document.createElement('canvas').getContext('2d')
          const layers = []
          for (let node = el; node; node = node.parentElement)
            layers.unshift(getComputedStyle(node).backgroundColor)
          const paint = (color) => {
            ctx.fillStyle = color
            ctx.fillRect(0, 0, 1, 1)
          }
          const luminance = () =>
            Array.from(ctx.getImageData(0, 0, 1, 1).data)
              .slice(0, 3)
              .map((x) => x / 255)
              .map((x) => (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4))
              .reduce((v, x, i) => v + x * [0.2126, 0.7152, 0.0722][i], 0)
          paint('white')
          layers.forEach(paint)
          const bg = luminance()
          paint(getComputedStyle(el).color)
          const fg = luminance()
          return (Math.max(bg, fg) + 0.05) / (Math.min(bg, fg) + 0.05)
        })
        assert.ok(contrast >= 4.5, 'Actual alert contrast ' + contrast)
        await ui.screenshot({ path: path.join(out, 'command-save-error.png') })
      } finally {
        await ui.evaluate(() => window.restoreAuditStorage())
      }
      await dialog.getByRole('button', { name: '保存' }).click()
      await ui.locator('.commands-card').filter({ hasText: 'Saved after retry' }).waitFor()
    })
    if (process.argv.includes('--editor-before')) return
    const state = await appApi('getBrowserState')
    await appApi('loadUrl', state.activeTabId, 'zhi://newtab')
  }
  await check('Normal launch opens new tab and ten internal routes render', async () => {
    const state = await appApi('getBrowserState')
    assert.equal(state.tabs.find((t) => t.id === state.activeTabId).url, 'zhi://newtab')
    const routes = {
      newtab: '.newtab-page',
      all: '.all-menu-page',
      settings: '.settings-panel,.panel-only-shell',
      bookmarks: '.bookmarks-page,.bookmarks-panel,.panel-only-shell',
      history: '.history-page,.history-panel,.panel-only-shell',
      downloads: '.downloads-page,.downloads-panel,.panel-only-shell',
      shortcuts: '.shortcuts-page,.panel-only-shell',
      commands: '.commands-page',
      themes: '.themes-page',
      extensions: '.ext-page'
    }
    for (const [route, selector] of Object.entries(routes)) {
      await appApi('loadUrl', state.activeTabId, 'zhi://' + route)
      await ui.locator(selector).first().waitFor({ timeout: 4500 })
      const next = await appApi('getBrowserState')
      assert.equal(next.tabs.find((t) => t.id === next.activeTabId).url, 'zhi://' + route)
    }
  })
  await check('Web panel entry opens and persists the supplied local page', async () => {
    await appApi('showPanel', 'webpanel')
    await wait(() => panelJS('!!document.querySelector(".webpanel-input")'), 'input missing')
    await panelJS(
      '(()=>{const el=document.querySelector(".webpanel-input");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(el,' +
        JSON.stringify(url + '/from-input') +
        ');el.dispatchEvent(new Event("input",{bubbles:true}));})()'
    )
    await panelJS('document.querySelector(".webpanel-add-btn").click()')
    await wait(() => hasPage(url + '/from-input'), 'no native panel opened')
    assert.ok((await appApi('webPanelGetAll')).some((p) => p.url === url + '/from-input'))
  })
  if (!process.argv.includes('--before')) {
    await check('Saved panels that share a URL still toggle by their own IDs', async () => {
      const same = url + '/twins'
      const first = await appApi('webPanelAdd', { name: 'Twin One', url: same, icon: '1' })
      const second = await appApi('webPanelAdd', { name: 'Twin Two', url: same, icon: '2' })
      await wait(
        () =>
          panelJS(
            'Array.from(document.querySelectorAll(".webpanel-saved-open")).some(b=>b.textContent==="Twin Two")'
          ),
        'second row missing'
      )
      await panelJS(
        'Array.from(document.querySelectorAll(".webpanel-saved-open")).find(b=>b.textContent==="Twin Two").click()'
      )
      await wait(
        async () => (await appApi('webPanelGetActive')) === second.id,
        'incorrect twin active'
      )
      await appApi('webPanelRemove', first.id)
      await appApi('webPanelRemove', second.id)
    })
    await check(
      'Selecting proxy groups rapidly displays only nodes from the latest group',
      async () => {
        await app.evaluate(({ ipcMain }) => {
          for (const key of ['status', 'getGroups', 'getNodes'])
            ipcMain.removeHandler('proxy:' + key)
          ipcMain.handle('proxy:status', () => ({
            running: false,
            enabled: false,
            currentNode: '',
            platform: 'QA'
          }))
          ipcMain.handle('proxy:getGroups', () =>
            ['A', 'B', 'C'].map((name) => ({ name, type: 'Selector', now: '', all: [] }))
          )
          ipcMain.handle('proxy:getNodes', async (_e, group) => {
            if (group === 'B') await new Promise((r) => setTimeout(r, 450))
            return [{ name: 'Fixture group ' + group, type: 'direct', alive: true, delay: null }]
          })
        })
        await appApi('showPanel', 'proxy')
        await wait(
          () => panelJS('!!document.querySelector(".proxy-node-tools option[value=C]")'),
          'proxy selector missing'
        )
        for (const group of ['B', 'C']) {
          await panelJS(
            '(()=>{const select=document.querySelector(".proxy-node-tools select");select.value=' +
              JSON.stringify(group) +
              ';select.dispatchEvent(new Event("change",{bubbles:true}))})()'
          )
        }
        await new Promise((r) => setTimeout(r, 700))
        const body = await panelJS('document.querySelector(".proxy-node-list")?.innerText')
        assert.ok(
          body?.includes('Fixture group C') && !body?.includes('Fixture group B'),
          String(body)
        )
      }
    )
  }
  await appApi('webPanelHide')
  await appApi('hidePanel')
  const item = await appApi('webPanelAdd', { name: 'Fixture', url: url + '/one', icon: 'P' })
  await appApi('webPanelToggle', item.id)
  await check('Visible web panel follows an edited URL', async () => {
    await wait(() => hasPage(url + '/one'), 'initial panel did not load')
    assert.equal(await appApi('webPanelUpdate', item.id, { url: url + '/two' }), true)
    await wait(() => hasPage(url + '/two'), 'old page remained after edit')
  })
  await check('Unknown panel id preserves active panel and layout', async () => {
    const result = await appApi('webPanelToggle', 'missing-panel')
    assert.equal(result.activeId, item.id)
  })
  await check('Panel removal disk failure preserves record and allows retry', async () => {
    await withWriteFailure('web-panels.json', async () => {
      await assert.rejects(appApi('webPanelRemove', item.id))
      assert.ok((await appApi('webPanelGetAll')).some((p) => p.id === item.id))
    })
    assert.equal(await appApi('webPanelRemove', item.id), true)
  })
  const cmd = { label: 'QA local', type: 'open-url', payload: url + '/command' }
  await check('Custom command save failure keeps list unchanged and allows retry', async () => {
    const before = (await appApi('commandPaletteGetCustom')).length
    await withWriteFailure('custom-commands.json', async () => {
      await assert.rejects(appApi('commandPaletteAddCustom', cmd))
      assert.equal((await appApi('commandPaletteGetCustom')).length, before)
    })
    const saved = await appApi('commandPaletteAddCustom', cmd)
    assert.ok(saved.id)
    assert.equal((await appApi('commandPaletteExecuteCustom', saved)).success, true)
    await wait(() => hasPage(cmd.payload), 'saved URL command did not run')
    assert.equal((await appApi('commandPaletteRemoveCustom', saved.id)).success, true)
  })
  await check('Rejected theme image leaves prior theme active and no new directory', async () => {
    const base = path.join(profile, 'themes', '_user')
    const count = () => (fs.existsSync(base) ? fs.readdirSync(base).length : 0)
    const n = count(),
      before = await appApi('themesGetActive')
    await assert.rejects(
      appApi('themesCreateCustom', {
        name: 'Image',
        colors: {},
        backgroundDataUrl: 'data:image/png;base64,YWJj'
      })
    )
    assert.equal((await appApi('themesGetActive')).id, before.id)
    assert.equal(count(), n)
  })
  await check(
    'Failed theme registry write leaves no custom theme files and is retryable',
    async () => {
      const base = path.join(profile, 'themes', '_user')
      const count = () => (fs.existsSync(base) ? fs.readdirSync(base).length : 0)
      const n = count()
      await withWriteFailure(path.join('themes', '_registry.json'), async () => {
        await assert.rejects(
          appApi('themesCreateCustom', { name: 'Write failure', colors: { frame: '#334455' } })
        )
        assert.equal(count(), n)
      })
      const theme = await appApi('themesCreateCustom', {
        name: 'Retry',
        colors: { frame: '#334455' }
      })
      assert.equal((await appApi('themesGetActive')).id, theme.id)
    }
  )
  await check('Same-name theme manifest edits refresh version and colors', async () => {
    const theme = await appApi('themesCreateCustom', {
      name: 'Stable name',
      colors: { frame: '#334455' }
    })
    const file = path.join(profile, 'themes', '_user', theme.id, 'manifest.json')
    const manifest = JSON.parse(fs.readFileSync(file, 'utf8'))
    manifest.version = '1.1.0'
    manifest.theme.colors.frame = [7, 19, 31]
    fs.writeFileSync(file, JSON.stringify(manifest))
    const summary = (await appApi('themesList')).find((t) => t.id === theme.id)
    assert.equal(summary.version, '1.1.0')
    assert.equal(summary.preview.frame, 'rgb(7, 19, 31)')
  })
  await close()
  await startupChecks()
}

async function startupChecks() {
  const folder = path.join(profile, 'QA-manual', 'renderer')
  fs.mkdirSync(folder, { recursive: true })
  const local = path.join(folder, 'index.html')
  fs.writeFileSync(local, '<!doctype html><title>Local startup</title><p>Local startup fixture</p>')
  const localUrl = require('node:url').pathToFileURL(local).href
  await boot([local])
  await check(
    'Launching with a local HTML file including renderer/index.html displays that file',
    () => wait(() => hasPage(localUrl), 'startup document missing')
  )
  await check(
    'Startup diagnostics omit user filenames, profile paths and raw command lines',
    async () => {
      const log = fs.readFileSync(path.join(profile, 'startup-intent.log'), 'utf8')
      assert.ok(log.includes('[startup-intent]'))
      assert.ok(
        !log.includes('QA-manual') &&
          !log.includes(path.basename(profile)) &&
          !log.includes('--user-data-dir')
      )
    }
  )
}
main()
  .catch((e) => log.push({ name: 'runner', ok: false, error: String(e) }))
  .finally(async () => {
    try {
      await close()
    } finally {
      server.closeAllConnections()
      server.close()
      const filename = process.argv.includes('--theme-images')
        ? 'theme-images-result.json'
        : 'result.json'
      fs.writeFileSync(path.join(out, filename), JSON.stringify(log, null, 2))
      if (
        path.dirname(profile) === path.resolve(os.tmpdir()) &&
        path.basename(profile).startsWith('zhi-surfaces-')
      )
        fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 })
      console.log(JSON.stringify({ passed: log.filter((t) => t.ok).length, total: log.length }))
      if (log.some((t) => !t.ok)) process.exitCode = 1
    }
  })
