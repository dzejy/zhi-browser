const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const http = require('node:http')
const { once } = require('node:events')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(),'zhi-popup-qa-'))
const output = path.join(root, 'tmp-qa-ui','popup-flows')
const expected = '杭州 + / & é 😀'
const checks = [], seen = new Map()
let app, shell, origin
const form = method => `<form method="${method}" action="/${method}-result" target="_blank" accept-charset="UTF-8">
<input name="q" value="杭州 + / &amp; é 😀"><input name="tag" value="甲"><input name="tag" value="乙"><button id="submit">Submit</button></form>`
const server=http.createServer(async (req,res)=>{
  const url=new URL(req.url,'http://loopback.test')
  res.setHeader('Content-Type','text/html; charset=utf-8')
  if(url.pathname.startsWith('/source-')){
    const name=url.pathname.slice('/source-'.length)
    if(name==='private') res.setHeader('Set-Cookie','scope=private; Path=/; SameSite=Lax')
    if(name==='link') res.setHeader('Set-Cookie','scope=normal; Path=/; SameSite=Lax')
    const body=name==='get'||name==='post'?form(name):name==='blank'?
      '<button id="go">Pop up</button><script>go.onclick=()=>{const child=window.open("about:blank","_blank");setTimeout(()=>child.location.href="/blank-result",60)}</script>':
      '<a id="go" href="/'+(name==='private'?'private':'link')+'-result" target="_blank">New tab</a>'
    res.end('<!doctype html><meta charset="utf-8"><title>Fixture '+name+'</title>'+body)
    return
  }
  const parts=[]
  for await(const part of req) parts.push(part)
  seen.set(url.pathname,{method:req.method,query:url.searchParams,body:Buffer.concat(parts).toString(),type:req.headers['content-type'],cookie:req.headers.cookie||''})
  res.end('<!doctype html><title>Destination</title><h1>Local destination</h1>')
})
async function until(probe,label) {
  const end=Date.now()+7500
  while(Date.now()<end){const result=await probe();if(result)return result;await new Promise(r=>setTimeout(r,40))}
  throw new Error('Timed out: '+label)
}
async function check(name,run){
  try{await run();checks.push({name,ok:true})}
  catch(error){checks.push({name,ok:false,error:error.message});process.exitCode=1}
}
const browserState=()=>shell.evaluate(()=>window.api.getBrowserState())
async function source(name,privateTab=false){
  const url=origin+'/source-'+name
  await shell.evaluate(([u,p])=>p?window.api.incognitoNewTab(u):window.api.createTab(u),[url,privateTab])
  const page=await until(()=>app.context().pages().find(p=>p.url()===url),url)
  return {page,url}
}
async function run(){
  server.listen(0,'127.0.0.1');await once(server,'listening')
  origin='http://127.0.0.1:'+server.address().port
  const env={...process.env,NODE_ENV:'production',ZHI_ALLOW_MULTI_INSTANCE_FOR_QA:'1'}
  delete env.ELECTRON_RUN_AS_NODE;delete env.ELECTRON_RENDERER_URL
  app=await _electron.launch({cwd:root,env,args:['--user-data-dir='+profile,process.env.ZHI_QA_MAIN||'.']})
  shell=await app.firstWindow();await shell.waitForFunction(()=>!!window.api?.getAboutInfo)
  assert.equal(path.dirname((await shell.evaluate(()=>window.api.getAboutInfo())).userDataPath),profile)
  await check('target=_blank link opens a distinct managed tab, keeping its source',async()=>{
    const {page,url}=await source('link')
    await page.locator('#go').click()
    const t=await until(async()=>(await browserState()).tabs.find(t=>t.url===origin+'/link-result'),'new managed link tab')
    assert.ok((await browserState()).tabs.some(i=>i.id!==t.id&&i.url===url))
    const request=await until(()=>seen.get('/link-result'),'link GET');assert.equal(request.method,'GET')
    assert.equal(request.cookie,'scope=normal')
  })
  for(const method of ['get','post']) await check(method.toUpperCase()+' target=_blank preserves UTF-8, escapes, repeated fields and method',async()=>{
    const {page}=await source(method)
    await page.locator('#submit').click()
    const received=await until(()=>seen.get('/'+method+'-result'),method+' form received')
    assert.equal(received.method,method.toUpperCase())
    if(method==='post') assert.match(received.type||'',/^application\/x-www-form-urlencoded/i)
    const values= method==='post' ? new URLSearchParams(received.body) : received.query
    assert.equal(values.get('q'),expected);assert.deepEqual(values.getAll('tag'),['甲','乙'])
    await until(async()=>(await browserState()).tabs.some(t=>t.url.startsWith(origin+'/'+method+'-result')),'new managed form tab')
  })
  await check('about:blank popup accepts the delayed assigned address',async()=>{
    const {page}=await source('blank')
    await page.locator('#go').click()
    await until(()=>seen.get('/blank-result'),'assigned destination request')
    const child=await until(()=>app.context().pages().find(p=>p.url()===origin+'/blank-result'),'navigated popup')
    assert.equal(await child.locator('h1').textContent(),'Local destination')
    await child.close()
  })
  await check('private target=_blank uses the exact opener session; regular cookies stay separate',async()=>{
    const {page,url}=await source('private',true)
    await page.locator('#go').click()
    const dest=origin+'/private-result'
    const t=await until(async()=>(await browserState()).tabs.find(t=>t.url===dest),'private child')
    assert.equal(t.isIncognito,true)
    const request=await until(()=>seen.get('/private-result'),'private child request')
    assert.equal(request.cookie,'scope=private')
    const state=await until(()=>app.evaluate(async({session,webContents},[from,to])=>{
      const all=webContents.getAllWebContents(),a=all.find(x=>x.getURL()===from),b=all.find(x=>x.getURL()===to)
      if(!a || !b) return null
      return {same:a.session===b.session,isolated:b.session!==session.defaultSession,
        normal:(await session.defaultSession.cookies.get({url:to,name:'scope'}))[0]?.value}
    },[url,dest]),'both private Chromium documents committed')
    assert.deepEqual(state,{same:true,isolated:true,normal:'normal'})
  })
}
run().catch(e=>{checks.push({name:'setup',ok:false,error:String(e)});process.exitCode=1}).finally(async()=>{
  if(app)await app.close();server.close();server.closeAllConnections()
  if(path.dirname(profile)===path.resolve(os.tmpdir())&&path.basename(profile).startsWith('zhi-popup-qa-'))
    fs.rmSync(profile,{recursive:true,force:true,maxRetries:4,retryDelay:150})
  fs.mkdirSync(output,{recursive:true})
  const report={finished:new Date().toISOString(),passed:checks.filter(c=>c.ok).length,failed:checks.filter(c=>!c.ok).length,checks}
  fs.writeFileSync(path.join(output,'result.json'),JSON.stringify(report,null,2));console.log(JSON.stringify(report,null,2))
})
