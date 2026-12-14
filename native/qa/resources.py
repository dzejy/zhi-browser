"""Resource stages shared by QA and uninstrumented desktop builds.

All pages are ordinary same-site controlled articles. Restore, activation,
whole-group sleep, single-page wake and group close use the product's
public inputs. Optional QA snapshots are observations only. Stop on unsafe
machine pressure, and keep the last checkpoint on every failure.
"""
from __future__ import annotations
from accessible import *
from fixture import Seed,record,add_tabs
from gallery import save,stamp,lookup
from wake import pulse,ms,perf,series
from flows import Site,PAGE
from counters import Sample,peak,condition
from collections import Counter
import statistics

class Driver(Client):
    pass
def make_article(idx):
    body=PAGE.replace('%ZONE%','ALPHA').replace('%TONE%','#0e6473').replace('%PAPER%','#eef5ff')
    body=body.replace('雪山 · ALPHA',f'阅读 {idx:03d}').replace('雪山图书馆</h1>',f'雪山图书馆 · {idx:03d}</h1>')
    return body.replace('</script>',f'window.addEventListener("load",()=>send("ready/{idx:03d}"));</script>').encode(),'text/html; charset=utf-8'
def articles(site,n,empty=False):
    empty_doc=(b'<!doctype html><meta charset="utf-8"><title>Empty</title><script>addEventListener("load",()=>fetch("/event?q=ready/000"))</script>','text/html; charset=utf-8')
    site.files={f'/article-{i}':empty_doc if empty else make_article(i) for i in range(n)}
    return [site.url+k for k in site.files]
def plan(state,urls,style='Lumen'):
    if urls:add_tabs(state,urls)
    p=state['prefs']
    p.update(style=style,system=False)
    p['shortcuts']['custom'].update({'tab:next':'f3','tab:prev':'f4','browser:desktop':'f7','space:little':'f8'})
def seen(site):
    return {int(e['q'][6:]) for e in site.events if e['q'].startswith('ready/')}
def trace(app):
    s=app.read() if app.trace else None
    if not s:return {}
    vals=Counter(v[4] for v in s['page_states'])
    return {'pages':dict(vals),'active':s['active'],'tabs':s['tabs'],'error':s['error'],'snapshot':s.get('resources')}
def node(app,label,limit=24):
    last=None
    still=0
    for i in range(limit):
        items=view(app)
        candidate=next((v for v in items if v['id'].startswith('zhi.') and label in v['name'] and '.2.' in v['id'] and v['r'][3]>=24 and v['enabled'] and not v['off']),None)
        if candidate:return candidate
        nodes=[v for v in items if '.2.' in v['id'] and v['enabled'] and not v['off'] and v['r'][3]>=20]
        if not nodes:
            time.sleep(.1);continue
        descriptions=[v['name'][:32] for v in nodes]
        # In a long review list only the cancel/back buttons may be
        # actionable. Track visible labels and geometry as well as controls.
        viewport=tuple((v['id'],v['name'],tuple(v['r'])) for v in items
                       if not v['off'] and '.2.' in v['id'])
        still=still+1 if viewport==last else 0
        last=viewport
        # Non-interactive rows may be absent from the accessibility tree.
        # Keep the hard scroll bound if there is no reliable progress marker.
        if still>=4 and len(viewport)>len(nodes)+2:break
        mid=nodes[len(nodes)//2]
        app.wheel(*app.point_for(mid),-4,pause=.23)
    app.save_access('missed')
    raise RuntimeError(('No control',label,descriptions if last else []))
def settle(app,condition,timeout=18):
    if app.trace:return wait(lambda:condition(trace(app)),timeout,'logical and CEF states')
    # An uninstrumented build reports its own visible status via public
    # controls. OS counters and the server still work with no QA snapshot.
    time.sleep(2.)
def sleep_others(app,ws=1):
    app.operate(f'zhi.workspace.{ws}.0',button='right')
    app.operate(node(app,'休眠空闲页'))
    app.no_dialog()
def close_others(app,id=1):
    app.operate(f'zhi.tab.{id}.0',button='right')
    app.operate(node(app,'关闭其他'))
    app.operate(node(app,'确认关闭'))
    app.no_dialog()
def pause_and_measure(metrics,stage,samples,count=4,step=.42):
    current=[]
    for _ in range(count):
        time.sleep(step)
        row=metrics.system(stage)
        current.append(row);samples.append(row)
    result={k:statistics.median(v for r in current if (v:=r.get(k)) is not None)
            for k in ('private_mib','resident_mib','handles','group_cpu','machine_cpu','gpu_mib','processes','threads')
            if any(r.get(k)!=None for r in current)}
    result.update(last=current[-1],peak=peak(current))
    return result
def memory_check():
    if psutil.virtual_memory().available<3*1024**3:
        raise RuntimeError('Stopping workload with less than 3 GiB available.')
def load_all(app,n,site,metrics,samples,store):
    times=[]
    for i in range(1,n):
        memory_check()
        start=perf()
        pulse(app,0x72,app.hwnd)
        wait(lambda:i in seen(site),12,'activate article '+str(i))
        times.append(ms(start))
        if app.trace:
            app.state(lambda s:s['active']==i+1 and not s['loading'] and s['doc']>0,12)
        time.sleep(.055)
        samples.append(metrics.system('loading',i%4==0 or i==n-1))
        if i%10==0:app.report('loaded',count=i+1,private=samples[-1]['private_mib'])
    if n>1:
        pulse(app,0x72,app.hwnd)
        app.item('zhi.tab.1.0',where=lambda v:v['selected']==1)
    store.update(first_load_upper_ms=series(times),loaded=sorted(seen(site)),load_peak=peak(samples))
def perform(app,n,mode,row,site,a):
    elapsed=perf()
    samples=[]
    with app:
        row.update(hwnd_ms=ms(elapsed),dpi=u.GetDpiForWindow(app.hwnd),snapshot=app.trace)
        metrics=Sample(app)
        samples.append(metrics.system('created'))
        if n:
            wait(lambda:0 in seen(site),15,'foreground article')
            row.update(first_document_upper_ms=ms(elapsed))
        app.resize(a.width,a.height)
        row['start_status']=trace(app)
        row['initial']=pause_and_measure(metrics,'initial',samples,step=a.step)
        row['initial_pages']=sorted(seen(site))
        if n:assert row['initial_pages']==[0],row['initial_pages']
        assert not site.blocked or n
        app.report('initial',n=n,mode=mode,memory=row['initial'].get('private_mib'),pages=row['initial_pages'])
        if a.photo:app.shot('initial')
        if n>1 and a.restore_only is False:
            load_all(app,n,site,metrics,samples,row)
            row['live']=pause_and_measure(metrics,'loaded',samples,step=a.step)
            row['live_status']=trace(app)
            if a.photo:app.shot('loaded')
            sleep_others(app)
            settle(app,lambda t:t.get('pages',{}).get('Sleeping')==n-1,40)
            row['sleep']=pause_and_measure(metrics,'asleep',samples,5,a.step)
            row['sleep_status']=trace(app)
            app.report('sleep',status=row['sleep_status'],memory=row['sleep'].get('private_mib'))
            if a.photo:app.shot('asleep')
            before=site.count('ready/001')
            wakeup=perf()
            pulse(app,0x72,app.hwnd)
            wait(lambda:site.count('ready/001')==before+1,15,'actual wake')
            row['wake_upper_ms']=ms(wakeup)
            if app.trace:app.state(lambda s:s['active']==2 and not s['loading'])
            pulse(app,0x73,app.hwnd)
            app.item('zhi.tab.1.0',where=lambda v:v['selected']==1)
            time.sleep(.78)
            close_others(app)
            settle(app,lambda t:t.get('tabs')==1,40)
            row['closed']=pause_and_measure(metrics,'others-closed',samples,5,a.step)
            row['closed_status']=trace(app)
            if a.photo:app.shot('closed')
            assert len(seen(site))==n
        row['sample_peak']=peak(samples)
        row['requests']={k:v for k,v in sorted(Counter(t['path'] for t in site.events).items())}
        row['machine']=condition()
    row['exit']=app.proc.returncode
    state=record(app.root/'library.sqlite3')
    row['persisted_tabs']=len(state['tabs'])
    if n>1 and not a.restore_only:assert len(state['tabs'])==1
    row.update(passed=True,end=stamp())

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--cases',default='blank,lumen,elegant,1,10,20,30,50,100')
    p.add_argument('--qa',action='store_true')
    p.add_argument('--width',type=int,default=1280)
    p.add_argument('--height',type=int,default=820)
    p.add_argument('--step',type=float,default=.5)
    p.add_argument('--restore-only',action='store_true')
    p.add_argument('--photo',action='store_true')
    p.add_argument('--keep-going',action='store_true')
    a=p.parse_args()
    cases=a.cases.split(',')
    assert all(v in ('blank','empty','lumen','elegant') or v.isdigit() and 1<=int(v)<=100 for v in cases)
    seed=Seed(a.src,a.run)
    out=dict(start=stamp(),build=seed.build,src=str(seed.src),machine=condition(),qa=a.qa,requested=cases,
        viewport=[a.width,a.height],step_s=a.step,notes='Fresh synthetic SQLite clone per case. Cold profile, OS file cache uncontrolled. Private commit and summed resident memory, PDH dedicated process GPU, own IPv4 table counts. CPU relative to all logical processors. No persisted user data.',
        results=[])
    for i,mode in enumerate(cases):
        with Site('ALPHA') as site:
            n=int(mode) if mode.isdigit() else int(mode=='empty')
            urls=articles(site,n,empty=mode=='empty') if n else ['zhi://blank'] if mode=='blank' else []
            app=seed.prepare(f'case-{i:02d}-{mode}',lambda state:plan(state,urls,'Elegant' if mode=='elegant' else 'Lumen'))
            app.trace=a.qa
            row=dict(start=stamp(),mode=mode,folder=app.folder.name,passed=False)
            out['results'].append(row)
            try:perform(app,n,mode,row,site,a)
            except BaseException as e:
                row['error']=traceback.format_exc(limit=5)
                print(row['error'],flush=True)
                if not a.keep_going or not isinstance(e,Exception):raise
            finally:save(a.run/'report.json',out)
    out.update(end=stamp(),passed=sum(r['passed'] for r in out['results']))
    save(a.run/'report.json',out)
    assert out['passed']==len(cases)
if __name__=='__main__':main()
