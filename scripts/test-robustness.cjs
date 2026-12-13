// Isolated regression tests for main-process failures and persisted data.
// Run: node scripts/test-robustness.cjs [--baseline]
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const vm = require('node:vm')
const Module = require('node:module')
const { execFileSync } = require('node:child_process')
const { EventEmitter } = require('node:events')
const ts = require('typescript')
const AdmZip = require('adm-zip')

const root = path.resolve(__dirname, '..')
const baseline = process.argv.includes('--baseline')
const updatesOnly = process.argv.includes('--extension-updates')
const accessOnly = process.argv.includes('--access-boundaries')
const sandbox = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-robustness-'))
const results = []

function loader(mocks = {}) {
  const cache = new Map()
  function load(relative) {
    const filename = path.isAbsolute(relative) ? relative : path.join(root, relative)
    if (cache.has(filename)) return cache.get(filename).exports
    const source = baseline
      ? execFileSync('git', ['show', `HEAD:${path.relative(root, filename).replaceAll('\\', '/')}`], { cwd: root, encoding: 'utf8' })
      : fs.readFileSync(filename, 'utf8')
    const code = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true } }).outputText
    const mod = { exports: {} }
    cache.set(filename, mod)
    const nativeRequire = Module.createRequire(filename)
    const localRequire = (id) => {
      if (Object.hasOwn(mocks, id)) return mocks[id]
      if (id === '@electron-toolkit/utils') return { is: { dev: false } }
      if (id.startsWith('.')) {
        const candidate = path.resolve(path.dirname(filename), id)
        if (fs.existsSync(`${candidate}.ts`)) return load(`${candidate}.ts`)
        if (fs.existsSync(path.join(candidate, 'index.ts'))) return load(path.join(candidate, 'index.ts'))
      }
      return nativeRequire(id)
    }
    vm.runInThisContext(Module.wrap(code), { filename })(mod.exports, localRequire, mod, filename, path.dirname(filename))
    return mod.exports
  }
  return load
}

async function test(name, action) {
  try {
    await action()
    results.push({ name, ok: true })
  } catch (error) {
    results.push({ name, ok: false, error: String(error) })
  }
}

function fixture(name) {
  const dir = path.join(sandbox, name)
  fs.mkdirSync(dir, { recursive: true })
  return dir
}

function deferred() {
  let resolve, reject
  const promise = new Promise((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}

async function main() {
  if (!baseline && !updatesOnly) await require('./test-access-boundaries.cjs')({ loader, fixture, test })
  if (accessOnly) return
  await require('./test-extension-updates.cjs')({ loader, fixture, test, deferred })
  if (updatesOnly) return
  const handlers = new Map()
  let bridgeCalls = 0
  loader({ electron: { ipcMain: { handle: (name, fn) => handlers.set(name, fn) }, dialog: {} } })('src/main/extensions/ipc-handlers.ts')
    .registerExtensionIpcHandlers({ handleChromeApiCall: () => ++bridgeCalls })
  const call = (url, id = 'a'.repeat(32)) => handlers.get('ext:chromeApiCall')({ sender: {}, senderFrame: { url } }, { method: 'bookmarks.getTree', extensionId: id, args: [] })
  await test('ordinary website cannot read bookmarks through the bridge', async () => {
    const before = bridgeCalls
    await assert.rejects(call('https://example.test/'), /扩展/)
    assert.equal(bridgeCalls, before)
  })
  await test('extension cannot impersonate another extension', () => assert.rejects(call(`chrome-extension://${'b'.repeat(32)}/popup.html`), /扩展/))
  await test('matching extension frame reaches controller', async () => assert.equal(await call(`chrome-extension://${'a'.repeat(32)}/popup.html`), bridgeCalls))
  if (!baseline) {
    const { validateChromeBridgePermission: validate } = loader()('src/main/extensions/polyfills/chrome-api-bridge.config.ts')
    await test('sensitive bridge methods require declared permissions', () => {
      for (const method of ['bookmarks.create', 'history.deleteAll', 'declarativeNetRequest.updateDynamicRules', 'tabs.query']) assert.throws(() => validate(method, []), /权限/)
      assert.doesNotThrow(() => validate('bookmarks.getTree', ['bookmarks']))
      assert.doesNotThrow(() => validate('declarativeNetRequest.getDynamicRules', ['declarativeNetRequestWithHostAccess']))
    })
  }

  for (const value of [null, {}, [null, 7, { url: 'https://valid.test', title: 'Keep me' }]]) {
    await test(`bookmarks tolerate malformed data ${JSON.stringify(value)}`, () => {
      const profile = fs.mkdtempSync(path.join(sandbox, 'bookmarks-'))
      const data = path.join(profile, 'browser-data')
      fs.mkdirSync(data)
      const file = path.join(data, 'bookmarks.json')
      const original = JSON.stringify(value)
      fs.writeFileSync(file, original)
      const bookmarks = loader({ electron: { app: { getPath: () => profile } } })('src/main/bookmarks.ts')
      assert.equal(bookmarks.getBookmarks().length, Array.isArray(value) ? 1 : 0)
      assert.equal(fs.readFileSync(file, 'utf8'), original)
    })
    await test(`history tolerates malformed data ${JSON.stringify(value)}`, () => {
      const history = loader()('src/main/history/legacy.ts')
      assert.equal(history.normalizeHistory(value).length, Array.isArray(value) ? 1 : 0)
    })
  }
  await test('failed bookmark save preserves in-memory data and allows retry', () => {
    const profile = fixture('bookmarks-retry')
    const data = path.join(profile, 'browser-data')
    fs.mkdirSync(data)
    const file = path.join(data, 'bookmarks.json')
    fs.writeFileSync(file, JSON.stringify([{ url: 'https://keep.test', title: 'Keep' }]))
    const bookmarks = loader({ electron: { app: { getPath: () => profile } } })('src/main/bookmarks.ts')
    assert.equal(bookmarks.getBookmarks()[0].title, 'Keep')
    fs.renameSync(file, file + '.fixture')
    fs.mkdirSync(file)
    assert.throws(() => bookmarks.clearBookmarks(), /保存失败/)
    assert.equal(bookmarks.getBookmarks().length, 1)
    assert.throws(() => bookmarks.updateBookmark('https://keep.test', { title: 'Changed' }), /保存失败/)
    assert.equal(bookmarks.getBookmarks()[0].title, 'Keep')
    fs.rmdirSync(file)
    fs.renameSync(file + '.fixture', file)
    bookmarks.updateBookmark('https://keep.test', { title: 'Saved' })
    assert.equal(bookmarks.getBookmarks()[0].title, 'Saved')
    assert.equal(JSON.parse(fs.readFileSync(file, 'utf8'))[0].title, 'Saved')
  })

  await test('partial disk write leaves original JSON intact and cleans temporary files', () => {
    const userData = fixture('storage')
    const dataDir = path.join(userData, 'browser-data')
    fs.mkdirSync(dataDir)
    const file = path.join(dataDir, 'bookmarks.json')
    fs.writeFileSync(file, '["original"]')
    const failingFs = { ...fs, writeFileSync: (target) => { fs.writeFileSync(target, '{'); throw new Error('disk full') } }
    const storage = loader({ electron: { app: { getPath: () => userData } }, fs: failingFs, 'node:fs':failingFs })('src/main/storage.ts')
    storage.writeJSON('bookmarks.json', ['new'])
    assert.equal(fs.readFileSync(file, 'utf8'), '["original"]')
    assert.deepEqual(fs.readdirSync(dataDir), ['bookmarks.json'])
    const normal = loader({ electron: { app: { getPath: () => userData } } })('src/main/storage.ts')
    normal.writeJSON('bookmarks.json', ['recovered'])
    assert.deepEqual(normal.readJSON('bookmarks.json', []), ['recovered'])
  })

  const profile = fixture('crx')
  const { ExtensionInstaller } = loader({ electron: { app: { getPath: () => profile } } })('src/main/extensions/installer.ts')
  const installer = new ExtensionInstaller()
  function writeCrx(name, entries, headerBytes = 0) {
    const zip = new AdmZip()
    for (const [entry, content] of Object.entries(entries)) zip.addFile(entry, Buffer.from(content))
    const header = Buffer.alloc(12)
    header.write('Cr24'); header.writeUInt32LE(3, 4); header.writeUInt32LE(headerBytes, 8)
    const file = path.join(profile, name + '.crx')
    fs.writeFileSync(file, Buffer.concat([header, zip.toBuffer()]))
    return file
  }
  const manifest = JSON.stringify({ manifest_version: 3, name: 'Fixture', version: '1.0' })
  await test('invalid CRX never deletes an existing installation', async () => {
    const installed = path.join(installer.getExtensionsDir(), 'installed')
    fs.mkdirSync(installed)
    fs.writeFileSync(path.join(installed, 'keep.txt'), 'original')
    const corrupt = path.join(profile, 'corrupt.crx')
    fs.writeFileSync(corrupt, 'not a crx')
    await assert.rejects(installer.unpackCrx(corrupt, 'installed'))
    assert.equal(fs.readFileSync(path.join(installed, 'keep.txt'), 'utf8'), 'original')
  })
  await test('incomplete header and missing manifest leave no target directory', async () => {
    const bad = writeCrx('bad-header', {}, 0xffffffff)
    await assert.rejects(installer.unpackCrx(bad, 'bad-header'))
    assert.equal(fs.existsSync(path.join(installer.getExtensionsDir(), 'bad-header')), false)
    const missing = writeCrx('missing-manifest', { 'readme.txt': 'hello' })
    await assert.rejects(installer.unpackCrx(missing, 'missing-manifest'))
    assert.equal(fs.existsSync(path.join(installer.getExtensionsDir(), 'missing-manifest')), false)
  })
  await test('directory traversal id cannot delete files outside extension root', async () => {
    const outside = path.join(profile, 'outside')
    fs.mkdirSync(outside)
    fs.writeFileSync(path.join(outside, 'keep.txt'), 'safe')
    await assert.rejects(installer.unpackCrx(writeCrx('escape', { 'manifest.json': manifest }), '../outside'))
    assert.equal(fs.readFileSync(path.join(outside, 'keep.txt'), 'utf8'), 'safe')
  })
  await test('valid CRX installs, retains local source, and leaves no staging files', async () => {
    const input = writeCrx('valid', { 'manifest.json': manifest, 'page.html': '<p>ok</p>' })
    const dir = await installer.unpackCrx(input, 'valid', false)
    assert.equal(JSON.parse(fs.readFileSync(path.join(dir, 'manifest.json'))).name, 'Fixture')
    assert.ok(fs.existsSync(input))
    assert.equal(fs.readdirSync(installer.getExtensionsDir()).some(name => name.startsWith('.unpack-')), false)
  })

  const prefs = { ai: { baseUrl: 'https://api.test/v1', apiKey: 'SECRET', model: 'test' } }
  const messages = [{ role: 'user', content: 'hello' }]
  await test('AI text errors are readable and redact secrets', async () => {
    const { callAI } = loader({ electron: { net: { fetch: async () => new Response('quota exceeded SECRET', { status: 429 }) } } })('src/main/aiProvider.ts')
    const result = await callAI(prefs, messages)
    assert.equal(result.success, false)
    assert.match(result.error, /quota exceeded/)
    assert.equal(result.error.includes('SECRET'), false)
  })
  await test('AI timeout cancels request and permits a later successful call', async () => {
    let hang = true
    let aborted = false
    const { callAI } = loader({ electron: { net: { fetch: (_url, { signal }) => {
      if (!hang) return Promise.resolve(new Response(JSON.stringify({ choices: [{ message: { content: 'Recovered' } }] })))
      return new Promise((_resolve, reject) => {
        signal?.addEventListener('abort', () => { aborted = true; reject(new Error('aborted')) })
        // Bound baseline failure so this regression test never hangs.
        setTimeout(() => reject(new Error('test watchdog')), 100)
      })
    } } } })('src/main/aiProvider.ts')
    const result = await callAI(prefs, messages, { timeoutMs: 10 })
    assert.ok(aborted)
    assert.match(result.error, /超时/)
    hang = false
    assert.equal((await callAI(prefs, messages)).text, 'Recovered')
  })

  function previewEnvironment(electron) {
    const load = loader({ electron })
    const mod = load('src/main/tab-preview.ts')
    if (baseline) return { mod, event: {sender:{}} }
    const { registerAppRenderer, rendererArguments } = load('src/main/trusted-renderer.ts')
    const sender = Object.assign(new EventEmitter(), {
      mainFrame: {url:rendererArguments[0].slice('--zhi-ui-entry='.length)}, isDestroyed: () => false
    })
    registerAppRenderer(sender)
    return { mod, event: { sender, senderFrame: sender.mainFrame } }
  }
  await test('hiding a preview prevents late load from reopening it', async () => {
    const previewHandlers = new Map()
    const pendingLoad = deferred()
    let shown = 0
    class Window extends EventEmitter {
      static fromWebContents() { return null }
      isDestroyed() { return false }
      setIgnoreMouseEvents() {} setAlwaysOnTop() {} setBounds() {} hide() {}
      loadURL() { return pendingLoad.promise }
      showInactive() { shown++ }
    }
    const { mod, event } = previewEnvironment({ BrowserWindow: Window, screen: { getDisplayNearestPoint: () => ({ workArea: { x:0, y:0, width:1280, height:800 } }) }, ipcMain: { handle: (name, fn) => previewHandlers.set(name, fn) } })
    mod.registerTabPreviewHandlers(() => null)
    const showing = previewHandlers.get('tabPreview:show')(event, { x: 100, y: 100, kind: 'newtab' })
    await previewHandlers.get('tabPreview:hide')(event)
    pendingLoad.resolve()
    await showing
    assert.equal(shown, 0)
  })
  await test('clearing a tab invalidates its in-flight screenshot', async () => {
    const previewHandlers = new Map()
    const pendingCapture = deferred()
    const { mod, event } = previewEnvironment({ ipcMain: { handle: (name, fn) => previewHandlers.set(name, fn) } })
    mod.registerTabPreviewHandlers(() => ({ webContents: { isDestroyed: () => false, capturePage: () => pendingCapture.promise } }))
    const capturing = previewHandlers.get('tabPreview:capture')(event, 1)
    mod.clearTabPreview(1)
    pendingCapture.resolve({ isEmpty: () => false, resize: () => ({ toDataURL: () => 'stale' }) })
    assert.equal(await capturing, null)
    mod.clearTabPreview(1)
  })

  if (!baseline) {
    const data = loader()('src/renderer/src/pages/newtab/stored-data.ts')
    await test('new tab data recovers malformed shapes while retaining valid entries', () => {
      for (const value of [null, {}, [null], [{ name: 'bad', links: null }]]) assert.ok(data.normalizeCategories(value).length)
      assert.equal(data.normalizeCategories([{ name: 'Keep', links: [null, { name: 'Valid', url: 'https://valid.test' }] }])[0].links.length, 1)
      assert.ok(data.normalizeEngines({}).length)
      assert.equal(data.normalizeEngines([null, { name: 'Valid', url: 'https://valid.test?q=' }]).length, 1)
    })
  }

  if (!baseline && process.platform === 'win32') {
    await test('Windows association registration reports write denial and retries with quoted argv without touching the OS', async () => {
      let failing = true
      const writes = [], dialogs = [], protocolCalls = []
      const fakeExec = (_file, args, _options, cb) => {
        writes.push(args)
        cb(failing ? new Error('fixture denied') : null, '')
      }
      const {setAsDefaultBrowser} = loader({
        'node:child_process':{execFile:fakeExec},
        electron:{app:{isPackaged:false,getAppPath:()=>'C:/QA folder/Zhi',setAsDefaultProtocolClient:(...args)=>{protocolCalls.push(args);return true}},
          dialog:{showMessageBox:async options=>{dialogs.push(options.type);return {response:1}}},
          shell:{openExternal:()=>{throw new Error('unexpected for cancelled settings')}}}
      })('src/main/default-browser.ts')
      await setAsDefaultBrowser()
      assert.deepEqual(dialogs,['error']);assert.equal(protocolCalls.length,0)
      failing=false
      await Promise.all([setAsDefaultBrowser(),setAsDefaultBrowser()])
      assert.deepEqual(dialogs,['error','info']);assert.equal(protocolCalls.length,2)
      assert.ok(writes.some(args=>args.includes('"'+process.execPath+'" "C:/QA folder/Zhi" "%1"')))
    })
  }
  if (!baseline) {
    await test('theme replacement restores previous assets if registering the new version fails', () => {
      const dir = fixture('transaction-themes')
      const source = fixture('transaction-theme-source')
      const target = path.join(dir, 'sample')
      fs.mkdirSync(target)
      fs.writeFileSync(path.join(target, 'keep.txt'), 'previous')
      fs.writeFileSync(path.join(source, 'manifest.json'), JSON.stringify({name:'Replacement',theme:{}}))
      const { ThemeInstaller } = loader({ '../extensions/installer': {ExtensionInstaller: class {}},
        '../extensions/i18n-router': {resolveManifestMessage: (_dir, value) => value} })('src/main/themes/installer.ts')
      const installer = new ThemeInstaller(dir, () => 'en')
      assert.throws(() => installer.importUnpackedTheme('sample',source,'cws',false,()=>{throw new Error('index unavailable')}),/index unavailable/)
      assert.equal(fs.readFileSync(path.join(target,'keep.txt'),'utf8'),'previous')
      assert.deepEqual(fs.readdirSync(dir),['sample'])
      assert.equal(installer.importUnpackedTheme('sample',source,'cws',false,()=>{}).name,'Replacement')
    })
  }

  for (const failRename of [false, true]) {
    await test(`theme replacement preserves previous files on ${failRename ? 'rename failure' : 'invalid manifest'} and can retry`, () => {
      const themes = fixture(`themes-${failRename}`)
      const target = path.join(themes, 'sample')
      fs.mkdirSync(target)
      fs.writeFileSync(path.join(target, 'keep.txt'), 'previous')
      const source = fixture(`theme-source-${failRename}`)
      fs.writeFileSync(path.join(source, 'manifest.json'), JSON.stringify(failRename ? { name: 'New', theme: {} } : { name: 'Invalid' }))
      let failing = failRename
      const mockFs = { ...fs, renameSync: (from, to) => {
        if (failing && to === target && !from.endsWith('-previous')) throw new Error('injected rename failure')
        return fs.renameSync(from, to)
      } }
      const { ThemeInstaller } = loader({ fs: mockFs, '../extensions/installer': { ExtensionInstaller: class {} }, '../extensions/i18n-router': { resolveManifestMessage: (_dir, value) => value } })('src/main/themes/installer.ts')
      const installer = new ThemeInstaller(themes, () => 'en')
      assert.throws(() => installer.importUnpackedTheme('sample', source, 'cws'))
      assert.equal(fs.readFileSync(path.join(target, 'keep.txt'), 'utf8'), 'previous')
      failing = false
      fs.writeFileSync(path.join(source, 'manifest.json'), JSON.stringify({ name: 'Recovered', theme: {} }))
      const result = installer.importUnpackedTheme('sample', source, 'cws')
      assert.equal(result.name, 'Recovered')
      assert.equal(result.path, target)
      assert.deepEqual(fs.readdirSync(themes), ['sample'])
    })
  }

  if (!baseline) {
    await test('extension preparation cleans cancelled and failed installs and permits retry', async () => {
      let mode = 'cancel'
      const removed = []
      const { ExtensionSystem } = loader({
        electron: { session: { defaultSession: { extensions: { loadExtension: async () => { if (mode === 'load-fail') throw new Error('load failure'); return { id: 'ok' } } } } } },
        '../bookmarks': {}, '../history': {}, '../themes': {}, '../settings': {}, '../../shared/i18n': {},
        './installer': { ExtensionInstaller: class { discardPreparedDirectory(dir) { removed.push(dir) } } },
        './registry': { ExtensionRegistry: class {} }, './ipc-handlers': {}, './i18n-router': {},
        './crx-validator': {}, './permission-prompt': {}, './updater': {},
        './polyfills/declarative-net-request': { DeclarativeNetRequestPolyfill: class {} },
        './polyfills/sw-keepalive': { ServiceWorkerKeepalive: class {} }
      })('src/main/extensions/index.ts')
      const system = new ExtensionSystem()
      system.confirmPreparedInstall = async () => { if (mode === 'cancel') throw new Error('cancelled') }
      await assert.rejects(system.loadPreparedExtension('prepared', 'test'), /cancelled/)
      mode = 'load-fail'
      await assert.rejects(system.loadPreparedExtension('prepared', 'test'), /load failure/)
      mode = 'ok'
      assert.equal((await system.loadPreparedExtension('prepared', 'test')).id, 'ok')
      assert.deepEqual(removed, ['prepared', 'prepared'])
    })
    await test('prepared directory cleanup refuses paths outside extensions', () => {
      const profile = fixture('cleanup-profile')
      const { ExtensionInstaller } = loader({ electron: { app: { getPath: () => profile } } })('src/main/extensions/installer.ts')
      const installer = new ExtensionInstaller()
      const outside = fixture('cleanup-outside')
      assert.throws(() => installer.discardPreparedDirectory(outside), /拒绝/)
      assert.ok(fs.existsSync(outside))
      const prepared = path.join(installer.getExtensionsDir(), 'prepared')
      fs.mkdirSync(prepared)
      installer.discardPreparedDirectory(prepared)
      assert.equal(fs.existsSync(prepared), false)
    })
  }
}

main().catch(error => results.push({ name: 'test runner', ok: false, error: String(error) })).finally(() => {
  const out = path.join(root, 'tmp-qa-ui', 'robustness')
  fs.mkdirSync(out, { recursive: true })
  const report = { baseline, passed: results.filter(result => result.ok).length, failed: results.filter(result => !result.ok).length, results }
  const prefix = accessOnly ? 'access-boundaries-' : updatesOnly ? 'extension-updates-' : ''
  const reportName = prefix + (baseline ? 'baseline' : 'result')
  fs.writeFileSync(path.join(out, reportName + '.json'), JSON.stringify(report, null, 2))
  console.log(JSON.stringify(report, null, 2))
  if (path.dirname(sandbox) === path.resolve(os.tmpdir()) && path.basename(sandbox).startsWith('zhi-robustness-')) fs.rmSync(sandbox, { recursive: true, force: true })
  if (report.failed) process.exitCode = 1
})
