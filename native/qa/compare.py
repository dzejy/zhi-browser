"""Independent baselines for the unmodified 4.0 build and installed Blink
browsers. Process-private data directories, loopback content only. No CDP,
browser automation extension, account or change to the user's defaults.
"""
from resources import *
from counters import MB
from desktop_guard import require_desktop
import qa_cleanup
import hashlib,traceback,platform,math
from urllib.parse import urlsplit

def executable(kind):
    pf=Path(os.environ['ProgramFiles'])
    x86=Path(os.environ.get('ProgramFiles(x86)',pf))
    loc=Path(os.environ['LOCALAPPDATA'])
    if kind=='4.0':return ROOT/'dist/2026-12-13-classic/win-unpacked/zhi-browser.exe'
    suffix={'chrome':'Google/Chrome/Application/chrome.exe','edge':'Microsoft/Edge/Application/msedge.exe'}[kind]
    paths=[folder/suffix for folder in (pf,x86,loc)]
    return next((p for p in paths if p.is_file()),paths[0])
def digest(f):
    with f.open('rb') as r:return hashlib.file_digest(r,'sha256').hexdigest()
def isolate(dest,kind,urls):
    assert dest.is_relative_to(TMP.resolve()) and not dest.exists()
    qa_cleanup.make_scratch(dest)
    if kind=='4.0':
        data=dest/'browser-data'
        data.mkdir()
        if urls:
            tabs=[dict(id='fixture'+str(i),url=url,title='资料页 '+str(i+1),isPinned=False) for i,url in enumerate(urls)]
            save(data/'session.json',dict(version=4,tabs=tabs,activeIndex=0))
            save(data/'preferences.json',dict(_schemaVersion=2,startup=dict(behavior='restoreSession'),
                personal=dict(keepPinned=True,protectPinned=True),hibernation=dict(enabled=False)))
def browser_size(hwnd):
    r=W.RECT()
    assert u.GetClientRect(hwnd,C.byref(r))
    return [r.right,r.bottom]
class Relaunch:
    # Edge's stub may exit(0) after starting a fresh browser. Follow only the
    # direct child whose image, profile, creation time and role we checked.
    def __init__(self,process):
        self.process=process;self.pid=process.pid;self.returncode=None
        self.handle=C.windll.kernel32.OpenProcess
        self.handle.argtypes=[W.DWORD,W.BOOL,W.DWORD]
        self.handle.restype=W.HANDLE
        self.h=self.handle(0x100000|0x1000,False,self.pid)
        if not self.h or not process.is_running():raise RuntimeError('new window has exited')
        self.query=C.windll.kernel32.GetExitCodeProcess
        self.query.argtypes=[W.HANDLE,C.POINTER(W.DWORD)]
        self.release=C.windll.kernel32.CloseHandle
        self.release.argtypes=[W.HANDLE]
    def poll(self):
        if self.returncode is None:
            code=W.DWORD(0)
            if not self.query(self.h,C.byref(code)):raise OSError('process exited')
            if code.value!=259:
                self.returncode=code.value
                self.release(self.h);self.h=None
        return self.returncode
    def wait(self,timeout):
        limit=time.monotonic()+timeout
        while self.poll() is None:
            if time.monotonic()>limit:raise subprocess.TimeoutExpired('temporary browser',timeout)
            time.sleep(.07)
        return self.returncode
    def kill(self):
        if self.process.is_running():self.process.kill()
def children(launcher):
    # Take a single parent-ID snapshot. psutil's per-PID ppid() can repeat
    # the full snapshot for every unrelated process on some Windows builds.
    class Entry(C.Structure):
        _fields_=[('size',W.DWORD),('usage',W.DWORD),('pid',W.DWORD),('heap',C.c_size_t),
                  ('module',W.DWORD),('threads',W.DWORD),('ppid',W.DWORD),('priority',W.LONG),
                  ('flags',W.DWORD),('name',W.WCHAR*260)]
    k=C.WinDLL('kernel32',use_last_error=True)
    k.CreateToolhelp32Snapshot.restype=W.HANDLE
    k.CloseHandle.argtypes=[W.HANDLE]
    for func in (k.Process32FirstW,k.Process32NextW):
        func.argtypes=(W.HANDLE,C.POINTER(Entry))
    handle=k.CreateToolhelp32Snapshot(2,0)
    if handle in (None,W.HANDLE(-1).value):raise C.WinError(C.get_last_error())
    found=[]
    try:
        item=Entry()
        item.size=C.sizeof(Entry)
        have=k.Process32FirstW(handle,C.byref(item))
        while have:
            if item.ppid==launcher:found.append(item.pid)
            have=k.Process32NextW(handle,C.byref(item))
    finally:k.CloseHandle(handle)
    return found
def reassigned(exe,profile,launcher,began):
    matches=[]
    for pid in children(launcher):
        try:
            proc=psutil.Process(pid)
            if proc.ppid()!=launcher or proc.create_time()<began-.1 or not Path(proc.exe()).samefile(exe):continue
            args=proc.cmdline()
            if any(s.startswith('--type=') for s in args):continue
            roots=[v.split('=',1)[1] for v in args if v.startswith('--user-data-dir=')]
            if len(roots)==1 and Path(roots[0]).samefile(profile):matches.append(proc)
        except (OSError,psutil.Error):continue
    if len(matches)>1:raise RuntimeError('ambiguous profile ownership')
    return matches[0] if matches else None
class Reference(Session):
    def __init__(self,folder,kind,urls):
        path=executable(kind)
        if not path.is_file():raise FileNotFoundError(path)
        super().__init__(path.parent,folder,trace=False)
        self.bin=path
        self.kind=kind
        self.profile=self.folder/('zhi-e2e-'+kind)
        self.flags=['--user-data-dir='+str(self.profile),'--no-first-run','--no-default-browser-check',
            '--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost']
        for url in urls:
            if url!='about:blank':
                x=urlsplit(url)
                assert x.scheme=='http' and x.hostname=='127.0.0.1' and x.port and x.path.startswith('/article-')
        isolate(self.profile,kind,urls)
        self.urls=urls
        if kind!='4.0':
            self.flags+=['--disable-background-mode','--disable-background-networking','--disable-sync','--disable-component-update']
        self.args=[str(self.bin),*self.flags]+([] if kind=='4.0' else urls or ['about:blank'])
    def start(self):
        require_desktop()
        self.t0=time.perf_counter()
        env=dict(os.environ)
        for k in ('ELECTRON_RUN_AS_NODE','ELECTRON_RENDERER_URL'):env.pop(k,None)
        if self.kind=='4.0':
            env.update(ZHI_ALLOW_MULTI_INSTANCE_FOR_QA='1',NODE_ENV='production')
        began=time.time()
        with (self.folder/'app.log').open('xb') as log:
            self.proc=subprocess.Popen(self.args,cwd=self.bin.parent,env=env,stdout=log,stderr=log,
                stdin=subprocess.DEVNULL,creationflags=subprocess.CREATE_NO_WINDOW)
        qa_cleanup.watch_process(self.profile, self.proc)
        proc=psutil.Process(self.proc.pid)
        self.report('start',pid=self.proc.pid,executable=str(self.bin),kind=self.kind)
        try:
            assert Path(proc.exe()).samefile(self.bin) and '--user-data-dir='+str(self.profile) in proc.cmdline()
        except psutil.NoSuchProcess:
            self.proc.wait(2)
        def candidate():
            if self.proc.poll() is not None:
                if self.kind=='edge' and self.proc.returncode==0 and not isinstance(self.proc,Relaunch):
                    child=wait(lambda:reassigned(self.bin,self.profile,proc.pid,began),8,'matching Edge relaunched browser')
                    self.proc=Relaunch(child)
                    qa_cleanup.watch_process(self.profile, self.proc)
                    self.report('relaunch',launcher_pid=proc.pid,child_pid=child.pid)
                else:raise RuntimeError(('early exit',self.proc.returncode))
            wins=[h for h,c,t in winlist(self.proc.pid) if c=='Chrome_WidgetWin_1' and min(browser_size(h))>320]
            return max(wins,key=lambda h:math.prod(browser_size(h)),default=None)
        self.hwnd=wait(candidate,28,'owned browser window')
        require_desktop(hwnd=self.hwnd)
        self.report('ready',hwnd=self.hwnd,size=browser_size(self.hwnd),dpi=u.GetDpiForWindow(self.hwnd))
        return self
    def close(self):
        if not self.proc:return
        if self.proc.poll() is None:
            if self.hwnd and self.owns(self.hwnd):self.msg(16,h=self.hwnd)
            try:self.proc.wait(12)
            except subprocess.TimeoutExpired:
                # Do not send keys to dialogs or affect any existing user's
                # processes. Kill only this exact disposable process's handle.
                self.report('abnormal-close',kind=self.kind)
                self.proc.kill();self.proc.wait(8)
        self.report('exit',code=self.proc.returncode)
    def __exit__(self,*err):
        self.close()
        if not err[0]:assert self.proc.returncode==0
def run_case(app,site,n,row,a):
    t=perf()
    samples=[]
    with app:
        row.update(pid=app.proc.pid,hwnd_ms=ms(t),flags=app.flags,dpi=u.GetDpiForWindow(app.hwnd))
        metrics=Sample(app)
        samples.append(metrics.system('created'))
        if n:
            wait(lambda:seen(site),25,'first controlled page')
            row.update(first_document_upper_ms=ms(t))
        app.resize(a.width,a.height)
        row['size']=browser_size(app.hwnd)
        if n>1 and app.kind!='4.0':
            # Chrome/Edge have no matching session fixture. Measure a real
            # multi-URL startup separately, recording how many actually loaded.
            limit=time.monotonic()+min(60,8+n*.5)
            while len(seen(site))<n and time.monotonic()<limit:
                memory_check()
                time.sleep(.4)
                samples.append(metrics.system('loading',False))
        row['initial']=pause_and_measure(metrics,'initial',samples,count=4,step=a.step)
        row['loaded']=sorted(seen(site))
        row['requests']=dict(Counter(v['path'] for v in site.events))
        row['rejected']=site.blocked
        row['sample_peak']=peak(samples)
        row['machine']=condition()
        row['renderers']=row['initial']['last']['roles'].get('renderer',0)
        if n:assert row['loaded'] and (row['loaded']==[0] if app.kind=='4.0' else True)
        if app.kind=='4.0':
            assert (app.profile/'browser-data').exists()
            assert any(p.name!='session.json' and p.name!='preferences.json' for p in app.profile.rglob('*') if p.is_file())
        else:assert (app.profile/'Default').is_dir()
    row['exit']=app.proc.returncode
    if app.kind=='4.0' and row['mode']=='blank':
        row['alias']='4.0 maps about:blank to its new tab. Not equivalent to a dedicated empty window.'
    elif app.kind=='4.0' and app.urls:
        saved=json.loads((app.profile/'browser-data/session.json').read_text('utf8'))
        row['persisted']=len(saved['tabs'])
        row['foreground']=saved['tabs'][saved['activeIndex']]['url']
        assert row['foreground']==app.urls[0] and row['persisted']==len(app.urls)
def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,default=None,help='Path to the sibling 5.0 runtime for traceability')
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--cases',default='blank,home,1,10,20,30,50,100')
    p.add_argument('--kinds',default='4.0,chrome,edge')
    p.add_argument('--width',type=int,default=1280)
    p.add_argument('--height',type=int,default=820)
    p.add_argument('--step',type=float,default=.55)
    a=p.parse_args()
    dest=a.run.resolve()
    assert dest.is_relative_to(TMP.resolve()) and not dest.exists()
    dest.mkdir(parents=True)
    out=dict(start=stamp(),machine=condition(),platform=platform.platform(),viewport=[a.width,a.height],
        script=digest(Path(__file__)),programs={},results=[],method='4.0 reads native v4 session fixture. Chrome/Edge open the same controlled URLs on the command line, not a lazy restoration. No forced scale, network name resolution blocked except loopback. Private commit per process, system caches uncontrolled.')
    modes=a.cases.split(',')
    assert all(k in ('blank','home','empty') or k.isdigit() and 1<=int(k)<=100 for k in modes)
    for kind in a.kinds.split(','):
        path=executable(kind)
        out['programs'][kind]=dict(file=str(path),sha256=digest(path) if path.is_file() else None)
        if kind=='4.0':out['programs'][kind]['asar']=digest(path.parent/'resources/app.asar')
        for mode in modes:
            n=int(mode) if mode.isdigit() else int(mode=='empty')
            row=dict(kind=kind,mode=mode,start=stamp(),status='pending')
            out['results'].append(row)
            try:
                if not path.is_file() or mode=='home' and kind!='4.0':
                    row.update(status='na',reason='no executable' if not path.is_file() else 'different default page')
                    continue
                available=psutil.virtual_memory().available//MB
                if available<3000+(36*n if kind!='4.0' else 400):
                    row.update(status='blocked',reason='memory pressure',available_mib=available)
                    continue
                with Site('ALPHA') as site:
                    urls=articles(site,n,empty=mode=='empty') if n else ['about:blank'] if mode=='blank' else []
                    app=Reference(dest/(kind+'-'+mode),kind,urls)
                    run_case(app,site,n,row,a)
                    row.update(status='alias' if row.get('alias') else 'pass')
            except Exception:
                row.update(status='failed',error=traceback.format_exc(limit=6))
                print(row['error'],flush=True)
            finally:
                row.update(end=stamp())
                print(kind,mode,row['status'],row.get('initial',{}).get('private_mib'),flush=True)
                save(a.run/'report.json',out)
    out.update(end=stamp(),counts=dict(Counter(r['status'] for r in out['results'])))
    save(a.run/'report.json',out)
    assert not out['counts'].get('failed')
if __name__=='__main__':
    main()
