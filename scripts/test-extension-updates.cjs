// Run with: node scripts/test-robustness.cjs --extension-updates [--baseline]
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const AdmZip = require('adm-zip')

// Exercise the real registry, package extraction and on-disk upgrade. Replace
// the store and native Electron loader to inject failures at the public API.
module.exports = async function checkExtensionUpdates({ loader, fixture, test, deferred }) {
  const id = 'a'.repeat(32)
  const storeId = 'b'.repeat(32)
  const manifest = (version, permissions = []) => ({
    name: 'Fixture extension', version, manifest_version: 3, permissions
  })
  const readVersion = (dir) => JSON.parse(fs.readFileSync(path.join(dir, 'manifest.json'))).version

  function setup(name, { enabled = true, damagedRegistry = false } = {}) {
    const profile = fixture('update-' + name)
    const managedRoot = path.join(profile, 'extensions')
    const original = path.join(managedRoot, storeId)
    fs.mkdirSync(original, { recursive: true })
    fs.writeFileSync(path.join(original, 'manifest.json'), JSON.stringify(manifest('1.0')))
    fs.writeFileSync(path.join(original, 'old-only.txt'), 'old asset')
    const entry = { id, path: original, enabled, source: 'webstore', installedAt: 17 }
    const registryFile = path.join(profile, 'extension-registry.json')
    fs.writeFileSync(registryFile, JSON.stringify(damagedRegistry ? [null, 7, {}, entry] : [entry]))
    const state = { failLoad: false, failSave: false, consent: true, permissions: [], gate: null, loads: [], downloads: [] }
    const nativeExtension = (dir) => {
      const data = JSON.parse(fs.readFileSync(path.join(dir, 'manifest.json')))
      return { id, name: data.name, path: dir, version: data.version, manifest: data, url: 'chrome-extension://' + id + '/' }
    }
    const running = new Map(enabled ? [[id, nativeExtension(original)]] : [])
    const extensions = {
      getAllExtensions: () => [...running.values()],
      removeExtension: (extensionId) => running.delete(extensionId),
      loadExtension: async (dir) => {
        const ext = nativeExtension(dir)
        state.loads.push(ext.version)
        if (state.failLoad && ext.version === '2.0') throw new Error('injected load failure')
        running.set(id, ext)
        return ext
      }
    }
    const fakeFs = { ...fs, writeFileSync: (file, ...args) => {
      if (!state.failSave) return fs.writeFileSync(file, ...args)
      fs.writeFileSync(file, '[')
      throw new Error('injected partial registry write')
    } }
    const net = { fetch: async (url) => {
      const updateRequest = new URL(url).searchParams.get('x')
      const requested = new URLSearchParams(updateRequest).get('id')
      return new Response(requested === storeId
        ? '<updatecheck status="ok" version="2.0" codebase="https://store.test/update"/>'
        : '<updatecheck status="noupdate"/>')
    } }
    const load = loader({ electron: { app: { getPath: () => profile }, net, session: { defaultSession: { extensions } } },
      fs: fakeFs, 'node:fs': fakeFs, '../bookmarks': {}, '../history': {}, '../themes': {}, '../settings': {},
      './permission-prompt': { confirmExtensionInstall: async () => state.consent }
    })
    const { ExtensionRegistry } = load('src/main/extensions/registry.ts')
    const { ExtensionSystem } = load('src/main/extensions/index.ts')
    const system = new ExtensionSystem()
    system.installer.downloadCrx = async (requestedId) => {
      state.downloads.push(requestedId)
      if (state.gate) await state.gate.promise
      const zip = new AdmZip()
      zip.addFile('manifest.json', Buffer.from(JSON.stringify(manifest('2.0', state.permissions))))
      zip.addFile('new-only.txt', Buffer.from('new asset'))
      const header = Buffer.alloc(12)
      header.write('Cr24')
      header.writeUInt32LE(3, 4)
      const file = path.join(managedRoot, id + '.crx')
      fs.writeFileSync(file, Buffer.concat([header, zip.toBuffer()]))
      return file
    }
    function persisted() { return new ExtensionRegistry().get(id) }
    function assertOldVersion() {
      assert.deepEqual(persisted(), entry)
      assert.equal(readVersion(original), '1.0')
      assert.equal(fs.readFileSync(path.join(original, 'old-only.txt'), 'utf8'), 'old asset')
      assert.equal(fs.existsSync(path.join(original, 'new-only.txt')), false)
      assert.equal(running.get(id)?.version, enabled ? '1.0' : undefined)
    }
    return { state, running, original, profile, entry, registryFile, ExtensionRegistry, persisted, system, assertOldVersion }
  }

  await test('store update keeps runtime ID and installation location on success', async () => {
    const { system, state, running, original, entry, persisted } = setup('success')
    const [candidate] = await system.checkUpdates()
    assert.ok(candidate, 'checkUpdates should query the original store ID')
    assert.equal(candidate.id, id, 'public update actions use the running Electron ID')
    const info = await system.applyUpdate(candidate.id)
    assert.equal(info.version, '2.0')
    assert.equal(info.id, id)
    assert.deepEqual(state.downloads, [storeId])
    assert.equal(running.get(id).path, original)
    assert.deepEqual(persisted(), entry)
    assert.equal(readVersion(original), '2.0')
    assert.equal(fs.existsSync(path.join(original, 'old-only.txt')), false)
    assert.equal(fs.readFileSync(path.join(original, 'new-only.txt'), 'utf8'), 'new asset')
  })
  await test('a rejected native load restores old files and runtime, then retry succeeds', async () => {
    const { system, state, original, assertOldVersion } = setup('load-failure')
    state.failLoad = true
    await assert.rejects(system.applyUpdate(id), /injected load failure/)
    assertOldVersion()
    state.failLoad = false
    assert.equal((await system.applyUpdate(id)).version, '2.0')
    assert.equal(readVersion(original), '2.0')
  })
  await test('declining changed permissions leaves old version available for retry', async () => {
    const { system, state, assertOldVersion } = setup('cancel')
    state.permissions = ['storage']
    state.consent = false
    await assert.rejects(system.applyUpdate(id))
    assertOldVersion()
    assert.deepEqual(state.loads, [])
    state.consent = true
    assert.equal((await system.applyUpdate(id)).version, '2.0')
  })
  await test('disabled extension updates on disk without starting extension code', async () => {
    const { system, state, running, original, persisted } = setup('disabled', { enabled: false })
    const info = await system.applyUpdate(id)
    assert.equal(info.enabled, false)
    assert.equal(readVersion(original), '2.0')
    assert.equal(persisted().enabled, false)
    assert.equal(running.size, 0)
    assert.deepEqual(state.loads, [])
    await system.enable(id)
    assert.equal(running.get(id).version, '2.0')
  })
  await test('concurrent update and uninstall cannot change the in-progress installation', async () => {
    const { system, state, persisted } = setup('concurrent')
    const gate = state.gate = deferred()
    const updating = system.applyUpdate(id)
    try {
      assert.throws(() => system.uninstall(id))
    } finally {
      gate.resolve()
      await updating
    }
    assert.ok(persisted())
    assert.equal(system.getAllInfo()[0].version, '2.0')
  })
  await test('first enable after an unusable disabled update restores and loads the previous version', async () => {
    const { system, state, running, original, persisted } = setup('first-enable', { enabled: false })
    await system.applyUpdate(id)
    state.failLoad = true
    await system.enable(id)
    assert.deepEqual(state.loads, ['2.0', '1.0'])
    assert.equal(readVersion(original), '1.0')
    assert.equal(persisted().enabled, true)
    assert.equal(running.get(id).version, '1.0')
    state.failLoad = false
    assert.equal((await system.applyUpdate(id)).version, '2.0')
  })
  await test('partial registry write leaves disk and live registry intact, including after restart', () => {
    const { state, entry, profile, persisted, ExtensionRegistry } = setup('registry-failure')
    const registry = new ExtensionRegistry()
    state.failSave = true
    assert.throws(() => registry.remove(id))
    assert.deepEqual(registry.get(id), entry)
    assert.deepEqual(persisted(), entry)
    assert.equal(fs.readdirSync(profile).some((name) => name.endsWith('.tmp')), false)
    state.failSave = false
    registry.setEnabled(id, false)
    assert.equal(persisted().enabled, false)
  })
  await test('malformed registry rows do not hide a valid extension after restart', () => {
    const { entry, ExtensionRegistry } = setup('registry-restart', { damagedRegistry: true })
    const registry = new ExtensionRegistry()
    assert.deepEqual(registry.getEnabled(), [entry])
    assert.deepEqual(registry.getAll(), [entry])
  })
}
