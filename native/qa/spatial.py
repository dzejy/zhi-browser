"""T44–T49. Click positions from visible windows and actual screen scale.
All pages, workspaces and bookmarks are synthetic, never a user's profile.
The physical input stream and monitor configuration remain untouched."""
from layouts import Session,tool,lookup,select,commit,visible,state_json,Site,record_site,wait
from movie import Clip
from pathlib import Path
from contextlib import nullcontext
import time, argparse, math, json, re, hashlib

def point(r):
    x,y,w,h=r
    return x+w*.5,y+h*.5

def box(s,key,depth=0):
    return next((r for _,a,r,d in s['hits'] if a==key and d==depth),None)

def fit(s,r):
    x,y,w,h=r;_,_,ww,hh=s['size']
    return 0<=x<=ww and 0<=y<=hh and x+w<=ww+.2 and y+h<=hh+.2 and w>0 and h>0

def visible_spaces(s):
    return [(int(key[6:-1]),r) for _,key,r,d in s['hits'] if key.startswith('Space(') and not d]

def measure(app,key,trigger,kind='',side=None,ctx=None):
    s=app.state(lambda s:s.get('popup') and s.get('panel') and s['panel']['state']=='Near')
    panel=s['popup'];x,y,w,h=panel;tx,ty,tw,th=trigger
    dx=max(0,x-tx-tw,tx-x-w);dy=max(0,y-ty-th,ty-y-h)
    gap=math.hypot(dx,dy)
    app.report('popup-anchor',key=key,kind=kind,side=side,client=s['size'][2:],scale=s['scale'],trigger=trigger,
               panel=panel,edge_distance=round(gap,2),layers=s['layers'],style=s['style'],target=s['panel']['target'])
    assert fit(s,panel) and gap<=9,(key,panel,trigger,kind)
    if ctx is not None:
        assert s['web']==ctx['web']
        assert (s['active'],s['env'],s['doc'])==(ctx['active'],ctx['env'],ctx['doc'])
    if side is not None and kind=='toolbar':
        half=s['size'][2]*.5
        assert (tx+tw*.5<half)==(side=='Left'),(panel,trigger)
        assert abs((x-tx) if side=='Left' else (x+w-tx-tw))<9
    return s

def style(app,want):
    if app.state()['style']!=want:
        tool(app,'Style')
        app.panel_click('Pick(Style)')
        app.clear_layers()
        app.state(lambda s:s['style']==want and not s['writing_prefs'],10)

def rows(app):
    s=app.state()
    result=visible_spaces(s)
    assert s['ws'] in [k for k,r in result]
    plus=box(s,'Show(Create)')
    assert plus and fit(s,plus) and min(plus[2:])>=24
    controls=[r for _,r in result]
    if box(s,'Show(Spaces)'):controls.append(box(s,'Show(Spaces)'))
    controls.append(plus)
    for r in controls:assert min(r[2:])>=24 and fit(s,r),r
    for r,n in zip(controls,controls[1:]):
        assert r[0]+r[2]-.1<=n[0]<=r[0]+r[2]+10,(r,n)
    app.report('workspaces-visible',width=s['size'][2],vertical=s['theme']['vertical'],at=s['ws'],
               locations=result,plus=plus,overflow=box(s,'Show(Spaces)'))
    return result

def direct(app,k):
    trigger=box(app.state(),f'Space({k})')
    assert trigger
    app.click(f'Space({k})',0)
    s=app.state(lambda s:s['ws']==k and not s['popup'])
    return s['env']

def create(app,i):
    old=app.state()
    trigger=box(old,'Show(Create)')
    app.click('Show(Create)',0)
    s=measure(app,'Show(Create)',trigger,'new workspace')
    assert s['popup'][2]<s['size'][2]*.85 and s['focus']=='Some(Name)'
    app.type('校对' if i in (2,3) else ('查阅'+str(i)+'中文标题测试两份同名文件只在临时资料中打开'))
    if i%2:app.key('enter')
    else:app.panel_click('Create')
    s=app.state(lambda s:s['ws']!=old['ws'] and not s['popup'],12)
    wait(lambda:any(v['id']==s['ws'] and v['environment']==s['env'] for v in state_json(app)['workspaces']),8,'check committed new workspace')
    return s['ws'],s['env']

def drag_cancel(app,r,t):
    scale=app.state()['scale']
    def pos(u):
        x,y=map(lambda v:round(v*scale),point(u));return x|(y<<16)
    app.msg(512,0,pos(r));app.msg(513,1,pos(r));time.sleep(.12)
    app.msg(512,1,pos(t));time.sleep(.21)
    app.key('escape')
    app.msg(514,0,pos(t));time.sleep(.32)

def workspaces(app,args,look):
    app.resize(1440,898)
    style(app,look)
    rows(app);app.shot('01-first')
    ids=[(1,1)]
    with Clip(app,'direct-and-create',fps=15,limit=72) if args.movies else nullcontext():
        ids.extend([create(app,2),create(app,3)])
        assert len(set(k for k,e in ids))==3
        assert len(set(e for k,e in ids))==3
        for k,e in ids:assert direct(app,k)==e
        v=rows(app)
        assert len(v)==3
        app.click(f'Space({ids[1][0]})',0,button='right')
        s=app.state(lambda s:s['popup'] and s['top']=='管理工作区')
        assert s['ws']==ids[2][0]
        app.shot('02-context')
        app.clear_layers()
        drag_cancel(app,v[0][1],v[1][1])
        assert rows(app)==v
        app.report('drag-cancelled',order=[k for k,r in v])
    for i in range(4,13):ids.append(create(app,i))
    assert len(set(k for k,e in ids))==12
    assert len(set(e for k,e in ids))==12
    ws=state_json(app)['workspaces']
    assert [w['id'] for w in ws]==[k for k,e in ids]
    assert ws[1]['name']==ws[2]['name']=='校对'
    for orientation in (False,True):
        if orientation:
            tool(app,'Layout');select(app,'Flip(Vertical)');commit(app)
            lookup(app,lambda t:t['vertical'])
        for width,height in [(2560,1390),(1280,830),(960,713),(600,620)]:
            app.resize(width,height)
            s=app.state(lambda s:abs(s['size'][2]-width)<1.5,6)
            items=rows(app)
            assert all(s['theme']['vertical']==orientation for _ in items)
            k,trigger=next(item for item in items if item[0]!=s['ws']) if len(items)>1 else items[0]
            assert direct(app,k)==dict(ids)[k]
            if len(items)<12:
                snap=app.state()
                trigger=box(snap,'Show(Spaces)')
                assert trigger
                app.click('Show(Spaces)',0)
                p=measure(app,'Show(Spaces)',trigger,'overflow')
                assert p['popup'][2]<.8*width
                app.shot(f'03-{int(orientation)}-{width}-overflow')
                app.panel_click(f'Space({ids[-1][0]})')
                app.state(lambda s:s['ws']==ids[-1][0] and not s['popup'])
            app.shot(f'04-{int(orientation)}-{width}-last')
            rows(app)
    assert len(state_json(app)['workspaces'])==12
    app.report('workspace-matrix-complete',style=look,spaces=12)

def locate(app,key,prefer_menu=False):
    s=app.state()
    direct=box(s,key)
    if not prefer_menu and direct:return direct,0
    app.click('Tool(More)',0)
    for _ in range(22):
        p=app.state(lambda s:s['popup'] and s['panel'])
        r=box(p,key,2)
        if r:return r,2
        if p['panel']['scroll']>=p['panel']['cap']-.1:break
        x,y,w,h=p['popup'];app.wheel(x+.48*w,y+.43*h,-3)
    raise AssertionError(('tool unavailable in more',key,[a for _,a,_,d in p['hits'] if d==2]))

def place(app,name,side):
    key=f'Tool({name})'
    r,d=locate(app,key)
    app.click(key,d,button='right')
    op=f'Customize({name}, Some({side}), true, false)' if side else f'Customize({name}, None, false, false)'
    select(app,op)
    if lookup(app)['unsaved']:commit(app)
    else:app.clear_layers()
    def committed():
        prefs=state_json(app)['prefs']
        layout=prefs['layouts'][prefs['layout']]
        if side:return name in layout[side.lower()] and name in layout['pinned']
        return name in layout['more']
    wait(committed,8,'verify saved tool location '+key)

def tools(app,args,look,site):
    app.resize(2560,1390)
    style(app,look)
    ctx=app.state(lambda s:s['web'] and s['doc'] and not s['loading'],15)
    wait(lambda:site.count('owner:'),10)
    app.click('Tool(Star)');app.panel_click('SaveStar')
    app.state(lambda s:s.get('marks') and not s['popup'])
    time.sleep(.6)
    snapshot=site.count('resize')
    names=['Proxy','Downloads','Extensions','Theme']
    for side in ['Left','Right',None]:
        for name in names:place(app,name,side)
        assert app.state()['web']==ctx['web']
        stamp=side or 'More'
        with Clip(app,'anchors-'+stamp,fps=13,limit=110) if args.movies else nullcontext():
            for name in names:
                key=f'Tool({name})'
                trigger,d=locate(app,key,not side)
                app.click(key,d)
                s=measure(app,key,trigger,'toolbar' if side else 'More',side,ctx)
                x,y,w,h=s['popup']
                if side:
                    assert y<ctx['web'][0][1][1]<y+h
                app.wheel(x+w*.63,y+h*.6,-3)
                assert site.count('wheel')==0
                if args.photos:app.shot('anchor-'+stamp+'-'+name)
                app.clear_layers()
                app.state(lambda s:not s['popup'] and s['web']==ctx['web'])
                assert site.count('resize')==snapshot and not site.count('click')
    app.report('anchor-matrix-complete',style=look,view=ctx['web'],events=site.count('resize'),account=ctx['env'])

if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True);p.add_argument('--run',type=Path,required=True)
    p.add_argument('--cases',default='workspaces,tools');p.add_argument('--styles',default='Lumen,Elegant')
    p.add_argument('--movies',action='store_true');p.add_argument('--photos',action='store_true')
    args=p.parse_args()
    for look in args.styles.split(','):
        for case in args.cases.split(','):
            path=args.run/(look+'-'+case)
            if case=='workspaces':
                with Session(args.src,path) as app:workspaces(app,args,look)
            elif case=='tools':
                with Site('ALPHA') as site,Session(args.src,path,args=[site.url+'/first']) as app:
                    try:tools(app,args,look,site)
                    finally:record_site(app,[site])
            else:raise ValueError(case)
