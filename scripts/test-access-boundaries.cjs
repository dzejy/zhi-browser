const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const fs = require('node:fs')
const path = require('node:path')

module.exports = async function accessBoundaries({ loader, fixture, test }) {
  const handlers = new Map()
  const electron = { ipcMain: { handle: (name, fn) => handlers.set(name, fn), on() {} },
    app: Object.assign(new EventEmitter(), { getPath: () => fixture('access') }), dialog: {},
    session: {defaultSession: Object.assign(new EventEmitter(), {webRequest: {
      onBeforeRequest() {}, onBeforeSendHeaders() {}, onHeadersReceived() {}
    }})} }
  const load = loader({ electron })
  const { storePageExtensionId } = load('src/shared/web-store-page.ts')
  const { registerAppRenderer, registerBrowserTab, rendererArguments } = load('src/main/trusted-renderer.ts')
  const { setupScriptInjection, prepareScripts, authorizeGM, revokeScriptContexts } = load('src/main/userscript/injector.ts')
  const store = load('src/main/userscript/store.ts')
  const { cookieScope } = load('src/main/userscript/grants.ts')
  const tab = (url) => Object.assign(new EventEmitter(), { mainFrame: { url }, isDestroyed: () => false })
  const event = sender => ({ sender, senderFrame: sender.mainFrame })
  const id = 'a'.repeat(32)
  const currentStore = 'https://chromewebstore.google.com/detail/sample/' + id
  await test('a delayed gesture from the previous tab cannot scroll the current tab', async () => {
    const prior = tab('https://first.example')
    const next = tab('https://second.example')
    let visible = prior
    const actions = []
    load('src/main/mouse-gesture.ts').registerMouseGestureHandlers(action=>actions.push(action),()=>visible)
    const gesture=handlers.get('gesture:execute')
    assert.equal(await gesture(event(prior),'U',0),true)
    visible=next
    assert.equal(await gesture(event(prior),'U',0),false)
    assert.deepEqual(actions,['scrollTop'])
    assert.equal(await gesture(event(next),'U',0),true)
  })
  let controllerCalls = 0
  load('src/main/extensions/ipc-handlers.ts').registerExtensionIpcHandlers({
    getAllInfo: () => ['managed'], installFromWebStore: value => { controllerCalls++; return value }
  })
  const trusted = tab(rendererArguments[0].slice('--zhi-ui-entry='.length))
  registerAppRenderer(trusted)
  await test('tool permissions are bounded by WebContents identity, channel, main frame and live document', () => {
    const { canCall, isTrustedUIEvent } = load('src/main/trusted-renderer.ts')
    const { TOOL_CAPABILITIES, bridgeFor } = load('src/shared/tool-capabilities.ts')
    const channels = ['passwords:getAll','settings:update','history:clear','ext:getAll','proxy:subscribe',
      ...Object.values(TOOL_CAPABILITIES).flatMap(item=>Object.values(item))]
    for (const [role, spec] of Object.entries(TOOL_CAPABILITIES)) {
      const sender = tab(trusted.mainFrame.url+'#'+role)
      registerAppRenderer(sender,role)
      assert.equal(isTrustedUIEvent(event(sender)),false)
      const allowed = Object.values(spec)
      for (const key of channels) assert.equal(canCall(event(sender),key),allowed.includes(key),role+' / '+key)
      assert.equal(canCall({sender,senderFrame:{...sender.mainFrame}},allowed[0]),false)
      assert.throws(() => handlers.get('ext:getAll')(event(sender)))
      sender.mainFrame.url='https://outside.test/'
      assert.equal(canCall(event(sender), allowed[0]),false)
      const bridge = bridgeFor({...spec, updateSettings(){}, getAllPasswords(){}},role)
      assert.deepEqual(Object.keys(bridge).sort(),Object.keys(spec).sort())
    }
    assert.deepEqual(bridgeFor({updateSettings(){}},'__proto__'),{})
    assert.equal(canCall(event(tab(trusted.mainFrame.url)), 'quick-note:save'), false)
  })
  await test('extension management admits the registered app document only', () => {
    const handler = handlers.get('ext:getAll')
    assert.deepEqual(handler(event(trusted)), ['managed'])
    assert.throws(() => handler(event(tab(trusted.mainFrame.url))))
    assert.throws(() => handler({sender: trusted, senderFrame: {url: trusted.mainFrame.url}}))
  })
  await test('all download, proxy, sniffer and script management commands require the registered UI', async () => {
    const prefs = () => ({ proxy: {}, downloader: { enabled: false, type: 'builtin' } })
    load('src/main/downloader/index.ts').registerDownloaderHandlers()
    load('src/main/downloader/index.ts').registerBuiltinDownloaderHandlers(prefs, () => null, () => null)
    load('src/main/proxy/index.ts').registerProxyHandlers(prefs, prefs)
    load('src/main/sniffer/index.ts').registerSnifferHandlers(() => null, () => {})
    load('src/main/userscript/ipc-handler.ts').registerUserScriptIPC(() => {})
    const unregistered = event(tab(trusted.mainFrame.url))
    const management = [...handlers.entries()].filter(([key]) =>
      /^(?:downloader|builtin-download|proxy|sniffer|userscript):/.test(key) &&
      !['userscript:gm-call', 'userscript:prepare'].includes(key))
    assert.ok(management.length >= 30)
    for (const [, handler] of management) assert.throws(() => handler(unregistered), /管理界面/)
    assert.deepEqual(await handlers.get('builtin-download:getList')(event(trusted)), [])
    assert.deepEqual(await handlers.get('sniffer:getResources')(event(trusted)), [])
    assert.deepEqual(await handlers.get('proxy:getLogs')(event(trusted)), [])
    assert.deepEqual(await handlers.get('userscript:get-all')(event(trusted)), [])
  })
  await test('store detail origin, item ID and main frame are checked together', () => {
    assert.equal(storePageExtensionId(currentStore), id)
    assert.equal(storePageExtensionId('https://chrome.google.com/webstore/detail/' + id), id)
    assert.equal(storePageExtensionId('https://example.test/detail/' + id), null)
    assert.equal(storePageExtensionId('https://chromewebstore.google.com/category/' + id), null)
    const handler = handlers.get('ext:installFromStorePage')
    const sender = tab(currentStore)
    assert.throws(() => handler(event(sender), id))
    registerBrowserTab(sender)
    assert.equal(handler(event(sender), id), id)
    assert.throws(() => handler(event(sender), 'b'.repeat(32)))
    assert.throws(() => handler({sender, senderFrame: {url: currentStore}}, id))
    assert.equal(controllerCalls, 1)
  })
  const meta = ['// ==UserScript==', '// @name QA', '// @match https://site.test/*', '// @exclude */excluded',
    '// @grant GM.getValue', '// ==/UserScript=='].join('\n')
  const script = store.installScript(meta)
  const sender = tab('https://site.test/page')
  registerBrowserTab(sender)
  setupScriptInjection(sender)
  const [prepared] = prepareScripts(event(sender))
  await test('script handles belong to one registered top frame and declared operation', () => {
    assert.ok(prepared.token)
    assert.equal(authorizeGM(event(sender), prepared.token, 'getValue').script.id, script.id)
    assert.throws(() => authorizeGM(event(tab(sender.mainFrame.url)), prepared.token, 'getValue'))
    assert.throws(() => authorizeGM({sender, senderFrame: {url: sender.mainFrame.url}}, prepared.token, 'getValue'))
    assert.throws(() => authorizeGM(event(sender), prepared.token, 'setValue'))
    assert.deepEqual(prepareScripts(event(sender)), [])
  })
  await test('grant use rechecks URL, enable state and code revision', () => {
    sender.mainFrame.url = 'https://site.test/excluded'
    assert.throws(() => authorizeGM(event(sender), prepared.token, 'getValue'))
    sender.mainFrame.url = 'https://site.test/allowed'
    store.toggleScript(script.id, false)
    assert.throws(() => authorizeGM(event(sender), prepared.token, 'getValue'))
    store.toggleScript(script.id, true)
    store.installScript(meta + '\n// updated')
    assert.throws(() => authorizeGM(event(sender), prepared.token, 'getValue'))
  })
  await test('navigation and removal revoke old contexts and outstanding requests', () => {
    sender.emit('did-start-navigation', {}, 'https://site.test/next', false, true)
    const next = prepareScripts(event(sender))[0]
    const context = authorizeGM(event(sender), next.token, 'getValue')
    const outstanding = new AbortController()
    context.requests.set('fixture', outstanding)
    revokeScriptContexts(script.id)
    assert.equal(outstanding.signal.aborted, true)
    assert.throws(() => authorizeGM(event(sender), next.token, 'getValue'))
    assert.throws(() => authorizeGM(event(sender), prepared.token, 'getValue'))
  })
  await test('cookie default, explicit path, origin, port and domain stay within the page scope', () => {
    const page = 'https://one.site.test:8000/x'
    assert.equal(cookieScope(page, {}), page)
    assert.equal(cookieScope(page, {url: '/y'}), 'https://one.site.test:8000/y')
    assert.throws(() => cookieScope(page, {url: 'https://one.site.test/x'}))
    assert.throws(() => cookieScope(page, {url: 'https://two.site.test:8000/x'}))
    assert.throws(() => cookieScope(page, {domain: '.site.test'}))
  })
  await test('updates preserve a disabled script and reject invalid source', () => {
    store.toggleScript(script.id, false)
    assert.equal(store.installScript(meta + '\n// update 2').enabled, false)
    assert.throws(() => store.installScript('<html>service unavailable</html>'))
    assert.equal(store.getAllScripts().length, 1)
  })
  await test('different display names retain independent code even with identical legacy IDs', () => {
    const one = store.installScript(meta.replace('@name QA', '@name 音乐'))
    const two = store.installScript(meta.replace('@name QA', '@name 阅读'))
    assert.notEqual(one.id, two.id)
    assert.equal(store.getScript(one.id).meta.name, '音乐')
    store.removeScript(one.id)
    assert.equal(store.installScript(two.code + '\n// update').id, two.id)
  })
  await test('corrupt script data is preserved and an unreadable registry leaves scripts disabled', () => {
    const dir = path.join(electron.app.getPath('userData'), 'userscripts')
    const data = path.join(dir, script.id + '.storage.json')
    fs.writeFileSync(data, '{broken')
    assert.throws(() => store.setScriptStorage(script.id, 'value', 42))
    assert.equal(fs.readFileSync(data, 'utf8'), '{broken')
    fs.writeFileSync(path.join(dir, 'scripts.json'), '{broken')
    assert.ok(store.getAllScripts().every(s => !s.enabled))
    assert.throws(() => store.installScript(meta))
    assert.equal(fs.readFileSync(path.join(dir, 'scripts.json'), 'utf8'), '{broken')
  })
}
