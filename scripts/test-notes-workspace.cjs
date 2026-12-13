// Run directly with Node. Each scenario uses an empty profile and fresh main-process modules.
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const Module = require('node:module')
const assert = require('node:assert/strict')
const ts = require('typescript')
const root = path.resolve(__dirname, '..')
const source = path.join(root, 'src') + path.sep
const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-documents-'))
const results = []
let dir
let encryptionAvailable = true
const originLoad = Module._load
const origTs = require.extensions['.ts']
Module._load = function (id, ...args) {
  if (id === 'electron') return {
    app: { getPath: key => key === 'downloads' ? path.join(dir, 'downloads') : dir },
    safeStorage: {
      isAsyncEncryptionAvailable: async () => encryptionAvailable,
      getSelectedStorageBackend: () => 'test-keyring',
      encryptStringAsync: async value => Buffer.from('fixture:' + value),
      decryptStringAsync: async bytes => {
        if (!bytes.toString().startsWith('fixture:')) throw new Error('fixture key unavailable')
        return {result:bytes.toString().slice(8)}
      }
    }
  }
  return originLoad.call(this, id, ...args)
}
require.extensions['.ts'] = (mod, filename) => {
  const { outputText } = ts.transpileModule(fs.readFileSync(filename, 'utf8'), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      esModuleInterop: true
    }
  })
  mod._compile(outputText, filename)
}
function restart() {
  for (const key of Object.keys(require.cache))
    if (key.startsWith(source)) delete require.cache[key]
}
function load(moduleName) {
  return require(path.join(source, 'main', moduleName))
}
async function test(name, fn) {
  encryptionAvailable = true
  dir = fs.mkdtempSync(path.join(temp, 'profile-'))
  restart()
  try {
    await fn()
    results.push({ name, ok: true })
  } catch (error) {
    results.push({ name, ok: false, error: String(error) })
  }
}
function write(file, value) {
  fs.writeFileSync(file, JSON.stringify(value))
}
function read(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8'))
}
async function withBlockedTarget(file, action) {
  const original = file + '.fixture'
  fs.renameSync(file, original)
  fs.mkdirSync(file)
  try {
    await action()
  } finally {
    fs.rmdirSync(file)
    fs.renameSync(original, file)
  }
}
function workspace(id) {
  return {
    id,
    name: id,
    icon: 'X',
    color: '#6366f1',
    createdAt: 1,
    isDefault: id === 'default',
    tabIds: [],
    pinnedTabIds: []
  }
}
async function run() {
try {
  await test('AI key migrates from legacy preferences and survives locked-keyring nonsecret edits', async () => {
    const s=load('settings')
    await s.initializeSettings()
    const file=path.join(dir,'browser-data','preferences.json')
    const raw=read(file)
    raw.ai.apiKey='fictional-api-key';raw.ai.baseUrl='https://one.test/v1'
    write(file,raw);restart()
    const migrated=load('settings')
    await migrated.initializeSettings()
    assert.equal(migrated.getPreferences().ai.apiKey,raw.ai.apiKey)
    assert.equal(read(file).ai.apiKey,'')
    const protectedKey=read(file)._encryptedAiKey
    assert.ok(protectedKey)
    encryptionAvailable=false;restart()
    const locked=load('settings')
    await locked.initializeSettings()
    assert.equal(locked.getPreferences().ai.apiKey,'')
    locked.updatePreferences({showBookmarkBar:false})
    assert.equal(read(file)._encryptedAiKey,protectedKey)
    await assert.rejects(()=>locked.updateSettings({ai:{apiKey:'another-fictional-key'}}))
    encryptionAvailable=true;restart()
    const recovered=load('settings')
    await recovered.initializeSettings()
    assert.equal(recovered.getPreferences().ai.apiKey,raw.ai.apiKey)
    assert.throws(()=>recovered.updatePreferences({ai:{baseUrl:'h'}}))
    assert.equal(read(file)._encryptedAiKey,protectedKey)
    recovered.updatePreferences({ai:{baseUrl:'https://one.test/v2'}})
    assert.equal(recovered.getPreferences().ai.apiKey,raw.ai.apiKey)
    recovered.updatePreferences({ai:{baseUrl:'https://two.test/v1', apiKey:raw.ai.apiKey}})
    assert.equal(recovered.getPreferences().ai.apiKey,'')
    assert.ok(!read(file)._encryptedAiKey)
  })
  await test('a temporary obstruction creating the data directory can recover without a restart', async () => {
    const directory = path.join(dir, 'browser-data')
    fs.writeFileSync(directory, 'fixture blocking directory creation')
    const storage = load('storage')
    assert.equal(storage.writeJSON('test.json', { value: 1 }), false)
    fs.unlinkSync(directory)
    assert.equal(storage.writeJSON('test.json', { value: 2 }), true)
    assert.equal(read(path.join(directory, 'test.json')).value, 2)
  })
  await test('failed note save does not affect cache or file; retry survives restart', async () => {
    const file = path.join(dir, 'quick-notes.json')
    const notes = load('quick-note/storage')
    const initial = { id: 'n1', title: 'A', content: 'initial', updatedAt: 1 }
    write(file, [initial])
    assert.equal(notes.getAllNotes()[0].content, 'initial')
    await withBlockedTarget(file, async () => {
      assert.throws(() => notes.upsertNote({ ...initial, content: 'changed' }))
      assert.equal(notes.getAllNotes()[0].content, 'initial')
    })
    assert.equal(read(file)[0].content, 'initial')
    notes.upsertNote({ ...initial, content: 'changed' })
    restart()
    assert.equal(load('quick-note/storage').getAllNotes()[0].content, 'changed')
  })
  await test('notes salvage valid rows from a mixed document without rewriting during read', async () => {
    const file = path.join(dir, 'quick-notes.json')
    write(file, [null, { id: 'keep', title: 'Keep', content: 'contents', updatedAt: 5 }, 7])
    const bytes = fs.readFileSync(file, 'utf8')
    const notes = load('quick-note/storage')
    assert.deepEqual(
      notes.getAllNotes().map((n) => n.id),
      ['keep']
    )
    assert.equal(fs.readFileSync(file, 'utf8'), bytes)
    notes.createNote()
    assert.equal(read(file).length, 2)
    const backup = fs.readdirSync(dir).find((name) => name.startsWith('quick-notes.json.recovery-'))
    assert.ok(backup)
    assert.equal(fs.readFileSync(path.join(dir, backup), 'utf8'), bytes)
  })
  await test('deleting the last persisted note does not resurrect it after restart', async () => {
    const file = path.join(dir, 'quick-notes.json')
    write(file, [{ id: 'remove', title: 'A', content: 'remove me', updatedAt: 3 }])
    assert.equal(load('quick-note/storage').deleteNote('remove'), true)
    restart()
    assert.equal(
      load('quick-note/storage')
        .getAllNotes()
        .some((n) => n.content === 'remove me'),
      false
    )
  })
  await test('workspace disk error preserves old active workspace and tab membership', async () => {
    const file = path.join(dir, 'workspaces.json')
    const store = load('workspace/store')
    store.loadWorkspaceState()
    store.addWorkspace(workspace('test'))
    await withBlockedTarget(file, async () => {
      assert.throws(() => store.switchWorkspace('test'))
      assert.equal(store.getState().activeWorkspaceId, 'default')
      assert.throws(() => store.addTabToWorkspace('test', 'tab1'))
      assert.deepEqual(store.getState().workspaces.find((w) => w.id === 'test').tabIds, [])
    })
    assert.equal(store.switchWorkspace('test'), true)
    store.addTabToWorkspace('test', 'tab1')
    restart()
    const state = load('workspace/store').loadWorkspaceState()
    assert.equal(state.activeWorkspaceId, 'test')
    assert.deepEqual(state.workspaces.find((w) => w.id === 'test').tabIds, ['tab1'])
  })
  await test('damaged workspace document retains valid entries, recovers default and layout', async () => {
    const file = path.join(dir, 'workspaces.json')
    write(file, {
      workspaces: [
        null,
        { ...workspace('keep'), tabIds: ['a', 'a', null, 'b'], pinnedTabIds: ['b', null] }
      ],
      activeWorkspaceId: 'missing',
      tabLayout: 'unknown',
      sidebarWidth: 'bad'
    })
    const bytes = fs.readFileSync(file, 'utf8')
    const store = load('workspace/store')
    const state = store.loadWorkspaceState()
    assert.equal(store.getActiveWorkspace().id, 'default')
    assert.deepEqual(state.workspaces.find((w) => w.id === 'keep').tabIds, ['a', 'b'])
    assert.equal(state.tabLayout, 'horizontal')
    assert.equal(fs.readFileSync(file, 'utf8'), bytes)
    store.switchWorkspace('keep')
    assert.ok(fs.readdirSync(dir).some((name) => name.startsWith('workspaces.json.recovery-')))
  })
  await test('unreadable preference JSON is not overwritten by normal startup', async () => {
    const file = path.join(dir, 'browser-data', 'preferences.json')
    fs.mkdirSync(path.dirname(file))
    fs.writeFileSync(file, '{"partial')
    const settings = load('settings')
    const initial = settings.getPreferences()
    assert.equal(fs.readFileSync(file, 'utf8'), '{"partial')
    settings.updatePreferences({ showBookmarkBar: !initial.showBookmarkBar })
    const backup = fs
      .readdirSync(path.dirname(file))
      .find((name) => name.startsWith('preferences.json.recovery-'))
    assert.ok(backup)
    assert.equal(fs.readFileSync(path.join(path.dirname(file), backup), 'utf8'), '{"partial')
    restart()
    assert.equal(load('settings').getPreferences().showBookmarkBar, !initial.showBookmarkBar)
  })
  await test('preference edits, imports and resets report failed persistence and retain old state', async () => {
    const file = path.join(dir, 'browser-data', 'preferences.json')
    fs.mkdirSync(path.dirname(file))
    write(file, { _schemaVersion: 1, showBookmarkBar: false })
    const settings = load('settings')
    const prefs = settings.getPreferences()
    await withBlockedTarget(file, async () => {
      assert.throws(() => settings.updatePreferences({ showBookmarkBar: true }))
      assert.equal(settings.getPreferences().showBookmarkBar, false)
      const result = await settings.importPreferences(JSON.stringify({ ...prefs, showBookmarkBar: true }))
      assert.equal(result.success, false)
      assert.throws(() => settings.resetPreferences())
      assert.equal(settings.getPreferences().showBookmarkBar, false)
    })
    assert.equal(read(file).showBookmarkBar, false)
    settings.updatePreferences({ showBookmarkBar: true })
    restart()
    assert.equal(load('settings').getPreferences().showBookmarkBar, true)
  })
  await test('portable exports omit AI and proxy credentials; imports retain only matching local credentials', async () => {
    const settings = load('settings')
    await settings.initializeSettings()
    const visible = await settings.updateSettings({
      ai: { baseUrl: 'https://ai.fixture.test/v1', apiKey: 'TEST-LOCAL-AI', model: 'demo' },
      proxy: {
        apiPort: 19090,
        secret: 'TEST-LOCAL-PROXY',
        subscriptionUrl: 'https://proxy.fixture.test/TEST-SUBSCRIPTION'
      },
      adblock: {
        blockHistory: [
          {
            id: 'test',
            url: 'https://site.fixture.test/private-location',
            hostname: 'site.fixture.test',
            resourceType: 'script',
            pageUrl: '',
            pageHostname: '',
            blockedAt: 1
          }
        ]
      }
    })
    assert.equal(visible.ai.apiKey,'')
    assert.equal(visible.proxy.secret,'')
    assert.equal(visible.proxy.subscriptionUrl,'')
    const local=settings.getPreferences()
    const disk=fs.readFileSync(path.join(dir,'browser-data','preferences.json'),'utf8')
    assert.ok(!/TEST-LOCAL|TEST-SUBSCRIPTION/.test(disk))
    const exported = settings.exportPreferences().data
    for (const secret of [
      'TEST-LOCAL-AI',
      'TEST-LOCAL-PROXY',
      'TEST-SUBSCRIPTION',
      'private-location'
    ]) {
      assert.equal(exported.includes(secret), false, 'portable export contains private test data')
    }
    assert.equal((await settings.importPreferences(exported)).success, true)
    assert.equal(settings.getPreferences().ai.apiKey, local.ai.apiKey)
    assert.equal(settings.getPreferences().proxy.secret, local.proxy.secret)
    assert.equal(settings.getPreferences().proxy.subscriptionUrl, local.proxy.subscriptionUrl)
    assert.deepEqual(settings.getPreferences().adblock.blockHistory, local.adblock.blockHistory)
    const changed = JSON.parse(exported)
    changed.ai.baseUrl = 'https://other.fixture.test/'
    changed.proxy.apiPort = 19123
    assert.equal((await settings.importPreferences(JSON.stringify(changed))).success, true)
    assert.equal(settings.getPreferences().ai.apiKey, '')
    assert.equal(settings.getPreferences().proxy.secret, '')
    assert.equal(settings.getPreferences().proxy.subscriptionUrl, '')
    assert.equal((await settings.importPreferences(JSON.stringify(local))).success, true)
    assert.equal(settings.getPreferences().ai.apiKey, local.ai.apiKey)
  })
} finally {
  Module._load = originLoad
  if (origTs) require.extensions['.ts'] = origTs
  else delete require.extensions['.ts']
  if (
    path.dirname(temp) === path.resolve(os.tmpdir()) &&
    path.basename(temp).startsWith('zhi-documents-')
  )
    fs.rmSync(temp, { recursive: true, force: true })
  const report = {
    passed: results.filter((r) => r.ok).length,
    failed: results.filter((r) => !r.ok).length,
    results
  }
  const output = path.join(root, 'tmp-qa-ui', 'notes-workspace')
  fs.mkdirSync(output, { recursive: true })
  fs.writeFileSync(
    path.join(
      output,
      process.argv.includes('--baseline') ? 'storage-before.json' : 'storage-after.json'
    ),
    JSON.stringify(report, null, 2)
  )
  console.log(JSON.stringify(report, null, 2))
  if (report.failed) process.exitCode = 1
}

}
run().catch(error=>{console.error(error);process.exitCode=1})
