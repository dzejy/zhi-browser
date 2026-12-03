const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const os = require('node:os')
const http = require('node:http')
const { once } = require('node:events')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-input-assist-'))
const output = path.join(root, 'tmp-qa-ui', 'input-assist')
const holder = '#__zhi_input_assist_holder__'
const html = `<!doctype html><style>input,button{margin:12px;height:36px}input{width:250px}</style>
<input id="secret" type="password" value="synthetic fixture"><input id="plain" type="text">
<button id="outside">Outside</button><button id="next">Next document</button>
<script>
document.querySelector('#next').onmousedown = e => e.preventDefault();
document.querySelector('#next').onclick = () => {
  addEventListener('pagehide', () => queueMicrotask(() => sessionStorage.setItem('leftAs', document.querySelector('#secret').type)), {once:true});
  location.href='/second';
};
document.querySelector('#plain').addEventListener('input', () => document.body.dataset.edit = document.querySelector('#plain').value);
</script>`
const server = http.createServer((req,res) => {
  const title = req.url === '/tab-one' ? 'First fixture tab' : req.url === '/tab-two' ? 'Second fixture tab' : 'Local form'
  res.writeHead(200, {'Content-Type':'text/html; charset=utf-8'}); res.end(html.replace('<style>', '<title>'+title+'</title><style>'))
})
const checks = []
let app
async function check(name, action) {
  try { await action(); checks.push({name,ok:true}) }
  catch(error) { checks.push({name,ok:false,error:error.message}); process.exitCode = 1 }
}
async function main() {
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  const origin = 'http://127.0.0.1:' + server.address().port
  const env = {...process.env,NODE_ENV:'production',ZHI_ALLOW_MULTI_INSTANCE_FOR_QA:'1'}
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  app = await _electron.launch({cwd:root,env,args:['--user-data-dir='+profile,process.env.ZHI_QA_MAIN || '.']})
  const shell = await app.firstWindow()
  await shell.waitForFunction(() => !!window.api?.getAboutInfo)
  assert.equal(path.dirname((await shell.evaluate(()=>window.api.getAboutInfo())).userDataPath),profile)
  const open = async suffix => {
    const url=origin+suffix
    await shell.evaluate(url=>window.api.createTab(url),url)
    const end=Date.now()+8000
    let page
    while(Date.now()<end && !(page=app.context().pages().find(p=>p.url()===url))) await new Promise(r=>setTimeout(r,30))
    assert.ok(page,'fixture tab did not open')
    await page.locator(holder).waitFor({state:'attached'})
    return page
  }
  const mode=page=>page.locator('#secret').evaluate(input=>input.type)
  const focusSecret=page=>page.locator('#secret').click({position:{x:10,y:10}})
  const reveal=page=>page.locator(holder+' button[title="显示密码"]').click()
  await check('explicit show and hide preserves the field and its original value',async()=>{
    const page=await open('/toggle')
    await focusSecret(page); await reveal(page)
    assert.equal(await mode(page),'text')
    await page.locator(holder+' button[title="隐藏密码"]').click()
    assert.equal(await mode(page),'password')
    assert.equal(await page.locator('#secret').inputValue(),'synthetic fixture')
  })
  await check('outside click remasks text, removes controls, and refocus offers reveal again',async()=>{
    const page=await open('/outside')
    await focusSecret(page); await reveal(page); await page.locator('#outside').click()
    await new Promise(r=>setTimeout(r,225))
    assert.equal(await mode(page),'password')
    assert.equal(await page.locator(holder).isVisible(),false)
    await focusSecret(page); assert.ok(await page.locator(holder+' button[title="显示密码"]').isVisible())
  })
  await check('quick switch and input clear affect only the current text field',async()=>{
    const page=await open('/switch')
    await focusSecret(page); await reveal(page); await page.locator('#plain').click()
    assert.equal(await mode(page),'password')
    await page.keyboard.type('typed fixture'); await focusSecret(page); await page.locator('#plain').click()
    await page.locator(holder+' button[title="清空输入"]').click()
    assert.equal(await page.locator('#plain').inputValue(),'')
    assert.equal(await page.locator('body').getAttribute('data-edit'),'')
    assert.equal(await page.locator('#secret').inputValue(),'synthetic fixture')
    assert.equal(await page.locator(holder).isVisible(),false)
  })
  await check('switching native browser tabs remasks the first tab before returning',async()=>{
    const first=await open('/tab-one')
    await open('/tab-two')
    const select=title=>shell.locator('.tab-title').filter({hasText:title}).click({timeout:5000})
    await select('First fixture tab'); await focusSecret(first); await reveal(first)
    await select('Second fixture tab')
    await shell.waitForFunction(async()=>{const s=await window.api.getBrowserState();return s.tabs.find(t=>t.id===s.activeTabId)?.title==='Second fixture tab'})
    await first.waitForFunction(()=>document.querySelector('#secret').type==='password',null,{timeout:2500,polling:50})
    assert.equal(await mode(first),'password')
    await select('First fixture tab'); await focusSecret(first)
    assert.ok(await first.locator(holder+' button[title="显示密码"]').isVisible())
    fs.mkdirSync(output,{recursive:true})
    await first.screenshot({path:path.join(output,'masked-after-switch.png'),clip:{x:0,y:0,width:750,height:92}})
  })
  await check('leaving a revealed document restores its type and the next document starts masked',async()=>{
    const page=await open('/first')
    await focusSecret(page); await reveal(page); await page.locator('#next').click()
    await page.waitForURL(origin+'/second')
    assert.equal(await page.evaluate(()=>sessionStorage.getItem('leftAs')),'password')
    assert.equal(await mode(page),'password')
    await focusSecret(page); await reveal(page); assert.equal(await mode(page),'text')
  })
}
main().catch(error=>{checks.push({name:'setup',ok:false,error:String(error)});process.exitCode=1}).finally(async()=>{
  if(app) await app.close()
  server.close(); server.closeAllConnections()
  if(path.dirname(profile)===path.resolve(os.tmpdir()) && path.basename(profile).startsWith('zhi-input-assist-'))
    fs.rmSync(profile,{recursive:true,force:true,maxRetries:4,retryDelay:150})
  fs.mkdirSync(output,{recursive:true})
  const report={finished:new Date().toISOString(),passed:checks.filter(c=>c.ok).length,failed:checks.filter(c=>!c.ok).length,checks}
  fs.writeFileSync(path.join(output,process.argv.includes('--baseline')?'before.json':'after.json'),JSON.stringify(report,null,2))
  console.log(JSON.stringify(report,null,2))
})
