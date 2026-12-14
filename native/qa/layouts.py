"""Final browser assembly, isolated profile, T08/T38/T40.
Act exclusively on our own windows. Use real profile transactions and a
competing local writer. Never change Windows appearance or monitor settings."""
from research import *
import struct
import zlib

def solid(path, rgb):
    # Synthetic image fixtures for luminance tests; no user image is read.
    def meta(name,data):
        return struct.pack(">I",len(data))+name+data+struct.pack(">I",zlib.crc32(name+data))
    bitmap=(b"\0"+bytes(rgb)*96)*64
    path.write_bytes(b"\x89PNG\r\n\x1a\n"+meta(b'IHDR',struct.pack('>IIBBBBB',96,64,8,2,0,0,0))
        +meta(b'IDAT',zlib.compress(bitmap))+meta(b'IEND',b''))

def lookup(app,check=lambda t:True,timeout=7):
    return app.state(lambda s:s.get('theme') and check(s['theme']),timeout)['theme']

def select(app,cmd):
    for _ in range(22):
        if visible(app,cmd,2)==cmd:
            app.click(cmd,2);return
        state=app.state()
        assert state.get('popup'),('closed',cmd)
        panel=state['panel']
        if panel['cap']-panel['scroll']<1:break
        x,y,w,h=state['popup']
        app.wheel(x+w*.7,y+h*.67,-4)
    app.key('home')
    app.panel_click(cmd)

def commit(app,action='Decor(Commit)'):
    select(app,action)
    app.state(lambda s:not s['writing_prefs'] and not s['trial'] and not s['theme']['changing'])
    app.clear_layers()

def edit(app,i,text):
    cmd='Focus(Theme('+str(i)+'))'
    if not app.state()['focus'].startswith('Some(Theme('+str(i)+'))'):
        select(app,cmd)
    app.type(text)
def compare(app):
    app.click('Tool(Menu)',0);app.click('NewWindow',2)
    app.switch_window(2);app.resize(1390,900)
    tool(app,'Theme')
    select(app,'Pick(Base(1))')
    lookup(app,lambda t:t['unsaved'] and t['base']==1)
    app.switch_window(1)
    assert lookup(app)['base']==0
    tool(app,'Theme');select(app,'Pick(Accent(3))')
    commit(app)
    app.switch_window(2);commit(app)
    state=state_json(app)['prefs']
    assert (state['base'],state['accent'])==(1,3)
    app.report('merged-independent',base=1,accent=3)
    tool(app,'Theme');select(app,'Pick(Base(5))')
    app.switch_window(1);tool(app,'Theme');select(app,'Pick(Base(4))')
    commit(app)
    app.switch_window(2);select(app,'Decor(Commit)')
    lookup(app,lambda t:t['error'] and t['unsaved'])
    app.shot('01-same-field-conflict')
    assert state_json(app)['prefs']['base']==4
    select(app,'Decor(Discard)')
    app.clear_layers();tool(app,'Theme')
    select(app,'Decor(Undo)')
    lookup(app,lambda t:t['error'])
    assert state_json(app)['prefs']['base']==4
    app.report('rejected-stale-change-and-undo',base=4)
    app.clear_layers()
    app.msg(16)
    wait(lambda:not app.read(),10,'second window close')
    app.switch_window(1)

def save_retry(app):
    tool(app,'Layout')
    select(app,'Flip(Vertical)')
    assert lookup(app,lambda t:t['vertical'] and t['unsaved'])
    before=state_json(app)['prefs']
    app.shot('02-layout-trial')
    owner=lock(app)
    try:
        select(app,'Decor(Commit)')
        controls=lookup(app,lambda t:t['error'] and not t['changing'])
        assert not controls['vertical'] and controls['unsaved']
        assert before==state_json(app)['prefs']
        app.shot('03-write-failed')
    finally:
        owner.rollback();owner.close()
    commit(app)
    saved=state_json(app)['prefs']
    assert saved['layouts'][saved['layout']]['vertical']
    tool(app,'Layout');commit(app,'Decor(Undo)')
    assert not lookup(app)['vertical']
    app.report('actual-storage-busy-retry-undo')

def pin(app):
    app.click('Tool(Proxy)',0,button='right')
    select(app,'Customize(Proxy, Some(Right), true, false)')
    select(app,'Decor(Destination(Workspace))')
    commit(app)
    prefs=state_json(app)
    ws=next(v for v in prefs['workspaces'] if v['id']==app.state()['ws'])
    local=ws['layout']
    assert 'Proxy' in local['pinned'] and 'Proxy' in local['right'] and not local['docks']
    assert 'Proxy' in prefs['prefs']['layouts'][prefs['prefs']['layout']]['left']
    for width in (600,960,1480):
        app.resize(width,875)
        if not visible(app,'Tool(Proxy)',0):
            app.click('Tool(More)',0)
            assert visible(app,'Tool(Proxy)',2)
            app.clear_layers()
        app.shot(f'04-{width}-fixed')
    assert lookup(app)['pinned']==local['pinned']
    app.click('Tool(Proxy)',0)
    s=app.state(lambda s:s['popup'] and s['panel']['state']=='Near')
    # The row position depends on tool order and density. Check the actual
    # pinned trigger's right edge, not an unrelated fraction of the window.
    trigger=next(r for _,a,r,d in s['hits'] if a=='Tool(Proxy)' and d==0)
    x,y,w,h=s['popup']
    assert trigger[0]>s['size'][2]/2 and abs(x+w-(trigger[0]+trigger[2]))<2
    assert abs(y-(trigger[1]+trigger[3]))<=6
    app.report('right-anchor',trigger=trigger,panel=s['popup'])
    app.clear_layers()
    app.report('explicit-pin-is-not-a-dock',priority=local['pinned'])
    tool(app,'Layout');select(app,'Decor(Follow)');commit(app)
    app.state(lambda s:'Proxy' in s['theme']['left'])
    tool(app,'Layout');select(app,'Decor(Export)')
    exported=wait(lambda:next((app.root/'Exports').glob('*.zhilayout'),None))
    data=json.loads(exported.read_text('utf8'));assert set(data)=={'format','plan'}
    assert set(data['plan'])=={'layout','look'} and data['plan']['look']['wallpaper'] is None
    select(app,'Decor(Area(New))')
    edit(app,6,'仅工具布局')
    commit(app,'Decor(SaveAs)')
    state=state_json(app)['prefs']
    copy=state['layouts'][state['layout']]
    assert copy['name']=='仅工具布局' and copy['variant']
    app.report('safe-layout-copy',files=1,index=state['layout'])

def picture(app):
    path=app.folder/'wall.png'
    path.write_bytes(b'bad png')
    tool(app,'Theme')
    select(app,'Decor(Area(Wallpaper))')
    edit(app,3,str(path));select(app,'Decor(Load(true))')
    lookup(app,lambda t:t['error'] and not t['changing'])
    assert not lookup(app)['wallpaper']
    app.shot('05-corrupt-file')
    for k,shade in enumerate([0,255]):
        solid(path,(shade,)*3)
        select(app,'Decor(Load(true))')
        lookup(app,lambda t:not t['changing'] and not t['error'] and t['wallpaper'] and t['image_loaded'])
        app.shot(f'06-{k}-backdrop')
    app.key('escape')
    select(app,'Decor(Area(Color))')
    edit(app,1,'#FFFAFB')
    # The second field starts with its original value. Erase with app-local messages.
    app.click('Focus(Theme(2))',2);app.key('end')
    for _ in range(7):app.key('back',.04)
    app.type('F4FAFF');select(app,'Decor(SetColor)')
    lookup(app,lambda t:t['base_rgb']==0xfffafb and t['accent_rgb']==0xf4faff)
    select(app,'Flip(Contrast)')
    lookup(app,lambda t:t['contrast'])
    app.shot('07-high-contrast')
    select(app,'Flip(Contrast)')
    commit(app)
    lookup(app,lambda t:t['wallpaper'] and t['image_loaded'])
    app.shot('08-bright-image')
    state=state_json(app)['prefs'];selected=state['layouts'][state['layout']]['variant']
    assert selected['base_rgb']==0xfffafb and selected['accent_rgb']==0xf4faff
    image=app.root/'Appearance'/(selected['wallpaper']+'.jpg')
    assert image.exists() and image.read_bytes().startswith(b'\xff\xd8')
    return image

if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('--src',type=Path,default=TMP/'dev')
    parser.add_argument('--run',type=Path,required=True)
    parser.add_argument('--style',default='Lumen')
    parser.add_argument('--flow',default='layouts')
    a=parser.parse_args()
    with Session(a.src,a.run) as app:
        app.resize(1480,900);top_change(app,a.style)
        compare(app);save_retry(app);pin(app);image=picture(app)
    with Session(a.src,a.run) as app:
        lookup(app,lambda t:t['image_loaded'])
        app.shot('09-recovered')
    assert image.is_relative_to(app.root/'Appearance')
    image.rename(image.with_suffix('.retained'))  # reversible in this fixture only
    with Session(a.src,a.run) as app:
        lookup(app,lambda t:t['image_error'] and t['wallpaper'] and not t['image_loaded'])
        app.shot('10-absent-file-fallback')
        tool(app,'Theme')
        select(app,'Decor(Area(Wallpaper))')
        select(app,'Decor(Background)');app.key('escape');commit(app)
        lookup(app,lambda t:not t['wallpaper'])
        app.report('recovered-without-overwrite',original=image.with_suffix('.retained').exists())
