"""Read-only checks of local x64 publication files and optional isolated QA launches.

A QA launch requires a disposable copy, an explicit flag and a matching QA-only
UI export. Never start a production install, reuse a profile, or inspect other
applications. Child roles derive only from this invocation's process tree.
"""
from __future__ import annotations
import argparse,hashlib,json,os,struct,subprocess,sys,tempfile,time
from pathlib import Path

ROOT=Path(__file__).resolve().parents[3]
QA=ROOT/'tmp/v5/cef'
sys.path.insert(0,str(ROOT/'native/engine'))
import brand


def require(test,message):
    if not test:raise RuntimeError(message)


def exports(raw):
    off=struct.unpack_from('<I',raw,60)[0]
    signature,machine,count=struct.unpack_from('<IHH',raw,off)
    opt=off+24
    optional=struct.unpack_from('<H',raw,off+20)[0]
    require((signature,machine,optional)==(0x4550,0x8664,240),'Expected PE32+ x64')
    require(struct.unpack_from('<H',raw,opt+70)[0]&0x140==0x140,'ASLR or NX disabled')
    sections=[struct.unpack_from('<IIII',raw,opt+optional+40*i+8) for i in range(count)]
    def offset(rva):
        for _,start,length,base in sections:
            if start<=rva<start+length and base+length<=len(raw):return base+rva-start
        raise RuntimeError('Invalid export directory')
    table=struct.unpack_from('<I',raw,opt+112)[0]
    if not table:return []
    n,names=struct.unpack_from('<I4xI',raw,offset(table)+24)
    require(n<10000,'Unexpected export count')
    out=[]
    for i in range(n):
        field=offset(struct.unpack_from('<I',raw,offset(names)+4*i)[0])
        out.append(raw[field:raw.index(b'\0',field,field+256)].decode('ascii'))
    return sorted(out)


def snapshot(folder):
    members={}
    for member in sorted(folder.rglob('*')):
        require(not member.is_symlink() and not getattr(member,'is_junction',lambda:False)(),
                'Unexpected link in runtime')
        st=member.stat()
        members[member.relative_to(folder).as_posix()]=(st.st_size,st.st_mtime_ns) if member.is_file() else ()
    return members


def inspect(folder,qa,report):
    sdk=[d/'Release/bootstrap.exe' for d in (QA/'sdk').glob('cef_binary_*') if d.is_dir()]
    source=next(p for p in sdk if p.is_file() and brand.digest(p.read_bytes())==brand.BOOTSTRAP)
    require(brand.sections((folder/'zhi5.exe').read_bytes())==brand.sections(source.read_bytes()),
            'Relocations or executable sections differ from the pinned bootstrap')
    report['pinned_bootstrap_code']=True
    for name in ('zhi5.exe','zhi5.dll','zhi_ui.dll'):
        raw=(folder/name).read_bytes()
        api=exports(raw)
        paths={str(root).replace('\\',sep) for root in (ROOT,Path.home()) for sep in ('\\','/')}
        lower=raw.lower()
        absolute=any(p.encode(e).lower() in lower for p in paths for e in ('utf-8','utf-16-le'))
        report[name]=dict(sha256=hashlib.sha256(raw).hexdigest(),exports=api,developer_path=absolute)
        require(not absolute or (qa and name=='zhi_ui.dll'),'Developer path in '+name)
    require('RunWinMain' in report['zhi5.dll']['exports'],'Missing checked bridge entry')
    ui=report['zhi_ui.dll']['exports']
    require('zhi_run' in ui and ('zhi_qa_synthetic_login' in ui)==qa,'Wrong application build')
    for name in ('zhi5.exe','zhi5.dll','zhi_ui.dll'):
        tests=[v for v in report[name]['exports'] if v.startswith(('zhi_qa_','zhi_fixture_'))]
        require(tests==(['zhi_qa_synthetic_login'] if name=='zhi_ui.dll' and qa else []),
                'Unexpected QA export in '+name)
    require(not any((folder/name).exists() for name in ('NVIDIA Corporation','zhi_fixture_input.dll',
          'zhi_engine_probe.dll','fixture','capture.exe')),'Unexpected QA or GPU artifact')


def stop_before_engine(src,folder,report):
    """Exercise a fresh, deliberately unusable runtime path with no live UI."""
    from sites import Session
    from desktop_guard import require_desktop
    require_desktop()
    files=snapshot(src)
    app=Session(src,folder)
    web=app.root/'Web'
    web.mkdir(parents=True)
    # A regular file where CEF expects a directory must survive startup.
    # It is moved aside only inside this disposable fixture, never overwritten.
    runtime=web/'Runtime'
    marker=b'unused temporary fixture'
    with runtime.open('xb') as f:f.write(marker)
    result=subprocess.run(app.args,cwd=src,timeout=20,creationflags=subprocess.CREATE_NO_WINDOW,
                          stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    require(result.returncode==2,'Unexpected invalid-directory result')
    diagnostic=(app.root/'startup-error.txt').read_text('utf-8')
    require('网页工作目录不可用' in diagnostic and str(src) not in diagnostic,
            'Missing or unsafe startup message')
    require(runtime.read_bytes()==marker and not (app.root/'qa-window-1.json').exists(),
            'Unexpected window startup or overwritten file')
    require(files==snapshot(src),'Runtime changed on invalid profile path')
    report.update(rejected_file=True,exit_code=result.returncode,readable_error=True)
    runtime.rename(web/'fixture-marker')


def launch(src,folder,restricted,report):
    import psutil
    from sites import Site,Session,PAGE,BODY,wait
    from qa_cleanup import make_scratch
    files=snapshot(src)
    with Site('ALPHA') as site:
        site.files={'/first':(PAGE.replace('%BODY%',BODY).encode('utf-8'),'text/html; charset=utf-8')}
        app=Session(src,folder,args=[site.url+'/first'])
        old=os.environ.copy()
        # Reproduce a stripped QA environment without changing machine settings.
        if restricted:
            temp=make_scratch(folder/'temp')
            allow={'PATH','PATHEXT','SYSTEMROOT','SYSTEMDRIVE','WINDIR','COMSPEC','PROGRAMFILES',
                   'PROGRAMFILES(X86)','PROGRAMW6432','PROCESSOR_ARCHITECTURE','NUMBER_OF_PROCESSORS',
                   'OS','APPDATA','LOCALAPPDATA','USERPROFILE','HOMEDRIVE','HOMEPATH'}
            for key in list(os.environ):
                if key.upper() not in allow:del os.environ[key]
            os.environ.update(TMP=str(temp),TEMP=str(temp),ZHI_QA_QUIET='1',
                              HTTP_PROXY='http://127.0.0.1:1',HTTPS_PROXY='http://127.0.0.1:1',
                              ALL_PROXY='http://127.0.0.1:1',NO_PROXY='127.0.0.1,localhost')
        try:
            with app:
                app.state(lambda s:s['doc'] and s['web'] and not s['loading'],25)
                wait(lambda:site.count('ready'))
                process=psutil.Process(app.proc.pid)
                require(Path(process.exe()).resolve()==app.bin,'Wrong browser process')
                cwd=(app.root/'Web/Runtime').resolve()
                require(cwd.is_dir() and Path(process.cwd()).resolve()==cwd,'Unexpected browser cwd')
                roles=[]
                time.sleep(1.4)
                for p in process.children(recursive=True):
                    try:
                        if Path(p.exe()).resolve()!=app.bin:continue
                        kind=next((s[7:] for s in p.cmdline() if s.startswith('--type=')),'unknown')
                        try:ok=Path(p.cwd()).resolve()==cwd
                        except psutil.AccessDenied:ok=None
                        roles.append({'pid':p.pid,'kind':kind,'profile_cwd':ok})
                    except (psutil.AccessDenied,psutil.NoSuchProcess):continue
                report.update(browser_cwd=True,children=roles,profile_driver=(cwd/'NVIDIA Corporation').is_dir())
                require(all(r['profile_cwd'] is not False for r in roles),'Unexpected child cwd')
                require({'gpu-process','renderer'}.issubset({r['kind'] for r in roles}),'Missing web or GPU process')
        finally:
            os.environ.clear()
            os.environ.update(old)
    changed=snapshot(src)
    report.update(package_changed=files!=changed,driver_in_install=(src/'NVIDIA Corporation').is_dir())
    require(files==changed,'Files in application directory changed during launch')


def run():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--src',required=True,type=Path)
    ap.add_argument('--qa-launch',action='store_true')
    args=ap.parse_args()
    src=args.src.resolve()
    require(src.is_relative_to(ROOT) and __debug__,'Use a local product output, with assertions enabled')
    if args.qa_launch:
        require(src.parent==QA and src.name.startswith('site'),'Requires a dedicated QA copy')
    out=Path(tempfile.mkdtemp(dir=QA,prefix='runtime-audit-')).resolve()
    print(out,flush=True)
    report=dict(qa=args.qa_launch,passed=False)
    try:
        inspect(src,args.qa_launch,report)
        if args.qa_launch:
            for minimal in (False,True):
                key='minimal' if minimal else 'normal'
                report[key]={}
                if not minimal:stop_before_engine(src,out/key,report[key])
                launch(src,out/key,minimal,report[key])
        report['passed']=True
    finally:
        (out/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf-8')


if __name__=='__main__':run()
