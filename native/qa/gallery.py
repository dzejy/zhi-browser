"""Render and inspect the 840 combinations through Windows UI Automation,
window messages and Windows Graphics Capture. No in-process command or QA
interface. Reuse only the blank database of the exact executable being tested.
"""
from accessible import *
from fixture import Seed,record,add_tabs
from flows import Site
import itertools,datetime,traceback
from PIL import ImageStat
from optics import sample as composited
from collections import Counter

SCENES=('home','history','downloads','settings','reading_ai')
SIZES=((1280,880),(600,880))
OPTIONS=list(itertools.product(('Lumen','Elegant'),range(7),(True,False),range(3)))

def save(file,obj):
    temp=file.with_suffix('.part')
    temp.write_text(json.dumps(obj,ensure_ascii=False,indent=1),encoding='utf8')
    temp.replace(file)
def stamp():
    return datetime.datetime.now().astimezone().isoformat(timespec='seconds')
def lookup(items,key):
    return next((i for i in items if i['id'].startswith(key+'.') and i['enabled'] and not i['off']),None)
def shape(i):
    return i['id'].rsplit('.',1)[0] if not i['id'].startswith('zhi.field.') else i['id']
def tool(app,name):
    code='zhi.tool.'+name
    if v:=lookup(view(app),code+'.0'):
        app.operate(v)
        return
    for parent in ['More','Menu']:
        if (v:=lookup(view(app),'zhi.tool.'+parent+'.0')):
            app.operate(v)
            for _ in range(12):
                tree=view(app)
                if (row:=lookup(tree,code+'.2')):
                    app.operate(row)
                    return
                rows=[i for i in tree if '.2.' in i['id']]
                if not rows:break
                app.wheel(*app.point_for(rows[len(rows)//2]),-4)
            app.clear()
    raise AssertionError('Missing tool '+name)

def measure(app,scene,w,h,name):
    nodes=app.save_access(name)
    dpi=u.GetDpiForWindow(app.hwnd)/96
    rect=W.RECT()
    assert u.GetClientRect(app.hwnd,C.byref(rect))
    im=app.shot(name)
    checks=[]
    labels=set()
    active=0
    short=[]
    all_bounds=[]
    for v in nodes:
        key=v['id'];x,y,a,b=v['r']
        if not v['name'].strip():checks.append('unnamed '+key)
        if key in labels:checks.append('duplicate '+key)
        labels.add(key)
        if v['off']:continue
        if min(a,b)<=0 or x< -1 or y< -1 or x+a>rect.right+1 or y+b>rect.bottom+1:
            checks.append('outside '+key)
        if not v['enabled']:continue
        active+=1
        if min(a,b)+.01<24*dpi:short.append((key,v['r']))
        all_bounds.append((shape(v),v['r']))
    if abs(w*dpi-rect.right)>1 or abs(h*dpi-rect.bottom)>1:checks.append('client size')
    if min(im.size)<200 or max(ImageStat.Stat(im.convert('RGB')).stddev)<5:checks.append('empty frame')
    if active<6:checks.append('no controls')
    wanted={'home':'zhi.field.home','history':'zhi.field.query','downloads':'zhi.dismiss.2','settings':'zhi.dismiss.2','reading_ai':'zhi.field.question'}[scene]
    if not any(v==wanted or v.startswith(wanted+'.') for v in labels):checks.append('missing '+wanted)
    if scene=='home' and w==1280 and len([v for v in labels if v.startswith('zhi.link.')])!=54:checks.append('home links')
    if scene!='home' and 'zhi.field.home' in labels:checks.append('background receives input')
    contrast=None
    if scene=='home' and w==1280:
        measured=composited(im,nodes)
        save(app.folder/(name+'.luma.json'),measured)
        contrast=dict(links=measured['minimum'],hint=measured['home']['ratio'],address=measured['address']['ratio'])
        for name_,value in contrast.items():
            if value<4.5:checks.append('check rendered contrast '+name_+' '+str(value))
    return dict(time=stamp(),contrast=contrast,scene=scene,width=w,height=h,device=[rect.right,rect.bottom],wgc=list(im.size),dpi=dpi,
        screen=name+'.png',tree=name+'.uia.json',nodes=len(nodes),active=active,issues=checks,small=short,
        geometry=hashlib.sha256(json.dumps(all_bounds).encode()).hexdigest(),status='fail' if checks or short else 'pass')

def run(app,site,row,save_progress):
    s=row['style']
    def frame(scene):
        for w,h in SIZES:
            app.resize(w,h)
            name=scene+'-'+str(w)
            shot=measure(app,scene,w,h,name)
            row['cases'].append(shot)
            save_progress()
        app.resize(*SIZES[0])
    with app:
        app.item('zhi.field.home',timeout=16)
        frame('home')
        app.operate('zhi.tab.2.0')
        wait(lambda:site.count('owner:ALPHA'),12,'fixture load')
        app.item('zhi.field.address')
        for scene,k in [('history','History'),('downloads','Downloads'),('settings','Settings')]:
            tool(app,k)
            app.item('zhi.dismiss.2')
            if k=='Downloads':
                app.operate(app.by_name('全部任务'))
                app.item('zhi.field.transfer-4')
            if lookup(view(app),'zhi.manage.2'):
                app.operate('zhi.manage.2')
                app.item('zhi.dismiss.2')
            frame(scene)
            app.clear()
        tool(app,'Read')
        app.by_name('存入资料库')
        app.operate('zhi.dock-left.2')
        app.item('zhi.undock.1')
        tool(app,'Ai')
        app.item('zhi.field.question')
        frame('reading_ai')
        app.clear()
        assert site.count('owner:ALPHA')==1
        assert site.count('click:')==0
    p=record(app.root/'library.sqlite3')['prefs']
    assert all(p[k]==row[k] for k in ('base','style','dark','density','accent')), 'look not applied'
    row['persisted']=True

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--samples',default='1,83')
    p.add_argument('--all',action='store_true')
    a=p.parse_args()
    seed=Seed(a.src,a.run)
    indices=list(range(len(OPTIONS))) if a.all else [int(i) for i in a.samples.split(',')]
    assert len(set(indices))==len(indices) and all(0<=i<len(OPTIONS) for i in indices)
    result=dict(start=stamp(),viewport_note='client in logical pixels / actual WGC size; reduced motion for static comparisons',
                sensors={n:hashlib.sha256(Path(__file__).with_name(n).read_bytes()).hexdigest() for n in ('optics.py','window.py','fixture.py','accessible.py')},driver=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                runtime=str(seed.src),build=seed.build,render='GPUI on Windows + CEF native child / WGC / UIA',
                cases=840,planned=len(indices)*10,groups=[])
    def sync():
        totals=Counter(c['status'] for r in result['groups'] for c in r['cases'])
        result['counts']={'pass':totals['pass'],'fail':totals['fail'],'skipped':0,'unrun':840-sum(totals.values())}
        save(a.run/'report.json',result)
    for i in indices:
        style,base,dark,density=OPTIONS[i]
        row=dict(index=i,start=stamp(),base=base,style=style,dark=dark,density=density,accent=6,cases=[],folder=f'case-{i:03d}')
        result['groups'].append(row)
        try:
            with Site('ALPHA') as site:
                def edit(state):
                    state['prefs'].update(style=style,base=base,accent=6,dark=dark,system=False,density=density,reduced=True)
                    add_tabs(state,['zhi://newtab',site.url+'/first'])
                app=seed.prepare(row['folder'],edit)
                run(app,site,row,sync)
        except Exception as exc:
            row['error']=traceback.format_exc()
            print(row['error'],flush=True)
        row['end']=stamp()
        sync()
        print(i,result['counts'],flush=True)
        if len(result['groups'])>=2 and all('error' in g for g in result['groups'][-2:]):break
    result['end']=stamp()
    sync()
    assert result['counts']['pass']==result['planned'] and all(g.get('persisted') for g in result['groups'])
if __name__=='__main__':main()