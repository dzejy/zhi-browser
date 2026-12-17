"""Offline closed inventory for the unified x64 product.
Only accepts new build folders, trusted executable names, pinned third-party
sources and the product's own compiled files. It never starts the browser.
"""
from __future__ import annotations
from pathlib import Path
from datetime import datetime, timezone
import sys, json, shutil, tomllib, subprocess, hashlib, os, re, argparse
import notices
from notices import ROOT, NATIVE, TRIPLE
sys.path.insert(0,str(NATIVE/'installer'))
import verify
TMP=ROOT/'tmp/v5'
DIST=ROOT/'dist'
RUNTIME=TMP/'shipping/target'/TRIPLE/'release'
THIRD={'mihomo.exe':'f519a3f6647642014554d430b267d6aab56cb516edf51fd2fb1f929c2e85cae6',
       'libcef.dll':'e58041f5afda0ba12d4a7f7c06d84185ca342f0e94cae5b6db56884fff334211'}
SNOW=ROOT/'src/renderer/src/assets/images/snow-1920.jpg'
CEF_BASE=set('CEF-CREDITS.html CEF-LICENSE.txt chrome_100_percent.pak chrome_200_percent.pak chrome_elf.dll d3dcompiler_47.dll dxcompiler.dll icudtl.dat libcef.dll resources.pak v8_context_snapshot.bin vk_swiftshader_icd.json vk_swiftshader.dll vulkan-1.dll zhi5.dll zhi5.exe'.split())
OWNED=('zhi5.exe','zhi5.dll','zhi_ui.dll','zhi-bridge.exe')

def need(cond,reason):
    if not cond:raise ValueError(reason)
def now():return datetime.now(timezone.utc).isoformat(timespec='seconds')
def digest(path):
    with path.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def write(file,data):
    with file.open('x',encoding='utf8',newline='\n') as f:
        json.dump(data,f,indent=1,ensure_ascii=False)
        f.write('\n')
def stdio(*cmd):
    r=subprocess.run(list(map(str,cmd)),capture_output=True,cwd=ROOT,check=True)
    return r.stdout.decode('utf8','replace')
def safe(path):
    if not path.is_absolute() or '..' in path.parts or path.anchor.startswith('\\\\'):return False
    for p in (path,*path.parents):
        if p.exists() and (p.is_symlink() or p.is_junction() or p.stat().st_file_attributes&0x400):return False
    return path.resolve()==path
def inputs(p,folders=None):
    for sub,dirs,files in os.walk(p):
        dirs[:]=[d for d in sorted(dirs) if d not in {'target','.git','__pycache__','.pytest_cache'}]
        for f in sorted(files):
            file=Path(sub)/f
            if file.suffix.lower() in ('.obj','.pyc','.pdb','.ilk','.log','.exe','.dll','.zip','.tmp'):continue
            if file.is_symlink():raise ValueError('Unsafe source')
            yield file
def source_digest():
    paths=[ROOT/'icon.ico',ROOT/'Build-5.0.ps1',SNOW,*inputs(NATIVE)]
    return hashlib.sha256(''.join(digest(p)+'  '+p.relative_to(ROOT).as_posix()+'\n' for p in paths).encode()).hexdigest()
def rows(folder):
    for f in sorted(folder.rglob('*')):
        need(safe(f),'Link in package tree')
        if f.is_file():
            yield {'path':f.relative_to(folder).as_posix(),'size':f.stat().st_size,'sha256':digest(f)}
def text(data,s):return s.encode() in data or s.encode('utf-16le') in data
def inspect(install,edition,version,dumpbin):
    files={}
    for name in OWNED:
        file=install/name
        b=file.read_bytes()
        lower=b.lower()
        need(verify.machine(file)==0x8664,'Not x64')
        rules={'development path':[str(ROOT).lower(),ROOT.as_posix().lower(),str(Path.home()).lower(),'\\target\\release\\','/target/release/'],
            'test controls':['--qa-ime','--qa-quality','--qa-clauses','--qa-foreground','qa-window-','__zhi_fixture','zhi_fixture_input','native-errors.log','--remote-debugging-port=','--remote-debugging-pipe','no_trace_private','owner:alpha','lab-restricted-'],
            'test-only media probe':['media-qa.ndjson'],
            'other runtimes':['app.asar','electron.exe','electron/js2c','webview2loader.dll'],
            'private headers':['-----begin openssh private key','-----begin rsa private key','-----begin ec private key','-----begin private key-----']}
        for label,tokens in rules.items():
            matches=[i for i,t in enumerate(tokens) if text(lower,t)]
            need(not matches,f'{name} includes {label} ({matches})')
        if name=='zhi5.exe':
            need(text(b,version),'ProductVersion missing')
        if name=='zhi_ui.dll':
            need(text(b,version),'Shell version mismatch')
            required=[s.encode('utf8') in b for s in ('@Dzejy — 2026 — Zhi导航','孤舟蓑笠翁，独钓寒江雪。','Tips：雪太多的时候点击Z清理雪吧')]
            home=NATIVE/'assets/home.json'
            nav=json.loads(home.read_text('utf8'))
            need([len(c['links']) for c in nav]==[9]*6,'Invalid factory navigation')
            need(digest(home)=='39e0d96db572339c0a2a09ba4b7e7742cc002f157b0f4f6469009f5fa862b5ab','Navigation differs from approved original')
            need(digest(SNOW)=='351ff747576a2ab0d8897b9cdd4ef84f4f5c254345388389510160d42698dd59','Wallpaper differs from approved original')
            required.extend([SNOW.read_bytes() in b,home.read_bytes() in b])
            need(all(required) and not text(b,'智浏览器  ·  公开体验'),'Factory home missing or substituted')
        output=stdio(dumpbin,'/NOLOGO','/DEPENDENTS',file)
        deps=sorted(set(re.findall(r'^\s*([a-z0-9._-]+\.dll)\s*$',output,re.M|re.I)),key=str.lower)
        need(deps and not any(re.match('^(?:VCRUNTIME|MSVCP[0-9]|ucrtbased)',n,re.I) for n in deps),f'Review CRT dependencies for {name}')
        files[name]=dict(x64=True,bytes=len(b),sha256=hashlib.sha256(b).hexdigest(),imports=deps)
    return files
def create(args):
    dest=args.dest.absolute()
    edition=args.edition
    cef=args.cef.absolute()
    license_dir=args.licenses.absolute()
    version=tomllib.loads((NATIVE/'Cargo.toml').read_text('utf-8'))['package']['version']
    need(edition=='Default' and verify.supported(version),'Unsupported release identity')
    need(dest.name==edition and (dest.parent.parent in (DIST,TMP/'packages')) and not dest.exists() and safe(dest),'Use a new release folder')
    for folder in (cef,license_dir):
        need(folder.is_relative_to(TMP/'shipping') and safe(folder),'Use the clean staging area')
    need({p.name for p in cef.iterdir()}==CEF_BASE|{'locales'},'Unexpected CEF payload')
    locales=list((cef/'locales').iterdir())
    need(len(locales)==220 and all(p.is_file() and re.fullmatch(r'[\w-]+\.pak',p.name) for p in locales),'Locale inventory')
    need((cef/'locales/zh-CN.pak').is_file() and (cef/'locales/en-US.pak').is_file(),'Missing primary locale')
    need({p.name for p in license_dir.iterdir()}=={notices.APACHE,notices.GPL,notices.TAFFY,'Cargo-Windows.json','Cargo-notices.txt','Rust-library.html','README.txt'},'Missing or unexpected license documents')
    copies=[(p,p.relative_to(cef)) for p in sorted(cef.rglob('*')) if p.is_file()]
    copies.extend((p,Path('licenses')/p.name) for p in sorted(license_dir.iterdir()))
    copies.extend((p,Path(p.name)) for p in [ROOT/'resources/mihomo.exe',RUNTIME/'zhi-bridge.exe',RUNTIME/'zhi_ui.dll'])
    need(all(safe(p) and p.is_file() and p.stat().st_size for p,_ in copies),'Missing or invalid input')
    for p,rel in copies:
        if rel.name in THIRD:need(digest(p)==THIRD[rel.name],'Unpinned '+rel.name)
    dest.mkdir(parents=True)
    for p,rel in copies:
        target=dest/rel
        target.parent.mkdir(exist_ok=True)
        need(not target.exists() and safe(target.parent),'Unexpected target')
        shutil.copyfile(p,target)
        need(digest(target)==digest(p),'Copy mismatch')
    binaries=inspect(dest,edition,version,args.dumpbin)
    parts=list(rows(dest))
    info={'edition':edition,'version':version,'arch':'x64','built_utc':now(),'target':TRIPLE,'profile':'release',
          'channel':'local-test','features':[],'authenticode':'unsigned',
          'runtime':{'gpui':'0.3.0','cef':'158.1.51-sol-158.3782+g726bb20','media':'Windows platform codecs','chromium':'158.0.8127.108','render':'Windows D3D11 + native CEF windows',
                     'sandbox':True,'fonts':'Windows system','mihomo':'v1.19.24','bridge':'local stdio'},
          'toolchain':{tool:stdio(tool+'.exe','--version').strip().splitlines()[0] for tool in ('cargo','rustc','cmake')},
          'locks':{(s+'/Cargo.lock').lstrip('/'):digest(NATIVE/s/'Cargo.lock') for s in notices.MANIFESTS},
          'binary_review':binaries,'source_sha256':source_digest(),'files':parts}
    manifest=dest/verify.MANIFEST
    write(manifest,info)
    print(json.dumps(verify.runtime(dest,digest(manifest)).identity(),ensure_ascii=False))
if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--dest',type=Path,required=True)
    p.add_argument('--cef',type=Path,required=True)
    p.add_argument('--licenses',type=Path,required=True)
    p.add_argument('--dumpbin',type=Path,required=True)
    p.add_argument('--edition',required=True)
    create(p.parse_args())
