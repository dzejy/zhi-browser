"""T17 bounded userscript API compatibility in one synthetic, consented origin."""
from __future__ import annotations
import argparse,json,tempfile,time
from pathlib import Path
from urllib.parse import urlsplit
from sites import Site,Session,QA,wait,show,pick,tool,policy,approve,type_field
from site_restart import digest,PERMISSION
from flows import Handler

PAGE="""<!doctype html><meta charset=utf-8><title>站点脚本测试</title><link rel=icon href="data:,">
<style>body{font:17px/1.7 'Microsoft YaHei UI';background:#e7f2fa;color:#153b54;padding:38px}
article{padding:26px;background:white;border-radius:16px;max-width:400px}</style>
<article><h1>本机阅读偏好</h1><p id=progress>尚未授权脚本</p></article>
<script>
const tag=document.querySelector('article');
const send=q=>fetch('/event?q='+encodeURIComponent(q),{cache:'no-store'});
document.cookie='fixture=site; Path=/; SameSite=Strict';
new MutationObserver(()=>{
 let marker=tag.dataset.status;
 if(!document.cookie.split('; ').includes('fixture=site'))marker='site-cookie-changed';
 if(typeof window.GM!=='undefined'||typeof window.GM_cookie!=='undefined')marker='unexpected-binding';
 document.querySelector('#progress').textContent=marker;
 send(marker)
}).observe(tag,{attributes:true,attributeFilter:['data-status']});
send('ready')
</script>"""

SCRIPT="""// ==UserScript==
// @name 阅读偏好与匿名请求
// @version 1
// @match %ORIGIN%/*
// @connect self
// @grant GM_cookie
// @grant GM.cookie
// @grant GM_xmlhttpRequest
// @grant GM.xmlHttpRequest
// @grant GM.getValue
// @grant GM.setValue
// @grant GM.listValues
// ==/UserScript==
const mark=value=>document.querySelector('article').dataset.status=value;
const check=(ok,name)=>{if(!ok)throw Error(name)};
try{
 const previous=await GM.getValue('counter',0);
 const list=await GM_cookie('list',{});
 check(previous===0?list.length===0:list.length===1&&list[0].value==='local-'+previous,'prior');
 await GM_cookie('set',{name:'fixture',value:'local-'+(previous+1)});
 const values=await GM.cookie.list({name:'fixture'});
 check(values.length===1&&values[0].isolated&&values[0].value==='local-'+(previous+1),'private');
 check(!(await GM.listValues()).some(k=>k!=='counter'),'keys');
 await GM.cookie.set({name:'discard',value:'erase'});
 await GM_cookie.delete({name:'discard'});
 check((await GM.cookie.list({})).length===1,'delete');
 const denied=async promise=>{try{await promise;return false}catch{return true}};
 check(await denied(GM.cookie.list({url:'%OTHER%/never'})),'cookie-domain');
 const first=await new Promise((resolve,reject)=>GM_xmlhttpRequest({
   url:'/sample/one',onload:resolve,onerror:reject,ontimeout:reject
 }));
 check(first.status===200&&first.responseText==='fixture'&&first.responseHeaders==='','legacy');
 const second=await GM.xmlHttpRequest({url:'/sample/object',responseType:'json',anonymous:true});
 check(second.response.id===42,'object');
 const canceled=await new Promise(resolve=>{
    const r=GM_xmlhttpRequest({url:'/sample/hold',onabort:()=>resolve(true),
        onerror:()=>resolve(false),onload:()=>resolve(false),ontimeout:()=>resolve(false)});
    setTimeout(()=>r.abort(),260);
 });
 check(canceled,'abort');
 check(await denied(GM.xmlHttpRequest({url:'/sample/redirect'})),'redirect');
 check(await denied(GM.xmlHttpRequest({url:'%OTHER%/never'})),'outside');
 check(await denied(GM.xmlHttpRequest({url:'/sample/never',method:'POST'})),'post');
 check(await denied(GM.xmlHttpRequest({url:'/sample/never'})),'budget');
 await GM.setValue('counter',previous+1);
 mark('verified-'+(previous+1))
}catch(e){mark('failed-'+(e?.message||'other'))}
"""


class Document(Handler):
    def do_POST(self):
        self.server.unexpected+=1
        self.send_error(403)

    def do_GET(self):
        server=self.server
        path=urlsplit(self.path).path
        if self.headers.get('Host')!=server.authority:return self.send_error(403)
        if not path.startswith('/sample/'):
            del self.headers['Cookie']
            return super().do_GET()
        prohibited=any(self.headers.get(k) for k in ['Cookie','Authorization','Referer','Proxy-Authorization'])
        self.close_connection=True
        server.observed.append([path,prohibited])
        if path=='/sample/redirect':
            self.send_response(307)
            self.send_header('Location',server.other+'/never')
            self.send_header('Connection','close')
            self.send_header('Content-Length','0')
            self.end_headers()
            return
        if path=='/sample/hold':time.sleep(1.45)
        body=b'{"id":42}' if path=='/sample/object' else b'fixture'
        try:
            self.send_response(200)
            self.send_header('Content-Type','application/json' if path=='/sample/object' else 'text/plain')
            self.send_header('Content-Length',str(len(body)))
            self.send_header('Cache-Control','no-store')
            self.send_header('Connection','close')
            self.end_headers()
            self.wfile.write(body)
        except (ConnectionResetError,ConnectionAbortedError,BrokenPipeError):
            if path!='/sample/hold':raise


def verify(src,folder,a,b,report):
    a.RequestHandlerClass=Document
    a.files={'/first':(PAGE.encode(),'text/html; charset=utf-8')}
    a.other=b.url
    a.unexpected=0
    a.observed=report['requests']=[]
    f=folder/'sample.user.js'
    f.write_text(SCRIPT.replace('%ORIGIN%',a.url).replace('%OTHER%',b.url),encoding='utf8')
    original=digest(f)
    def result(n):
        wait(lambda:a.count('verified-'+str(n)) or a.count('failed-') or
             a.count('unexpected-') or a.count('site-cookie-'),15)
        report['markers']=[e['q'] for e in a.events if e['q'] and e['q']!='ready']
        assert report['markers']==['verified-'+str(k) for k in range(1,n+1)]
        assert a.unexpected==0 and not b.events
        assert a.observed==[['/sample/'+path,False] for path in ('one','object','hold','redirect')]*n
    with Session(src,folder,args=[a.url+'/first']) as app:
        app.resize(1280,824)
        app.state(lambda s:s['web'] and s['doc'] and not s['loading'],25)
        wait(lambda:a.count('ready'))
        if report['elegant']:
            tool(app,'Style')
            app.click('Pick(Style)')
            app.clear_layers()
        show(app,'Scripts')
        pick(app,r'Go\(Add')
        type_field(app,4,str(f))
        pick(app,r', Import\)',pause=.85)
        app.shot('01-package')
        approve(app,'Install')
        file=wait(lambda:policy(app))
        pick(app,r'Go\(Item\(1')
        pick(app,r'Ask\('+PERMISSION)
        app.shot('02-scope')
        pick(app,r', Reject\)')
        time.sleep(.35)
        assert not a.observed and not b.events
        approve(app,PERMISSION)
        result(1)
        time.sleep(.75)
        app.shot('03-consented')
        previous=file.read_bytes()
        app.clear_layers()
        app.key('f5')
        wait(lambda:a.count('ready')>=2,12)
        result(2)
        wait(lambda:file.read_bytes()!=previous)
        app.shot('04-storage')
        show(app,'Scripts')
        pick(app,r'Go\(Item\(1')
        approve(app,r'Revoke\(1')
        app.clear_layers()
        app.key('f5')
        wait(lambda:a.count('ready')>=3,12)
        time.sleep(1.2)
        result(2)
        app.shot('05-revoked')
        assert digest(f)==original
        report.update(no_credentials=True,denied_foreign=True,prior_cookie_untouched=True,revoked=True)


def run():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--src',required=True,type=Path)
    p.add_argument('--elegant',action='store_true')
    args=p.parse_args()
    src=args.src.resolve()
    if not __debug__ or src.parent!=QA.resolve() or not src.name.startswith('site'):
        raise RuntimeError('Dedicated QA runtime required')
    folder=Path(tempfile.mkdtemp(dir=QA,prefix='site-gm-')).resolve()
    print(folder,flush=True)
    report=dict(build={k:digest(src/k) for k in ('zhi5.exe','zhi5.dll','zhi_ui.dll')},
                elegant=args.elegant,passed=False)
    try:
        with Site('ALPHA') as a,Site('BRAVO') as b:verify(src,folder,a,b,report)
        report['passed']=True
    finally:(folder/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf8')


if __name__=='__main__':run()
