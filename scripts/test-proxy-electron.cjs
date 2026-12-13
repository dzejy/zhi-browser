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
  if (req.url === '/other-group') return res.end(fixture('third').replace('audit-group','new-group'))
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
    assert.ok(!original.includes('isolated-qa'))
    assert.ok(JSON.parse(original).sealed)
    const readVault=async()=>app.evaluate(async({safeStorage},encrypted)=>(await safeStorage.decryptStringAsync(Buffer.from(encrypted,'base64'))).result,JSON.parse(fs.readFileSync(configPath,'utf8')).sealed)
    assert.ok((await readVault()).includes('isolated-qa'))
    const noLeftovers=()=>assert.deepEqual(fs.readdirSync(path.dirname(configPath)).filter(file=>/^runtime-.*yaml$/.test(file)),[])
    noLeftovers()
    results.push('subscription encrypted at rest, native validation file removed')
    results.push('YAML starting with a comment accepted')
    assert.equal((await api('proxyUpdateSubscription', url + '/empty')).success, false)
    assert.equal(fs.readFileSync(configPath, 'utf8'), original)
    results.push('empty response preserves old config')
    assert.equal((await api('proxyUpdateSubscription', url + '/bad')).success, false)
    assert.equal(fs.readFileSync(configPath, 'utf8'), original)
    results.push('stopped core validates staged subscription before replacing the last usable config')
    fs.writeFileSync(configPath,await readVault()) // Simulate a 3.4 installation.
    const on = await api('proxyToggle', true); assert.equal(on.success, true, on.error)
    noLeftovers()
    const migrated=fs.readFileSync(configPath,'utf8')
    assert.ok(!migrated.includes('isolated-qa') && JSON.parse(migrated).sealed)
    results.push('migrated legacy YAML after a successful core launch')
    const route = () => app.evaluate(({ session }) => session.defaultSession.resolveProxy('http://example.invalid'))
    assert.ok((await route()).includes(String(ports[0])))
    assert.ok((await api('proxyStatus')).groups.some(group => group.all.includes('first')))
    results.push('bundled core ready and isolated Electron session uses selected port')
    await api('updateSettings',{personal:{proxyBypass:['example.invalid','*.site.invalid']}})
    assert.equal(await route(),'DIRECT')
    const info=await api('proxyDiagnose','sub.site.invalid')
    assert.equal(info.route,'direct')
    assert.ok(info.ready && info.configured && info.running)
    assert.equal((await api('proxyDiagnose','other.invalid')).route,'proxy')
    assert.ok((await api('incognitoNewTab')).success)
    const privateRoutes=()=>app.evaluate(async({webContents})=>{
      const page=webContents.getAllWebContents().find(p=>!p.session.isPersistent()&&p.getType()!=='devtools')
      return Promise.all(['example.invalid','other.invalid'].map(domain=>page.session.resolveProxy('https://'+domain)))
    })
    const [direct,proxied]=await privateRoutes()
    assert.equal(direct,'DIRECT')
    assert.ok(proxied.includes(String(ports[0])))
    await api('updateSettings',{personal:{proxyBypass:[]}})
    assert.ok((await privateRoutes())[0].includes(String(ports[0])))
    results.push('routing diagnosis and updated bypass list cover normal and private partitions')
    const policies=async()=>{
      const res=await fetch('http://127.0.0.1:'+ports[1]+'/rules',{headers:{Authorization:'Bearer isolated-qa'}})
      assert.equal(res.status,200)
      return (await res.json()).rules.map(r=>[r.type,r.payload,r.proxy])
    }
    const baseline=await policies()
    const item=(id,match,value)=>({kind:'route',enabled:true,id,match,value})
    const book={version:1,paused:false,items:[item('single','news.host.invalid','audit-group'),item('family','*.host.invalid','DIRECT'),
      item('ip','192.0.2.34','REJECT')]}
    await api('rulesSave',book)
    const expected=await policies()
    assert.deepEqual(expected.slice(0,3),[['Domain','news.host.invalid','audit-group'],['DomainSuffix','host.invalid','DIRECT'],['IPCIDR','192.0.2.34/32','REJECT']])
    assert.deepEqual(expected.slice(3),baseline)
    assert.equal((await api('proxyDiagnose','news.host.invalid')).policy,'audit-group')
    assert.equal((await api('proxyDiagnose','sub.host.invalid')).policy,'DIRECT')
    assert.equal((await api('proxyDiagnose','192.0.2.34')).policy,'REJECT')
    assert.ok(!(await readVault()).includes('news.host.invalid'))
    await api('rulesSave',{...book,paused:true})
    assert.deepEqual(await policies(),baseline)
    await api('rulesSave',book)
    assert.deepEqual(await policies(),expected)
    for(const invalid of [item('x','*','DIRECT'),item('x','invalid','DIRECT,REJECT'),item('x','news.invalid','unknown-group')]){
      await assert.rejects(()=>api('rulesSave',{...book,items:[invalid]}))
      assert.deepEqual((await api('rulesList')).book,book)
      assert.deepEqual(await policies(),expected)
    }
    assert.equal((await api('proxyUpdateSubscription',url+'/other-group')).success,false)
    assert.deepEqual(await policies(),expected)
    results.push('prioritized site, suffix and IPv4 policies reach real core, pause cleanly and reject missing groups')
    const ruleFile=path.join(profile,'browser-data','personal-rules.json')
    fs.renameSync(ruleFile,ruleFile+'.saved')
    fs.mkdirSync(ruleFile)
    try{
      await assert.rejects(()=>api('rulesSave',{...book,paused:true}))
      assert.deepEqual(await policies(),expected)
      assert.deepEqual((await api('rulesList')).book,book)
      noLeftovers()
      results.push('failed personal rule write restores live proxies and leaves metadata unchanged')
    }finally{fs.rmdirSync(ruleFile);fs.renameSync(ruleFile+'.saved',ruleFile)}
    const bad = await api('proxyUpdateSubscription', url + '/bad')
    assert.equal(bad.success, false); assert.equal(fs.readFileSync(configPath,'utf8'),migrated)
    assert.ok((await api('proxyStatus')).groups.some(group => group.all.includes('first')))
    results.push('core rejects unusable subscription without losing active or persisted config')
    const next = await api('proxyUpdateSubscription', url + '/second')
    assert.equal(next.success, true, next.error)
    assert.ok((await api('proxyStatus')).groups.some(group => group.all.includes('second')))
    assert.ok((await readVault()).includes('second'))
    noLeftovers()
    assert.deepEqual(await policies(),expected)
    assert.ok(!(await readVault()).includes('news.host.invalid'))
    const prefFile=path.join(profile,'browser-data','preferences.json')
    fs.renameSync(prefFile,prefFile+'.saved')
    fs.mkdirSync(prefFile)
    try {
      assert.equal((await api('proxyUpdateSubscription',url+'/first')).success,false)
      assert.ok((await readVault()).includes('second'))
      assert.ok((await api('proxyStatus')).groups.some(group=>group.all.includes('second')))
      noLeftovers()
      results.push('failed preference write rolls back live and encrypted configuration')
    } finally {fs.rmdirSync(prefFile);fs.renameSync(prefFile+'.saved',prefFile)}
    results.push('base64 subscription reloads live, same session and new node')
    assert.equal((await api('proxyToggle', false)).success, true)
    assert.equal(await route(), 'DIRECT')
    assert.equal((await api('proxyToggle',true)).success,true)
    assert.deepEqual(await policies(),expected)
    await api('rulesSave',{...book,items:[]})
    assert.deepEqual(await policies(),baseline)
    assert.equal((await api('proxyToggle',false)).success,true)
    results.push('subscription refresh and full restart reapply exactly one copy of each rule')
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
