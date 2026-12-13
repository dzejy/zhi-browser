// Verify the NSIS payload without registering the application or replacing a
// real installation. Everything extracted stays under a fresh QA directory.
const fs=require('node:fs')
const path=require('node:path')
const {createHash}=require('node:crypto')
const assert=require('node:assert/strict')
const {execFileSync}=require('node:child_process')
const asar=require('@electron/asar')
const yaml=require('yaml')
const root=path.resolve(__dirname,'../..')
const {version}=require('../../package.json')
const dist=path.resolve(process.argv[2]||'dist')
const out=path.resolve(process.env.ZHI_QA_OUTPUT||path.join(root,'tmp/v4/payload-'+Date.now()))
const exe='zhi-browser.exe'
const setup='Zhi Browser Setup '+version+'.exe'
const archive=path.join(dist,setup)
const fromBuild=path.join(dist,'win-unpacked')
const into=path.join(out,'payload')
const recheck=process.argv.includes('--recheck')
if(!recheck)assert(!fs.existsSync(into),'Use a fresh QA directory, never overwrite an earlier payload')
fs.mkdirSync(out,{recursive:true})
const digest=(file,algorithm='sha256',enc='hex')=>createHash(algorithm).update(fs.readFileSync(file)).digest(enc)
const report={version,installer:setup,bytes:fs.statSync(archive).size,sha256:digest(archive),checks:[]}
function pass(text){report.checks.push(text);console.log('PASS',text)}
const metadata=yaml.parse(fs.readFileSync(path.join(dist,'latest.yml'),'utf8'))
assert.equal(metadata.version,version)
assert.equal(metadata.files[0].size,report.bytes)
assert.equal(metadata.files[0].sha512,digest(archive,'sha512','base64'))
assert.equal(metadata.sha512,metadata.files[0].sha512)
assert.equal(metadata.path,setup.replaceAll(' ','-'))
assert(fs.statSync(archive+'.blockmap').size>0)
pass('Version, installer length and SHA-512 match the update metadata')
function unpack(file,folder,...files){
  execFileSync(process.env.ZHI_7ZIP||'7z.exe',['x',file,'-o'+folder,'-y','-bso0',...files],{windowsHide:true,stdio:'inherit'})
}
if(!recheck){
  unpack(archive,out,'$PLUGINSDIR/app-64.7z')
  unpack(path.join(out,'$PLUGINSDIR','app-64.7z'),into)
}
const files=dir=>fs.readdirSync(dir,{recursive:true,withFileTypes:true}).filter(d=>d.isFile()).map(d=>path.relative(dir,path.join(d.parentPath,d.name))).sort()
const payloadFiles=files(into)
const unpackedFiles=files(fromBuild)
const matches={}
for(const file of unpackedFiles) {
  const value=digest(path.join(into,file))
  assert.equal(value,digest(path.join(fromBuild,file)),file)
  matches[file]=value
}
const extra=payloadFiles.filter(file=>!unpackedFiles.includes(file))
assert.ok(extra.every(name=>name==='resources\\elevate.exe'),JSON.stringify(extra))
report.inside={exe:matches[exe],app:matches['resources\\app.asar'],proxy:matches['resources\\mihomo.exe']}
for(const hash of Object.values(report.inside))assert.equal(hash.length,64)
report.sizeUnpacked=payloadFiles.reduce((sum,name)=>sum+fs.statSync(path.join(into,name)).size,0)
report.unpackedFiles=unpackedFiles.length
report.installerExtras=extra
pass('Matched '+unpackedFiles.length+' unpacked files byte-for-byte with the installer payload')
const bundle=path.join(into,'resources/app.asar')
const entries=asar.listPackage(bundle).map(x=>x.replaceAll('\\','/').replace(/^\//,''))
const manifest=JSON.parse(asar.extractFile(bundle,'package.json').toString('utf8'))
assert.equal(manifest.version,version)
assert.equal(manifest.main,'./out/main/index.js')
const assets=files(path.join(root,'out')).map(f=>'out/'+f.replaceAll('\\','/'))
assert(assets.includes('out/main/history-worker.js'))
for(const asset of assets){
  const stored=asar.extractFile(bundle,path.normalize(asset))
  const built=fs.readFileSync(path.join(root,asset))
  assert.ok(stored.equals(built),'Build mismatch '+asset)
}
report.productionFiles=assets.length
pass('Verified all '+assets.length+' production files, including the SQLite worker, against the packaged ASAR')
const all=[...entries,...payloadFiles.map(f=>f.replaceAll('\\','/'))]
assert.equal(all.filter(f=>/(?:^|\/)mihomo\.exe$/i.test(f)).length,1)
assert.equal(report.inside.proxy,digest(path.join(root,'resources/mihomo.exe')))
const forbidden=all.filter(f=>/(?:^|\/)(?:browser-data|public-profile|\.env|\.git|history\.sqlite(?:-wal)?|(?:preferences|workspaces|personal-rules|session|ai-profiles|passwords|history|bookmarks|downloads|notes|subscriptions?)\.json|.*\.(?:pem|pfx|key|bak|tmp|log|map))(?:$|\/)/i.test(f))
const dependencyMaps=forbidden.filter(f=>/^node_modules\/(tldts|tldts-core)\/dist\/.+\.js\.map$/.test(f))
for(const file of dependencyMaps){
  assert(asar.extractFile(bundle,path.normalize(file)).equals(fs.readFileSync(path.join(root,file))))
}
report.vendorSourceMaps=dependencyMaps.length
assert.deepEqual(forbidden.filter(f=>!dependencyMaps.includes(f)),[])
assert(!entries.some(name=>name.startsWith('out/')&&/\.(ttf|otf)$/i.test(name)))
report.woff2=assets.filter(f=>f.endsWith('.woff2')).length
report.fontBytes=assets.filter(f=>/\.(woff2?|ttf|otf)$/i.test(f)).reduce((n,f)=>n+fs.statSync(path.join(root,f)).size,0)
for(const file of assets.filter(f=>f.endsWith('.css'))){
  const text=fs.readFileSync(path.join(root,file),'utf8')
  for(const match of text.matchAll(/url\(\s*['"]?([^'")]+)['"]?\s*\)/g)){
    const value=match[1].trim()
    if(/^(?:data:|https?:|#|%23|var\()/.test(value))continue
    const key=path.posix.normalize(path.posix.join(path.posix.dirname(file),decodeURIComponent(value.split(/[?#]/)[0])))
    assert(assets.includes(key),'Unresolved CSS resource '+value)
  }
}
pass('Single proxy executable, working CSS assets, no original font binaries or profile and credential files')
fs.writeFileSync(path.join(out,'files.json'),JSON.stringify(matches,null,2))
fs.writeFileSync(path.join(out,'package.json'),JSON.stringify(report,null,2))
console.log('SHA256',report.sha256)
