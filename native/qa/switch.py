"""Warm loaded tab switching measured outside GPUI via WGC + UIA + loopback.
Only the selected, isolated test HWND is captured. No screen/input hooks.
Timing starts before mouse down. WGC capture timestamps use QPC, as does
perf_counter_ns on Windows. Each activation must yield a matching response
from the clicked page, with no request sent to the previous document.
"""
from accessible import *
from wake import perf,series,ms,until
from fixture import Seed,add_tabs
from gallery import save,stamp
from flows import Site
import threading

COLORS=((23,110,117),(141,64,117))
def article(k,delay=0):
    body="""<!doctype html><meta charset=utf-8><title>页 %K%</title>
    <style>html,body{margin:0;background:rgb(%COLOR%);color:white;height:100%}
    main{padding:45px;font:24px 'Microsoft YaHei UI'}</style>
    <main>浏览资料 %K%　<span>点击内容核对本页的响应</span></main>
    <script>
    function log(s){fetch('/event?q='+encodeURIComponent(s),{cache:'no-store'});}
    document.addEventListener('click',()=>{
       const report=()=>log('clicked-%K%');
       if(%MS%>0)setTimeout(report,%MS%);else report();
    });
    window.addEventListener('load',()=>log('loaded-%K%'));
    </script>"""
    return body.replace('%K%',str(k)).replace('%MS%',str(delay)).replace('%COLOR%',','.join(map(str,COLORS[k]))).encode(),'text/html; charset=utf-8'

class Markers:
    def __init__(self,app,nodes,style,seconds=280):
        # The timestamp here must come from WGC presentation frames.
        # PrintWindow samples on the inactive desktop do not measure it.
        from desktop_guard import require_desktop
        require_desktop(real_input=True)
        self.app=app
        assert app.owns(app.hwnd) and app.profile.is_relative_to(TMP.resolve())
        self.out=open(app.folder/'qpc.csv','w',encoding='utf8')
        self.out.write('frame_100ns,sampled_qpc,width,height,x,y,l0,l1,e0,e1,r0,g0,b0,r1,g1,b1,r2,g2,b2\n')
        frequency=C.c_longlong()
        assert C.windll.kernel32.QueryPerformanceFrequency(C.byref(frequency))
        self.frequency=frequency.value
        self.cmd=[str(TMP/'tools/frames.exe'),str(app.hwnd),str(app.proc.pid),'60',str(seconds)]
        self.cmd.extend(str(round(v)) for n in nodes for v in n['r'])
        self.elegant=style=='Elegant'
        self.frames=[]
        self.issues=[]
    def reader(self):
        for raw in iter(self.child.stdout.readline,b''):
            try:
                v=list(map(int,raw.split(b',')))
                self.out.write(raw.decode('ascii'))
                if len(v)!=19:raise ValueError(v)
                start=8 if self.elegant else 6
                a,b=v[start:start+2]
                t=v[0]*100
                sampled=v[1]*10**9//self.frequency
                pixels=[v[10:13],v[13:16],v[16:19]]
                page=next((i for i,color in enumerate(COLORS) if all(max(abs(x-y) for x,y in zip(rgb,color))<=10 for rgb in pixels)),None)
                self.frames.append(dict(t=t,observed=sampled,page=page,left=a,right=b,active=0 if a>b+10 else 1 if b>a+10 else None))
            except ValueError as e:self.issues.append(str(e))
    def __enter__(self):
        self.child=subprocess.Popen(self.cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,creationflags=subprocess.CREATE_NO_WINDOW)
        self.thread=threading.Thread(target=self.reader,daemon=True)
        self.thread.start()
        return self
    def __exit__(self,*_):
        if self.child.poll() is None:
            self.child.stdin.close()
            try:self.child.wait(4)
            except subprocess.TimeoutExpired:self.child.kill();self.child.wait()
        self.thread.join(3)
        self.out.close()
        self.app.report('capture',frames=len(self.frames),frequency=self.frequency,issues=self.issues,
            exit=self.child.returncode,error=self.child.stderr.read()[:240].decode('utf8','replace'))
    def snapshot(self):
        return self.frames[-1] if self.frames else {}
def request(app,x,y,h):
    pos=(x&65535)|((y&65535)<<16)
    app.msg(512,0,pos,h)
    moment=perf()
    app.msg(513,1,pos,h);app.msg(514,0,pos,h)
    return moment
def click_ready(app,point):
    try:
        h,x,y=app.child_at(*point)
        if not h or h==app.hwnd:return None
        return h,x,y
    except AssertionError:return None

def one(app,site,stream,targets,point,k,index):
    start_index=len(stream.frames)
    from_=len(site.events)
    expected=targets[k]
    offset=expected['r']
    pos=[round(offset[j]+offset[j+2]/2) for j in range(2)]
    before=stream.snapshot()
    start=request(app,*pos,app.hwnd)
    result=dict(which=k,iteration=index,request_ns=start,initial_page=before.get('page'),initial_tab=before.get('active'),initial_scores=[before.get('left'),before.get('right')])
    seen=0
    def settle():
        nonlocal seen
        while start_index+seen<len(stream.frames):
            s=stream.frames[start_index+seen];seen+=1
            if s['t']<start:continue
            if s['active']==k:result.setdefault('shell_ms',(s['t']-start)/1e6)
            if s['page']==k:result.setdefault('content_ms',(s['t']-start)/1e6)
            if s['active']==k and s['page']==k:return True
        return False
    visible=until(settle,1450)
    result['seen_ms']=ms(start)
    result['ready']=bool(visible)
    # Never click if either marker is wrong. This is an independent site
    # response measurement including capture, dispatch and loopback overhead.
    if visible and (route:=until(lambda:click_ready(app,point),400)):
        proof=request(app,route[1],route[2],route[0])
        result['test_input_ms']=(proof-start)/1e6
        clicked=until(lambda:next((e for e in site.events[from_:] if e['q'].startswith('clicked-')),None),1400)
        result['clicked']=clicked and clicked['q']
        if clicked:
            result['interactive_ms']=(clicked['mono_ns']-start)/1e6
            result['echo_ms']=(clicked['mono_ns']-proof)/1e6
    time.sleep(.068)
    frames=[f for f in stream.frames[start_index:] if f['t']>=start]
    result['frames']=len(frames)
    result['blank_frames']=sum(f['page'] is None for f in frames)
    result['early_frames']=sum(f['active']==1-k and f['page']==k for f in frames)
    result['stale_frames']=sum(f['active']==k and f['page']==1-k for f in frames)
    result['wrong_click']=result.get('clicked') not in (None,'clicked-'+str(k))
    result['timeout']=not visible or 'interactive_ms' not in result
    if visible:
        result['placeholder_ms']=max(0.,result['content_ms']-result['shell_ms'])
    result['ok']=bool(visible and result.get('clicked')=='clicked-'+str(k) and before.get('active')==1-k and before.get('page')==1-k)
    return result
def totals(rows):
    return dict(attempts=len(rows),success=sum(r['ok'] for r in rows),
        failure_rate=sum(not r['ok'] for r in rows)/max(1,len(rows)),
        timeouts=sum(r['timeout'] for r in rows),wrong=sum(r['wrong_click'] for r in rows),
        early=sum(bool(r['early_frames']) for r in rows),
        stale=sum(bool(r['stale_frames']) for r in rows),blank=sum(bool(r['blank_frames']) for r in rows),
        missing_response=sum('interactive_ms' not in r for r in rows),
        **{k:series([r[k] for r in rows if k in r and r['ok']]) for k in 
           ('shell_ms','content_ms','interactive_ms','placeholder_ms','seen_ms','echo_ms')})
def run(seed,site,a,out):
    site.files={f'/paper{k}':article(k,a.delay) for k in range(2)}
    def setup(state):
        add_tabs(state,[site.url+'/paper'+str(k) for k in range(2)])
        state['prefs'].update(style=a.style,system=False)
    with seed.prepare('switch',setup) as app:
        app.resize(1280,780)
        wait(lambda:site.count('loaded-0')==1,15,'foreground page')
        assert site.count('loaded-1')==0
        app.operate('zhi.tab.2.0')
        wait(lambda:site.count('loaded-1')==1,15,'secondary page')
        app.operate('zhi.tab.1.0',pause=.82)
        nodes=[app.item(f'zhi.tab.{n}.0') for n in (1,2)]
        out.update(dpi=u.GetDpiForWindow(app.hwnd),tabs=[v['r'] for v in nodes])
        app.shot('first')
        point=(630,500)
        with Markers(app,nodes,a.style) as m:
            out['frequency']=m.frequency
            if not until(lambda:m.frames,4000):raise RuntimeError('no WGC samples')
            time.sleep(.22)
            start=m.snapshot()
            print('markers',nodes,start,'now',perf(),flush=True)
            assert abs(start['t']-perf())<3*10**9 and start['observed']>=start['t']-10**6,'QPC mismatch'
            assert start['active']==0 and start['page']==0,'calibration failed'
            for i in range(-4,a.n):
                k=(i+1)%2
                row=one(app,site,m,nodes,point,k,i)
                out['warmup' if i<0 else 'switches'].append(row)
                out['overall']=totals(out['switches'])
                if not row['ok'] or i<0 or i%10==0:print(row,flush=True)
                if not row['ok']:
                    app.shot('fault-'+str(i))
                save(a.run/'report.json',out)
                if row['timeout'] and not until(lambda:m.snapshot().get('active')==k and m.snapshot().get('page')==k,1000):break
            out['capture_delay_ms']=series([(v['observed']-v['t'])/1e6 for v in m.frames])
        app.shot('last')
        out['loads']=[site.count(f'loaded-{i}') for i in (0,1)]
        out['marker_errors']=m.issues
        out['sampler_exit']=m.child.returncode
    out['exit']=app.proc.returncode
def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--style',choices=['Elegant','Lumen'],default='Lumen')
    p.add_argument('--delay',type=int,default=0)
    p.add_argument('--n',type=int,default=5)
    a=p.parse_args()
    assert 0<a.n<=300 and 0<=a.delay<1000
    seed=Seed(a.src,a.run)
    out=dict(start=stamp(),runtime=str(seed.src),build=seed.build,requested=a.n,style=a.style,delay=a.delay,
        method='WM_LBUTTONDOWN to WGC QPC first active title accent, all 3 independent page markers, and matching loopback post-paint click response (upper bound).',
        warmup=[],switches=[])
    try:
        with Site('ALPHA') as site:run(seed,site,a,out)
    finally:
        out['end']=stamp()
        save(a.run/'report.json',out)
    print(out['overall'])
    assert out['overall']['success']==a.n and out['loads']==[1,1] and not out['marker_errors'] and out['sampler_exit']==0
if __name__=='__main__':main()
