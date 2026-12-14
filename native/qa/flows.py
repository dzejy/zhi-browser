"""End-to-end GPUI/CEF checks against only ephemeral loopback HTTP fixtures.
Each proxy is an isolated synthetic site: it answers only the fixture's
authority and has no forwarding implementation or network credentials.
"""
from window import *
from contextlib import contextmanager,ExitStack
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import urlsplit,parse_qs
import sqlite3,threading,re,secrets

PAGE="""<!doctype html><meta charset="utf-8"><title>雪山 · %ZONE%</title>
<style>
body{font:18px "Microsoft YaHei UI";color:#123145;background:%PAPER%;margin:0}
header{background:%TONE%;color:white;padding:22px 44px}
main{padding:12px 44px}h1{font-size:36px;margin:12px 0}
p{line-height:2;width:max-content}input,button{padding:10px;font-size:19px}
a{color:%TONE%;padding-right:38px}td{padding:12px;border-bottom:1px solid #1232}
</style>
<header>受控资料室 · %ZONE%　　<span id="account">账号核对</span></header>
<main><h1>雪山图书馆</h1>
<p id="quote">雪山图书馆位于杭州。馆内图书可借阅。</p>
<p id="quote2">二层北侧设有一间开放阅览室。</p>
<p>ZHIDOC  ·  <span id="marker">%ZONE%</span></p>
<input id="ordinary" type="text" placeholder="普通输入" autocomplete="off">
<button id="mark">记录点击</button><span id="count"> 0</span>
<p><a href="/next">继续阅读</a><a target="_blank" href="/ref">查看引文</a>
<a href="/download">样例下载</a></p>
<table><tr><th>区域</th><th>藏书</th></tr><tr><td>文学</td><td>286</td></tr></table>
<div style="height:900px"></div><p>页尾校验 雪线</p></main>
<script>
const zone="%ZONE%";
const who=localStorage.getItem('who')||zone;
localStorage.setItem('who',who);
document.getElementById('account').textContent=who;
let n=0;
function send(what){fetch('/event?q='+encodeURIComponent(what)).catch(()=>{})}
document.addEventListener('click',e=>{send('click:'+e.target.id);document.getElementById('count').textContent=++n;});
document.addEventListener('wheel',()=>send('wheel'));
document.getElementById('ordinary').addEventListener('input',e=>send('value:'+e.target.value));
send("owner:"+who+" width:"+innerWidth+" height:"+innerHeight);
window.addEventListener("resize",()=>send("resize:"+innerWidth+"x"+innerHeight));
function select(id){
 const n=document.getElementById(id),r=document.createRange();
 r.selectNodeContents(n);getSelection().removeAllRanges();getSelection().addRange(r);
}
if(location.pathname=="/first")select("quote");
if(location.pathname=="/second")select("quote2");
document.addEventListener("keydown",e=>{if(e.key==="F7")select("quote2")});
</script>"""
class Site(ThreadingHTTPServer):
    daemon_threads=True
    allow_reuse_address=False
    def __init__(self,zone,port=None):
        self.zone=zone;self.events=[];self.blocked=0;self.off=False
        # Bind a real, unprivileged listener directly. On hosts with a custom
        # ephemeral range, port 0 can choose a Chromium restricted service.
        for attempt in range(40):
            try:
                super().__init__(('127.0.0.1',34000+secrets.randbelow(11000)),Handler)
                break
            except OSError as e:
                if attempt==39 or getattr(e,'winerror',0) not in (10013,10048):raise
        self.authority='127.0.0.1:'+str(port or self.server_port)
    @property
    def url(self):return 'http://'+self.authority
    @property
    def proxy(self):return 'http://127.0.0.1:'+str(self.server_port)
    def count(self,key):return sum(e['q'].startswith(key) for e in self.events)
    def __enter__(self):
        self.t=threading.Thread(target=self.serve_forever,daemon=True)
        self.t.start()
        return self
    def __exit__(self,*_):
        self.shutdown();self.server_close();self.t.join(3)
class Handler(BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    def log_message(self,*args):pass
    def do_CONNECT(self):
        # The synthetic service itself is the endpoint. Parse the subsequent
        # plain HTTP request on this same socket, never dial another host.
        if self.path!=self.server.authority or not getattr(self.server,'tunnel',False):
            self.server.blocked+=1;self.send_error(403);return
        self.server.tunnels+=1
        self.send_response_only(200,"Connection established")
        self.end_headers()
        self.close_connection=False
    def do_GET(self):
        site=self.server
        u=urlsplit(self.path)
        if (u.netloc or self.headers.get('Host'))!=site.authority:
            site.blocked+=1;self.send_error(403);return
        if site.off:self.close_connection=True;return
        path=u.path;q=parse_qs(u.query).get('q',[''])[0]
        owner=self.headers.get('Cookie','')
        site.events.append(dict(ts=time.time(),mono_ns=time.perf_counter_ns(),path=path,q=q,account=owner))
        if path in getattr(site,"files",{}):data,mime=site.files[path]
        elif path=="/event":data=b'ok';mime="text/plain"
        elif path=="/favicon.ico":data=b'';mime='image/x-icon'
        elif path=="/download":data=b'ZHIDOC\n'*10000;mime='application/octet-stream'
        else:
            idx=["ALPHA","BRAVO","CHARLIE"].index(site.zone)
            data=PAGE.replace('%ZONE%',site.zone).replace('%TONE%',['#145980','#774588','#13685d'][idx]).replace('%PAPER%',['#eff9fc','#f9f1ff','#e9faf5'][idx]).encode()
            mime='text/html; charset=utf-8'
        self.send_response(200)
        if not owner:self.send_header('Set-Cookie','who='+site.zone+'; HttpOnly; SameSite=Lax; Path=/')
        self.send_header('Content-Length',str(len(data)));self.send_header('Content-Type',mime)
        self.send_header('Cache-Control','no-store');self.send_header('Connection','close')
        if path=='/download':self.send_header('Content-Disposition','attachment; filename="fixture.txt"')
        self.end_headers();self.wfile.write(data)
def open_url(app,url):
    app.click("NewTab")
    app.state(lambda s:s['focus']=='Some(Address)' and not s['web'])
    app.type(url);app.key("enter")
    return app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'],12)
def sql(app,stmt,*args):
    with sqlite3.connect((app.root/'library.sqlite3').as_uri()+'?mode=ro',uri=True,timeout=2) as db:
        return list(db.execute(stmt,args))
def visible(app,name,depth=None):
    s=app.read()
    return s and next((a for _,a,r,d in s['hits'] if a.startswith(name) and (depth is None or d==depth)),None)
def tool(app,name):
    label='Tool('+name+')'
    if not visible(app,label,0):
        if visible(app,'Tool(More)',0):
            app.click('Tool(More)')
            if visible(app,label,2):app.click(label,2);return
            app.key('escape')
        app.click('Tool(Menu)',0)
        app.panel_click(label)
    else:app.click(label,0)
def record_site(app,sites):
    for s in sites:
        app.report('site',zone=s.zone,requests=len(s.events),rejected=s.blocked,clicks=s.count('click'),wheel=s.count('wheel'))
    (app.folder/'network.json').write_text(json.dumps({s.zone:s.events for s in sites},ensure_ascii=False,indent=2),encoding='utf8')

def local(app,site):
    init=app.state(lambda s:s['doc']>0 and not s['loading'] and s['web'],15)
    wait(lambda:site.count('owner:'),5)
    app.report('document',tab=init['active'],document=init['doc'],slot=init['web'])
    # The requested external URL can finish loading at the initial window
    # dimensions, before the resize from this test is delivered by Chromium.
    # Observe the actual viewport before any overlay click. Observe *all*
    # subsequent resizes, including resizes to the same dimensions.
    want=tuple(round(d) for d in init['web'][0][1][2:])
    def matched():
        # The two fetches can reach the threaded loopback server out of
        # order. The owner event always describes the initial document.
        # Prefer the resize sent later by the document, even if it arrived first.
        events=[e['q'] for e in site.events]
        for q in reversed([v for v in events if v.startswith('resize:')] or events):
            m=re.search(r'(?:width:|resize:)(\d+)(?: height:|x)(\d+)',q)
            if m:
                size=tuple(map(int,m.groups()))
                return size if all(abs(n-v)<=1 for n,v in zip(size,want)) else None
    actual=wait(matched,8,'web page must receive the requested viewport before overlays')
    resize_baseline=site.count('resize')
    app.report('pre-overlay',requested=want,observed=actual,resizes=resize_baseline,mono_ns=time.perf_counter_ns())
    app.shot('01-document')
    assert {r['account'] for r in site.events if r['path']=='/event'}=={'who=ALPHA'}
    app.click('Tool(Star)')
    app.shot('02-star')
    app.click('SaveStar')
    app.state(lambda s:s.get('marks'))
    app.shot('03-marks')
    for at,name in enumerate(['Proxy','Bookmarks','Note']):
        tool(app,name)
        overlay=app.state(lambda s:s['popup'] and visible(app,'Dismiss',2))
        assert overlay['web']==init['web']
        app.shot(f'04-{at}-{name}')
        if name=='Note':app.click('Excerpt');time.sleep(.42)
        app.clear_layers()
        app.state(lambda s:not s['popup'])
    app.shot('05-return')
    app.report('records',kinds=sql(app,'select kind,count(*) from records group by kind'))
    assert site.count('click')==0 and site.count('wheel')==0
    assert site.count('resize')==resize_baseline,site.events
    assert sql(app,'select count(*) from records where kind=1')==[(1,)]
    assert sql(app,'select count(*) from records where kind=4')==[(1,)]

def identities(app,sites):
    origin=sites[0]
    snapshots=[]
    for i,site in enumerate(sites):
        if i:
            app.click("Show(Create)");app.type("身份"+str(i+1))
            app.click("Focus(Line)",2);app.type(site.proxy);app.click("Create")
            app.state(lambda s:s['ws']!=snapshots[-1]['ws'] and not s['popup'])
            row=open_url(app,origin.url+'/first')
        else:
            row=app.state(lambda s:s['doc'] and not s['loading'] and s['web'],15)
        wait(lambda:site.count("owner:"),6,'missing owner on '+site.zone)
        app.shot('identity-'+site.zone)
        snapshots.append(row)
        app.report('owner',who=site.zone,tab=row['active'],env=row['env'],ws=row['ws'],doc=row['doc'])
    assert len({r['env'] for r in snapshots})==len(sites)
    for site in sites:
        assert site.events[0]['path']=='/first' and site.events[0]['account']==''
        assert all(r['account']=="who="+site.zone and r['q'].startswith("owner:"+site.zone) for r in site.events if r['q'].startswith('owner:'))
    app.click('Space(1)');app.state(lambda s:s['env']==1)
    tool(app,'Split')
    app.click('SplitToggle('+str(snapshots[1]['active'])+')')
    pair=wait(lambda:visible(app,'Pair([',2))
    app.click(pair)
    app.state(lambda s:len(s['web'])==2)
    app.shot('split')
    app.click('Unpair',0,0)
    app.state(lambda s:len(s['web'])==1)

def main():
    p=argparse.ArgumentParser()
    p.add_argument('--run',type=Path);p.add_argument('--src',type=Path,default=TMP/'dev')
    p.add_argument('--flow',choices=['local','identities'],default='local')
    p.add_argument('--osr',action='store_true')
    a=p.parse_args()
    with ExitStack() as ctx:
        site=ctx.enter_context(Site('ALPHA'))
        sites=[site]
        if a.flow=='identities':
            for label in ['BRAVO','CHARLIE']:sites.append(ctx.enter_context(Site(label,site.server_port)))
        with Session(a.src,a.run,a.osr,args=[site.url+'/first']) as app:
            try:
                app.resize(1440,780)
                if a.flow=='local':local(app,site)
                else:identities(app,sites)
            finally:record_site(app,sites)
if __name__=='__main__':main()
