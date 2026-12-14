"""T17 real-window coexistence. Only synthetic localhost documents and requests."""
import argparse,json,tempfile,time
from pathlib import Path
from urllib.parse import urlsplit
from sites import Session,QA,Site,tool,show,pick,approve,type_field,panel,wait,policy
from site_navigation import crx,user_script
from site_restart import digest,PERMISSION
from flows import Handler

PAGE="""<!doctype html><meta charset=utf-8><link rel=icon href="data:,"><title>霜雪观察 · 请求记录</title>
<style>body{background:#e8f4fc;padding:32px;font:18px/1.7 "Microsoft YaHei UI";color:#18405b}
article{background:white;padding:22px;border-radius:16px;max-width:480px}</style>
<article><h2>本地测试记录</h2><p id=tag>等待授权</p><div id=status></div></article>
<script>
const tag=document.querySelector('#tag'),box=document.querySelector('#status');
const ping=q=>fetch('/event?q='+encodeURIComponent(q),{cache:'no-store'});
new MutationObserver(()=>ping('run-'+tag.dataset.kind+'-'+tag.dataset.runs)).observe(tag,
  {attributes:true,attributeFilter:['data-runs']});
let seen=0;
setInterval(async()=>{
 const n=Number(await (await fetch('/phase',{cache:'no-store'})).text());
 if(n<=seen)return;
 seen=n;
 let result='denied';
 try{
   const response=await fetch('%TARGET%/sample-'+n+'.txt',{mode:'cors',credentials:'omit',cache:'no-store'});
   if((await response.text()).length!==3584)throw Error('wrong fixture');
   result='allowed';
 }catch{}
 box.textContent=n+'  ·  '+result;ping('target-'+n+'-'+result);
},180);
ping('ready')
</script>"""


class Document(Handler):
    def end_headers(self):
        if self.headers.get('Origin')==self.server.allowed:
            self.send_header('Access-Control-Allow-Origin',self.server.allowed)
        super().end_headers()


class Control(Handler):
    def do_GET(self):
        site=self.server
        if self.headers.get('Host')!=site.authority:return self.send_error(403)
        if urlsplit(self.path).path=='/phase':
            body=str(site.phase).encode()
            self.send_response(200)
            self.send_header('Content-Type','text/plain')
            self.send_header('Content-Length',str(len(body)))
            self.send_header('Cache-Control','no-store')
            self.end_headers()
            self.wfile.write(body)
            return
        super().do_GET()


def fixture(args,folder,a,b,report):
    a.authority='localhost:'+str(a.server_port)
    a.phase=0
    a.RequestHandlerClass=Control
    b.allowed=a.url
    b.RequestHandlerClass=Document
    a.files={'/first':(PAGE.replace('%TARGET%',b.url).encode(),'text/html; charset=utf-8')}
    b.files={f'/sample-{n}.txt':(b'plain exhibit\n'*256,'text/plain') for n in range(1,16)}
    script=folder/'local.user.js'
    script.write_bytes(user_script(a))
    extension=folder/'local.crx'
    extension.write_bytes(crx(a,False))
    rules=folder/'rules.list'
    results=report['outcomes']=[]
    def probe(allow):
        time.sleep(.35)
        a.phase+=1
        n=a.phase
        wait(lambda:a.count(f'target-{n}-'),12)
        actual=sum(r['path']==f'/sample-{n}.txt' for r in b.events)
        results.append({'step':n,'allowed':allow,'server_get':actual})
        assert actual==int(allow),results
        assert a.count(f'target-{n}-'+('allowed' if allow else 'denied'))==1
    def install(name,path,key,item,marker):
        show(app,name)
        pick(app,r'Go\(Add')
        type_field(app,key,str(path))
        pick(app,r', Import\)',pause=.7)
        approve(app,'Install')
        pick(app,rf'Go\(Item\({item}')
        approve(app,PERMISSION)
        wait(lambda:a.count('run-'+marker))
        app.clear_layers()
    def load(text,first=False,valid=True):
        rules.write_text(text,encoding='utf8')
        if first:
            pick(app,r'Go\(EditFilter')
            type_field(app,7,str(rules))
        before=file.read_bytes()
        pick(app,r', ReadFilter\)',pause=.8)
        if not valid:
            app.shot('02-rejected-update')
            assert file.read_bytes()==before
            return
        pick(app,r', SaveFilter\)',pause=.75)
        wait(lambda:file.read_bytes()!=before)
    with Session(args.src,folder,args=[a.url+'/first']) as app:
        app.resize(1280,784)
        start=app.state(lambda s:s['doc'] and s['web'] and not s['loading'],25)
        wait(lambda:a.count('ready'))
        if args.elegant:
            tool(app,'Style')
            app.click('Pick(Style)')
            app.clear_layers()
        install('Scripts',script,4,1,'local-GM-1')
        install('Extensions',extension,8,2,'local-MV3-2')
        file=policy(app)
        assert file and file.is_file()
        probe(True)
        show(app,'Filter')
        load('! host list\n0.0.0.0\t127.0.0.1\n',first=True)
        probe(False)
        app.shot('01-filtered')
        pick(app,r'Go\(EditFilter')
        load('||127.0.0.1^$script',valid=False)
        probe(False)
        load('||127.0.0.1^\n@@||127.0.0.1^')
        probe(True)
        app.shot('03-destination-only')
        pick(app,r', UndoFilter\)',pause=.75)
        probe(False)
        pick(app,r', PauseFilter\)')
        probe(True)
        pick(app,r', PauseFilter\)')
        probe(False)
        app.shot('04-resumed')
        app.clear_layers()
        tool(app,'Sniff')
        time.sleep(.52)
        app.shot('05-sniff')
        rows=set()
        for _ in range(5):
            rows.update(name for name in panel(app) if name.startswith('Transfer(Resource(Select('))
            x,y,w,h=app.state()['popup']
            app.wheel(x+w*.46,y+h*.65,-1)
        assert len(rows)==3,rows
        report['sniff_allowed_only']=len(rows)
        assert app.state()['doc']==start['doc']
        assert a.count('run-')==2
        app.clear_layers()
        app.key('f5')
        wait(lambda:a.count('ready')==2,15)
        wait(lambda:a.count('run-')==4,10)
        wait(lambda:a.count('target-7-denied')==2,10)
        assert len(b.events)==3,b.events
        app.shot('06-after-reload')
        report['script_markers']=[e['q'] for e in a.events if e['q'].startswith('run-')]
        assert report['script_markers']==['run-local-GM-1','run-local-MV3-2']*2


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',type=Path,required=True)
    p.add_argument('--elegant',action='store_true')
    args=p.parse_args()
    args.src=args.src.resolve()
    if not __debug__ or args.src.parent!=QA.resolve() or not args.src.name.startswith('site'):
        raise RuntimeError('Dedicated local QA build required')
    folder=Path(tempfile.mkdtemp(prefix='site-coexist-',dir=QA)).resolve()
    print(folder,flush=True)
    report=dict(build={key:digest(args.src/key) for key in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                elegant=args.elegant,passed=False)
    try:
        with Site('ALPHA') as a,Site('BRAVO') as b:fixture(args,folder,a,b,report)
        report['passed']=True
    finally:
        (folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf-8')


if __name__=='__main__':run()
