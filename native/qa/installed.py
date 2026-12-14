"""Exercise actual released product via UIA, GPUI input and real CEF client regions.

A private local listener owns all documents. No remote URL, browser automation
port, diagnostic flag, global keyboard, physical mouse or machine preference.
The disabled native surface and cutout are probed, not assumed from a picture.
"""
from accessible import Client, view, W, C, u, TMP, wait
from fixture import record
from flows import Site,record_site,PAGE
from movie import Clip
from contextlib import nullcontext
from pathlib import Path
import argparse,time,json,sqlite3,hashlib,psutil,sys

gdi=C.WinDLL('gdi32',use_last_error=True)
gdi.CreateRectRgn.argtypes=[C.c_int]*4
gdi.CreateRectRgn.restype=W.HANDLE
gdi.DeleteObject.argtypes=[W.HANDLE]
gdi.PtInRegion.argtypes=[W.HANDLE,C.c_int,C.c_int]
u.GetWindowRgn.argtypes=[W.HWND,W.HANDLE]
u.GetWindowRgn.restype=C.c_int
u.IsWindowEnabled.argtypes=[W.HWND]
u.GetParent.argtypes=[W.HWND]
u.GetParent.restype=W.HWND
u.GetClassNameW.argtypes=[W.HWND,W.LPWSTR,C.c_int]
u.WindowFromPoint.argtypes=[W.POINT]
u.WindowFromPoint.restype=W.HWND

def has(item,key):
    return (item['id']==key or item['id'].startswith(key+'.')) and item['enabled'] and not item['off'] and min(item['r'][2:])>0

def find(items,key):
    return next((x for x in items if has(x,key)),None)

def state(app):
    try:return record(app.root/'library.sqlite3')
    except (FileNotFoundError,sqlite3.OperationalError):return None

def saved(app,predicate,label):
    def ready():
        s=state(app)
        return s if s and predicate(s) else None
    return wait(ready,12,'Committed change '+label)

def layout(s):
    return s['prefs']['layouts'][s['prefs']['layout']]

def scale(app):
    return u.GetDpiForWindow(app.hwnd)/96

def tree(app):
    return view(app)

def choose(app,key,label=None,limit=18):
    # Traverse the actual panel viewport. Zhi exposes only visible rows.
    for _ in range(limit):
        items=tree(app)
        candidate=next((i for i in items if has(i,key) and (label is None or i['name'].startswith(label))),None)
        if candidate:
            app.operate(candidate)
            return candidate
        close=find(items,'zhi.dismiss.2')
        if not close:raise AssertionError(('no popup',key,label))
        x,y=app.point_for(close)
        app.wheel(x-40,y+88,-3)
    app.save_access('unavailable')
    raise AssertionError(('not reachable',key,label))

def tool(app,k):
    key='zhi.tool.'+k
    node=find(view(app),key+'.0')
    if node:app.operate(node)
    else:
        app.operate('zhi.tool.Menu.0')
        choose(app,key+'.2')
    return app.item('zhi.dismiss.2')

def switch_style(app,look):
    initial=saved(app,lambda s:True,'initial')
    if initial['prefs']['style']!=look:
        tool(app,'Style');app.operate('zhi.style.2')
        app.clear()
        saved(app,lambda s:s['prefs']['style']==look,look)
    app.report('style',style=look)

def surface(app):
    # Walk from the active web document up to its own immediate client host.
    app.item('zhi.field.address')
    h,_,_=app.child_at(360,340)
    if h==app.hwnd:return None
    for _ in range(14):
        assert app.owns(h)
        up=u.GetParent(h)
        if up==app.hwnd:return h
        h=up
        if not h:return None
    raise AssertionError('CEF surface nesting')

def bounds(app,h):
    assert app.owns(h)
    r=W.RECT()
    assert u.GetWindowRect(h,C.byref(r))
    p=W.POINT(r.left,r.top)
    assert u.ScreenToClient(app.hwnd,C.byref(p))
    return [p.x,p.y,r.right-r.left,r.bottom-r.top]

def region(app,h,client_points):
    x,y,w,hgt=bounds(app,h)
    region=gdi.CreateRectRgn(0,0,0,0)
    assert region
    try:
        kind=u.GetWindowRgn(h,region)
        points=[]
        for i,j in client_points:
            assert x<=i<x+w and y<=j<y+hgt,(i,j,[x,y,w,hgt])
            points.append(bool(gdi.PtInRegion(region,i-x,j-y)) if kind else True)
        return dict(kind=kind,enabled=bool(u.IsWindowEnabled(h)),inside=points,surface=[x,y,w,hgt])
    finally:gdi.DeleteObject(region)

def disabled(app,h,points):
    def exact():
        v=region(app,h,points)
        return v if v['kind'] and not v['enabled'] and not any(v['inside']) else None
    return wait(exact,7,'native clipped and disabled CEF')

def resumed(app,h,points):
    def exact():
        v=region(app,h,points)
        return v if v['enabled'] and all(v['inside']) else None
    return wait(exact,8,'native CEF region restored')

def submit(app,url):
    app.operate('zhi.field.address')
    # This helper is used only on an empty address bar of a newly created tab.
    app.type(url);app.key('enter')

def viewport(app,h,height):
    def exact():
        b=bounds(app,h)
        return b if abs(b[1]-height*scale(app))<4 else None
    return wait(exact,9,'committed client viewport')

def evidence(app,a):
    build=app.evidence()
    assert all(f in build for f in ('zhi5.exe','zhi5.dll','libcef.dll','zhi_ui.dll','zhi-bridge.exe','mihomo.exe'))
    assert app.profile.resolve().is_relative_to(TMP.resolve())
    assert Path(psutil.Process(app.proc.pid).exe()).samefile(app.bin)
    if a.production:assert not (app.root/'qa-window-1.json').exists()
    app.report('image',runtime=str(app.src),profile=str(app.root),product='智浏览器',
               build=build,dpi=int(scale(app)*96),production=a.production)
    return build

def panel(app,site,a):
    app.resize(1440,875)
    wait(lambda:site.count('owner:'),25,'first document')
    h=wait(lambda:surface(app),14,'CEF host')
    app.operate('zhi.tool.Star.0');app.operate('zhi.save-star.2')
    mark=app.item('zhi.action.0',where=lambda i:site.url in i['name'])
    app.no_dialog();time.sleep(.64)
    start=bounds(app,h)
    x0,y0,w0,h0=start
    events=site.count('resize');loads=site.count('owner:')
    assert not site.count('click') and not site.count('wheel')
    app.save_access('01-mark');app.shot('01-mark')
    r=mark['r']
    plus=app.item('zhi.workspace-new.0')
    px,py,pw,ph=plus['r']
    mx=min(r[0]+r[2]-3,px+7)
    my=r[1]+r[3]//2
    assert r[0]<=mx<r[0]+r[2] and px<mx and py+ph<my<y0,(r,plus,start)
    testpoints=[(int(px+48),y0+14),(int(px+70),y0+120),(int(px+240),y0+210)]
    clip=Clip(app,'bookmark-and-cef',fps=18,limit=88) if a.movie else nullcontext()
    with clip:
        app.operate(plus)
        app.item('zhi.field.name')
        clipped=disabled(app,h,testpoints)
        assert clipped['surface']==start
        app.report('blocked',**clipped,points=testpoints,bookmark=r,hit=[mx,my],plus=plus['r'])
        app.shot('02-crosses-bookmark')
        # Inside a panel margin that physically covers the saved bookmark.
        k=scale(app)
        app.click_at(mx/k,my/k)
        app.item('zhi.dismiss.2')
        assert not u.IsWindowEnabled(h)
        # The system hit test skips this disabled child, even for points
        # which normally belong to Chromium. Test wheel and pointer there.
        cx,cy=testpoints[1]
        assert app.child_at(cx/k,cy/k)[0]==app.hwnd
        app.wheel(cx/k,cy/k,-3)
        app.click_at((px+5)/k,cy/k)
        app.key('escape');app.no_dialog()
        live=resumed(app,h,testpoints)
        app.report('restored',**live)
        assert live['surface']==start
        app.operate('zhi.tool.Menu.0')
        choose(app,'zhi.tool.Theme.2')
        app.item('zhi.dismiss.2')
        assert not u.IsWindowEnabled(h)
        app.shot('03-second-level')
        app.key('escape')
        app.shot('04-back')
        app.clear();app.no_dialog()
        app.operate('zhi.tool.Proxy.0')
        app.item('zhi.field.network-0')
        app.operate('zhi.tool.Downloads.0')
        app.item('zhi.dismiss.2')
        app.shot('05-right')
        assert not u.IsWindowEnabled(h)
        # Outside the right panel, at an ordinary page location. First
        # click cancels, next click at the SAME position reaches Chromium.
        x,y=360,340
        assert app.child_at(x,y)[0]==app.hwnd
        app.click_at(x,y)
        app.no_dialog()
        resumed(app,h,testpoints)
        time.sleep(.56)
        assert site.count('resize')==events,(site.events,start)
        assert site.count('owner:')==loads and not site.count('click') and not site.count('wheel')
        app.report('protected-input',resize_before=events,resize_after=site.count('resize'),owners=loads,click=0,wheel=0)
        leaf,j,l=app.child_at(x,y)
        assert leaf!=app.hwnd
        position=(j&0xffff)|((l&0xffff)<<16)
        app.msg(512,0,position,leaf);app.msg(513,1,position,leaf);app.msg(514,0,position,leaf)
        wait(lambda:site.count('click')==1,8,'click reaches document after panel dismissal')
        pt=W.POINT(round(x*k),round(y*k))
        assert u.ClientToScreen(app.hwnd,C.byref(pt))
        # Prefer a physically exposed point for Chromium's native wheel
        # routing. Never bring a window above another running application.
        found=False
        for candidate_y in (235,360,475,650,735):
            for candidate_x in (160,365,660,830,991,1240,1360):
                screen=W.POINT(round(candidate_x*k),round(candidate_y*k))
                assert u.ClientToScreen(app.hwnd,C.byref(screen))
                if app.owns(u.WindowFromPoint(screen)):
                    exposed,vx,vy=app.child_at(candidate_x,candidate_y)
                    if exposed!=app.hwnd:
                        pt=screen;leaf=exposed
                        app.msg(512,0,(vx&0xffff)|((vy&0xffff)<<16),leaf)
                        found=True
                        break
            if found:break
        # A native Chromium view may expose an accessibility or compositor
        # child below the wheel receiver. Check the actual hierarchy.
        rcv=leaf
        while found and app.owns(rcv) and rcv not in (h,app.hwnd):
            cls=C.create_unicode_buffer(128);u.GetClassNameW(rcv,cls,len(cls))
            app.report('wheel-route',owned_at_point=app.owns(u.WindowFromPoint(pt)),receiver=cls.value)
            app.msg(522,(-120&0xffff)<<16,(pt.x&0xffff)|((pt.y&0xffff)<<16),rcv)
            time.sleep(.75)
            if site.count('wheel'):break
            rcv=u.GetParent(rcv)
        if not site.count('wheel'):
            app.report('wheel-unconfirmed',note='Original desktop remains active, checking page scroll via its own PageDown.')
            app.msg(256,34,0x1510001,leaf);app.msg(257,34,0xc1510001,leaf)
        wait(lambda:site.count('scroll:')>0,7,'document scroll after dismissal')
        app.shot('06-active')
    assert site.count('click')==1 and site.count('wheel')<=1 and site.count('scroll:')>0
    app.report('positive-controls',clicks=site.count('click'),wheels=site.count('wheel'))
    for on in (False,True):
        tool(app,'Layout')
        choose(app,'zhi.action.2','书签栏')
        choose(app,'zhi.action.2','保存至')
        saved(app,lambda s:layout(s)['bar']==on,'bookmarks visibility')
        app.clear();app.no_dialog()
        b=wait(lambda:bounds(app,h) if (bounds(app,h)[1]==y0)==on else None,9,'bookmarks resized client')
        assert b[1]==y0 if on else b[1]<y0
        app.report('bookmarks-toggle',visible=on,client=b)
        app.operate('zhi.tool.Proxy.0')
        app.item('zhi.field.network-0')
        assert not u.IsWindowEnabled(h) and bounds(app,h)==b
        app.shot('07-bar-'+str(on))
        app.clear()
    app.report('overlay-matrix-complete',click=site.count('click'),wheel=site.count('wheel'),width=w0,scale=k)


def home(app,site,a):
    app.resize(1440,846)
    style=state(app)['prefs']['style']
    time.sleep(.6)
    items=app.save_access('01-default')
    assert all(n['name'].strip() for n in items)
    assert len({n['id'] for n in items})==len(items)
    links=[n for n in items if n['id'].startswith('zhi.link.')]
    assert len(links)==54 and len({item['id'].split('.')[2] for item in links})==6
    for k in ('field.home','field.address','field.search','workspace.1','tab-new','tool.Proxy.0','tool.Style.0'):
        assert find(items,'zhi.'+k),k
    app.shot('01-default')
    app.report('home',style=style,links=len(links),unique_names=len(set(n['name'] for n in links)))
    app.invoke_style()
    app.key('tab')
    keyboard=app.save_access('02-keyboard')
    app.report('keyboard',active=[n['id'] for n in keyboard if n['focus']])
    app.key('escape')
    app.no_dialog()
    app.operate('zhi.workspace-new.0')
    app.item('zhi.field.name')
    name='风雪 · 译文𠮷 中文 日本語 92'
    payload=name.encode('utf-16-le')
    for i in range(0,len(payload),2):
        app.msg(258,int.from_bytes(payload[i:i+2],'little'),1)
        time.sleep(.02)
    app.shot('03-mixed')
    app.key('enter')
    app.item('zhi.workspace',where=lambda n:'风雪' in n['name'])
    s=saved(app,lambda v:len(v['workspaces'])==2,'mixed text')
    assert s['workspaces'][-1]['name']==name,s['workspaces'][-1]['name']
    workspace=s['workspaces'][-1]['id']
    app.report('mixed-text',utf16_units=len(payload)//2,equal=True,workspace=workspace)
    app.shot('04-created')
    app.operate('zhi.workspace.1.0')
    app.item('zhi.workspace.1.0',where=lambda n:n['selected']==1)
    app.operate('zhi.workspace-new.0')
    app.item('zhi.field.name')
    app.type('取消这组')
    app.key('escape')
    app.no_dialog()
    switch_style(app,{'Lumen':'Elegant','Elegant':'Lumen'}[style])
    app.shot('05-contrast')
    switch_style(app,style)
    app.operate(f'zhi.workspace.{workspace}.0')
    app.item(f'zhi.workspace.{workspace}.0',where=lambda i:i['selected']==1)
    assert len(state(app)['workspaces'])==2
    assert site.events==[]
    assert app.root.name=='Default' and not any((app.profile/x).exists() for x in ('Public','Personal'))
    app.shot('06-restored')
    app.report('style-preserved',workspace=workspace,look=style)

def correct(site,base=0):
    return wait(lambda:site.count('owner:'+site.zone)>base,20,'expected document '+site.zone)

def assert_owners(sites):
    for service in sites:
        assert service.events and service.count('owner:'+service.zone)
        for item in service.events:
            if item['account']:assert item['account']=='who='+service.zone,item
            if item['q'].startswith('owner:'):
                assert item['q'].startswith('owner:'+service.zone+' ') and item['account']=='who='+service.zone,item

def identity(app,site,a):
    app.resize(1440,850)
    with Site('BRAVO',site.server_port) as b, Site('CHARLIE',site.server_port) as c:
        sites=[site,b,c]
        try:
            ids=[]
            envs=[]
            tabs=[]
            labels=['日常','美国 AI','日本阅读']
            for i,target in enumerate(sites):
                if i:
                    app.operate('zhi.workspace-new.0')
                    app.item('zhi.field.name')
                    app.type(labels[i]);app.operate('zhi.field.line')
                    app.type(target.proxy);app.operate('zhi.create.2')
                    app.no_dialog()
                    app.item('zhi.workspace',where=lambda n:labels[i] in n['name'] and n['selected']==1)
                    app.operate('zhi.tab-new.0')
                    submit(app,site.url+'/first')
                correct(target)
                wait(lambda:surface(app),12,'visible Chromium child')
                s=saved(app,lambda s:len(s['workspaces'])==i+1 and any(t['workspace']==s['workspaces'][-1]['id'] and t['url']==site.url+'/first' for t in s['tabs']),'routed document')
                ws=s['workspaces'][-1]
                env=next(t for t in s['environments'] if t['id']==ws['environment'])
                if i:assert env['proxy']==target.proxy
                ids.append(ws['id']);envs.append(env['id']);tabs.append(ws['active'])
                assert target.events[0]['path']=='/first' and target.events[0]['account']==''
                app.shot('01-'+target.zone)
                app.report('isolated',zone=target.zone,tab=tabs[-1],workspace=ids[-1],environment=envs[-1])
            assert_owners(sites)
            assert len(set(envs))==len(set(ids))==len(set(tabs))==3
            def switch(idx):
                k=f'zhi.workspace.{ids[idx]}.0'
                app.operate(k)
                app.item(k,where=lambda n:n['selected']==1)
                app.item(f'zhi.tab.{tabs[idx]}.0',where=lambda n:n['selected']==1)
            clip=Clip(app,'switch-and-compare',fps=16,limit=80) if a.movie else nullcontext()
            with clip:
                switch(0)
                tool(app,'Split')
                app.save_access('02-split-choices')
                choose(app,'zhi.action.2','美国 AI')
                choose(app,'zhi.action.2','左右对照')
                app.no_dialog()
                s=saved(app,lambda d:len(d['workspaces'][0]['split'])==2,'split')
                assert set(s['workspaces'][0]['split'])==set(tabs[:2])
                app.item('zhi.action.0',where=lambda n:n['name'].startswith('退出分屏'))
                time.sleep(.46)
                app.shot('03-comparison')
                leaves=[app.child_at(x,386)[0] for x in (318,997)]
                assert leaves[0]!=leaves[1] and app.hwnd not in leaves
                app.report('split',tabs=tabs[:2],children=leaves)
                app.operate(app.by_name('退出分屏'))
                saved(app,lambda d:not d['workspaces'][0]['split'],'end comparison')
                switch(1)
                style=s['prefs']['style']
                switch_style(app,'Elegant' if style=='Lumen' else 'Lumen')
                app.item(f'zhi.tab.{tabs[1]}.0',where=lambda n:n['selected']==1)
                switch_style(app,style)
                switch(2);switch(1)
            initial=[t.count('owner:') for t in sites]
            direct=sum(e['path']=='/first' for e in site.events)
            b.off=True
            app.operate('zhi.tool.Reload.0')
            retry=app.item('zhi.action.0',where=lambda n:n['name'] in ['重新加载','重试线路'],timeout=25)
            app.save_access('04-blocked');app.shot('04-blocked')
            assert sum(e['path']=='/first' for e in site.events)==direct and b.count('owner:')==initial[1]
            app.report('route-unavailable',retry=retry['name'],other_owners=initial)
            switch(2)
            app.operate('zhi.tool.Reload.0')
            correct(c,initial[2])
            switch(1)
            b.off=False
            app.operate(app.item('zhi.action.0',where=lambda n:n['name'] in ['重新加载','重试线路']))
            correct(b,initial[1])
            app.shot('05-resumed')
            assert sum(e['path']=='/first' for e in site.events)==direct
            assert_owners(sites)
            app.report('route-resumed',owners=[t.count('owner:') for t in sites],direct_unchanged=direct)
            # Proper restart with the same isolated library, listeners still
            # bound to the same addresses, testing real session recovery.
            app.close()
            assert app.proc.returncode==0
            app.args=app.args[:2]
            app.start()
            app.item(f'zhi.workspace.{ids[1]}.0',where=lambda n:n['selected']==1,timeout=21)
            app.item(f'zhi.tab.{tabs[1]}.0',where=lambda n:n['selected']==1)
            correct(b,initial[1]+1)
            s=state(app)
            assert s['prefs']['style']==style
            assert [v['id'] for v in s['workspaces']]==ids
            assert [v['environment'] for v in s['workspaces']]==envs
            assert_owners(sites)
            app.shot('06-reopened')
            app.report('restart-ok',workspace=ids[1],active=tabs[1],style=style)
        finally:
            record_site(app,sites)


def feedback(app,site,a):
    app.resize(1440,812)
    correct(site)
    h=wait(lambda:surface(app),10,'web surface')
    before=bounds(app,h)
    x,y,w,height=before
    k=scale(app)
    pts=[(round(x+w/2),y+round(29*k)),(x+round(200*k),y+round(155*k))]
    # The preceding style switch produces its own timed status message.
    assert resumed(app,h,pts)['surface']==before
    app.shot('01-full')
    clip=Clip(app,'notice',fps=16,limit=60) if a.movie else nullcontext()
    with clip:
        # This tool operates immediately and must give on-page feedback,
        # without blocking Chromium to the sides of the notification.
        def toggle():
            top=find(tree(app),'zhi.tool.Dark.0')
            if top:app.operate(top)
            else:
                app.operate('zhi.tool.Menu.0')
                choose(app,'zhi.tool.Dark.2')
        toggle()
        def cutout():
            r=region(app,h,pts)
            return r if r['enabled'] and r['inside']==[False,True] else None
        try:
            r=wait(cutout,3,'status must cut an enabled CEF child')
        except Exception:
            app.report('no-notice-cutout',points=pts,**region(app,h,pts))
            raise
        assert before==r['surface']
        app.report('notice-cutout',points=pts,**r)
        leaf,j,l=app.child_at(pts[1][0]/k,pts[1][1]/k)
        assert leaf!=app.hwnd and u.IsWindowEnabled(leaf)
        position=(j&0xffff)|((l&0xffff)<<16)
        app.msg(512,0,position,leaf);app.msg(513,1,position,leaf);app.msg(514,0,position,leaf)
        wait(lambda:site.count('click')==1,4,'page clickable around feedback')
        app.shot('02-status')
        assert resumed(app,h,pts)['surface']==before
        app.shot('03-cleared')
        toggle()
        assert wait(cutout,3,'repeated notification')['surface']==before
        app.shot('04-restored')
        resumed(app,h,pts)
    assert site.count('owner:')==1 and site.count('click')==1
    app.report('feedback-ok',same_surface=before,clicks=site.count('click'))


def tabs(app,site,a):
    """T05 in ordinary product UI, including teardown of the sleeping web HWND."""
    app.resize(1440,890)
    correct(site)
    s=saved(app,lambda v:v['tabs'][-1]['url']==site.url+'/first','initial document')
    origin=s['tabs'][-1]['id']
    initial=len(s['tabs'])
    assert origin==s['workspaces'][0]['active']
    style=s['prefs']['style']
    def tab(s,key):return next((t for t in s['tabs'] if t['id']==key),{})
    def menu(key):
        app.operate(app.item('zhi.tab.'+str(key)+'.0'),button='right')
        app.item('zhi.dismiss.2')
    def action(key,label):
        menu(key);choose(app,'zhi.action.2',label);app.clear()
    def pick(key):
        k=f'zhi.tab.{key}.0'
        app.operate(k)
        app.item(k,where=lambda i:i['selected']==1)
    def fresh(path):
        before=site.count('owner:')
        app.operate('zhi.tab-new.0')
        submit(app,site.url+path)
        correct(site,before)
        s=saved(app,lambda v:any(t['url']==site.url+path for t in v['tabs']),'loaded '+path)
        return next(t['id'] for t in s['tabs'] if t['url']==site.url+path)
    def title(key,text):
        menu(key)
        app.operate('zhi.field.title')
        app.key('end')
        for _ in range(16):app.key('back',delay=.027)
        app.type(text)
        choose(app,'zhi.action.2','重命名')
        saved(app,lambda v:tab(v,key).get('label','').endswith(text),'label')
        app.clear()
    def close(key):
        app.operate(f'zhi.close-tab.{key}.0')
        saved(app,lambda v:v['closed'] and v['closed'][0]['id']==key,'recently closed')
    def reopen(label):
        tool(app,'Tabs')
        choose(app,'zhi.action.2',label)
        app.clear()
        s=saved(app,lambda v:any(t['label'].endswith(label) for t in v['tabs']),'undo '+label)
        return next(t['id'] for t in s['tabs'] if t['label'].endswith(label))
    action(origin,'固定')
    start=site.url+'/first'
    saved(app,lambda s:tab(s,origin).get('start')==start and tab(s,origin)['tier']=='Pinned','pin')
    app.shot('01-pinned')
    leaf,j,l=app.child_at(512,300)
    assert leaf!=app.hwnd and u.IsWindowEnabled(leaf)
    position=(j&0xffff)|((l&0xffff)<<16)
    app.msg(512,0,position,leaf);app.msg(513,1,position,leaf);app.msg(514,0,position,leaf)
    s=saved(app,lambda s:tab(s,origin).get('url')==site.url+'/next','navigate away')
    assert tab(s,origin)['start']==start
    app.shot('02-away')
    app.operate(app.item('zhi.action.0',where=lambda i:'回到固定起点' in i['name']))
    saved(app,lambda s:tab(s,origin).get('url')==start,'reset')
    action(origin,'保护')
    saved(app,lambda s:tab(s,origin).get('protected'),'protect')
    menu(origin)
    choose(app,f'zhi.close-tab.{origin}.2')
    app.item('zhi.accept.2')
    app.shot('03-close-protected')
    app.key('escape');app.clear()
    assert tab(state(app),origin)['protected']
    b=fresh('/article')
    h=wait(lambda:surface(app),10,'new web view')
    second=site.url+'/article'
    title(b,'研读甲')
    c=fresh('/comparison')
    title(c,'研读乙')
    assert app.owns(h)
    n=site.count('owner:')
    action(b,'休眠')
    wait(lambda:not app.owns(h),12,'old native web host released on sleep')
    assert site.count('owner:')==n
    app.shot('04-sleep')
    action(b,'复制标签')
    correct(site,n)
    d=saved(app,lambda v:sum(t['url']==second for t in v['tabs'])==2,'copy sleeping URL')
    copies=[t for t in d['tabs'] if t['url']==second]
    copy=next(t['id'] for t in copies if t['id']!=b)
    assert tab(d,copy)['source']==b and d['workspaces'][0]['active']==copy
    assert len({(t['workspace'],t['environment']) for t in copies})==1
    assert site.count('owner:')==n+1
    app.report('sleep-duplicate',origin=b,copy=copy,first_page=start,prior_hwnd=h,prior_released=True)
    action(b,'多选');action(c,'多选')
    menu(c)
    choose(app,'zhi.action.2','已选操作')
    choose(app,'zhi.action.2','分组')
    app.operate('zhi.field.folder')
    group='阅读/风与雪'
    app.type(group)
    choose(app,'zhi.action.2','确认调整分组 2 页')
    app.clear()
    d=saved(app,lambda v:all(tab(v,k).get('folder')==group for k in [b,c]),'group')
    assert not tab(d,copy)['folder']
    tool(app,'Tabs')
    app.save_access('05-groups');app.shot('05-groups')
    choose(app,'zhi.action.2','归档与休眠')
    choose(app,'zhi.action.2','1 天')
    saved(app,lambda v:v['workspaces'][0]['archive_hours']==24,'opt-in archival')
    app.clear()
    action(copy,'归档标签')
    saved(app,lambda v:len(v['archive'])==1 and v['archive'][0]['url']==second,'archive')
    pick(b);close(b)
    pick(c);close(c)
    d=state(app)
    assert d['closed'][0]['id']==c and d['closed'][1]['id']==b
    assert len(d['tabs'])==initial and tab(d,origin)['protected']
    app.shot('06-preserved')
    app.close();assert app.proc.returncode==0
    app.args=app.args[:2];app.start();app.item('zhi.workspace-new.0')
    current=state(app)
    assert current['prefs']['style']==style and current['workspaces'][0]['archive_hours']==24
    assert tab(current,origin)['start']==start and tab(current,origin)['protected']
    restored_c=reopen('研读乙')
    restored_b=reopen('研读甲')
    d=state(app)
    assert not d['closed'] and all(tab(d,k)['folder']==group for k in (restored_b,restored_c))
    assert tab(d,restored_b)['url']==second and tab(d,restored_c)['url']==site.url+'/comparison'
    tool(app,'Tabs')
    choose(app,'zhi.action.2','归档与休眠')
    archived=d['archive'][0]
    choose(app,'zhi.action.2',archived['label'] or archived['title'])
    app.clear()
    d=saved(app,lambda v:not v['archive'] and len(v['tabs'])==initial+3,'archive recovery')
    assert tab(d,origin)['tier']=='Pinned' and len(set(t['environment'] for t in d['tabs']))==1
    app.shot('07-recovered')
    app.report('tabs-restored',protected=origin,others=[restored_b,restored_c],archive_before=1,archive_after=0,group=group)

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--run',type=Path,required=True)
    p.add_argument('--cases',default='panel')
    p.add_argument('--styles',default='Lumen,Elegant')
    p.add_argument('--production',action='store_true')
    p.add_argument('--movie',action='store_true')
    a=p.parse_args()
    folder=a.run.resolve()
    assert folder.is_relative_to(TMP.resolve()) and not folder.exists()
    folder.mkdir(parents=True)
    output=[]
    for style in a.styles.split(','):
        for case in a.cases.split(','):
            path=folder/(style+'-'+case)
            with Site('ALPHA') as site:
                if case in ('panel','tabs'):
                    page=PAGE.replace('%ZONE%','ALPHA').replace('%TONE%','#145980').replace('%PAPER%','#eff9fc')
                    page=page.replace('</script>',"window.addEventListener('scroll',()=>send('scroll:'+scrollY));</script>")
                    if case=='tabs':
                        page=page.replace('</script>',"window.addEventListener('click',()=>location.href='/next');</script>")
                    site.files={'/first':(page.encode('utf8'),'text/html; charset=utf-8')}
                with Client(a.src,path,args=[site.url+'/first'] if case in ('panel','identity','status','tabs') else []) as app:
                    try:
                        app.item('zhi.workspace-new')
                        build=evidence(app,a)
                        switch_style(app,style)
                        {'panel':panel,'home':home,'identity':identity,'status':feedback,'tabs':tabs}[case](app,site,a)
                    finally:
                        if case!='identity':record_site(app,[site])
                assert app.proc.returncode==0
                if a.production:assert not (app.root/'qa-window-1.json').exists()
                output.append(dict(case=case,style=style,path=str(path),image=build,exit=app.proc.returncode))
                (folder/'report.json').write_text(json.dumps(output,ensure_ascii=False,indent=2),encoding='utf8')
if __name__=='__main__':main()
