// All Electron runs use disposable profiles. A test failure is recorded and
// does not prevent exercising the remaining features.
const assert = require('node:assert/strict')
const { spawn } = require('node:child_process')
const { createHash } = require('node:crypto')
const path = require('node:path')
const fs = require('node:fs')
const root = path.resolve(__dirname, '../..')
const mode = process.argv[2] || 'smoke'
const legacy = [
  'test-bookmarks-private-ui',
  'test-browsing-controls',
  'test-chrome-upgrade',
  'test-download-ui-electron',
  'test-downloads-electron',
  'test-extensions-electron',
  'test-input-assist-electron',
  'test-library-panel-lifecycle',
  'test-library-ui',
  'test-newtab-electron',
  'test-notes-workspace-ui',
  'test-page-display',
  'test-password-storage',
  'test-popup-flows-electron',
  'test-proxy-electron',
  'test-robustness',
  'test-screenshots-electron',
  'test-settings-contrast',
  'test-sidebar-layout',
  'test-userscripts-electron',
  'verify-project-surfaces',
  'verify-reading-flows',
  'verify-tab-lifecycle',
  'test-notes-workspace',
  'test-dev-entry-electron'
]
const v4 = fs
  .readdirSync(path.join(root, 'scripts'))
  .filter((f) => /^test-v4-.*\.cjs$/.test(f))
  .map((f) => f.slice(0, -4))
  .sort()
const source = v4.filter(
  (n) => !['test-v4-soak', 'test-v4-performance', 'test-v4-visual'].includes(n)
)
const packaged = source.filter(
  (n) => !['test-v4-core', 'test-v4-storage', 'test-v4-contracts'].includes(n)
)
const profiles = {
  smoke: [
    'test-v4-contracts',
    'test-v4-core',
    'test-v4-session',
    'test-v4-isolation',
    'test-v4-storage',
    'test-v4-settings'
  ],
  legacy,
  source,
  full: [...legacy, ...source, 'test-v4-performance', 'test-v4-visual'],
  packaged,
  matrix: ['test-v4-visual'],
  performance: ['test-v4-performance'],
  soak: ['test-v4-soak']
}
assert(Object.hasOwn(profiles, mode), 'Unknown QA mode')
const suite = profiles[mode]
const env = { ...process.env }
delete env.ZHI_QA_KEEP_PROFILE
delete env.ZHI_QA_ELECTRON_EXE
delete env.ELECTRON_RUN_AS_NODE
delete env.ELECTRON_RENDERER_URL
if (['smoke', 'legacy', 'source', 'full'].includes(mode)) delete env.ZHI_QA_BINARY
const packagedMode = mode === 'packaged' || mode === 'soak'
if (packagedMode && !env.ZHI_QA_BINARY) {
  env.ZHI_QA_BINARY = path.join(root, 'dist', 'win-unpacked', 'zhi-browser.exe')
}
if (env.ZHI_QA_BINARY) {
  env.ZHI_QA_BINARY = path.resolve(env.ZHI_QA_BINARY)
  assert(fs.existsSync(env.ZHI_QA_BINARY), 'No packaged application at ZHI_QA_BINARY')
} else {
  assert(
    fs.existsSync(path.join(root, 'out/main/history-worker.js')),
    'A production build is required'
  )
}
const out = path.resolve(
  env.ZHI_QA_OUTPUT || path.join(root, 'tmp/v4/runs', mode + '-' + Date.now())
)
fs.mkdirSync(out, { recursive: true })
env.ZHI_QA_OUTPUT = out
const reportFile = path.join(out, 'suite-' + mode + '.json')
assert(
  !fs.existsSync(reportFile),
  'Choose a clean output directory to keep previous evidence intact'
)
function digest(file) {
  return createHash('sha256').update(fs.readFileSync(file)).digest('hex')
}
const hash = () =>
  env.ZHI_QA_BINARY
    ? {
        exe: digest(env.ZHI_QA_BINARY),
        asar: digest(path.join(path.dirname(env.ZHI_QA_BINARY), 'resources/app.asar'))
      }
    : {
        main: digest(path.join(root, 'out/main/index.js')),
        worker: digest(path.join(root, 'out/main/history-worker.js')),
        preload: digest(path.join(root, 'out/preload/index.js')),
        renderer: digest(path.join(root, 'out/renderer/index.html'))
      }
const report = {
  mode,
  app: require('../../package.json').version,
  runtime: process.version,
  platform: process.platform + '-' + process.arch,
  startedAt: new Date().toISOString(),
  packaged: !!env.ZHI_QA_BINARY,
  digest: hash(),
  total: suite.length,
  results: [],
  complete: false
}
function save() {
  fs.writeFileSync(reportFile, JSON.stringify(report, null, 2))
}
async function run(name) {
  const start = performance.now()
  const file = path.join(root, 'scripts', name + '.cjs')
  const log = path.join(out, name + '.log')
  const output = fs.openSync(log, 'w')
  let timeout = false
  const maxMinutes =
    name === 'test-v4-soak'
      ? 500
      : name === 'test-v4-visual'
        ? 45
        : name === 'test-v4-performance'
          ? 18
          : 7
  const processResult = await new Promise((resolve) => {
    const child = spawn(process.execPath, [file], {
      cwd: root,
      env,
      windowsHide: true,
      stdio: ['ignore', output, output]
    })
    const timer = setTimeout(() => {
      timeout = true
      if (child.exitCode === null) child.kill()
    }, maxMinutes * 60000)
    child.once('error', (error) => {
      clearTimeout(timer)
      resolve({ code: 1, error: error.code })
    })
    child.once('exit', (code, signal) => {
      clearTimeout(timer)
      resolve({ code, signal })
    })
  })
  fs.closeSync(output)
  const result = {
    name,
    ...processResult,
    timeout,
    passed: processResult.code === 0 && !timeout,
    seconds: +((performance.now() - start) / 1000).toFixed(2)
  }
  report.results.push(result)
  save()
  console.log(
    result.passed ? 'PASS' : 'FAIL',
    name,
    result.seconds + 's',
    report.results.length + '/' + suite.length
  )
  if (!result.passed) process.exitCode = 1
}
async function main() {
  console.log('Evidence', out)
  save()
  for (const name of suite) await run(name)
  assert.deepEqual(hash(), report.digest, 'build changed during QA')
  report.finishedAt = new Date().toISOString()
  report.passed = report.results.filter((r) => r.passed).length
  report.complete = true
  save()
  console.log('Completed', report.passed + '/' + report.total, mode)
}
main().catch((e) => {
  console.error(e)
  process.exitCode = 1
})
