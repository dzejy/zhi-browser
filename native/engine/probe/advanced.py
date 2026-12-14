"""Additional isolated browser checks, invoked only by check.py's test driver.

Every selected file is newly created under the individual run directory. All
inputs target windows checked against the PID returned by the probe launcher.
This module never opens a user profile, changes a proxy or sends global input.
"""
import base64
import ctypes as C
from ctypes import wintypes as W
from io import BytesIO
import json
import quopri
import socket
import socketserver
import threading
import time
from PIL import Image
from win_fixture import U, xy


def current_doc(d, tab):
    d.read()
    return next(e['doc'] for e in reversed(d.events)
                if e['kind']=='document' and e['tab']==tab)


def history(d,summary,site):
    tab=1
    original=site+'/init'
    d.navigate(tab,original)
    doc=current_doc(d,tab)
    time.sleep(.22)
    d.read()
    start=len(d.events)
    d.script(tab,site,"setTimeout(()=>history.pushState({},'', '/spa-page'),150)")
    d.wait('address',tab,lambda e:e['data']['url']==site+'/spa-page',start=start)
    time.sleep(.32)
    d.read()
    summary['spa_order']=[[e['kind'],e['data'].get('loading')] for e in d.events[start:]
        if e.get('tab')==tab and e['kind'] in ('navigating','loading','address','loaded','document')]
    assert current_doc(d,tab)==doc
    d.script(tab,site,"document.title='wrong-scope'",event='error',url=original)
    d.script(tab,site,"document.title='same-document-ok'")
    d.wait('title',tab,lambda e:e['data']['title']=='same-document-ok',start=start)
    assert not any(e.get('tab')==tab and e['kind']=='title' and e['data']['title']=='wrong-scope'
                   for e in d.events[start:])
    summary['checks'].append('same-document navigation keeps identity but invalidates prior script URL')


def failures(d,summary,site,routes,offline):
    history(d,summary,site)
    # Recreate a proxy that silently drops a request (ERR_EMPTY_RESPONSE).
    # Controlled server counts catch retries even when a UI hides the page.
    def count(path):
        return [r for r in summary['requests'] if r['path']==path]
    def failed(path,command,**fields):
        d.read()
        start=len(d.events)
        offline.add(path)
        try:
            d.command(command,tab=1,**fields)
            result=d.wait('error',1,lambda e:e['data'].get('url')==site+path,start=start)
            assert result['data']['code']==-324,result
            assert result['data']['retry_get']==(path!='/receipt'),result
        finally:
            offline.discard(path)
        return len(count(path)),len(d.events)
    def retained(path,ticket,seconds):
        prior,first=ticket
        time.sleep(seconds)
        d.read()
        assert len(count(path))==prior,(path,prior,count(path))
        assert not any(e.get('tab')==1 and e['kind']=='navigating'
                       for e in d.events[first:]),d.events[first:]

    d.navigate(1,site+'/drop','A|/drop')
    ticket=failed('/drop','act',action='reload')
    retained('/drop',ticket,3.2)
    d.route(1,9,'pause',ready=False)
    d.route(1,10,routes[1])
    retained('/drop',ticket,2.4)
    d.navigate(1,site+'/drop','B|/drop')
    assert count('/drop')[-1]['route']=='B' and len(count('/drop'))==ticket[0]+1
    summary['checks'].append('ERR_EMPTY_RESPONSE does not retry across pause and restored route until explicit GET')
    failed('/manual-reload','navigate',url=site+'/manual-reload')
    pos=len(d.events)
    d.command('act',tab=1,action='hard_reload')
    d.wait('title',1,lambda e:e['data']['title'].startswith('B|/manual-reload'),start=pos)
    d.navigate(1,site+'/prior','B|/prior')
    ticket=failed('/back-test','navigate',url=site+'/back-test')
    retained('/back-test',ticket,.4)
    pos=len(d.events)
    d.command('act',tab=1,action='back')
    d.wait('title',1,lambda e:e['data']['title'].startswith(('B|/prior','B|/manual-reload')),start=pos)
    assert len(count('/back-test'))==ticket[0]
    summary['checks'].append('manual reload uses the failed GET target, explicit history back after failure')

    ticket=failed('/receipt','navigate',url=site+'/failed-post-form')
    assert ticket[0]==1 and count('/receipt')[0]['method']=='POST'
    for action in ['reload','hard_reload']:
        pos=len(d.events)
        d.command('act',tab=1,action=action)
        d.wait('error',1,lambda e:'重复发送' in e['data'].get('message',''),start=pos)
    d.route(1,11,routes[0])
    retained('/receipt',ticket,1.5)
    d.navigate(1,site+'/after-failure','A|/after-failure')
    assert len(count('/receipt'))==1
    summary['checks'].append('failed POST cannot be refreshed, replayed or converted to GET; explicit new URL works')


def documents(d,summary,site):
    start=len(d.events)
    d.navigate(1,site+'/file-fetches','resources done')
    for path,mime in [('/sample.TXT','text/plain'),('/weekly','text/csv'),
                      ('/code.md','text/markdown'),('/payload','text/plain'),
                      ('/report.JSON','application/json'),('/json-export','application/json'),
                      ('/map.geojson','application/geo+json')]:
        found=d.wait('resource',1,lambda e:e['data']['url']==site+path,start=start)
        assert found['data']['mime']==mime and found['data']['auth']=='unknown'
        assert 'not-shared' not in str(found) and found['data']['method']=='GET'
    assert not any(e['kind']=='resource' and '/status' in e['data']['url'] for e in d.events[start:])
    summary['checks'].append('text, JSON documents and attachments recognized, text and JSON APIs and header filenames omitted')


def canvas(d,summary,site,ui):
    for name,expected in [('default-canvas',(255,255,255)),('page-canvas',(20,40,60))]:
        for tab in (1,2):
            d.navigate(tab,site+'/'+name,'canvas')
            result=d.page(tab,'screenshot',event='screenshot',full=False)
            with Image.open(BytesIO(base64.b64decode(result['png'],validate=True))) as im:
                actual=im.convert('RGB').getpixel((im.width//2,im.height//2))
                assert actual==expected,(name,tab,actual,expected)
        time.sleep(.35)
        pair=ui.image(name)
        if pair is not None:
            for x in (290,880):
                actual=pair.convert('RGB').getpixel((x,340))
                assert all(abs(a-b)<=3 for a,b in zip(actual,expected)),(name,x,actual)
    summary['checks'].append('native and OSR default browser canvas readable, authored background respected')


def swaps(d,summary,site,proxy,ui):
    """Only the selected native window can receive clicks. A clipped
    destination must stay disabled, even if an overlay update races a swap."""
    slot=dict(parent=ui.parent,x=0,y=80,width=580,height=530,visible=True)
    start=len(d.events)
    d.command('open',tab=81,env=1,private=False,revision=1,proxy=proxy,
              url=site+'/swapped',viewport={**slot,'visible':False},osr=False)
    extra=d.wait('created',81,start=start)['data']['hwnd']
    ui.assert_owner(extra)
    handles={1:ui.surfaces[0],81:extra}
    d.wait('loaded',81,start=start)
    d.wait('title',81,lambda e:'|/swapped|' in e['data']['title'],start=start)
    docs={tab:current_doc(d,tab) for tab in handles}
    def swap(old,new,paired=True):
        marker=len(d.events)
        d.command('swap',**{'from':old,'to':new,'viewport':slot})
        result=d.wait('swapped',new,start=marker)
        assert result['data']['paired']==paired and result['doc']==docs[new]
        assert not U.IsWindowVisible(handles[old]) and U.IsWindowVisible(handles[new])
        assert U.GetParent(handles[new])==ui.parent
    for i in range(1,5):
        swap(1,81)
        marker=len(d.events)
        target=ui.web_click(1,44,38)
        assert target==extra or U.IsChild(extra,target)
        d.wait('title',81,lambda e:e['data']['title'].endswith(f'|{i}|0|'),start=marker)
        swap(81,1)
    marker=len(d.events)
    d.command('cuts',tab=81,blocked=True,holes=[[0,0,190,160,12]])
    d.wait('clipped',81,lambda e:e['data']['blocked'],start=marker)
    swap(1,81,False)
    assert not U.IsWindowEnabled(extra)
    hit=U.ChildWindowFromPointEx(ui.parent,W.POINT(74,134),7)
    assert hit==ui.parent and not U.IsWindowVisible(handles[1])
    marker=len(d.events)
    d.command('cuts',tab=81,blocked=False,holes=[])
    d.wait('clipped',81,lambda e:not e['data']['blocked'],start=marker)
    swap(81,1)
    unchanged=d.page(1,'capture',event='capture')
    assert unchanged['title'].endswith('|0|0|') and current_doc(d,1)==docs[1]
    assert sum(r['path']=='/swapped' for r in summary['requests'])==1
    d.command('close',tab=81)
    d.wait('closed',81)
    summary['checks'].append('native paired tab switches preserve documents, click isolation and blocked overlay fallback')


def split_click(d,summary,site,ui):
    # Two real child browsers of the same parent, not a mixed OSR pair.
    # Exercise precisely the same local coordinates on each side.
    def place(tab,parent,x,visible):
        d.command('place',tab=tab,viewport=dict(parent=parent,x=x,y=80,width=580,height=530,visible=visible))
        d.page(tab,'capture',event='capture')
    for tab in (1,3):d.navigate(tab,site+'/native-click','single')
    place(2,ui.parent,590,False)
    place(3,ui.parent,590,True)
    assert U.GetParent(ui.surfaces[2])==ui.parent
    start=len(d.events)
    for side,tab,text in [(1,1,'甲'),(2,3,'乙')]:
        child=ui.web_click(side,79,33)
        d.wait('title',tab,lambda e:e['data']['title'].startswith('click:'),start=start,timeout=5)
        ui.send(child,0x102,ord(text),1)
        d.wait('title',tab,lambda e:e['data']['title']=='input:'+text,start=start,timeout=5)
    # A real second click on the same page still reaches the browser as
    # a double click. Keeping single-frame checks avoids iframe retargeting.
    ui.web_click(2,79,33)
    d.wait('title',3,lambda e:e['data']['title']=='click:1/2',start=start,timeout=5)
    place(3,ui.parents[1],0,True)
    place(2,ui.parent,590,True)
    summary['checks'].append('native split same-position clicks keep separate carets and ordinary in-page double-click')


def invoke(d, tab, command, expected='result', **params):
    d.read()
    start=len(d.events)
    request=4096+d.seq
    if tab:
        params.update(tab=tab,doc=current_doc(d,tab))
    d.command(command,request=request,**params)
    result=d.wait(None,tab,lambda e:e.get('request')==request,start=start,timeout=26)
    assert result['kind']==expected,(command,expected,result['kind'],result['data'].get('message'))
    return result['data']


def prepare(d, summary, proxy):
    for revision,address,ready in [(1,'pause',False),(2,proxy,True),(2,proxy,True)]:
        start=len(d.events)
        d.command('prepare',env=75,private=False,revision=revision,proxy=address)
        route=d.wait('route',0,lambda e:e['env']==75,start=start)
        assert route['data']['applied'] and route['data']['ready']==ready,route
        assert not any(e['kind']=='created' and e.get('env')==75 for e in d.events[start:])
    d.command('release',env=75)
    d.wait('released',0,lambda e:e['env']==75)
    first=len(d.events)
    d.command('close',tab=404)
    d.command('close',tab=404)
    d.wait('closed',404,start=first)
    summary['checks'].append('preflight without a tab, paused acknowledgement and idempotent context reuse')


def regions(d, summary, ui):
    gdi=C.WinDLL('gdi32',use_last_error=True)
    gdi.CreateRectRgn.restype=W.HANDLE
    gdi.PtInRegion.argtypes=[W.HANDLE,C.c_int,C.c_int]
    gdi.DeleteObject.argtypes=[W.HANDLE]
    U.GetWindowRgn.argtypes=[W.HWND,W.HANDLE]
    assert sum(e['kind']=='closed' and e['tab']==404 for e in d.events)==1
    for tab in (1,2):
        hwnd=ui.surfaces[tab-1]
        ui.assert_owner(hwnd)
        start=len(d.events)
        d.command('cuts',tab=tab,blocked=True,holes=[[-40,-60,280,220,18],[340,80,120,160,28]])
        d.wait('clipped',tab,lambda e:e['data']['blocked'],start=start)
        region=gdi.CreateRectRgn(0,0,1,1)
        try:
            assert region and U.GetWindowRgn(hwnd,region)>0
            assert not U.IsWindowEnabled(hwnd)
            assert not gdi.PtInRegion(region,0,0)
            assert gdi.PtInRegion(region,260,100)
            assert gdi.PtInRegion(region,340,80)
            assert not gdi.PtInRegion(region,380,120)
        finally:
            if region:
                gdi.DeleteObject(region)
        # Swap a modal pair for a non-modal status chip. It must expose the
        # readable part of the surface while continuing to clip the chip.
        start=len(d.events)
        d.command('cuts',tab=tab,blocked=False,holes=[[140,0,290,94,16]])
        d.wait('clipped',tab,lambda e:not e['data']['blocked'],start=start)
        region=gdi.CreateRectRgn(0,0,1,1)
        try:
            assert region and U.GetWindowRgn(hwnd,region)>0
            assert U.IsWindowEnabled(hwnd) and U.IsWindowVisible(hwnd)
            assert gdi.PtInRegion(region,0,0) and gdi.PtInRegion(region,140,0)
            assert not gdi.PtInRegion(region,185,50)
            assert gdi.PtInRegion(region,380,120)
        finally:
            if region:gdi.DeleteObject(region)
        # When a different application is in front, Windows may route wheel
        # events to it. Here test hit ownership + document scrolling. Actual
        # CEF wheel events with a hole are tested by portable.py.
        child=ui.hit((tab-1)*590+280,360)[0]
        assert child==hwnd or U.IsChild(hwnd,child)
        start=len(d.events)
        assert d.page(tab,'scroll',dx=0,dy=290)['scroll']>0
        d.wait('activity',tab,lambda e:e['data']['scroll']>0,start=start,timeout=6)
        start=len(d.events)
        d.page(tab,'scroll',dx=0,dy=-2000)
        d.wait('activity',tab,lambda e:e['data']['scroll']==0,start=start,timeout=6)
        # Raw user interaction remains possible. Programmatic actions must
        # wait until there is no modal or nonmodal obstruction at all.
        doc=current_doc(d,tab)
        start=len(d.events)
        d.command('grant',tab=tab,doc=doc,lease=29000+tab,ttl_ms=12000,write=False)
        d.wait('granted',tab,start=start)
        d.page(tab,'scroll',lease=29000+tab,dx=0,dy=190,event='error')
        start=len(d.events)
        d.command('cuts',tab=tab,blocked=False,holes=[])
        d.wait('clipped',tab,lambda e:not e['data']['blocked'],start=start)
        assert U.IsWindowEnabled(hwnd)
        region=gdi.CreateRectRgn(0,0,1,1)
        try:assert region and U.GetWindowRgn(hwnd,region)==0
        finally:
            if region:gdi.DeleteObject(region)
        assert d.page(tab,'scroll',lease=29000+tab,dx=0,dy=0)['scroll']==0
        start=len(d.events)
        d.command('grant',tab=tab,doc=doc,lease=0,ttl_ms=0,write=False)
        d.wait('takeover',tab,start=start)
        r=d.page(tab,'region',event='screenshot',x=12,y=14,width=132,height=104)
        assert r.get('region') and not r.get('full')
        with Image.open(BytesIO(base64.b64decode(r['png'],validate=True))) as im:
            assert 1<im.width<=134 and 1<im.height<=106
            im.verify()
        d.page(tab,'region',event='error',x=-1,y=14,width=132,height=104)
    summary['checks'].append('native + OSR multi-hole rounded region, negative offset, web-only PNG crop and bounds')
    summary['checks'].append('native + OSR non-modal status hole keeps remaining area scrollable and clears exactly')
    summary['checks'].append('agent cannot scroll a partially obscured document; new request succeeds only after all holes clear')


def translated(d, summary, site):
    d.navigate(1,site+'/translate','fixture translate')
    selected=d.page(1,'locate',text='山间的一行文字',scroll=0)
    assert selected['matched']
    batch=d.page(1,'translate_scan',selection=True)
    assert [p['text'] for p in batch['segments']]==['山间的一行文字'],batch
    values=[[batch['segments'][0]['id'],'Translated <literal>']]
    data=d.page(1,'translate_apply',batch=batch['batch'],values=values,bilingual=True)
    assert data['applied']==1 and data['skipped']==0,data
    text=d.page(1,'capture',event='capture')['text']
    assert '山间的一行文字' in text and 'Translated <literal>' in text
    d.page(1,'translate_apply',batch=batch['batch'],values=values,bilingual=False,event='error')
    assert d.page(1,'translate_restore')['restored']==1
    batch=d.page(1,'translate_scan',selection=False)
    values=[[item['id'],'Verified'] for item in batch['segments']]
    assert values and all('OMIT' not in s['text'] for s in batch['segments']),batch
    d.script(1,site,"document.querySelector('#source').textContent='changed by the site'")
    data=d.page(1,'translate_apply',batch=batch['batch'],values=values,bilingual=False)
    assert data['skipped']>=1
    d.page(1,'translate_restore')
    batch=d.page(1,'translate_scan',selection=False)
    d.navigate(1,site+'/other')
    d.page(1,'translate_apply',batch=batch['batch'],values=values,bilingual=False,event='error')
    summary['checks'].append('translation selection, literal markup, sensitive exclusions, changed text, replay, restore and navigation')


def scoped_filter(d, summary, site):
    """Read the actual image request count, never a global network setting."""
    host='127.0.0.1'
    other='127.0.0.2'
    def grant(origin,seconds=60,exceptions=(),allowed=None):
        d.read()
        start=len(d.events)
        until=str(int((time.time()+seconds)*1000))
        optional={} if allowed is None else {'resource_exceptions':list(allowed)}
        d.command('scoped_filter',env=1,blocked=[],exceptions=list(exceptions),
                  rules=[dict(owner='41',blocked=[host,other],until={origin:until})],**optional)
        e=d.wait('filtered',0,lambda e:e['env']==1,start=start)
        assert e['data'].get('addons')==int(seconds>0),e
        assert e['data']['resource_exceptions']==len(allowed or []),e
    def image(tab,step,allowed,target=host,owner='41'):
        start=len(d.events)
        mark=len(summary['requests'])
        doc=current_doc(d,tab)
        d.script(tab,site,f"""const image=new Image();
            image.onload=()=>document.title='allowed {step}';
            image.onerror=()=>document.title='denied {step}';
            image.src='{site.replace(host,target)}/probe-image.png?dnr={step}';document.body.append(image)""")
        expected=('allowed ' if allowed else 'denied ')+str(step)
        d.wait('title',tab,lambda e:e['doc']==doc and e['data']['title']==expected,start=start)
        seen=sum(row['path']=='/probe-image.png' for row in summary['requests'][mark:])
        assert seen==int(allowed),(tab,step,seen)
        if not allowed:
            d.wait('blocked',tab,lambda e:e['doc']==doc and e['data']==dict(host=target,addon=owner),start=start)
    d.navigate(1,site+'/network-rule')
    d.navigate(2,site+'/network-reference')
    grant(site)
    image(1,1,False)
    image(2,2,True)
    grant(site,exceptions=(host,))
    image(1,3,True)
    image(1,30,True,other)
    grant(site,allowed=(host,))
    image(1,31,True)
    image(1,32,False,other)
    grant(site)
    image(1,33,False)
    start=len(d.events)
    d.command('filter',env=1,blocked=[],exceptions=[],resource_exceptions=['bad..host'])
    d.wait('error',0,lambda e:e['env']==1,start=start)
    image(1,34,True)
    start=len(d.events)
    d.command('filter',env=1,blocked=[host,other],exceptions=[],resource_exceptions=[host])
    d.wait('filtered',0,lambda e:e['env']==1 and e['data']['resource_exceptions']==1,start=start)
    image(1,35,True)
    image(1,36,False,other,'0')
    start=len(d.events)
    d.command('filter',env=1,blocked=[],exceptions=[],resource_exceptions=['-bad.test'])
    d.wait('error',0,lambda e:e['env']==1,start=start)
    image(1,37,False,other,'0')
    summary['checks'].append('site and destination exceptions stay distinct; malformed updates preserve user denials, remove add-on grants')
    grant(site,seconds=-1)
    image(1,4,True)
    grant('http://127.0.0.1:1')
    image(1,5,True)
    grant(site)
    start=len(d.events)
    d.command('filter',env=1,blocked=[],exceptions=[])
    d.wait('filtered',0,lambda e:e['env']==1 and e['data'].get('addons')==0,start=start)
    image(1,6,True)
    summary['checks'].append('static addon block bound to exact origin and environment, attributed denial, expiry, exception and revoke')


def permission_settings(d,summary,site):
    def query(tab,change=None,event='result',origin=site):
        return invoke(d,tab,'permission_state',event,origin=origin,change=change)
    before=query(1)
    assert before['origin']==site and before['settings']['notifications']['value']=='ask',before
    block=dict(kind='notifications',previous='ask',block=True)
    reset=dict(kind='notifications',previous='block',block=False)
    query(1,block,'error',origin='http://127.0.0.1:1')
    query(1,dict(block,previous='allow'),'error')
    after=query(1,block)
    assert after['settings']['notifications']==dict(value='block',reset=True),after
    query(1,block,'error')
    assert query(2)['settings']['notifications']['value']=='ask'
    assert query(1,reset)['settings']['notifications']['value']=='ask'
    query(1,reset,'error')
    summary['checks'].append('current-origin Chromium settings, block and reset, wrong-origin, stale value and environment separation')


def synthetic_record(env,site):
    """Seal two fixed dummy strings. No credential or OS session is read."""
    class Blob(C.Structure):
        _fields_=[('size',W.DWORD),('data',C.c_void_p)]
    def blob(buf):
        return Blob(len(buf)-1,C.addressof(buf))
    crypt=C.WinDLL('crypt32',use_last_error=True)
    kernel=C.WinDLL('kernel32',use_last_error=True)
    crypt.CryptProtectData.argtypes=[C.POINTER(Blob),W.LPCWSTR,C.POINTER(Blob),
                                     C.c_void_p,C.c_void_p,W.DWORD,C.POINTER(Blob)]
    kernel.LocalFree.argtypes=[C.c_void_p]
    payload=C.create_string_buffer(json.dumps(['fixture-person','fixture-not-a-secret']).encode())
    salt=C.create_string_buffer(f'zhi.vault/1/{env}/{site}'.encode())
    encoded=Blob()
    assert crypt.CryptProtectData(C.byref(blob(payload)),None,C.byref(blob(salt)),
                                  None,None,1,C.byref(encoded))
    try:
        return base64.b64encode(C.string_at(encoded.data,encoded.size)).decode('ascii')
    finally:
        kernel.LocalFree(encoded.data)


def credentials(d,summary,site):
    d.navigate(1,site+'/login-fixture','fixture form')
    assert d.page(1,'capture',event='capture')['login_required']
    sealed=synthetic_record(1,site)
    d.script(1,site,"void 0")
    invoke(d,1,'credential','error',env=1,origin=site,sealed=sealed)
    d.navigate(1,site+'/login-fixture?fresh','fixture form')
    doc=current_doc(d,1)
    start=len(d.events)
    d.command('grant',tab=1,doc=doc,lease=64051,ttl_ms=18000,write=True)
    d.wait('granted',1,start=start)
    d.page(1,'observe',lease=64051,event='error')
    d.command('grant',tab=1,doc=doc,lease=0,ttl_ms=0,write=False)
    d.wait('takeover',1,start=start)
    invoke(d,1,'credential','error',env=1,origin=site.replace('127.0.0.1','localhost'),sealed=sealed)
    invoke(d,1,'credential','error',env=1,origin=site,sealed=synthetic_record(2,site))
    invoke(d,1,'credential',env=1,origin=site,sealed=sealed)
    d.wait('title',1,lambda e:e['data']['title']=='input received',start=start)
    d.wait('protection',1,lambda e:e['doc']==doc and e['data']['restricted'],start=start)
    d.page(1,'screenshot',full=False,event='error')
    d.page(1,'capture',event='error')
    d.page(1,'translate_scan',selection=False,event='error')
    invoke(d,1,'credential','error',env=1,origin=site,sealed=sealed)
    d.script(1,site,"document.title='not permitted'",event='error')
    start=len(d.events)
    d.command('grant',tab=1,doc=doc,lease=64052,ttl_ms=18000,write=False)
    d.wait('error',1,start=start)
    assert not any(r['path']=='/never-submit' for r in summary['requests'])
    assert 'fixture-not-a-secret' not in (d.run/'events.jsonl').read_text(encoding='utf-8')
    summary['checks'].append('synthetic single-use same-origin fill, no submit, cross-env denial and Agent exclusion')


def gestures(d,summary,ui,site):
    for tab in (1,2):
        start=len(d.events)
        d.command('peek_mode',tab=tab,alt_click=True,escape=True,elegant=tab==2,menu=[1,1])
        d.wait('error',tab,lambda e:'菜单' in e['data']['message'],start=start)
        d.command('peek_mode',tab=tab,alt_click=True,escape=True,elegant=tab==2,menu=list(range(10)))
        d.wait('peek_mode',tab,lambda e:e['data']['escape'] and e['data']['alt_click'] and
               e['data']['elegant']==(tab==2),start=start)
        d.navigate(tab,site+'/gesture')
        start=len(d.events)
        d.command('gestures',tab=tab,enabled=True)
        d.wait('gestures',tab,lambda e:e['data']['enabled'],start=start)
        h,x,y=ui.hit((tab-1)*590+round(44*ui.dpi/96),80+round(110*ui.dpi/96))
        dist=round(90*ui.dpi/96)
        ui.send(h,0x204,2,xy(x,y))
        for n in range(1,5):
            ui.send(h,0x200,2,xy(x+dist*n//4,y))
        ui.send(h,0x205,0,xy(x+dist,y))
        d.wait('gesture',tab,lambda e:e['data']['code']=='R',start=start)
        d.script(tab,site,"document.body.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))")
        ui.web_click(tab,44,38)
        h,_,_=ui.hit((tab-1)*590+round(44*ui.dpi/96),80+round(38*ui.dpi/96))
        ui.send(h,0x100,0x1b,0x10001)
        ui.send(h,0x101,0x1b,0xc0010001)
        d.wait('title',tab,lambda e:e['data']['title']=='site handled escape',start=start)
        d.page(tab,'capture',event='capture')
        assert not any(e['kind']=='peek_escape' and e['tab']==tab for e in d.events[start:])
        ui.send(h,0x100,0x1b,0x10001)
        ui.send(h,0x101,0x1b,0xc0010001)
        d.wait('peek_escape',tab,start=start)
        d.command('peek_mode',tab=tab,alt_click=False,escape=False,elegant=tab==2,menu=[3,4,0])
        d.wait('peek_mode',tab,lambda e:not e['data']['escape'],start=start)
        d.command('gestures',tab=tab,enabled=False)
        d.wait('gestures',tab,lambda e:not e['data']['enabled'],start=start)
        assert sum(e['kind']=='gesture' and e['tab']==tab for e in d.events[start:])==1
    summary['checks'].append('right-button path dispatches exactly once on release for native and OSR')
    summary['checks'].append('Escape ignores synthetic input and site cancellation, then exits Peek on native and OSR')


def selected_files(d,summary,ui,site):
    d.navigate(1,site+'/source-file')
    d.script(1,site,"const p=document.createElement('p');p.textContent='ZhiFindFixture zhiFindFixture';document.body.append(p)")
    for match,count in [(False,2),(True,1)]:
        start=len(d.events)
        d.command('find',tab=1,text='ZhiFindFixture',forward=True,match_case=match,next=False)
        d.wait('found',1,lambda e:e['data']['count']==count,start=start)
    d.command('act',tab=1,action='stop_find')
    start=len(d.events)
    mark=len(summary['requests'])
    d.command('act',tab=1,action='source')
    event=d.wait('source',1,start=start)
    assert set(event['data'])=={'ok','hwnd'} and event['data']['ok']
    popup=int(event['data']['hwnd'])
    ui.assert_owner(popup)
    assert popup not in ui.parents and popup not in ui.surfaces
    ui.send(popup,0x10)
    d.wait('source_closed',1,start=start)
    assert not any(row['path']=='/source-file' for row in summary['requests'][mark:])
    summary['checks'].append('case-sensitive find and inert in-memory main document source with no second GET')
    path=d.run/'fixture-page.pdf'
    assert not path.exists()
    invoke(d,1,'save_pdf',path=str(path))
    data=path.read_bytes()
    assert data.startswith(b'%PDF-') and b'%%EOF' in data[-128:]
    invoke(d,1,'save_pdf','error',path=str(path))
    assert path.read_bytes()==data
    html=d.run/'inert.html'
    html.write_text('<!doctype html><p>local</p><img src="'+site+'/never-request">'+
                    '<script>location="'+site+'/never-script"</script>',encoding='utf-8')
    svg=d.run/'drawing.svg'
    svg.write_text('<svg xmlns="http://www.w3.org/2000/svg" width="160" height="120">'+
                   '<rect width="80" height="90" fill="#255659"/><image href="'+site+'/never-svg"/></svg>',
                   encoding='utf-8')
    archives=[]
    for encoding,body in [('quoted-printable',quopri.encodestring(html.read_bytes())),
                          ('base64',base64.b64encode(html.read_bytes()))]:
        archive=d.run/f'{encoding}.mhtml'
        archive.write_bytes(b'MIME-Version: 1.0\r\nContent-Type: multipart/related;\r\n'+
                            b'  boundary="demo_A"\r\n\r\n--demo_A\r\nContent-Type: text/html; charset=utf-8\r\n'+
                            b'Content-Transfer-Encoding: '+encoding.encode()+b'\r\n\r\n'+body+
                            b'\r\n--demo_A\r\nContent-Type: text/plain\r\n\r\nother\r\n--demo_A--\r\n')
        archives.append(archive)
    for source in (html,path,svg,*archives):
        item=invoke(d,0,'preview','preview',parent=ui.parent,path=str(source))
        popup=int(item['hwnd'])
        ui.assert_owner(popup)
        assert popup not in ui.parents
        if source==path and not summary.get('skip_wgc'):
            # A successfully created pop-up alone does not prove that the
            # built-in viewer presented the PDF after component startup.
            for delay in (1.3,1.2,2.2):
                time.sleep(delay)
                image=ui.image('local-pdf-preview',parent=popup).convert('L')
                hist=image.histogram()
                if sum(hist[245:])>18000 and sum(hist[:128])>1200:
                    break
            summary['pdf_preview']={'size':list(image.size),'paper':sum(hist[245:]),
                                    'ink':sum(hist[:128])}
            assert sum(hist[245:])>18000 and sum(hist[:128])>1200,summary['pdf_preview']
        ui.send(popup,0x10)
    assert not any(r['path'].startswith('/never-') for r in summary['requests'])
    summary['checks'].append('PDF structure and no overwrite, local preview response for HTML/PDF/SVG/MHTML without loopback fetch')


def web_pdf(d,summary,ui,site,fixture):
    fixture.pdf=(d.run/'fixture-page.pdf').read_bytes()
    try:
        d.navigate(1,site+'/viewer.pdf')
        # Observe the browser's own controlled web surface. The fixture has
        # a pale blue page, darker ink and a separate viewer toolbar.
        for delay in (1.1,1.3,2.3):
            time.sleep(delay)
            result=d.page(1,'screenshot',event='screenshot',full=False)
            raw=base64.b64decode(result['png'],validate=True)
            with Image.open(BytesIO(raw)) as image:
                colors=image.convert('RGB').getcolors(maxcolors=image.width*image.height)
                paper=sum(n for n,(r,g,b) in colors if 222<=r<=238 and 237<=g<=250 and b>=246)
                ink=sum(n for n,(r,g,b) in colors if 5<=r<=55 and 60<=g<=115 and 80<=b<=145)
                summary['web_pdf']={'size':list(image.size),'paper':paper,'ink':ink}
                if paper>12000 and ink>60:
                    break
        (d.run/'web-pdf.png').write_bytes(raw)
        assert paper>12000 and ink>60,summary['web_pdf']
        requests=[r for r in summary['requests'] if r['path']=='/viewer.pdf']
        assert requests and all(r['route']=='A' for r in requests),requests
        summary['checks'].append('embedded PDF document pixels and correct environment for every PDF request')
    finally:
        fixture.pdf=None


def preview_network(d,summary,ui):
    """Count TCP connections before a request exists. A request log alone
    cannot see a speculative preconnection from the document preloader."""
    class Sink(socketserver.BaseRequestHandler):
        def handle(self):
            self.server.opens+=1
            self.request.settimeout(.6)
            try:
                if self.request.recv(1):
                    self.server.writes+=1
            except OSError:
                pass
    counts={}
    summary['preview_network']=counts
    with socketserver.ThreadingTCPServer(('127.0.0.1',0),Sink) as listener:
        listener.opens=listener.writes=0
        worker=threading.Thread(target=listener.serve_forever,daemon=True)
        worker.start()
        try:
            with socket.create_connection(listener.server_address,timeout=2) as own:
                own.sendall(b'V')
            for _ in range(40):
                if listener.writes:break
                time.sleep(.02)
            assert listener.opens==listener.writes==1
            dest='http://127.0.0.1:'+str(listener.server_address[1])
            for kind,extra in [('html',''),('hints',f'<link rel="preconnect" href="{dest}">')]:
                item=d.run/f'isolated-{kind}.html'
                body=(f'<!doctype html><meta charset=utf-8>{extra}<title>Fixture</title>'
                      '<style>body{background:#1a9a81;color:white}</style><body>'
                      f'<script>document.body.style.background="red";fetch("{dest}/script")</script>'
                      f'<img src="{dest}/image"><iframe src="{dest}/frame"></iframe>'
                      f'<link rel="stylesheet" href="{dest}/style">')
                item.write_text(body,encoding='utf8')
                before=(listener.opens,listener.writes)
                result=invoke(d,0,'preview','preview',parent=ui.parent,path=str(item))
                popup=int(result['hwnd'])
                ui.assert_owner(popup)
                time.sleep(1.1)
                picture=ui.image('isolated-'+kind,parent=popup)
                ui.send(popup,0x10)
                if picture is not None:
                    color=picture.convert('RGB').getpixel((picture.width//2,picture.height//2))
                    assert all(abs(a-b)<=3 for a,b in zip(color,(26,154,129))),color
                counts[kind]=dict(tcp=listener.opens-before[0],data=listener.writes-before[1])
        finally:
            listener.shutdown()
            worker.join(2)
    assert listener.opens==listener.writes==1,counts
    summary['checks'].append('isolated local HTML, stylesheet, embedded frame and explicit preconnect never establish TCP')


def origin_clear(d,summary,site):
    invoke(d,3,'clear_origin','error',origin=site.replace('127.0.0.1','localhost'),data=True,cookies=False)
    invoke(d,3,'clear_origin',origin=site,data=True,cookies=False)
    d.navigate(3,site+'/storage-erased','C|/storage-erased|id=C|-')
    invoke(d,3,'clear_origin',origin=site,data=False,cookies=True)
    d.navigate(3,site+'/cookies-erased','C|/cookies-erased||-')
    d.navigate(2,site+'/still-private','B|/still-private|id=B|B')
    summary['checks'].append('separate per-origin storage and host-only cookie erasure with another environment intact')


def media(d,summary,site):
    for i in (1,2):
        d.page(i,'playback',command='pause')
        d.script(i,site,"""
        const video=document.querySelector('video');
        video.addTextTrack('captions','fixture','zh');
        video.addTextTrack('subtitles','example','en');
        const audio=document.createElement('audio');
        audio.muted=true;audio.volume=.25;document.body.append(audio);
        """)
        prefs=d.page(i,'media_prefs',volume=.55,rate=1.5,subtitle=1)
        assert prefs['caption_index']==1 and prefs['volume']==55 and prefs['media_index']==1,prefs
        assert d.page(i,'playback',command='caption_next')['caption_index']==2
        other=d.page(i,'playback',command='next')
        assert other['media_index']==2 and other['volume']==25 and not other['selected_playing'],other
        again=d.page(i,'playback',command='next')
        assert again['media_index']==1 and again['volume']==55 and not again['playing'],again
        duration=again['media_duration']
        assert 4<=duration<=6,duration
        d.page(i,'media_position',index=2,duration=duration,position=1,event='error')
        d.page(i,'media_position',index=1,duration=duration+1,position=1,event='error')
        mark=d.page(i,'media_position',index=1,duration=duration,position=1)
        assert mark['media_position']==1 and not mark['playing'],mark
    summary['checks'].append('explicit player choice, subtitle track, playback resume validation, no autoplay or volume crossover')


def addon(d,summary,ui,site):
    """Isolated same-process fixture. No shell-wide input or user extension."""
    for options in (False,True):
        start=len(d.events)
        request=4096+d.seq
        background="chrome.runtime.onMessage.addListener((msg,from,reply)=>reply({count:msg.count+2}))"
        page="""
        (async()=>{
          let isolated=false;
          try { void top.document.body } catch { isolated=true }
          if(!isolated||typeof __zhiActivity!=='undefined')throw new Error();
          let denied=false;
          try{await fetch('%s/never-addon')}catch{denied=true}
          if(!denied)throw new Error();
          const obj=await chrome.storage.local.get({count:0});
          const reply=await chrome.runtime.sendMessage(obj);
          await chrome.storage.local.set({count:reply.count,greeting:chrome.i18n.getMessage('hello',[0])});
        })();
        """%site
        d.command('addon',request=request,parent=ui.parent,options=options,elegant=options,
                  persist=True,extension_id='fixture',worker=background,files={'view.js':page},
                  html='<main>本机选项</main><script src="view.js"></script>',
                  manifest={'manifest_version':3,'permissions':['storage']},
                  messages={'hello':'你好 $1'},values={'count':3})
        opened=d.wait('addon_ready',0,lambda e:e['request']==request,start=start)
        popup=int(opened['data']['hwnd'])
        ui.assert_owner(popup)
        assert popup not in ui.parents
        changed=d.wait('addon_state',0,lambda e:e['request']==request and
                       (not e['data']['ok'] or e['data']['dirty']),start=start)
        assert changed['data']['ok'],changed
        ui.image('addon-options' if options else 'addon-popup',parent=popup)
        if options:
            rect=W.RECT()
            assert U.GetClientRect(popup,C.byref(rect))
            scale=U.GetDpiForWindow(popup)/96
            ui.click(rect.right-round(58*scale),rect.bottom-round(28*scale),window=popup)
        else:
            d.command('close_addon',request=request)
        result=d.wait('addon_result',0,lambda e:e['request']==request,start=start)['data']
        assert result['saved']==options,result
        if options:assert result['values']=={'count':5,'greeting':'你好 0'},result
        else:assert 'values' not in result
    assert not any(e['path']=='/never-addon' for e in summary['requests'])
    summary['checks'].append('isolated popup/options, paired worker, scoped storage, denial of network and unconfirmed save')


def park(d,summary,ui):
    docs=[current_doc(d,tab) for tab in (1,2)]
    result=invoke(d,0,'park','parked',parent=ui.parent)
    assert result['ok'] and result['count']==2,result
    for tab in (1,2):
        h=ui.surfaces[tab-1]
        ui.assert_owner(h)
        owner=U.GetParent(h)
        ui.assert_owner(owner)
        assert owner not in ui.parents and not U.IsWindowVisible(h)
        d.page(tab,'screenshot',full=False,event='error')
    for tab in (1,2):
        parent=ui.parents[1]
        v=dict(parent=parent,x=590*(tab-1),y=80,width=580,height=530,visible=True)
        d.command('place',tab=tab,viewport=v)
        d.page(tab,'capture',event='capture')
        h=ui.surfaces[tab-1]
        assert current_doc(d,tab)==docs[tab-1]
        assert U.GetParent(h)==parent and U.IsWindowVisible(h)
    summary['checks'].append('park all surfaces, hidden screenshot guard, cross-window reparent without document replacement')


def suspend(d,summary,ui,site):
    for tab in (1,2):
        result=invoke(d,tab,'suspend','suspend')
        assert not result['closing'], result
        viewport=dict(parent=ui.parents[1],x=590*(tab-1),y=80,width=580,height=530,visible=False)
        d.command('place',tab=tab,viewport=viewport)
        d.page(tab,'capture',event='capture')
        if tab==1:
            # This page requested a beforeunload confirmation after a click.
            # A background sleep must decline it without displaying a dialog.
            result=invoke(d,tab,'suspend','suspend')
            assert not result['closing'] and '确认离开' in result['message'],result
            d.page(tab,'capture',event='capture')
            d.command('close',tab=tab)
            d.wait('closed',tab)
            continue
        d.navigate(tab,site+'/login-fixture')
        d.page(tab,'capture',event='capture')
        result=invoke(d,tab,'suspend','suspend')
        assert not result['closing'], result
        d.navigate(tab,site+'/replayable')
        d.page(tab,'capture',event='capture')
        start=len(d.events)
        result=invoke(d,tab,'suspend','suspend')
        assert result['closing'] and result['scroll']>=0,result
        d.wait('closed',tab,start=start)
        order=[e['kind'] for e in d.events[start:] if e.get('tab')==tab and e['kind'] in ('suspend','closed')]
        assert order==['suspend','closed'],order
    summary['checks'].append('visible, beforeunload and login guards, replayable hidden page accepted before closed')
