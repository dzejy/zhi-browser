"""T08/T30/T43 search and navigation. Loopback only, no public endpoints."""
from layouts import *
class Probe(ThreadingHTTPServer):
    daemon_threads=True
    def __init__(self):
        self.requests=[]
        class Handler(BaseHTTPRequestHandler):
            def log_message(self,*a):pass
            def do_GET(self):
                url=urlsplit(self.path);q=parse_qs(url.query).get('q',[''])[0]
                self.server.requests.append((url.path,q,self.headers.get('Cookie')))
                if url.path=='/suggest':
                    if q=='雪山':time.sleep(.85)
                    data=json.dumps([q,[q+' 一',q+' 二','https://example.invalid/']]).encode()
                    mime='application/x-suggestions+json'
                else:
                    data='<!DOCTYPE html><meta charset="utf-8"><title>测试引擎</title>本机检索结果'.encode()
                    mime='text/html; charset=utf-8'
                self.send_response(200);self.send_header('Content-Type',mime)
                self.send_header('Content-Length',str(len(data)))
                self.send_header('Set-Cookie','isprivate=1; Path=/; HttpOnly')
                self.end_headers()
                try:self.wfile.write(data)
                except OSError:pass
        super().__init__(('127.0.0.1',0),Handler)
        self.url=f'http://127.0.0.1:{self.server_port}'
    def __enter__(self):
        threading.Thread(target=self.serve_forever,daemon=True).start()
        return self
    def __exit__(self,*e):
        self.shutdown();self.server_close()

def search(app,cond=lambda v:True):
    return app.state(lambda s:s['search'] and cond(s['search']))['search']
def stored(app,cond,timeout=8):
    return wait(lambda:app.state()['writing_prefs']==False and cond(state_json(app)['prefs']),timeout,'storage acknowledgement')
def management(app):
    app.clear_layers();app.click('Show(Engine)',0);select(app,'Show(Catalog(Manage))')

def engines(app,site):
    assert app.state()['engine']==0
    management(app)
    select(app,'Show(Catalog(Entry(true, None)))')
    app.type('资料室');select(app,'Focus(Engine)');app.type(site.url+'/test?q=%s')
    select(app,'Search(Catalog(Save))')
    stored(app,lambda p:p['engines'] and p['engines'][0]['name']=='资料室')
    app.clear_layers();app.click('Show(Engine)',0)
    select(app,'Show(Catalog(Default(true)))')
    select(app,'Search(Catalog(Choose(true, 6)))')
    app.state(lambda s:s['engine']==6 and not s['writing_prefs'])
    state=state_json(app)
    assert state['prefs']['engine']==0 and state['workspaces'][0]['engine']['name']=='资料室'
    app.clear_layers()
    app.click('Focus(Home)',0);app.type('不发送')
    time.sleep(.5)
    assert not site.requests
    app.key('escape');app.key('escape')
    management(app)
    select(app,'Show(Catalog(Endpoint))')
    app.type(site.url+'/suggest?q=%s')
    select(app,'Search(Catalog(Online(true)))')
    stored(app,lambda p:p['lookup']['endpoint'])
    app.clear_layers()
    app.state(lambda s:s['route'])
    app.click('Focus(Home)',0)
    app.key('end')
    for _ in range(5):app.key('back',.05)
    app.type('雪山')
    wait(lambda:any(q=='雪山' for _,q,_ in site.requests))
    app.type('教程')
    app.key('down');key=search(app,lambda s:s['selected'])['selected']
    s=search(app,lambda s:s['remote']==3)
    assert s['selected']==key and s['types'].count('建议')==3
    app.shot('02-open-suggestions')
    time.sleep(.6)
    assert search(app)['selected']==key
    app.key('enter');tab_ready(app)
    wait(lambda:('/test','雪山教程',None) in site.requests)
    app.report('late-suggestion-cancelled',selection=key,requests=len(site.requests))
    app.click('NewTab',0);app.type('地址栏只查本机')
    time.sleep(.55)
    assert not any(q=='地址栏只查本机' for p,q,c in site.requests)
    app.key('escape');app.key('escape')
    management(app)
    select(app,'Show(Catalog(Endpoint))')
    select(app,'Search(Catalog(Online(false)))')
    stored(app,lambda p:p['lookup']['endpoint'] is None)
    app.clear_layers()
    assert all(not cookie for p,q,cookie in site.requests if p=='/suggest')
    app.report('per-space-engine-and-privacy',requests=len(site.requests))
def commands(app):
    for q,key in [('> 打开分屏','Tool(Split)'),('> 整理当前标签','Organize'),('超级管理','Tool(Menu)'),('节点','Tool(Proxy)'),('休眠','Tool(Performance)'),('对比当前选中的网页','Research')]:
        tool(app,'Command');app.type(q)
        s=search(app,lambda s:key in s['keys'])
        if q.startswith('>'):assert set(s['types'])<={'命令','工具'}
        app.key('escape');app.clear_layers()
        app.report('command',query=q,matched=key)
    for q,allowed in [('@标签 测试',{'标签'}),('@下载 PDF',{'下载'}),('@笔记 资料',{'笔记','摘录'}),('上周看的 Rust 教程',{'历史','笔记','正文','快照','书签','下载','摘录'})]:
        tool(app,'Command');app.type(q)
        s=search(app,lambda s:s['types'] and not s['busy'])
        assert set(s['types'])<=allowed|{'本机'},s
        app.report('local-only',query=q,matched=s['types'])
        app.key('escape');app.clear_layers()
    tool(app,'Command');app.type('> 打开分屏')
    search(app,lambda s:s['keys'][0]=='Tool(Split)' if s['keys'] else False)
    app.key('enter');app.state(lambda s:s['top']=='分屏对照')
    app.clear_layers()
def navigation(app):
    old=wait(lambda:state_json(app))['prefs']['categories']
    assert [len(g['links']) for g in old]==[9]*6
    x,y,_=app.hit('Quick(0, 0)',0)
    tx,ty,_=app.hit('Group(1)',0)
    app.drag((x,y),(tx,ty))
    stored(app,lambda p:len(p['categories'][0]['links'])==8)
    assert state_json(app)['prefs']['categories'][1]['links'][-1]==old[0]['links'][0]
    app.shot('01-moved')
    app.click('Show(Home)',0);select(app,'UndoLinks')
    stored(app,lambda p:p['categories']==old)
    app.clear_layers()
    app.click('Show(Home)',0);select(app,'Show(HomeLinks)')
    select(app,'Show(Group(18446744073709551615))')
    app.type('额外分类')
    select(app,'GroupSave(18446744073709551615)')
    stored(app,lambda p:len(p['categories'])==7)
    select(app,'Group(6)')
    select(app,'Show(Link(6, 18446744073709551615))')
    app.type('本地阅读');select(app,'Focus(Url)');app.type('https://example.test/')
    select(app,'Focus(Glyph)');app.type('雪')
    select(app,'LinkSave(6, 18446744073709551615)')
    stored(app,lambda p:p['icons'].get('https://example.test/')=='雪')
    app.clear_layers()
    app.click('Show(Home)',0);select(app,'Show(HomeLinks)')
    select(app,'Show(Confirm(ResetDirectory))');app.key('escape')
    assert len(state_json(app)['prefs']['categories'])==7
    select(app,'Show(Confirm(ResetDirectory))');select(app,'Accept(ResetDirectory)')
    stored(app,lambda p:p['categories']==old)
    app.clear_layers()
    app.click('Show(Home)',0);select(app,'UndoLinks')
    stored(app,lambda p:len(p['categories'])==7)
    app.clear_layers()
    app.report('directory-edit-move-restore-undo',custom=7)
if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('--src',type=Path,required=True)
    parser.add_argument('--run',type=Path,required=True)
    parser.add_argument('--flow',default='search')
    parser.add_argument('--style',default='Lumen')
    a=parser.parse_args()
    with Probe() as site:
        with Session(a.src,a.run) as app:
            app.resize(1440,880);top_change(app,a.style)
            navigation(app);engines(app,site);commands(app)
        with Session(a.src,a.run) as app:
            app.state(lambda s:s['engine']==6)
            assert state_json(app)['prefs']['icons']['https://example.test/']=='雪'
            app.report('restored',engine=6,style=app.state()['style'])
