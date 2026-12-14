"""T50 and R10 with real CEF video and four different native overlays.

A delayed local SVG keeps the browser's load progress animation active.
Sample GPUI's CPU scene intervals only during that animation. Once the
response is released, the test checks playback, layout and tool recovery,
without imposing an artificial render loop on a stationary document.
"""
from __future__ import annotations
import argparse,json,math,tempfile,threading,time
from pathlib import Path
from sites import Site,Session,setup,wait,tool,panel,QA
from site_restart import digest
from flows import Handler
from quality import inject


class Art(Handler):
    def do_GET(self):
        if self.path=='/etching.svg':
            if self.headers.get('Host')!=self.server.authority:return self.send_error(403)
            self.server.pending.set()
            if not self.server.finish.wait(100):return self.send_error(504)
        super().do_GET()


def fixture(site,folder):
    setup(folder,site,'media')
    site.RequestHandlerClass=Art
    site.pending=threading.Event()
    site.finish=threading.Event()
    content,mime=site.files['/first']
    site.files['/first']=(content+b"""<script>
    {
    const video=document.querySelector('video');
    video.addEventListener("playing",()=>send("timeline:playing"));
    let last=-1;
    video.addEventListener("timeupdate",()=>{
      if(!video.paused && Math.floor(video.currentTime)!==last) {
        last=Math.floor(video.currentTime);send("timeline:"+last)
      }
    });
    document.addEventListener('click',()=>send('unexpected-click'));
    window.addEventListener('load',()=>send('artwork-ready'))
    video.muted=true;
    video.play().catch(e=>send('failure:'+e.name))
    }
    </script>
    <img alt="" src="/etching.svg" width=10 height=10>""",mime)
    site.files['/etching.svg']=(b'<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>','image/svg+xml')


def profile(app,site,report):
    app.resize(1280,784)
    start=app.state(lambda s:s['doc'] and s['loading'] and s['web'] and s['frames'],22)
    assert site.pending.wait(8)
    wait(lambda:site.count('timeline:')>1,10)
    if report['style']=='Elegant':
        tool(app,'Style')
        app.click('Pick(Style)')
        app.clear_layers()
    style=report['style']
    anchor=app.state(lambda s:s['style']==style and s['frames']['animation'],8)
    assert anchor['env']==start['env'] and anchor['doc']==start['doc']
    measures=report['frames']={}
    report['surface']=anchor['web']
    def measure(label,name,required=None,battery=False,n=16):
        app.clear_layers()
        if name:
            tool(app,name)
            buttons=panel(app)
            assert any('Site(Apply(' in x and f', {name}, ' in x for x in buttons),buttons
        last=app.state()['frames']['sample']
        t=time.perf_counter()
        rows=[]
        while len(rows)<n:
            s=app.state(lambda item:item['frames']['sample']>last,6)
            frame=s['frames']
            assert s['doc']==anchor['doc'] and s['env']==anchor['env'] and s['web']==anchor['web']
            assert s['loading'] and not s['error'] and bool(s['popup'])==bool(name)
            assert s['style']==style and frame['animation']
            assert required is None or frame['light']==required
            assert frame['battery']==battery
            last=frame['sample']
            rows.append([last,*frame['latest_us'],frame['light'],frame['battery'],frame['stimulus']])
        intervals=sorted(v[1] for v in rows)
        prepare=sorted(v[2] for v in rows)
        wall=round(time.perf_counter()-t,3)
        p95=math.ceil(n*.95)-1
        summary=dict(samples=len(rows),seconds=wall,p50_us=intervals[(n-1)//2],p95_us=intervals[p95],
                     prepare_p95_us=prepare[p95],light=sum(int(v[3]) for v in rows))
        app.report('frame-summary',panel=name,stage=label,**summary)
        measures[label]=dict(panel=name,rows=rows,**summary)
        app.shot(label)
    measure('00-baseline',None)
    measure('01-overlay','Media')
    inject(app,1)
    app.state(lambda s:s['frames']['light'] and not s['frames']['battery'],10)
    measure('02-pressure','Privacy',True)
    inject(app,2)
    app.state(lambda s:not s['frames']['light'],20)
    measure('03-restored','Scripts',False)
    inject(app,3)
    app.state(lambda s:s['frames']['light'] and s['frames']['battery'],10)
    measure('04-power','Filter',True,True)
    inject(app,2)
    app.state(lambda s:not s['frames']['battery'] and not s['frames']['light'],10)
    measure('05-recovered','Media',False)
    app.clear_layers()
    inject(app,4)
    before=site.count('timeline:')
    assert site.count('unexpected-click')==0
    site.finish.set()
    wait(lambda:site.count('artwork-ready'),12)
    wait(lambda:site.count('timeline:')>before+1,10)
    s=app.state(lambda s:not s['loading'] and not s['frames']['animation'],12)
    assert s['doc']==anchor['doc'] and s['env']==anchor['env'] and s['web']==anchor['web']
    assert not s['error'] and not s['popup']
    app.shot('06-idle')
    report.update(timeline_events=site.count('timeline:'),no_clicks=not site.count('unexpected-click'),
                  animation_released=True)


def run():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--src',type=Path,required=True)
    parser.add_argument('--elegant',action='store_true')
    parser.add_argument('--osr',action='store_true')
    args=parser.parse_args()
    src=args.src.resolve()
    if not __debug__ or src.parent!=QA.resolve() or not src.name.startswith('site'):
        raise RuntimeError('Use a dedicated local QA copy')
    folder=Path(tempfile.mkdtemp(dir=QA,prefix='site-frames-')).resolve()
    print(folder,flush=True)
    report=dict(build={f:digest(src/f) for f in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                style='Elegant' if args.elegant else 'Lumen',route='OSR' if args.osr else 'Native',
                columns=['sample','interval_us','prepare_us','light','battery','synthetic_policy_input'],
                conditions='QA animation pacing only. Owned HWND. Intervals do not measure GPU presentation.',
                stimuli=['natural','sustained delay','clear pressure','battery'],passed=False)
    try:
        with Site('ALPHA') as site:
            fixture(site,folder)
            with Session(src,folder,osr=args.osr,args=['--qa-quality',site.url+'/first']) as app:
                try:profile(app,site,report)
                finally:
                    report['events']=[event['q'] or event['path'] for event in site.events]
                    site.finish.set()
        report['passed']=True
    finally:
        (folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf-8')


if __name__=='__main__':run()
