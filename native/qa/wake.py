"""Hot search and Little Zhi. Never inject global keys. Start in a fresh
profile with two app-local function bindings. The first character goes to
the new HWND as soon as the OS reports it. UIA independently confirms it.
The probe never writes through UIA and returns no field values."""
from accessible import *
from fixture import Seed
from gallery import save,stamp
import math,statistics

perf=time.perf_counter_ns
def series(samples):
    if not samples:return {'n':0}
    s=sorted(samples)
    return dict(n=len(s),median=statistics.median(s),p95=s[math.ceil(len(s)*.95)-1],peak=s[-1],minimum=s[0])
def ms(stamp):
    return (perf()-stamp)/1e6
def pulse(app,vk,handle):
    sc=u.MapVirtualKeyW(vk,0)
    app.msg(256,vk,1|(sc<<16),handle)
    app.msg(257,vk,0xc0000001|(sc<<16),handle)
def window(app,caption):
    return next((h for h,c,t in winlist(app.proc.pid) if t==caption and c=='Zed::Window'),None)
def until(fn,limit=2000):
    start=perf()
    while ms(start)<limit:
        if val:=fn():return val
        time.sleep(.001)
    return None
def display(app,h):
    assert app.owns(h)
    return bool(u.IsWindowVisible(h))
def attempt(app,parent,k,i,record=False,repeat=False):
    little=k=='little'
    title="智浏览器 · Little Zhi" if little else "智浏览器 · 搜索"
    field="zhi.field.lookup" if little else "zhi.field.commands"
    vk=0x77 if little else 0x76
    r=dict(index=i,pass_id=k,ok=False,lost=None,wrong=None,timeout=False,blank=None)
    assert app.owns(parent) and not window(app,title)
    start=perf()
    pulse(app,vk,parent)
    h=until(lambda:window(app,title),3500)
    if not h:
        r.update(timeout=True,ms=ms(start),reason='no visible auxiliary HWND')
        return r
    r.update(visible_ms=ms(start),hwnd=h)
    app.hwnd=h
    app.msg(258,ord('x'),1,h)
    r.update(first_char_ms=ms(start))
    # A non-mutating, bounded response from the same HWND. UIA below
    # independently proves that input made it to the intended field.
    result=C.c_size_t()
    r['responsive']=bool(u.SendMessageTimeoutW(h,0,0,0,2,1500,C.byref(result)))
    r['response_ms']=ms(start)
    if repeat:pulse(app,vk,parent)
    r['repeat']=repeat
    app.msg(258,ord('Q'),1,h)
    def checked():
        a=view(app)
        r['tree']=len(a);r['blank']=not bool(a)
        return next((v for v in a if v['id']==field),None)
    got=until(checked,2700)
    r['verification_ms']=ms(start)
    if got and got['marker']!=2:
        time.sleep(.18)
        got=checked()
    if record:
        app.save_access(f'{k}-{i}')
        app.shot(f'{k}-{i}')
    r['wrong']=not got or len([v for v in winlist(app.proc.pid) if v[2]==title])!=1
    r['marker']=got['marker'] if got else -2
    r['focus']=got['focus'] if got else None
    r['lost']=r['marker'] in (0,1,3)
    r['ok']=bool(not r['wrong'] and r['responsive'] and r['marker']==2)
    for _ in range(3):
        if not app.owns(h) or not u.IsWindowVisible(h):break
        pulse(app,27,h)
        if until(lambda:not u.IsWindowVisible(h),320):break
    if not until(lambda:not u.IsWindowVisible(h),1900):
        r.update(timeout=True,ok=False,reason='not closed')
    r['alive_hidden']=bool(u.IsWindow(h) and not u.IsWindowVisible(h))
    app.hwnd=parent
    return r

def stats(rows):
    passed=[r for r in rows if r['ok']]
    return dict(attempts=len(rows),success=len(passed),failure_rate=1-len(passed)/max(1,len(rows)),
        lost=sum(r['lost'] is True for r in rows),wrong=sum(r['wrong'] is True for r in rows),
        timeout=sum(r['timeout'] for r in rows),empty=sum(r['blank'] is True for r in rows),
        reused=sum(r['alive_hidden'] for r in passed),distinct_hosts=len({r['hwnd'] for r in passed}),
        first_char_ms=series([r['first_char_ms'] for r in passed]),
        all_visible_ms=series([r['visible_ms'] for r in rows if 'visible_ms' in r]),
        response_ms=series([r['response_ms'] for r in passed]),
        confirmed_by_uia_ms=series([r['verification_ms'] for r in passed]))
def plan(state):
    table=state['prefs']['shortcuts']['custom']
    table.update({'browser:desktop':'f7','space:little':'f8'})
def run(app,root,count,mode,out):
    tests=out['runs']
    with app:
        app.resize(1280,780)
        app.item('zhi.field.home')
        parent=app.hwnd
        for k in mode:
            test=dict(id=k,attempts=[],warmup=[])
            tests.append(test)
            for i in range(-3,count):
                result=attempt(app,parent,k,i,record=i in (-3,0,count-1),repeat=i==-1)
                test['warmup' if i<0 else 'attempts'].append(result)
                if i%10==0 or i<0 or not result['ok']:print(result,flush=True)
                test['stats']=stats(test['attempts'])
                save(root/'report.json',out)
                if result['timeout'] or i==-1 and not any(v['ok'] for v in test['warmup']):break
                time.sleep(.12)
            print(k,test['stats'],flush=True)
            app.hwnd=parent
            if any('智浏览器 ·' in x[2] for x in winlist(app.proc.pid)):break
        app.item('zhi.field.home')
        out['visible_after']=[c for _,c,_ in winlist(app.proc.pid)]
    out['exit']=app.proc.returncode

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--mode',default='search,little')
    p.add_argument('--n',type=int,default=5)
    a=p.parse_args()
    assert 0<a.n<=1000
    mode=a.mode.split(',')
    assert all(k in ('search','little') for k in mode)
    seed=Seed(a.src,a.run)
    out=dict(start=stamp(),runtime=str(seed.src),build=seed.build,requested=a.n,
             entry='Local F7 and F8 bindings via owned WM_KEYDOWN, no RegisterHotKey timing',
             result='WM_CHAR queued at first visible window, independently checked for exact xQ via UIA',
             runs=[])
    try:run(seed.prepare('wake',plan),a.run,a.n,mode,out)
    finally:
        out['end']=stamp()
        save(a.run/'report.json',out)
    assert len(out['runs'])==len(mode)
    assert all(t['stats']['success']==a.n for t in out['runs'])
if __name__=='__main__':main()