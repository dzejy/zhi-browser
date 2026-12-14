"""P920 web colors, per-origin persistence and failure/recovery in GPUI."""
import argparse,json,tempfile,time
from pathlib import Path
from sites import Site,Session,QA,wait,tool,show,pick,panel,open_url,policy
from site_restart import digest

PAGE="""<!doctype html><meta charset=utf-8><link rel=icon href="data:,"><title>山谷记录</title>
<style>
body{background:%BACKGROUND%;color:%COLOR%;margin:0;font:18px/1.7 'Microsoft YaHei UI'}
article{padding:30px;width:400px}canvas{width:320px;height:110px;filter:opacity(.8)}
</style>
<article>
<h1>山脊上的颜色</h1>
<p>网页外观可以和浏览器分开设置。这张测试色卡会保持原样。</p>
<canvas width=320 height=110></canvas><p><a href=/first>继续查看资料</a></p>
</article>
<script>
const canvas=document.querySelector('canvas'),ctx=canvas.getContext('2d');
['#793b47','#cd714e','#ffe989','#9cdcc9','#467ab7'].forEach((color,n)=>{
 ctx.fillStyle=color;ctx.fillRect(n*64,0,64,110);
});
const ping=msg=>fetch('/event?q='+encodeURIComponent(msg),{cache:'no-store'});
let before='';
function inspect(){
 const root=getComputedStyle(document.documentElement),body=getComputedStyle(document.body);
 const site=body.backgroundColor==='rgb(23, 35, 61)'?'native':body.backgroundColor==='rgb(255, 255, 255)'?'light':
            body.backgroundColor==='rgb(27, 26, 25)'?'dark':'unexpected';
 const q=site+':'+(getComputedStyle(canvas).filter==='opacity(0.8)' && root.filter==='none' && body.filter==='none');
 if(q!==before){before=q;ping(q)}
}
new MutationObserver(inspect).observe(document.head,{childList:true});
inspect()
</script>"""


def start(app,elegant):
    app.resize(1260,778)
    app.state(lambda s:s['web'] and s['doc'] and not s['loading'],25)
    if elegant:
        tool(app,'Style')
        app.click('Pick(Style)')
        app.clear_layers()


def choose(app):
    show(app,'Scripts')
    if not any('DarkPage' in x for x in panel(app)):pick(app,r'Go\(DarkMode')


def fixture(src,folder,a,b,report):
    light=PAGE.replace('%BACKGROUND%','white').replace('%COLOR%','#244166')
    native=PAGE.replace('%BACKGROUND%','#17233d').replace('%COLOR%','white')
    for site in (a,b):
        site.files={'/first':(light.encode(),'text/html; charset=utf-8'),
                    '/night':(native.encode(),'text/html; charset=utf-8'),
                    '/brief.txt':('纯文本文档，不注入改色样式。'.encode(),'text/plain; charset=utf-8')}
    with Session(src,folder,args=[a.url+'/first']) as app:
        start(app,report['elegant'])
        shell=app.state()['theme']
        checkpoints=report['steps']=[]
        def check(name,site,state,old,timeout=9):
            wait(lambda:site.count(state+':true')>old,timeout)
            time.sleep(.26)
            assert not any(e['q'].endswith(':false') or e['q'].startswith('unexpected') for e in site.events)
            assert [e['q'] for e in site.events if e['q']][-1]==state+':true'
            current=app.state()['theme']
            assert shell['style']==current['style'] and shell['dark']==current['dark']
            checkpoints.append({'stage':name,'observed':state})
            app.shot(name)
        check('00-original',a,'light',0)
        tool(app,'Dark')
        check('01-once',a,'dark',0)
        app.clear_layers()
        app.key('f5')
        check('02-reloaded',a,'light',1)
        choose(app)
        pick(app,r', DarkDefault\)')
        check('03-default',a,'dark',1)
        file=wait(lambda:policy(app))
        previous=file.read_bytes()
        pick(app,r'DarkSite\(Some\(false\)')
        check('04-exception',a,'light',2)
        assert file.read_bytes()!=previous
        pick(app,r', DarkPage\)')
        check('05-manual-on-exception',a,'dark',2)
        app.clear_layers()
        app.key('f5')
        check('06-reloaded-exception',a,'light',3)
        open_url(app,b.url+'/first')
        check('07-other-port',b,'dark',0)
        open_url(app,b.url+'/night')
        check('08-native-dark',b,'native',0)
        show(app,'Scripts')
        app.shot('09-native-dark-status')
        app.clear_layers()
        open_url(app,b.url+'/brief.txt')
        time.sleep(.5)
        tool(app,'Dark')
        time.sleep(.5)
        if 'status' in app.state():
            report['warning_bounds']=app.state(lambda s:bool(s.get('status')),4)['status']
        app.shot('10-unsupported')
        show(app,'Scripts')
        app.shot('11-reason')
        app.clear_layers()
        open_url(app,a.url+'/first')
        check('12-still-excepted',a,'light',4)
        choose(app)
        previous=file.read_bytes()
        pick(app,r'DarkSite\(None\)')
        check('13-remove-exception',a,'dark',3)
        assert file.read_bytes()!=previous
        pick(app,r', DarkDefault\)')
        check('14-back-to-light',a,'light',5)
        app.clear_layers()
        assert not app.state()['error']
        report['unchanged_shell']=True


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',required=True,type=Path)
    p.add_argument('--elegant',action='store_true')
    args=p.parse_args()
    src=args.src.resolve()
    if not __debug__ or src.parent!=QA.resolve() or not src.name.startswith('site'):
        raise RuntimeError('Dedicated QA copy required')
    folder=Path(tempfile.mkdtemp(prefix='site-colors-',dir=QA)).resolve()
    print(folder,flush=True)
    report=dict(build={k:digest(src/k) for k in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                elegant=args.elegant,passed=False)
    try:
        with Site('ALPHA') as a,Site('BRAVO') as b:fixture(src,folder,a,b,report)
        report['passed']=True
    finally:
        (folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf8')


if __name__=='__main__':run()
