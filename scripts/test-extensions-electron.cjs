const assert = require('node:assert/strict')
const crypto = require('node:crypto')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const AdmZip = require('adm-zip')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-extensions-qa-'))
const profile = path.join(temp, 'profile')
const source = path.join(temp, 'user-selected-source')
fs.mkdirSync(source)
fs.mkdirSync(profile)
const {publicKey, privateKey} = crypto.generateKeyPairSync('rsa', {modulusLength:2048})
const key = publicKey.export({type:'spki', format:'der'})
const id = crypto.createHash('sha256').update(key).digest('hex').slice(0,32).split('')
  .map(digit => String.fromCharCode(97+parseInt(digit,16))).join('')
const manifest = version => ({manifest_version:3, name:'Local lifecycle fixture', version, key:key.toString('base64')})
function crx(version) {
  const zip = new AdmZip()
  zip.addFile('manifest.json', Buffer.from(JSON.stringify(manifest(version))))
  zip.addFile('version.txt', Buffer.from(version))
  const body = zip.toBuffer()
  const sig = crypto.sign('RSA-SHA1',body,privateKey)
  assert.ok(crypto.verify('RSA-SHA1',body,publicKey,sig))
  const header = Buffer.alloc(16)
  header.write('Cr24'); header.writeUInt32LE(2,4); header.writeUInt32LE(key.length,8); header.writeUInt32LE(sig.length,12)
  return Buffer.concat([header,key,sig,body])
}
const original = JSON.stringify(manifest('1.0'))
fs.writeFileSync(path.join(source,'manifest.json'), original)
fs.writeFileSync(path.join(source,'owner.txt'), 'user-owned fixture')
const firstCrx = crx('1.0'), secondCrx = crx('2.0')
const packagePath = path.join(temp,'owner.crx')
fs.writeFileSync(packagePath,firstCrx)
const env = {...process.env, NODE_ENV:'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA:'1'}
delete env.ELECTRON_RUN_AS_NODE
delete env.ELECTRON_RENDERER_URL
let app, page
const checks = []
const api = (method, ...args) => page.evaluate(([m,a]) => window.api[m](...a), [method,args])
async function start() {
  app = await _electron.launch({cwd:root, env,args:['--user-data-dir='+profile,process.env.ZHI_QA_MAIN || '.']})
  page = await app.firstWindow()
  await page.waitForFunction(() => !!window.api?.extensionsGetAll)
  assert.equal(path.dirname((await api('getAboutInfo')).userDataPath), profile)
  // Extension manager initializes in deferred startup. Wait for its IPC registration.
  for (let i=0;i<200;i++) {
    try { await api('extensionsGetAll'); return } catch { await new Promise(resolve=>setTimeout(resolve,60)) }
  }
  throw new Error('Extension manager did not initialize')
}
const runtime = () => app.evaluate(({session}, id)=>session.defaultSession.extensions.getExtension(id)?.version || null,id)
const list = async () => (await api('extensionsGetAll')).filter(item => item.id===id)
const manager = async () => {
  await api('openUrl','zhi://extensions',false)
  await page.locator('.ext-page').waitFor()
}
async function dialogs(selected, accept = true) {
  await app.evaluate(({dialog}, [selected,accept]) => {
    dialog.showOpenDialog = async () => ({canceled:!selected,filePaths:selected?[selected]:[]})
    dialog.showMessageBox = async () => ({response:accept?0:1,checkboxChecked:false})
  }, [selected,accept])
}
async function main() {
  await start()
  await dialogs(null)
  assert.equal(await api('extensionsInstallLocal'), null)
  assert.equal(await runtime(),null)
  checks.push('cancel local directory picker leaves Chromium and registry unchanged')

  // Create a real write failure before the first registry save; only the temporary profile is used.
  const registry = path.join(profile,'extension-registry.json')
  assert.equal(fs.existsSync(registry),false)
  fs.mkdirSync(registry)
  await dialogs(source)
  try {
    await assert.rejects(api('extensionsInstallLocal'))
    assert.equal(await runtime(),null,'failed registry write left extension loaded')
  } finally {
    fs.rmdirSync(registry)
  }
  checks.push('registry write failure rolls back the native local load and permits retry')

  await manager()
  await page.getByRole('button',{name:'加载已解压的扩展'}).click()
  await page.locator('.ext-card').filter({hasText:'Local lifecycle fixture'}).waitFor()
  const [installed] = await list()
  assert.equal(installed.id,id)
  assert.equal(await runtime(),'1.0')
  assert.equal((await list())[0].enabled,true)
  const permissions = await api('extensionsGetPermissionsDetail',id)
  assert.deepEqual(permissions.permissions,[])
  assert.deepEqual(permissions.hostPermissions,[])
  checks.push('local install reaches native Chromium and management reports zero permissions')
  await page.locator('.ext-card .ext-switch').click()
  await page.locator('.ext-card.is-disabled').waitFor()
  assert.equal(await runtime(),null)
  assert.equal((await list())[0].enabled,false)
  await app.close(); app=null
  await start()
  assert.equal(await runtime(),null)
  assert.equal((await list())[0].enabled,false)
  await manager()
  await page.locator('.ext-card.is-disabled .ext-switch').click()
  await page.locator('.ext-card:not(.is-disabled)').waitFor()
  assert.equal(await runtime(),'1.0')
  checks.push('disable persists across a real process restart; native re-enable works')
  const newer = JSON.stringify(manifest('1.1'))
  fs.writeFileSync(path.join(source,'manifest.json'),newer)
  await page.getByRole('button',{name:'查看 Local lifecycle fixture 详情'}).click()
  await page.getByRole('button',{name:'重新加载'}).click()
  await page.locator('.ext-card').filter({hasText:'v1.1'}).waitFor()
  assert.equal(await runtime(),'1.1')
  assert.equal((await list())[0].version,'1.1')
  if (process.argv.includes('--capture')) {
    const evidence = path.join(root,'tmp-qa-ui','robustness')
    fs.mkdirSync(evidence,{recursive:true})
    await page.locator('.ext-card').scrollIntoViewIfNeeded()
    await page.screenshot({path:path.join(evidence,'extensions-lifecycle-electron.png')})
  }
  await page.getByRole('button',{name:'卸载扩展',exact:true}).click()
  await page.locator('.ext-card').waitFor({state:'detached'})
  assert.equal(await runtime(),null)
  assert.deepEqual(await list(),[])
  assert.equal(fs.readFileSync(path.join(source,'manifest.json'),'utf8'),newer)
  assert.equal(fs.readFileSync(path.join(source,'owner.txt'),'utf8'),'user-owned fixture')
  checks.push('real local reload applies a new version; uninstall preserves both user-owned source files')

  await dialogs(packagePath,false)
  await assert.rejects(api('extensionsInstallCrxFile'))
  assert.ok(fs.readFileSync(packagePath).equals(firstCrx))
  assert.equal(await runtime(),null)
  checks.push('cancelling the permission dialog leaves signed local CRX bytes intact')
  await dialogs(packagePath,true)
  const packed = await api('extensionsInstallCrxFile')
  assert.equal(await runtime(),'1.0')
  assert.equal(path.dirname(packed.path), path.join(profile,'extensions'))
  assert.ok(fs.existsSync(packed.path))
  await api('extensionsUninstall',id)
  assert.equal(await runtime(),null)
  assert.equal(fs.existsSync(packed.path),false,'managed copy of the local CRX remained after uninstall')
  assert.ok(fs.readFileSync(packagePath).equals(firstCrx))
  checks.push('local CRX uninstall removes only the managed copy and preserves the original package')

  // Only the remote store transport is replaced. No store connection or third-party extension is used.
  await app.evaluate(({net}, [first,second]) => {
    let packages = 0
    net.fetch = async address => {
      const url = new URL(address)
      if(url.hostname !== 'clients2.google.com' || url.pathname !== '/service/update2/crx')
        throw new Error('Unexpected fixture transport request')
      if(url.searchParams.get('response') === 'updatecheck')
        return new Response('<updatecheck status="ok" version="2.0" codebase="https://fixture.invalid/own.crx"/>')
      if(url.searchParams.get('response') !== 'redirect') throw new Error('Unexpected fixture download')
      return new Response(Buffer.from(packages++===0?first:second,'base64'),{headers:{'Content-Type':'application/x-chrome-extension'}})
    }
  }, [firstCrx.toString('base64'),secondCrx.toString('base64')])
  await dialogs(null,true)
  assert.equal((await api('extensionsInstallWebStore',id)).version,'1.0')
  assert.equal(await runtime(),'1.0')
  const candidate = (await api('extensionsCheckUpdates')).find(update=>update.id===id)
  assert.equal(candidate.currentVersion,'1.0'); assert.equal(candidate.availableVersion,'2.0')
  const updated = await api('extensionsApplyUpdate',id)
  assert.equal(updated.id,id); assert.equal(updated.version,'2.0'); assert.equal(await runtime(),'2.0')
  assert.equal(fs.readFileSync(path.join(profile,'extensions',id,'version.txt'),'utf8'),'2.0')
  await api('extensionsUninstall',id)
  assert.equal(await runtime(),null)
  assert.ok(!fs.existsSync(path.join(profile,'extensions',id)))
  assert.ok(fs.readFileSync(packagePath).equals(firstCrx))
  checks.push('fixture transport + real signed package extraction, native v1-to-v2 activation, stable ID and managed uninstall')
}
main().catch(error=>{console.error(error); process.exitCode=1}).finally(async()=>{
  if(app) await app.close()
  if(path.dirname(temp)===path.resolve(os.tmpdir()) && path.basename(temp).startsWith('zhi-extensions-qa-'))
    fs.rmSync(temp,{recursive:true,force:true,maxRetries:4,retryDelay:120})
  console.log(JSON.stringify({passed:checks.length,checks},null,2))
})
