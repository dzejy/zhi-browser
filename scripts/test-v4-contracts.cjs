const path = require('node:path')
const fs = require('node:fs')
const ts = require('typescript')
const assert = require('node:assert/strict')
const { artifactDir } = require('./qa/harness.cjs')
const { verify } = require('./qa/channel-schema.cjs')
// Only this test process compiles modules from the checkout.
require.extensions['.ts'] = (module, file) => {
  const result = ts.transpileModule(fs.readFileSync(file, 'utf8'), {
    fileName: file,
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS }
  })
  module._compile(result.outputText, file)
}
const { emptyState, changes, applyChanges } = require('../src/shared/browser-delta.ts')
const { fitPanels, fitSidebar } = require('../src/shared/uiScale.ts')
const { TOOL_CAPABILITIES, bridgeFor } = require('../src/shared/tool-capabilities.ts')
const { invokeChannels, sendChannels } = require('../src/shared/ipc-schema.ts')
const { descriptors, validArguments } = require('../src/shared/ipc-validation.ts')
const { cleanAddress, normalizePersonalization } = require('../src/shared/personalization.ts')
const checks = []
const ok = (m) => {
  checks.push(m)
  console.log('PASS', m)
}
const { calls, registrations, methods, declarations, events } = verify()
const keys = new Set(registrations.map((r) => r.channel))
assert.equal(keys.size, registrations.length, 'duplicate channel registration')
assert.deepEqual([...methods].sort(), [...declarations].sort(), 'preload and exposed type mismatch')
for (const row of registrations) {
  if (row.call.startsWith('ipcMain.'))
    assert.ok(
      row.checks.length,
      'no sender gate in ' + row.name + ':' + row.line + ' ' + row.channel
    )
}
for (const row of calls) {
  const target = registrations.find((r) => r.channel === row.channel)
  assert.equal(target?.kind, row.kind, row.channel + ' does not have a matching handler')
  const spec = descriptors[row.channel]
  assert.ok(
    row.argc <= spec.length && row.argc >= spec.filter((s) => !s.endsWith('?')).length,
    row.channel + ' arity'
  )
}
const incoming = new Set(calls.map((r) => r.channel))
const legacy = registrations
  .filter((r) => !incoming.has(r.channel))
  .map((r) => r.channel)
  .sort()
assert.deepEqual(legacy, [
  'download:open-file',
  'download:show-in-folder',
  'reader:extract',
  'splitView:onSwap',
  'translate:text'
])
ok(
  methods.length +
    ' exposed methods and ' +
    incoming.size +
    ' unique requests match ' +
    keys.size +
    ' main registrations, with five legacy-only entries'
)
const dummy = Object.fromEntries(methods.map((m) => [m, () => {}]))
for (const [role, channels] of Object.entries(TOOL_CAPABILITIES)) {
  const exposed = bridgeFor(dummy, role)
  assert.deepEqual(Object.keys(exposed).sort(), Object.keys(channels).sort())
  for (const [method, channel] of Object.entries(channels)) {
    assert.ok(typeof exposed[method] === 'function', method + ' missing')
    assert.ok(
      [...calls, ...events].some((c) => c.channel === channel && c.method === method),
      role + ' ' + method + ' ' + channel
    )
  }
  for (const unsafe of [
    'getSettings',
    'passwordsGetAll',
    'passwordsShow',
    'getHistory',
    'updateSettings',
    'aiResearch',
    'rulesImport'
  ]) {
    assert.ok(!Object.hasOwn(exposed, unsafe), role + ' exposed ' + unsafe)
  }
}
for (const key of [null, undefined, '', 'data:', 'web', 'constructor', '__proto__'])
  assert.deepEqual(bridgeFor(dummy, key), {})
ok('Tool allowlists match their preload methods, unknown roles get no commands')
let negatives = 0
const sample = {
  string: 'x',
  number: 1,
  boolean: true,
  strings: ['x', 'y'],
  records: [{}],
  record: { tabId: 't', url: 'https://example.org/', pageTop: 0, uiViewHeight: 0, label: 'test' }
}
for (const [channel, spec] of Object.entries(descriptors)) {
  const args = spec.map((s) => sample[s.replace('?', '')])
  assert.ok(validArguments(channel, args), channel + ' valid shape')
  assert.ok(!validArguments(channel, [...args, null]), channel + ' extra argument')
  negatives++
  for (let i = 0; i < args.length; i++) {
    for (const bad of [null, NaN, () => {}, Symbol('x'), undefined]) {
      const broken = [...args]
      broken[i] = bad
      if (bad === undefined && spec[i].endsWith('?'))
        assert.ok(validArguments(channel, broken), channel)
      else {
        assert.ok(!validArguments(channel, broken), channel + ' invalid position ' + i)
        negatives++
      }
    }
  }
}
for (const [channel, args] of [
  ['constructor', []],
  ['unknown', []],
  ['tab:create', [{ url: 9 }]],
  ['tab:load-url', [{ url: 1 }]],
  ['history:delete', [['ok', 42]]],
  ['quick-note:flush-before-close', [[null]]],
  ['settings:update', [JSON.parse('{"__proto__": {}}')]]
]) {
  assert.ok(!validArguments(channel, args))
  negatives++
}
ok(negatives + ' malformed wire payloads rejected, with every optional argument checked')
let seed = 0x1243ba10
const rand = (n) => {
  seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
  return seed % n
}
let state = structuredClone(emptyState),
  replica = structuredClone(emptyState),
  serial = 0,
  patches = 0
for (let i = 0; i < 12000; i++) {
  const next = structuredClone(state)
  const target = rand(3) !== 0 ? next.tabs : next.downloads
  const at = rand(Math.max(target.length, 1))
  switch (rand(9)) {
    case 0:
    case 1:
      if (target.length < 100)
        target.splice(at, 0, { id: 'id-' + serial++, title: '标题 ' + i, flag: false })
      break
    case 2:
      target.splice(at, 1)
      break
    case 3:
      if (target.length) target[at].flag = !target[at].flag
      break
    case 4:
      if (target.length > 1) target.splice(rand(target.length), 0, ...target.splice(at, 1))
      break
    case 5:
      next.recentlyClosed = [
        { id: String(i), url: 'https://example.org/' + i },
        ...next.recentlyClosed.slice(0, 9)
      ]
      break
    case 6:
      next.findState = rand(3) ? { count: rand(56), active: rand(4) } : null
      break
    case 7:
      if (target.length) target[at].title = '雪线 ' + i
      break
  }
  next.activeTabId = next.tabs[rand(next.tabs.length || 1)]?.id || ''
  const delta = changes(state, next)
  if (delta) {
    patches++
    assert.equal(delta.revision, state.revision + 1)
    if (delta.tabs?.changed.length) assert.ok(delta.tabs.changed.length <= 1, 'sent unchanged tabs')
    if (delta.downloads?.changed.length)
      assert.ok(delta.downloads.changed.length <= 1, 'sent unchanged downloads')
    next.revision = delta.revision
    replica = applyChanges(replica, structuredClone(delta))
  }
  assert.deepEqual(replica, next, 'replica drift at ' + i)
  assert.equal(changes(next, structuredClone(next)), null, 'identical snapshot emitted at ' + i)
  state = next
}
ok(
  '12,000 randomized tab, download, recently closed and find-state transitions reconstruct an exact replica'
)
let layouts = 0
for (const w of [600, 601, 759, 760, 819, 820, 900, 1024, 1200, 1280, 1800, 2560])
  for (const rail of [0, 48])
    for (const width of [0, 48, 180, 340])
      for (const dock of [true, false])
        for (const tabSide of ['left', 'right'])
          for (const panelSide of ['left', 'right'])
            for (const webPanel of [0, 200, 360, 600])
              for (const panel of [340, 400, 620, 900]) {
                const verticalTabs = width ? fitSidebar(w, width) : 0
                const layout = {
                  width: w,
                  rail,
                  verticalTabs,
                  tabSide,
                  webPanel,
                  panel,
                  panelSide,
                  dock
                }
                const { webX, webWidth, panelX, panelWidth, pageX, pageWidth, docked } =
                  fitPanels(layout)
                const min = rail + (tabSide === 'left' ? verticalTabs : 0)
                const max = w - (tabSide === 'right' ? verticalTabs : 0)
                assert.ok(webX === min && webWidth <= webPanel)
                assert.ok(panelX >= min && panelX + panelWidth <= max && panelWidth >= 340)
                assert.ok(pageX >= webX + webWidth && pageWidth >= 300 && pageX + pageWidth <= max)
                if (docked) {
                  assert.ok(dock && pageWidth >= 320)
                  assert.ok(pageX + pageWidth <= panelX || pageX >= panelX + panelWidth)
                }
                layouts++
              }
ok(layouts + ' native panel layouts keep tabs, page and pinned tools inside their usable bounds')
for (const raw of [
  null,
  [],
  42,
  { layout: null },
  {
    layout: { tabHeight: -200, pins: [1, false, 'fake', 'ai'], addressWidth: 1e20 },
    menu: ['__proto__']
  },
  'bad'
]) {
  const p = normalizePersonalization(raw)
  assert.equal(typeof p.layout.quickSearch, 'boolean')
  assert.ok(p.layout.addressWidth >= 0 && p.layout.addressWidth <= 1600)
  assert.deepEqual(normalizePersonalization(p), p)
}
for (const url of [
  'https://example.org/?a=3&sig=a&utm_medium=keep',
  'https://example.org/?X-Amz-Signature=abc&utm_source=test',
  'file:///C:/a.pdf',
  'zhi://settings'
]) {
  assert.equal(cleanAddress(url), url)
}
ok('Malformed preferences normalize idempotently, signed and internal URLs stay unchanged')
const { diagnosticCode } = require('../src/shared/diagnostics.ts')
const leaked =
  'https://example.org/?token=qa-PRIVATE C:\\Users\\qa\\sensitive.pdf Bearer fake-api-key'
assert.equal(diagnosticCode(new Error(leaked)), 'FAILED')
assert.equal(diagnosticCode(Object.assign(new Error(leaked), { code: leaked })), 'FAILED')
assert.equal(diagnosticCode(Object.assign(new Error(leaked), { code: 'ENOSPC' })), 'ENOSPC')
assert.equal(
  diagnosticCode({
    get code() {
      throw new Error(leaked)
    }
  }),
  'FAILED'
)
let reads = 0
assert.equal(
  diagnosticCode({
    get code() {
      return ++reads === 1 ? 'ENOENT' : leaked
    }
  }),
  'ENOENT'
)
assert.equal(reads, 1)
assert.equal(diagnosticCode(new SyntaxError(leaked)), 'PARSE')
ok(
  'Diagnostics never echo a URL, credential, message or path, including unexpected and throwing error code getters'
)
const summary = {
  methods: methods.length,
  registrations: keys.size,
  requests: incoming.size,
  legacy,
  invoke: Object.keys(invokeChannels).length,
  send: Object.keys(sendChannels).length,
  negatives,
  layouts,
  mutations: 12000,
  patches,
  checks
}
fs.writeFileSync(path.join(artifactDir, 'contracts.json'), JSON.stringify(summary, null, 2))
