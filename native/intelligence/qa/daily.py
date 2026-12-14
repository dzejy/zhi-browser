"""Independent daily-use and visual review of the unseeded QA profile.

All messages and captures are restricted to the newly launched owned HWND.
No global input, clipboard, network suggestions, navigation or personal data.
"""
from __future__ import annotations
import argparse
import ctypes as C
from ctypes import wintypes as W
from pathlib import Path
import tempfile
import time
from lab_flow import Session,ROOT_QA,tool,find,u


def hits(s,key):
    return [r for _,a,r,d in s['hits'] if d==0 and a==key]


def position(r):
    x,y,w,h=r
    return x+w/2,y+h/2


def near(app,state,key,index,panel,trigger):
    r=hits(state,key)[index]
    px,py,pw,ph=panel['popup']
    dx=max(px-(r[0]+r[2]),r[0]-(px+pw),0)
    dy=max(py-(r[1]+r[3]),r[1]-(py+ph),0)
    app.report('anchor',action=key,trigger=trigger,index=index,rect=r,popup=panel['popup'],target=panel['top'],
               dx=round(dx,1),dy=round(dy,1),style=state['style'])
    return dx<=30 and dy<=30


def anchor(app,state,key,index):
    r=hits(state,key)[index]
    x,y=position(r)
    app.click_at(x,y)
    panel=app.state(lambda s:s['popup'],4)
    result=near(app,state,key,index,panel,'click')
    app.shot(key.split('(')[1].strip(')')+'-'+str(index))
    app.clear_layers()
    return result


def relocated(app,state,key):
    """Keep the same panel open while changing physical launch button and size."""
    origins=hits(state,key)
    app.click_at(*position(origins[0]))
    first=app.state(lambda s:s['popup'],4)
    px,py,pw,ph=first['popup']
    x,y=position(origins[1])
    assert not (px<=x<=px+pw and py<=y<=py+ph),'second trigger is obscured'
    app.click_at(x,y)
    panel=app.state()
    if not panel['popup']:
        app.report('origin-closed',action=key)
        return False
    assert panel['top']==first['top']
    ok=near(app,state,key,1,panel,'other-visible-trigger')
    app.resize(1280,780)
    changed=app.state(lambda s:s['popup'] and len(hits(s,key))==2,4)
    ok=near(app,changed,key,1,changed,'resize') and ok
    app.shot(key.split('(')[1].strip(')')+'-resize')
    app.clear_layers()
    app.resize(1440,780)
    return ok


def directory(app,w,h,style):
    app.resize(w,h)
    state=app.state(lambda s:s['style']==style and not s['popup'])
    theme=state['theme']
    wanted={'ToggleHome','Show(Create)','Full','NewTab','Focus(Home)','Submit(Home)','Show(Engine)'}
    missing=wanted-{a for _,a,r,d in state['hits'] if d==0}
    seen=set()
    app.shot('home-'+str(w)+'-'+str(h))
    initial=state['home']
    # Count only entries with at least 24 logical pixels visible, and
    # include every intermediate page while scrolling the card area.
    for _ in range(60):
        entries=[(a,r) for _,a,r,d in state['hits'] if d==0 and a.startswith('Quick(')]
        seen.update(a for a,r in entries if r[3]>=24)
        if not entries or len(seen)==54:break
        largest=max(entries,key=lambda item:item[1][3])[1]
        old=state['home'][3]
        app.wheel(*position(largest),-1)
        state=app.state()
        if abs(state['home'][3]-old)<.01:break
    app.report('directory',style=style,width=w,height=h,missing=sorted(missing),count=len(seen),
               start=initial,finish=state['home'],palette={k:theme[k] for k in
                   ('base','accent','dark','density','wallpaper','solid','contrast')})
    if state['home'][3]>0:
        app.shot('scrolled-'+str(w)+'-'+str(h))
        app.wheel(*position(largest),60)
        app.state(lambda s:s['home'][3]<.05)
    return len(seen)==54 and not missing


def begin(app,style):
    app.resize(1440,780)
    if style!='Lumen':
        tool(app,'Style')
        app.click('Pick(Style)')
        app.clear_layers()
        app.state(lambda s:s['style']==style and not s['writing_prefs'])


def review(app,style):
    begin(app,style)
    issues=[]
    for w,h in [(1440,780),(1280,880),(960,720),(600,720),(600,540)]:
        if not directory(app,w,h,style):issues.append('directory '+str((w,h)))
    app.resize(1440,780)
    s=app.state()
    for key in ('Tool(Menu)','Tool(Bookmarks)','Show(Engine)'):
        origins=hits(s,key)
        app.report('origins',action=key,rectangles=origins)
        assert len(origins)==2 and origins[0]!=origins[1]
        for i in range(len(origins)):
            if not anchor(app,s,key,i):issues.append(key+' '+str(i))
        if not relocated(app,s,key):issues.append(key+' relocated')
    app.click('ToggleHome')
    focused=app.state(lambda state:state['home'][0])
    app.shot('focused')
    if any(a.startswith('Quick(') for _,a,r,d in focused['hits'] if d==0):
        issues.append('focus still exposes entries')
    app.click('ToggleHome')
    app.state(lambda state:not state['home'][0])
    app.shot('returned')
    assert app.state()['tabs']==s['tabs'] and app.state()['active']==s['active']
    app.report('daily-review',issues=issues,style=style,unchanged_tab=True)
    assert not issues,issues
    app.report('completed',flow='daily',style=style)


def empty(app,style):
    """An empty group's add control must obey the same clipping as links."""
    begin(app,style)
    app.click('Show(Home)',0)
    find(app,'Show(HomeLinks)')
    find(app,'Show(Group(18446744073709551615))')
    app.state(lambda s:s['focus']=='Some(Title)')
    app.type('临时空分类')
    find(app,'GroupSave(18446744073709551615)')
    app.state(lambda s:not s['writing_prefs'] and s['home'][4]>0,7)
    app.clear_layers()
    key='Show(Link(6, 18446744073709551615))'
    for height in (730,690,755,780):
        app.resize(1440,height)
        s=app.state(lambda s:s['home'][4]>0 and not s['layers'])
        quick=next(r for _,a,r,d in s['hits'] if not d and a.startswith('Quick(') and r[3]>=24)
        app.wheel(*position(quick),-60)
        s=app.state(lambda s:hits(s,key) and abs(s['home'][4]-s['home'][3])<1)
        item=hits(s,key)[0]
        assert item[3]>=24
        app.wheel(*position(item),1)
        clipped=app.state(lambda s:s['home'][4]-s['home'][3]>1)
        add=hits(clipped,key)
        app.report('empty-clipping',height=height,full=item,shown=add,
                   delta=clipped['home'][4]-clipped['home'][3])
        if add and add[0][3]<24:
            app.shot('empty-cropped')
            app.click(key,0)
            modal=app.state(lambda s:s['popup'])
            app.shot('empty-cropped-action')
            app.report('cropped-active',r=add[0],popup=modal['popup'],top=modal['top'])
            app.clear_layers()
            raise AssertionError('partially clipped link action')
        if not add and height==730:
            app.shot('empty-inactive')
    # A tall viewport can still show the item after the upward wheel.
    # Read the live hit here and wait for the final down-scroll to land.
    quick=next(r for _,a,r,d in clipped['hits'] if not d and a.startswith('Quick(') and r[3]>=24)
    app.wheel(*position(quick),-60)
    app.state(lambda s:hits(s,key) and abs(s['home'][4]-s['home'][3])<1)
    app.click(key,0)
    find(app,'LinkSave(6,',False)
    app.shot('empty-active')
    app.clear_layers()
    app.report('completed',flow='empty',style=style)


def keyboard(app,style):
    begin(app,style)
    before=app.state()
    controls=[a for _,a,r,d in before['hits'] if d==0 and not a.startswith(('None','Move','Gap(','ResizeDock','Paragraph('))]
    fields={a for a in controls if a.startswith('Focus(')}
    assert {'Focus(Address)','Focus(Home)','Focus(Search)'}<=fields
    index=controls.index('Focus(Address)')
    app.report('tab-order',visible=len(controls),starts_at=controls[index:index+4],
               fields=sorted(fields),duplicates=sorted({a for a in controls if controls.count(a)>1}))
    app.click('Focus(Address)',0)
    app.state(lambda s:s['focus']=='Some(Address)')
    assert controls[index:index+3]==['Focus(Address)','Show(Engine)','Focus(Search)']
    app.key('tab')
    app.key('enter')
    engine=app.state(lambda s:s['popup'] and s['top']=='搜索引擎',4)
    bars=hits(before,'Show(Engine)')
    chosen=min(range(len(bars)),key=lambda i:bars[i][1])
    correctly_placed=near(app,before,'Show(Engine)',chosen,engine,'keyboard-enter')
    app.shot('tab-engine-selection')
    app.key('escape')
    app.state(lambda s:not s['popup'])
    app.key('tab')
    restored=app.state()['focus']=='Some(Search)'
    app.report('keyboard-return',toolbar=correctly_placed,restored=restored)
    app.click('Focus(Address)',0)
    app.state(lambda s:s['focus']=='Some(Address)')
    reach={'Focus(Address)'}
    transitions=[]
    for n in range(len(controls)+6):
        app.key('tab',delay=.095)
        # QA frame publication is throttled and nominally up to 70ms old.
        # Wait for the two precise focus changes under CPU pressure so
        # the previous input is never counted as a duplicate Tab action.
        if n==0:state=app.state(lambda s:s['focus']=='None',4)
        elif n==1:state=app.state(lambda s:s['focus']=='Some(Search)',4)
        else:state=app.state()
        if state['focus']!='None':
            reach.add(state['focus'].replace('Some(','Focus('))
            transitions.append((n+1,state['focus']))
        if n==1:app.shot('tab-after-engine')
        if fields<=reach:break
    app.shot('tab-end')
    assert before['active']==state['active'] and before['tabs']==state['tabs']
    app.report('tab-result',visited=sorted(reach),missing=sorted(fields-reach),
               transitions=transitions,steps=n+1,style=style)
    assert fields<=reach, fields-reach
    assert transitions[0]==(2,'Some(Search)')
    assert correctly_placed and restored
    app.report('completed',flow='keyboard',style=style)


def target(app,location):
    assert app.owns(app.hwnd)
    dpi=u.GetDpiForWindow(app.hwnd)/96
    x,y=(round(t*dpi) for t in location)
    assert 0<=x<=32767 and 0<=y<=32767
    p=W.POINT(x,y)
    assert u.ClientToScreen(app.hwnd,C.byref(p))
    return (x|(y<<16)),((p.x&0xffff)|((p.y&0xffff)<<16))


def cancel_drag(app,first,last):
    start=position(hits(app.state(),first)[0])
    end=position(hits(app.state(),last)[0])
    pos,_=target(app,start)
    app.msg(512,0,pos)
    app.msg(513,1,pos)
    for n in range(1,6):
        pos,_=target(app,[a+(b-a)*n/5 for a,b in zip(start,end)])
        app.msg(512,1,pos)
        time.sleep(.047)
    app.key('escape')
    app.msg(514,0,pos)
    time.sleep(.3)


def controls(app,style):
    """Hold the right button over the tab strip, with two wheel events in one press."""
    begin(app,style)
    for count in (2,3):
        app.click('NewTab',0)
        app.state(lambda s:s['tabs']==count)
    choose=lambda s:[a for _,a,r,d in s['hits'] if d==0 and a.startswith('Choose(')]
    before=app.state(lambda s:len(choose(s))==3)
    active=before['active']
    order=choose(before)
    current='Choose('+str(active)+')'
    assert current in order
    cancel_drag(app,order[0],order[-1])
    after=app.state()
    assert choose(after)==order and after['active']==active and after['tabs']==3
    app.report('tab-cancel',order=order,active=active)
    app.click(current,0,button='right')
    menu=app.state(lambda s:s['layers']==1)
    assert any(a.startswith('Tab('+str(active)+',') for _,a,r,d in menu['hits'] if d==2)
    assert menu['tabs']==3
    app.shot('tab-menu')
    app.clear_layers()
    tool(app,'Windows')
    find(app,'SpaceOp(Preferences)')
    find(app,'SpaceOp(Toggle(1))')
    app.clear_layers()
    p=position(hits(app.state(),current)[0])
    pos,wpos=target(app,p)
    app.msg(512,0,pos)
    app.msg(516,2,pos)
    for _ in range(2):
        app.msg(522,((-120&0xffff)<<16)|2,wpos)
        time.sleep(.17)
    app.msg(517,0,pos)
    time.sleep(.48)
    moved=app.state()
    expected=order[(order.index(current)+1)%len(order)]
    app.report('right-wheel',before=active,after=moved['active'],expected=expected,
               layers=moved['layers'],tabs=moved['tabs'],events=2)
    assert moved['tabs']==3 and choose(moved)==order and not moved['layers']
    assert 'Choose('+str(moved['active'])+')'==expected
    # A drag beyond threshold and back must not be reinterpreted as a close.
    q,_=target(app,(p[0]+15,p[1]))
    app.msg(516,2,pos)
    for where in (q,pos):
        app.msg(512,2,where)
        time.sleep(.12)
    app.msg(517,0,pos)
    time.sleep(.38)
    after=app.state()
    assert not after['layers'] and after['tabs']==3 and after['active']==moved['active']
    app.click(current,0,button='right')
    final=app.state(lambda s:s['tabs']==2)
    assert not final['layers'] and current not in choose(final) and final['active']==after['active']
    app.report('completed',flow='controls',style=style,right_click_close=1,drag_close=0,wheel_close=0)


def workspace(app,style):
    """No network and no pref seeding. Build 12 independent workspaces by real controls."""
    begin(app,style)
    initial=app.state()
    names=['日常','重复','重复']+['项目'+str(n) for n in range(4,11)]+['日常','需要在窄窗口和两种标签布局里都能辨认的长中文工作区甲']
    projects=[initial['ws']]
    envs=[initial['env']]
    labels=lambda s:[a for _,a,r,d in s['hits'] if not d and a.startswith('Space(')]
    command=lambda project:'Space('+str(project)+')'
    assert labels(initial)==[command(initial['ws'])] and hits(initial,'Show(Create)')
    for title in names[1:]:
        app.click('Show(Create)',0)
        app.state(lambda s:s['focus']=='Some(Name)')
        app.type(title)
        app.key('enter')
        now=app.state(lambda s:not s['layers'] and s['ws'] not in projects)
        projects.append(now['ws'])
        envs.append(now['env'])
        assert len(set(envs))==len(projects)
        assert command(projects[-1]) in labels(now) and hits(now,'Show(Create)')
        if len(projects)==3:
            shown=labels(now)
            assert shown==list(map(command,projects))
            app.shot('three-projects')
            cancel_drag(app,shown[0],shown[-1])
            s=app.state()
            assert labels(s)==shown and s['ws']==projects[-1]
            app.click(shown[0],0)
            app.state(lambda s:s['ws']==projects[0] and s['env']==envs[0])
            app.click(shown[-1],0)
            app.state(lambda s:s['ws']==projects[-1] and s['env']==envs[-1])
            app.report('workspace-cancel',one_click=True,order=shown)
    app.report('independent-projects',workspaces=projects,environments=envs)
    for vertical in (False,True):
        if vertical:
            from layouts import commit,select
            app.resize(1440,780)
            tool(app,'Layout')
            select(app,'Flip(Vertical)')
            commit(app)
            app.state(lambda s:s['theme']['vertical'])
        for width in (1440,960,600):
            app.resize(width,720)
            state=app.state(lambda s:s['style']==style and not s['layers'])
            assert hits(state,'Show(Create)') and hits(state,'Show(Spaces)')
            assert command(projects[-1]) in labels(state)
            stem=('vertical' if vertical else 'horizontal')+'-'+str(width)
            app.click('Show(Spaces)',0)
            app.state(lambda s:s['focus']=='Some(Query)')
            # The 11th project reuses the default 10-icon palette. Give it
            # the same name as the first to test visible disambiguation.
            same_icon=width==600
            app.type('日常' if same_icon else '重复')
            first,second=(0,10) if same_icon else (1,2)
            expected=[command(projects[first]),command(projects[second])]
            rows=lambda s:[a for _,a,r,d in s['hits'] if d==2 and a.startswith('Space(')]
            menu=app.state(lambda s:rows(s)==expected)
            app.shot(stem+'-duplicates')
            app.click(expected[1],2)
            selected=app.state(lambda s:s['ws']==projects[second] and s['env']==envs[second])
            assert not selected['layers']
            app.click('Show(Spaces)',0)
            app.state(lambda s:s['focus']=='Some(Query)')
            app.type('工作区甲')
            app.state(lambda s:rows(s)==[command(projects[-1])])
            app.click(command(projects[-1]),2)
            final=app.state(lambda s:s['ws']==projects[-1] and s['env']==envs[-1])
            app.click(command(projects[-1]),0,button='right')
            right=app.state(lambda s:s['layers']==1)
            app.shot(stem+'-long')
            app.key('escape')
            same=app.state(lambda s:not s['layers'])
            assert same['env']==final['env'] and same['tabs']==12
            app.report('workspace-view',layout=stem,vertical_requested=vertical,same_icon=same_icon,
                       add=hits(same,'Show(Create)'),visible=labels(same),chooser=menu['popup'],
                       right=right['popup'],selected=selected['ws'],returned=same['ws'])
    app.report('completed',flow='workspace',style=style)


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('--src',type=Path,required=True)
    parser.add_argument('--elegant',action='store_true')
    parser.add_argument('--osr',action='store_true')
    parser.add_argument('--keyboard',action='store_true')
    parser.add_argument('--workspace',action='store_true')
    parser.add_argument('--controls',action='store_true')
    parser.add_argument('--empty',action='store_true')
    args=parser.parse_args()
    folder=Path(tempfile.mkdtemp(prefix='daily-',dir=ROOT_QA))
    with Session(args.src,folder,args.osr) as owned:
        owned.state(lambda s:bool(hits(s,'Focus(Home)')))
        flow=keyboard if args.keyboard else workspace if args.workspace else controls if args.controls else empty if args.empty else review
        flow(owned,'Elegant' if args.elegant else 'Lumen')
