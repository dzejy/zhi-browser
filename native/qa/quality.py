"""T50 and V07. Owned GPUI surface only. Forced policy inputs are tagged.
Frame intervals are CPU clock intervals, separate from WGC movie timestamps.
Never send global input, alter power, stress the GPU or change OS preferences.
"""
from layouts import Session, TMP, tool, lookup, select, commit, u
from movie import Clip
from pathlib import Path
import argparse, json, time, hashlib, math

def inject(app,k):
    vk=131+k # F21 .. F24
    scan=u.MapVirtualKeyW(vk,0)
    app.msg(256,vk,1|(scan<<16))
    app.msg(257,vk,0xc0000001|(scan<<16))
    app.state(lambda s:s['frames']['stimulus']==k%4,7)

def check_theme(s,style):
    t=s['theme']
    assert t['style']==style and t['snow']==2 and t['banks']==2,t
    assert t['glass']==100 and not t['solid'] and not t['contrast'],t
    assert s['env']==1 and s['ws']==1 and not s['error']
    if not s['popup'] and not s['home'][0]:
        assert sum(1 for _,a,r,d in s['hits'] if a.startswith('Quick('))==54
        for key in ['ToggleHome','Space(1)','NewTab','Show(Create)']:
            assert any(a==key for _,a,_,_ in s['hits']),key

def prefs(app,flag):
    tool(app,'Theme')
    select(app,'Decor(Area(Motion))')
    select(app,'Flip('+flag+')')
    lookup(app,lambda t:t['unsaved'])
    app.key('escape')
    commit(app)

def series(app,name,style,n=20):
    rows=[]
    last=app.state()['frames']['sample']
    start=time.perf_counter()
    while len(rows)<n:
        s=app.state(lambda s:s['frames']['sample']>last,7)
        f=s['frames'];last=f['sample']
        check_theme(s,style)
        rows.append([last,f['light'],f['battery'],f['stimulus'],*f['latest_us'],s['snow']['draw'],s['snow']['count']])
    vals=sorted(r[4] for r in rows)
    app.report('frame-sample',case=name,wall=round(time.perf_counter()-start,3),
        p50_us=vals[math.ceil(n*.50)-1],p95_us=vals[math.ceil(n*.95)-1],
        samples=n,light=sum(1 for r in rows if r[1]),snow=s['snow'],cpu_tail=f['stats'])
    return rows

def run(a,style):
    p=a.run/style
    with Session(a.src,p,args=['--qa-quality']) as app:
        app.resize(1440,870)
        if style=='Elegant':
            app.click('Tool(Style)')
            app.click('Pick(Style)',2)
            app.clear_layers()
        s=app.state(lambda s:s['style']==style and s.get('frames') and s['frames']['sample']>5,12)
        check_theme(s,style)
        info={'ui':hashlib.sha256((a.src/'zhi_ui.dll').read_bytes()).hexdigest(),'style':style,
              'columns':['scene','compatibility','battery','stimulus','interval_us','prepare_us','drawn','total'],
              'stimuli':['natural','slow clock at policy only','clear pressure','power saver at policy only'],
              'conditions':'Owned, focus-free test window paced as foreground. Periodic QA sample. Window recording separate.'}
        info['baseline']=series(app,'default',style,a.n)
        app.shot('01-default')
        inject(app,1)
        s=app.state(lambda s:s['frames']['light'] and s['snow']['draw']<s['snow']['count'],10)
        assert not s['frames']['battery']
        info['slow']=series(app,'sustained-delay',style,a.n)
        app.shot('02-throttled')
        inject(app,2)
        s=app.state(lambda s:not s['frames']['light'] and s['snow']['draw']==s['snow']['count'],20)
        info['restored']=series(app,'recovered',style,a.n)
        app.shot('03-restored')
        inject(app,3)
        s=app.state(lambda s:s['frames']['battery'] and s['frames']['light'] and s['snow']['draw']<s['snow']['count'],7)
        info['power']=series(app,'battery',style,a.n)
        app.shot('04-battery')
        inject(app,2)
        app.state(lambda s:not s['frames']['battery'] and not s['frames']['light'],7)
        info['ac']=series(app,'policy-reset',style,12)
        assert all(r[1] for r in info['power']+info['slow'])
        assert not any(r[1] for r in info['restored']+info['ac'])
        s=app.state(lambda s:sum(s['snow']['ledges'])>0.25,12)
        prefs(app,'SnowPause')
        s=app.state(lambda s:s['theme']['paused'] and not s['popup'],6)
        ice=s['snow'];app.shot('05-frozen')
        time.sleep(1.24)
        assert app.state()['snow']==ice
        prefs(app,'SnowPause')
        app.state(lambda s:not s['theme']['paused'] and s['snow']['phase']>ice['phase'],6)
        app.report('paused',static_state=ice)
        prefs(app,'Reduced')
        s=app.state(lambda s:s['theme']['reduced'] and not s['popup'],6)
        before=s['snow']
        app.shot('06-reduced')
        time.sleep(1.2)
        assert app.state()['snow']==before
        app.click('ToggleHome')
        s=app.state(lambda s:s['home'][0])
        assert s['snow']['puffs']==0 and not any(s['snow']['ledges'])
        app.click('ToggleHome')
        prefs(app,'Reduced')
        app.state(lambda s:not s['theme']['reduced'] and s['snow']['phase']>before['phase'],7)
        with Clip(app,'snow-and-focus',fps=22,limit=60):
            s=app.state(lambda s:sum(s['snow']['ledges'])>.1,17)
            app.report('edge-and-floor-snow',ledges=s['snow']['ledges'])
            app.click('ToggleHome',pause=.03)
            s=app.state(lambda s:s['home'][0] and s['snow']['puffs']>0,5)
            assert not any(s['snow']['ledges'])
            app.type('归来')
            time.sleep(.6)
            app.click('ToggleHome')
            app.state(lambda s:not s['home'][0] and not s['snow']['puffs'],9)
            app.state(lambda s:sum(s['snow']['ledges'])>.1,17)
            time.sleep(.6)
        inject(app,4)
        s=app.state()
        check_theme(s,style)
        app.shot('07-resumed')
        info['final_snow']=s['snow']
        (p/'measurements.json').write_text(json.dumps(info,ensure_ascii=False,indent=2),encoding='utf8')
        app.report('quality-complete',style=style)
if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--src',type=Path,required=True);p.add_argument('--run',type=Path,required=True)
    p.add_argument('--n',type=int,default=30)
    p.add_argument('--styles',default='Lumen,Elegant')
    a=p.parse_args()
    for style in a.styles.split(','):run(a,style)
