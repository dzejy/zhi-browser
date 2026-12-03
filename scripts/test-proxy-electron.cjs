// Exercise the bundled core only with a disposable data directory and loopback-only fixtures.
// Run: node scripts/test-proxy-electron.cjs (after npm run build).
const assert = require('node:assert/strict')
const fs = require('node:fs')
const http = require('node:http')
const net = require('node:net')
const os = require('node:os')
const path = require('node:path')
const { once } = require('node:events')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-proxy-qa-'))
const profile = path.join(tmp, 'profile')
const runtime = path.join(tmp, 'app')
fs.mkdirSync(profile)
fs.mkdirSync(path.join(runtime, 'resources'), { recursive: true })
const entry = path.resolve(process.env.ZHI_QA_MAIN || path.join(root, 'out/main/index.js'))
fs.writeFileSync(path.join(runtime, 'package.json'), JSON.stringify({ name: 'proxy-qa', main: 'entry.cjs' }))
fs.writeFileSync(path.join(runtime, 'entry.cjs'), 'require(' + JSON.stringify(entry) + ')')
fs.copyFileSync(path.join(root, 'resources/mihomo.exe'), path.join(runtime, 'resources/mihomo.exe'))

const fixture = name => [
  '# an ordinary YAML subscription may start with a comment',
  'dns: {enable: false}', 'tun: {enable: false}', 'geo-auto-update: false', 'ipv6: false',
  'proxies:', '  - {name: ' + name + ', type: http, server: 127.0.0.1, port: 1}',
  'proxy-groups:', '  - {name: audit-group, type: select, proxies: [' + name + ']}',
  "rules: ['MATCH,REJECT']"
].join('\n')
const server = http.createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/plain' })
  if (req.url === '/empty') return res.end(' ')
  if (req.url === '/bad') return res.end('proxies: [{name: invalid, type: nonexistent-provider-type}]')
  if (req.url === '/second') return res.end(Buffer.from(fixture('second')).toString('base64'))
  res.end(fixture('first'))
})
async function tempPort() {
  const s = net.createServer()
  s.listen(0, '127.0.0.1')
  await once(s, 'listening')
  const port = s.address().port
  await new Promise(resolve => s.close(resolve))
  return port
}
const results = []
async function main() {
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const url = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1', NODE_ENV: 'production' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  const app = await _electron.launch({ cwd: root, env, args: ['--user-data-dir=' + profile, runtime] })
  try {
    const page = await app.firstWindow()
    await page.waitForFunction(() => !!window.api?.proxyToggle)
    assert.equal(path.dirname((await page.evaluate(() => window.api.getAboutInfo())).userDataPath), profile)
    const api = (key, val) => page.evaluate(([k,v]) => window.api[k](v), [key, val])
    const ports = await Promise.all([tempPort(), tempPort()])
    const proxyInfo = { enabled: false, autoStart: false, mixedPort: ports[0], apiPort: ports[1], secret: 'isolated-qa' }
    await api('updateSettings', { proxy: proxyInfo })
    const first = await api('proxyUpdateSubscription', url + '/first')
    assert.equal(first.success, true, first.error); assert.equal(first.nodeCount, 1)
    const configPath = path.join(profile, 'proxy', 'config.yaml')
    const original = fs.readFileSync(configPath, 'utf8')
    assert.ok(original.includes('isolated-qa'))
    results.push('YAML starting with a comment accepted')
    assert.equal((await api('proxyUpdateSubscription', url + '/empty')).success, false)
    assert.equal(fs.readFileSync(configPath, 'utf8'), original)
    results.push('empty response preserves old config')
    assert.equal((await api('proxyUpdateSubscription', url + '/bad')).success, false)
    assert.equal(fs.readFileSync(configPath, 'utf8'), original)
    results.push('stopped core validates staged subscription before replacing the last usable config')
    const on = await api('proxyToggle', true); assert.equal(on.success, true, on.error)
    const route = () => app.evaluate(({ session }) => session.defaultSession.resolveProxy('http://example.invalid'))
    assert.ok((await route()).includes(String(ports[0])))
    assert.ok((await api('proxyStatus')).groups.some(group => group.all.includes('first')))
    results.push('bundled core ready and isolated Electron session uses selected port')
    const bad = await api('proxyUpdateSubscription', url + '/bad')
    assert.equal(bad.success, false); assert.equal(fs.readFileSync(configPath, 'utf8'), original)
    assert.ok((await api('proxyStatus')).groups.some(group => group.all.includes('first')))
    results.push('core rejects unusable subscription without losing active or persisted config')
    const next = await api('proxyUpdateSubscription', url + '/second')
    assert.equal(next.success, true, next.error)
    assert.ok((await api('proxyStatus')).groups.some(group => group.all.includes('second')))
    assert.ok(fs.readFileSync(configPath,'utf8').includes('second'))
    results.push('base64 subscription reloads live, same session and new node')
    assert.equal((await api('proxyToggle', false)).success, true)
    assert.equal(await route(), 'DIRECT')
    const toggles = await page.evaluate(() => Promise.all([window.api.proxyToggle(true),window.api.proxyToggle(false)]))
    assert.ok(toggles.every(t => t.success), JSON.stringify(toggles))
    const status = await api('proxyStatus')
    assert.equal(status.enabled, false); assert.equal(status.running, false); assert.equal(await route(),'DIRECT')
    results.push('rapid enable then disable leaves core stopped and session DIRECT')
  } finally { await app.close() }
}
main().catch(error => { console.error(error); process.exitCode=1 }).finally(() => {
  server.close(); server.closeAllConnections()
  if(path.dirname(tmp) === path.resolve(os.tmpdir()) && path.basename(tmp).startsWith('zhi-proxy-qa-')) fs.rmSync(tmp,{recursive:true,force:true,maxRetries:8,retryDelay:150})
  console.log(JSON.stringify({passed:results.length, results},null,2))
})
