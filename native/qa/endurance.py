"""T22/T39 mixed Windows run for the actual executable, without test IPC.

Seed only a private copy of the exact build's pristine schema. Every operation
after launch goes through the application's own UI. A local, unforwardable,
three-route site verifies the receiver, cookie, active page and playback.
A timer alone is not a pass. Optional --qa also samples the view registry.
"""
from __future__ import annotations
from resources import *
from gallery import tool
from wake import attempt,window
from switch import click_ready,request
from contextlib import ExitStack
import sqlite3,threading,copy,hashlib,traceback,shutil,datetime,math,contextlib,random
from urllib.parse import urlsplit

OWNERS=['ALPHA','BRAVO','CHARLIE']
SPACES=[1,101,102]
SCOPES=[1,103,104]
GROUPS=[list(range(a,b)) for a,b in [(1,35),(35,68),(68,101)]]
TITLES=['日常','资料','阅读']
KEYS={'tab:next':'f3','tab:prev':'f4','browser:desktop':'f7','space:little':'f8',
      'tab:switch:1':'f2','space:preview':'f9','tab:close':'f10','browser:help':'','browser:style':'f1'}
def checksum(f):
    with Path(f).open('rb') as r:return hashlib.file_digest(r,'sha256').hexdigest()
def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='milliseconds')
def emit(path,row):
    with path.open('a',encoding='utf8') as f:f.write(json.dumps(row,ensure_ascii=False,separators=(',',':'))+'\n')
def responses(site,start,key):
    return [e for e in site.events[start:] if e['q']==key]
def event(site,start,key,timeout=15):
    return wait(lambda:responses(site,start,key),timeout,site.zone+' '+key)[0]
def install_fixtures(sites,run):
    """
    A generated silent VP8 clip, decoded by Chromium. Playback evidence needs
    a decoded frame, increasing currentTime and a matching site-side event.
    """
    clip=run/'silent.webm'
    cmd=[shutil.which('ffmpeg'),'-hide_banner','-nostdin','-loglevel','error','-f','lavfi','-i',
        'testsrc2=size=384x216:rate=20:duration=2','-c:v','libvpx','-threads','1','-deadline','realtime',
        '-b:v','230k','-an','-f','webm','-n',str(clip)]
    subprocess.run(cmd,check=True,creationflags=subprocess.CREATE_NO_WINDOW,timeout=25)
    data=clip.read_bytes()
    for k,site in enumerate(sites):
        site.files={'/clip.webm':(data,'video/webm')}
        for idx in GROUPS[k]+[0]:
            unit=str(idx)
            title=site.zone+' · '+(unit if idx else '临时文档')
            color=['#174c69','#4c3761','#165447'][k]
            body="""<!doctype html><html lang="zh"><meta charset="utf-8">
            <title>{TITLE}</title><style>
            body{font-family:"Microsoft Yahei UI",sans-serif;color:#162741;margin:0;background:#f5f8fd}
            main{max-width:960px;margin:auto;padding:30px}
            header{background:{COLOR};color:white;padding:16px 45px;font-weight:bold}
            video{display:block;margin:17px auto;background:#1f2830;min-height:140px;max-height:220px}
            button{display:block;margin:0 auto;font:inherit;padding:10px}
            </style><header>{TITLE}　　雪山文库</header><main><h1>风中积雪的形状</h1>
            <p>山脊两侧的风速和堆积量并不相同。比较甲、乙、丙三个观测点的记录时，还需要留意坡向和日照。</p>
            <video width=384 height=216 muted playsinline preload="none" src="/clip.webm"></video>
            <button>播放片段</button><p>本机只读观测样本 · {TITLE}</p></main>
            <script>
            const id='{ID}',v=document.querySelector('video');
            const out=s=>fetch('/event?q='+encodeURIComponent(s+'/'+id),{cache:'no-store'}).catch(()=>{});
            let done=false;
            addEventListener('load',()=>out('ready'));
            addEventListener('click',async()=>{
              done=false;v.currentTime=0;out('click');
              try{v.muted=true;await v.play();out('playing')}catch(e){out('error')}
            });
            v.addEventListener('timeupdate',()=>{
              if(!done && v.currentTime>=.35 && v.videoWidth>0 && v.readyState>=2) {
                done=true;v.pause();
                out('time/'+v.currentTime.toFixed(3)+'/'+v.getVideoPlaybackQuality().totalVideoFrames);
                out('played');
              }
            });
            </script></html>"""
            html=body.replace('{TITLE}',title).replace('{COLOR}',color).replace('{ID}',unit)
            site.files['/doc/'+unit]=(html.encode(),'text/html; charset=utf-8')
    return dict(clip_bytes=len(data),clip_sha256=checksum(clip),generator=cmd[1:-1])
def populate(data,sites):
    # All three routes address the same HTTP origin. The two proxies reply
    # locally. They have no forwarding code. Cookies must stay route-local.
    add_tabs(data,[sites[0].url+'/doc/'+str(i) for i in range(1,101)])
    p=data['prefs']
    p['shortcuts']['custom'].update(KEYS)
    p.update(style='Lumen',system=False)
    p['hands'].update(old_order=False,close_policy=0)
    for k,site in enumerate(sites):
        if k:
            w=copy.deepcopy(data['workspaces'][0])
            w.update(id=SPACES[k],environment=SCOPES[k],active=GROUPS[k][0],name=TITLES[k],icon=['🏠','📚','☃'][k])
            data['workspaces'].append(w)
            e=copy.deepcopy(data['environments'][0])
            e.update(id=SCOPES[k],name=site.zone,proxy=site.proxy)
            e['binding'].update(choice={'Local':site.proxy})
            data['environments'].append(e)
        else:data['environments'][0]['name']=site.zone
        for key in GROUPS[k]:
            data['tabs'][key-1].update(workspace=SPACES[k],environment=SCOPES[k])
    data['next_id']=105
def profile(app):
    return record(app.root/'library.sqlite3')
def durable(app,condition,detail,limit=14):
    def saved():
        try:
            data=profile(app)
            if data and condition(data):return data
        except (OSError,sqlite3.OperationalError):pass
    return wait(saved,limit,'persisted '+detail)
def default_active(state,k):
    return next(w['active'] for w in state['workspaces'] if w['id']==SPACES[k])
def snap(app,idx,phase):
    app.save_access(f'{idx:04}-{phase}')
    app.shot(f'{idx:04}-{phase}')
def press(app,key,delay=.19):
    pulse(app,0x6f+key,app.hwnd)
    if delay:time.sleep(delay)
def selected(app,tab,timeout=10):
    return app.item(f'zhi.tab.{tab}.0',where=lambda v:v['selected']==1,timeout=timeout)
def present(app,key):
    return any(n['id']==key and not n['off'] for n in view(app))
def lens_back(app):
    for _ in range(3):
        if not present(app,'zhi.field.lookup'):return
        app.key('escape')
    if present(app,'zhi.field.lookup'):raise RuntimeError('Peek still open')
def check_sites(sites,positions,run):
    failures=[]
    for k,site in enumerate(sites):
        chunk=site.events[positions[k]:]
        positions[k]+=len(chunk)
        for e in chunk:
            path=e['path']
            if path.startswith('/doc/') and int(path[5:]) not in GROUPS[k]+[0]:
                failures.append(('address',site.zone,path))
            if e['account'] and e['account']!='who='+site.zone:
                failures.append(('identity',site.zone,path))
            if path=='/event' and (e['account']!='who='+site.zone or e['q'].split('/')[-1] not in {str(t) for t in GROUPS[k]+[0]}):
                failures.append(('event',site.zone,e['q']))
        if chunk:emit(run/'traffic.ndjson',dict(time=now(),zone=site.zone,events=chunk))
    if failures:raise AssertionError(('unexpected network receiver',failures[:8]))
def responsive(app,h):
    val=C.c_size_t()
    return bool(app.owns(h) and u.SendMessageTimeoutW(h,0,0,0,2,1800,C.byref(val)))
def movie(app,site,tab,cycle):
    point=(604,490)
    route=wait(lambda:click_ready(app,point),8,'live child')
    i=len(site.events)
    start=request(app,route[1],route[2],route[0])
    event(site,i,'click/'+str(tab),6)
    event(site,i,'playing/'+str(tab),9)
    end=event(site,i,'played/'+str(tab),10)
    frame=next(e for e in site.events[i:] if e['q'].startswith('time/'))
    _,pos,frames,source=frame['q'].split('/')
    assert int(frames)>0 and float(pos)>=.35 and int(source)==tab
    cycle.update(video_frames=int(frames),video_time=float(pos),video_ms=round((end['mono_ns']-start)/1e6,2))
def crash_gpu(app):
    # Single disposable run only. Match exact managed executable, owner PID,
    # isolated profile, creation time, role and objects before perturbing it.
    main=psutil.Process(app.proc.pid)
    assert app.root.resolve().is_relative_to(TMP.resolve()) and app.profile.resolve().is_relative_to(app.folder.resolve())
    assert Path(main.exe()).samefile(app.bin) and '--profile-root='+str(app.profile) in main.cmdline()
    def matches():
        current=[]
        for child in main.children():
            try:
                if (child.ppid()==main.pid and child.create_time()>=main.create_time() and
                    Path(child.exe()).samefile(app.bin) and '--type=gpu-process' in child.cmdline()):
                    current.append(child)
            except (OSError,psutil.Error):pass
        return current
    candidates=matches()
    if len(candidates)!=1:raise RuntimeError('A unique owned Chromium GPU subprocess is required.')
    proc=candidates[0]
    assert proc.is_running() and main.is_running() and matches()==[proc]
    before=perf()
    proc.kill()
    proc.wait(12)
    def changed():
        return next((p for p in matches() if p!=proc),None)
    new=wait(changed,24,'a replacement GPU process in the same tree')
    return dict(stopped=proc.pid,recovered=new.pid,ms=ms(before),main_pid=main.pid)
class PulseLog:
    def __init__(self,app):
        self.app=app;self.h=app.hwnd
        self.phase='start';self.cycle=-1;self.quit=threading.Event()
        self.rows=[];self.errors=[];self.clock=time.monotonic()
        self.worker=threading.Thread(target=self.beat,daemon=True)
    def beat(self):
        while True:
            try:
                s=time.monotonic()
                alive=self.app.proc.poll() is None
                good=alive and responsive(self.app,self.h)
                e=dict(utc=now(),elapsed=round(s-self.clock,3),cycle=self.cycle,phase=self.phase,
                    process_alive=alive,message=good,delay_ms=round((time.monotonic()-s)*1000,2))
                self.rows.append(e)
                emit(self.app.folder/'heartbeat.ndjson',e)
                if not alive:break
            except Exception as exc:self.errors.append(str(exc))
            if self.quit.wait(12):break
    def __enter__(self):
        self.worker.start()
        return self
    def __exit__(self,*_):
        self.quit.set();self.worker.join(5)
    def summary(self):
        ticks=[v['elapsed'] for v in self.rows]
        delta=[b-a for a,b in zip(ticks,ticks[1:])]
        return dict(samples=len(ticks),failed=sum(not q['message'] for q in self.rows),
            max_gap_s=round(max(delta,default=0),2),gaps_over_30s=sum(v>30 for v in delta),
            max_response_ms=max((v['delay_ms'] for v in self.rows),default=None),errors=self.errors)

class Marathon:
    def __init__(self,app,sites,a,out):
        self.app=app;self.sites=sites;self.a=a;self.out=out;self.run=a.run
        self.positions=[0]*len(sites)
        self.offsets=[-1]*len(sites)
        self.paths=[set() for _ in sites]
        self.initial_hwnd=app.hwnd
        self.heartbeat=PulseLog(app)
        self.counters=Sample(app)
        self.began=time.monotonic();self.samples=[];self.data=[]
        self.failed=0;self.consecutive=0;self.fault=False
        self.num=0;self.style='Lumen'
        self.guard=[]
    def stage(self,step):
        self.heartbeat.phase=step
        self.current.update(last=step)
        emit(self.run/'steps.ndjson',dict(time=now(),iteration=self.num,step=step))
    def collect(self,label):
        row=self.counters.system(label)
        row['iteration']=self.num
        row['current_style']=self.style
        row['windows']=len(winlist(self.app.proc.pid))
        row['server_total']=sum(len(s.events) for s in self.sites)
        if row['tcp4'] and row['tcp4']['outside']:raise AssertionError('unexpected non-loopback listener')
        self.samples.append(row)
        return row
    def start(self):
        app=self.app
        proc=psutil.Process(app.proc.pid)
        assert Path(proc.exe()).samefile(app.bin)
        assert '--profile-root='+str(app.profile) in proc.cmdline()
        self.out.update(start_utc=now(),pid=proc.pid,image=proc.exe(),created_at=proc.create_time(),
            dpi=u.GetDpiForWindow(app.hwnd),first_hwnd=app.hwnd,folder=str(app.folder))
        self.out['machine']=condition()
        app.resize(1380,858)
        wait(lambda:self.sites[0].count('ready/1'),25,'initial real CEF page')
        selected(app,1)
        first=self.collect('initial')
        assert not any(s.events for s in self.sites[1:])
        assert {e['path'] for e in self.sites[0].events if e['path'].startswith('/doc/')}=={'/doc/1'}
        if app.trace:
            assert first['tabs']==100 and first['engine']['live']==1 and first['engine']['lazy']==99
        self.out['initial']=first
        snap(app,0,'startup')
        self.began=time.monotonic()
        self.out['clock_start']=now()
    def mark_style(self,style):
        app=self.app
        if self.style!=style:
            self.stage('switch-style')
            press(app,1)
            state=durable(app,lambda s:s['prefs']['style']==style,'style '+style)
            assert len(state['tabs'])==100
            if app.trace:app.state(lambda s:s['style']==style)
            self.style=style
        self.current['style']=self.style
    def arm(self):
        app=self.app
        k=self.num%3
        site=self.sites[k]
        self.current.update(identity=site.zone,space=SPACES[k])
        self.stage('activate-environment')
        app.operate(f'zhi.workspace.{SPACES[k]}.0')
        app.item(f'zhi.workspace.{SPACES[k]}.0',where=lambda v:v['selected']==1)
        if self.offsets[k]<0:
            event(site,0,'ready/'+str(GROUPS[k][0]),22)
            self.offsets[k]=0
        tab=GROUPS[k][self.offsets[k]]
        selected(app,tab)
        if app.trace:app.state(lambda s:s['active']==tab and s['env']==SCOPES[k] and s['doc'] and not s['loading'] and s['web'])
        self.paths[k].add(tab)
        self.current['tab']=tab
        return k,site,tab
    def auxiliary(self):
        app=self.app
        self.stage('auxiliary')
        mode='little' if self.num%2 else 'desktop'
        item=attempt(app,self.initial_hwnd,mode,self.num,record=self.num<2)
        self.current['auxiliary']=item
        assert item['ok'],item
        assert self.app.hwnd==self.initial_hwnd and responsive(app,self.initial_hwnd)
    def preview(self,site,tab,picture):
        self.stage('peek')
        app=self.app
        start=len(site.events);clock=perf()
        press(app,9)
        app.item('zhi.field.lookup')
        event(site,start,'ready/'+str(tab),18)
        self.current['peek_ms']=ms(clock)
        if app.trace:app.state(lambda s:s['lens'] and s['lens']['kind']=='Peek' and s['resources']['temporary']==1)
        if picture:snap(app,self.num,'peek')
        self.collect('preview')
        self.stage('return')
        lens_back(app)
        selected(app,tab)
        if app.trace:app.state(lambda s:not s['lens'] and not s['resources']['temporary'])
    def transient(self,site,tab,picture):
        self.stage('open-document')
        app=self.app
        start=len(site.events)
        app.operate('zhi.tab-new.0')
        app.item('zhi.field.address')
        app.type(self.sites[0].url+'/doc/0')
        app.key('enter')
        event(site,start,'ready/0')
        state=durable(app,lambda s:len(s['tabs'])==101 and sum(t['url'].endswith('/doc/0') for t in s['tabs'])==1,'open temporary document')
        temporary=next(t for t in state['tabs'] if t['url'].endswith('/doc/0'))
        assert temporary['environment']==SCOPES[self.num%3]
        selected(app,temporary['id'])
        self.current['opened']=temporary['id']
        self.stage('tool')
        m=['Tasks','Downloads','History','Proxy','Performance','Ai'][self.num%6]
        self.current['tool']=m
        tool(app,m)
        app.item('zhi.dismiss.2',timeout=7)
        if picture:snap(app,self.num,'panel-'+m)
        self.collect('tool')
        app.clear();app.no_dialog()
        self.stage('close-document')
        selected(app,temporary['id'])
        press(app,10)
        state=durable(app,lambda s:len(s['tabs'])==100 and not any(t['id']==temporary['id'] for t in s['tabs']),'closed temporary document')
        selected(app,tab)
        assert len(state['workspaces'])==3 and len(state['environments'])==3
        if app.trace:app.state(lambda s:s['active']==tab and s['tabs']==100)
    def sleep(self,k,target):
        self.stage('sleep-others')
        sleep_others(self.app,SPACES[k])
        if self.app.trace:
            def asleep(s):
                a=next((t for t in s['page_states'] if t[0]==target),None)
                return a and a[4]=='Sleeping' and not s['resources']['retiring']
            self.app.state(asleep,24)
        else:time.sleep(1.1)
    def rollover(self,k,site,tab,picture):
        self.stage('next')
        app=self.app
        following=(self.offsets[k]+1)%len(GROUPS[k])
        new=GROUPS[k][following];start=len(site.events)
        self.current.update(new_tab=new)
        press(app,3)
        selected(app,new)
        event(site,start,'ready/'+str(new))
        self.paths[k].add(new)
        if app.trace:app.state(lambda s:s['active']==new and not s['loading'] and s['web'])
        time.sleep(.43)
        self.sleep(k,tab)
        self.collect('sleep')
        self.stage('wake')
        start=len(site.events)
        before=perf()
        press(app,4)
        selected(app,tab)
        got=event(site,start,'ready/'+str(tab))
        self.current['wake_ms']=round((got['mono_ns']-before)/1e6,2)
        if app.trace:app.state(lambda s:s['active']==tab and not s['loading'] and s['web'])
        if picture:snap(app,self.num,'woke')
        self.stage('next-live')
        again=len(site.events)
        press(app,3)
        selected(app,new)
        time.sleep(.25)
        assert not responses(site,again,'ready/'+str(new)), 'Unexpected reload on live activation'
        self.offsets[k]=following
        self.sleep(k,tab)
        state=durable(app,lambda s:len(s['tabs'])==100 and default_active(s,k)==new,'current page')
        assert state['prefs']['style']==self.style
    def cycle(self):
        app=self.app
        k,site,tab=self.arm()
        self.mark_style('Elegant' if self.num%2 else 'Lumen')
        picture=self.num<self.a.photos or self.num%self.a.every==0
        if self.num==self.a.gpu_at and not self.fault:
            self.stage('controlled-gpu-exit')
            self.fault=True
            replacement=crash_gpu(app)
            self.current['gpu_recovery']=replacement
            self.out['gpu_recovery']=replacement
            time.sleep(1.)
            selected(app,tab)
            snap(app,self.num,'gpu-replacement')
        self.stage('play-muted')
        movie(app,site,tab,self.current)
        if 'gpu_recovery' in self.current:self.out['gpu_recovery']['playback_verified']=True
        self.collect('played')
        self.preview(site,tab,picture)
        self.auxiliary()
        self.transient(site,tab,picture)
        self.rollover(k,site,tab,picture)
        self.stage('rest')
        time.sleep(self.a.settle)
        row=self.collect('rest')
        self.current['rest']=row
        if app.trace:
            e=row['engine']
            assert row['tabs']==100 and e['temporary']==0 and e['shown']==1 and e['pending']<5 and e['retiring']==0 and e['views']<=3,e
        assert row['windows']==1 and responsive(app,app.hwnd)
        assert row['missed']==0 and row['processes']>=2,row
        check_sites(self.sites,self.positions,self.run)
        self.stage('finished')
    def status(self):
        rows=self.data
        good=[d for d in rows if d.get('ok')]
        self.out.update(latest=now(),cycles=len(rows),passed=len(good),failed=len(rows)-len(good),
            first_bad=[v['index'] for v in rows if not v.get('ok')][:10],
            seconds=round(time.monotonic()-self.began,3),styles=dict(Counter(v['style'] for v in good)),
            identities=dict(Counter(v['identity'] for v in good)),unique=[len(a) for a in self.paths],
            wake_ms=series([d['wake_ms'] for d in good]),loops_s=series([d['seconds'] for d in good]),
            tools=dict(Counter(v['tool'] for v in good)),heart=self.heartbeat.summary(),peak=peak(self.samples),
            requests={s.zone:dict(total=len(s.events),blocked=s.blocked) for s in self.sites})
        if good:self.out['steady']=trends(good)
        save(self.run/'report.json',self.out)
    def reset(self):
        # Recover only from temporary presentation issues on the same process.
        # Never overwrite a profile, kill the main process or skip an assertion.
        app=self.app
        app.hwnd=self.initial_hwnd
        if not responsive(app,app.hwnd):return False
        for title in ('智浏览器 · 搜索','智浏览器 · Little Zhi'):
            for _ in range(4):
                if not (h:=window(app,title)):break
                pulse(app,27,h);time.sleep(.28)
        app.clear()
        lens_back(app)
        state=profile(app)
        k=self.num%3
        if len(state['tabs'])==101:
            doc=next((t for t in state['tabs'] if t['url']==self.sites[0].url+'/doc/0'),None)
            if not doc:return False
            selected(app,doc['id'])
            press(app,10)
            state=durable(app,lambda d:len(d['tabs'])==100,'recovery')
        if len(state['tabs'])!=100:return False
        self.style=state['prefs']['style']
        app.operate(f'zhi.workspace.{SPACES[k]}.0')
        press(app,2)
        selected(app,GROUPS[k][0])
        self.offsets[k]=0
        sleep_others(app,SPACES[k]);time.sleep(1.7)
        return True
    def loop(self):
        self.start()
        with self.heartbeat:
            while self.num<self.a.cycles or time.monotonic()-self.began<self.a.seconds:
                if self.num and self.a.seconds and time.monotonic()-self.began>self.a.seconds+480:
                    raise TimeoutError('insufficient completed cycles within the observation period')
                self.heartbeat.cycle=self.num
                t=time.monotonic()
                self.current=dict(index=self.num,start=now(),ok=False)
                try:
                    memory_check()
                    self.cycle()
                    self.current.update(ok=True)
                    self.consecutive=0
                except Exception as e:
                    self.current['error']=traceback.format_exc(limit=6)
                    self.failed+=1;self.consecutive+=1
                    print(self.current['error'],flush=True)
                    try:
                        self.app.hwnd=self.initial_hwnd
                        snap(self.app,self.num,'fault')
                    except Exception:pass
                    if ('unexpected network' in str(e) or 'listener' in str(e) or 'less than 3 GiB' in str(e) or
                        self.failed>self.a.recoveries or self.consecutive>=3 or not self.reset()):raise
                    self.current['recovered']=True
                finally:
                    check_sites(self.sites,self.positions,self.run)
                    self.current.update(end=now(),seconds=round(time.monotonic()-t,3))
                    emit(self.run/'cycles.ndjson',self.current)
                    self.data.append(self.current)
                    self.status()
                    self.app.report('cycle',index=self.num,ok=self.current['ok'],last=self.current['last'] if 'last' in self.current else '',
                        seconds=self.current['seconds'],memory=self.current.get('rest',{}).get('private_mib'),total=self.out['passed'])
                self.num+=1
            self.out.update(clock_end=now(),complete=True)
        self.status()
        snap(self.app,self.num,'done')
        if self.a.gpu_at>=0:assert self.out.get('gpu_recovery',{}).get('playback_verified')
        assert self.out['passed']>=self.a.cycles and self.out['seconds']>=self.a.seconds

def trends(valid):
    # Report the raw shape, not an automatic diagnosis of a leak. Separate
    # repeated stops from the first warm-up and keep role totals inspectable.
    tail=valid[min(len(valid)//3,6):]
    d=dict(samples=len(valid),steady=len(tail),start_index=tail[0]['index'])
    def describe(key,vals):
        n=len(vals)
        if not n:return
        f=max(1,min(10,n//3))
        center=(n-1)/2
        slope=sum((i-center)*x for i,x in enumerate(vals))/max(0.01,sum((i-center)**2 for i in range(n)))
        d[key]=dict(min=min(vals),max=max(vals),first=statistics.median(vals[:f]),last=statistics.median(vals[-f:]),
                    slope_per_loop=round(slope,5),n=n)
    for key in ('processes','private_mib','resident_mib','threads','handles','gpu_mib','group_cpu','machine_cpu','windows','ram_percent'):
        describe(key,[r['rest'][key] for r in tail if r['rest'].get(key)!=None])
    for scope,key in [('engine','live'),('engine','views'),('engine','requests'),('engine','pending'),
                      ('tcp4','listen'),('tcp4','established'),('roles','renderer'),('roles','gpu')]:
        describe(scope+'_'+key,[r['rest'][scope][key] for r in tail if (r['rest'].get(scope) or {}).get(key) is not None])
    return d
def main():
    ap=argparse.ArgumentParser()
    ap.add_argument('--src',type=Path,required=True)
    ap.add_argument('--run',type=Path,required=True)
    ap.add_argument('--cycles',type=int,default=3)
    ap.add_argument('--seconds',type=float,default=0)
    ap.add_argument('--settle',type=float,default=2.)
    ap.add_argument('--qa',action='store_true')
    ap.add_argument('--gpu-at',type=int,default=-1)
    ap.add_argument('--photos',type=int,default=2)
    ap.add_argument('--every',type=int,default=50)
    ap.add_argument('--recoveries',type=int,default=0)
    a=ap.parse_args()
    if not __debug__:raise RuntimeError('Assertions required')
    assert 1<=a.cycles<=3000 and 0<=a.seconds<=12*3600 and .3<=a.settle<=45 and a.every>0
    assert not a.run.exists()
    seed=Seed(a.src,a.run)
    out=dict(requested_cycles=a.cycles,requested_seconds=a.seconds,settle_s=a.settle,gpu_at=a.gpu_at,qa=a.qa,
             root=str(seed.src),build=seed.build,script=checksum(__file__),prepared=now(),complete=False)
    save(a.run/'report.json',out)
    try:
        with ExitStack() as stack:
            origin=stack.enter_context(Site(OWNERS[0]))
            sites=[origin]+[stack.enter_context(Site(tag,origin.server_port)) for tag in OWNERS[1:]]
            out['media']=install_fixtures(sites,a.run)
            app=seed.prepare('session',lambda data:populate(data,sites))
            app.trace=a.qa
            with app:
                runner=Marathon(app,sites,a,out)
                runner.loop()
            out.update(exit=app.proc.returncode,closed=now())
            final=profile(app)
            assert len(final['tabs'])==100 and len(final['workspaces'])==3 and len(final['environments'])==3
            assert {t['url'] for t in final['tabs']}=={origin.url+'/doc/'+str(i) for i in range(1,101)}
            out.update(persisted=len(final['tabs']),rechecked=app.evidence())
            assert out['build']==out['rechecked']
            check_sites(sites,runner.positions,a.run)
            assert not out['failed'] and not out['heart']['failed'] and not out['heart']['errors'] and not out['heart']['gaps_over_30s']
            out['valid']=True
    except BaseException:
        out.update(valid=False,error=traceback.format_exc(limit=10))
        raise
    finally:
        out['ended']=now()
        save(a.run/'report.json',out)
if __name__=='__main__':main()
