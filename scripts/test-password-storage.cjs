// Uses a temporary folder, made-up credentials and an in-memory keyring.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const Module = require('node:module')
const os = require('node:os')
const path = require('node:path')
const { randomBytes } = require('node:crypto')
const { EventEmitter } = require('node:events')
const ts = require('typescript')

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-vault-test-'))
const data = path.join(dir, 'browser-data')
const file = path.join(data, 'passwords.json')
const keyring = new Map()
const ipcMain = new EventEmitter()
const handlers = new Map()
ipcMain.handle = (channel, handler) => handlers.set(channel, handler)
let available = true
const osKey = {
  isAsyncEncryptionAvailable: async () => available,
  getSelectedStorageBackend: () => 'gnome_libsecret',
  async encryptStringAsync(value) {
    const bytes = randomBytes(32)
    keyring.set(bytes.toString('hex'), value)
    return bytes
  },
  async decryptStringAsync(bytes) {
    const value = keyring.get(bytes.toString('hex'))
    if (value === undefined) throw new Error('not an OS-protected item')
    return {result:value}
  }
}
const originalLoad = Module._load
Module._load = function (id, ...args) {
  if (id === 'electron') return { app: { getPath: () => dir }, safeStorage: osKey, ipcMain }
  if (id === '../trusted-renderer') return { isTrustedUIEvent: event => event === appUI }
  return originalLoad.call(this, id, ...args)
}
require.extensions['.ts'] = (mod, filename) => {
  const code = ts.transpileModule(fs.readFileSync(filename, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 }
  }).outputText
  mod._compile(code, filename)
}
const appUI = {}
const account = { username: 'fixture', password: 'fixture-password', title: 'test', url: 'https://fixture.invalid' }
const results = []
async function check(name, fn) {
  await fn()
  results.push(name)
}
async function run() {
  const storeModule = require.resolve('../src/main/passwords/store.ts')
  let store = require(storeModule)
  let id
  await check('OS unavailable refuses new credentials; recovery saves only protected bytes', async () => {
    available = false
    await assert.rejects(() => store.addPassword(account))
    assert.equal(store.getAllPasswords().length, 0)
    assert.equal(fs.existsSync(file), false)
    available = true
    id = await store.addPassword(account)
    const saved = fs.readFileSync(file, 'utf8')
    assert.ok(!saved.includes(account.password))
    assert.ok(!saved.includes(Buffer.from(account.password).toString('base64')))
    assert.equal(await store.getPassword(id), account.password)
  })
  await check('key loss keeps existing entries unchanged and they reopen when the key returns', async () => {
    const before = fs.readFileSync(file, 'utf8')
    available = false
    await assert.rejects(() => store.getPassword(id))
    await assert.rejects(() => store.updatePassword(id, { password: 'replacement' }))
    assert.equal(fs.readFileSync(file, 'utf8'), before)
    available = true
    assert.equal(await store.getPassword(id), account.password)
  })
  await check('failed disk update and delete preserve the cache and support a retry', async () => {
    const before = fs.readFileSync(file, 'utf8')
    fs.renameSync(file, file + '.test')
    fs.mkdirSync(file)
    try {
      await assert.rejects(() => store.updatePassword(id, { title: 'edit' }))
      assert.throws(() => store.deletePassword(id))
      assert.equal(store.getAllPasswords()[0].title, 'test')
    } finally {
      fs.rmdirSync(file)
      fs.renameSync(file + '.test', file)
    }
    assert.equal(fs.readFileSync(file, 'utf8'), before)
    assert.equal(await store.updatePassword(id, { title: 'edit' }), true)
    assert.equal(store.getAllPasswords()[0].title, 'edit')
  })
  await check('unreadable legacy bytes stay on disk; partially damaged vault is backed up on edit', async () => {
    const rows = JSON.parse(fs.readFileSync(file, 'utf8'))
    const legacy = { ...rows[0], id: 'legacy', encryptedPassword: Buffer.from('old-fixture').toString('base64') }
    const raw = JSON.stringify([rows[0], null, legacy])
    fs.writeFileSync(file, raw)
    delete require.cache[storeModule]
    store = require(storeModule)
    assert.equal(store.getAllPasswords().length, 2)
    await assert.rejects(() => store.getPassword('legacy'))
    assert.equal(fs.readFileSync(file, 'utf8'), raw)
    await store.updatePassword('legacy', { password: 'protected-replacement' })
    assert.equal(await store.getPassword('legacy'), 'protected-replacement')
    assert.ok(fs.readdirSync(data).some(name => name.startsWith('passwords.json.recovery-') &&
      fs.readFileSync(path.join(data, name), 'utf8') === raw))
  })
  const auto = require('../src/main/password/index.ts')
  const prompts = []
  auto.registerPasswordHandlers((channel, payload) => prompts.push({ channel, payload }))
  let url = account.url + '/login'
  let active = true
  let loading = false
  let executions = 0
  const frame = { get url() { return url }, executeJavaScript: async () => { executions++; return true } }
  const wc = Object.assign(new EventEmitter(), { id: 7, mainFrame: frame,
    isDestroyed: () => false, getURL: () => url, getTitle: () => 'fixture', isLoadingMainFrame: () => loading })
  const event = { sender: wc, senderFrame: frame }
  auto.bindPasswordDetection(wc, () => active)
  await check('a save prompt contains display metadata and a single-use token; inactive tabs cannot save', async () => {
    ipcMain.emit('password:detect', event, { ...account, url, password: 'updated-fixture' })
    await new Promise(resolve=>setImmediate(resolve))
    const { payload } = prompts.at(-1)
    assert.deepEqual(Object.keys(payload).sort(), ['existing', 'token', 'url', 'username'])
    assert.equal(payload.url, account.url)
    active = false
    assert.equal((await handlers.get('password:auto-save')(appUI, payload.token)).success, false)
    active = true
    assert.equal((await handlers.get('password:auto-save')(appUI, payload.token)).success, false)
    assert.equal(await store.getPassword(id), account.password)
  })
  await check('one confirmation can be used only once while encryption is in flight', async () => {
    ipcMain.emit('password:detect',event,{...account,username:'second',url})
    await new Promise(resolve=>setImmediate(resolve))
    const {token}=prompts.at(-1).payload
    const save=handlers.get('password:auto-save')
    const results=await Promise.all([save(appUI,token),save(appUI,token)])
    assert.deepEqual(results.map(x=>x.success),[true,false])
    assert.equal(store.getAllPasswords().filter(x=>x.username==='second').length,1)
  })
  const fill = handlers.get('password:auto-fill')
  ipcMain.emit('password:check-autofill', event, url)
  loading = true
  assert.equal((await fill(appUI, id, wc.id)).success, false)
  loading = false
  wc.emit('did-start-navigation', {}, 'https://another-fixture.invalid', false, true)
  url = 'https://another-fixture.invalid'
  assert.equal((await fill(appUI, id, wc.id)).success, false)
  assert.equal(executions, 0)
  results.push('pending autofill skips a loading page and expires when the document changes')
  wc.emit('destroyed')
  console.log(JSON.stringify({ passed: results.length, checks: results }, null, 2))
}
run().catch(error => { console.error(error); process.exitCode = 1 }).finally(() => {
  Module._load = originalLoad
  delete require.extensions['.ts']
  if (path.dirname(dir) === path.resolve(os.tmpdir()) && path.basename(dir).startsWith('zhi-vault-test-')) {
    fs.rmSync(dir, { recursive: true, force: true })
  }
})
