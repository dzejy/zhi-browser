"""Standalone CEF integration probe. Uses only project test binaries and loopback sites."""
import ctypes as C
import base64
from ctypes import wintypes as W
from contextlib import ExitStack
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import socket
import socketserver
import shutil
from pathlib import Path
import subprocess
import sys
import threading
import time
from urllib.parse import urlsplit
import uuid

import psutil
from PIL import Image
from win_fixture import HitTest
import advanced
import dialogs
import playback
import portable
import transport

ROOT = Path(__file__).resolve().parents[3]
WORK = ROOT / 'tmp/v5/cef'
EXE = WORK / 'runtime/zhi5.exe'
sys.path.insert(0, str(ROOT / 'native/qa'))
from desktop_guard import require_desktop
from qa_cleanup import make_scratch, watch_process


def media_fixture(run):
    ff=shutil.which('ffmpeg')
    if not ff:
        raise RuntimeError('ffmpeg is required to synthesize the WebM test pattern')
    target=run/'pattern.webm'
    cmd=[ff,'-hide_banner','-loglevel','error','-nostdin','-f','lavfi',
         '-i','testsrc2=duration=5:size=240x136:rate=24','-f','lavfi',
         '-i','anullsrc=r=48000:cl=mono:d=5','-c:v','libvpx','-threads','1',
         '-b:v','220k','-c:a','libopus','-n',str(target)]
    subprocess.run(cmd,check=True,timeout=25,creationflags=subprocess.CREATE_NO_WINDOW)
    return target.read_bytes()


def write_json(p, value):
    p.write_text(json.dumps(value, indent=2, ensure_ascii=False), encoding='utf8')


def digest(file):
    with file.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def token(pid):
    k = C.WinDLL('kernel32', use_last_error=True)
    adv = C.WinDLL('advapi32', use_last_error=True)
    k.OpenProcess.restype = W.HANDLE
    h = W.HANDLE(k.OpenProcess(0x1000, False, pid))
    t = W.HANDLE()
    try:
        if not h or not adv.OpenProcessToken(h, 8, C.byref(t)):
            raise C.WinError(C.get_last_error())
        buf = C.create_string_buffer(512)
        n = W.DWORD()
        if not adv.GetTokenInformation(t, 25, buf, len(buf), C.byref(n)):
            raise C.WinError(C.get_last_error())
        sid = C.cast(buf,C.POINTER(C.c_void_p))[0]
        count = C.c_uint8.from_address(sid+1).value
        integrity = C.c_uint32.from_address(sid+8+4*(count-1)).value
        return {'integrity':integrity, 'restricted':bool(adv.IsTokenRestricted(t))}
    finally:
        if t:
            k.CloseHandle(t)
        if h:
            k.CloseHandle(h)


def children(proc):
    group = [psutil.Process(proc.pid)] + psutil.Process(proc.pid).children(recursive=True)
    result = []
    for child in group:
        try:
            args = child.cmdline()
            kind = next((s[7:] for s in args if s.startswith('--type=')), 'browser')
            result.append({'pid':child.pid, 'kind':kind, 'image':Path(child.exe()).name,
                           'no_sandbox':any(a.startswith('--no-sandbox') for a in args),
                           'private':child.memory_info().private,'handles':child.num_handles(),
                           **token(child.pid)})
        except (OSError,psutil.Error) as exc:
            result.append({'pid':child.pid,'error':str(exc)})
    return result


class Fixture(BaseHTTPRequestHandler):
    media=None
    pdf=None
    offline=set()
    tls_ports={}
    def log_message(self, *_):
        pass

    def do_POST(self):
        self.do_GET()

    def do_CONNECT(self):
        self.server.requests.append(dict(route=self.server.route,path='CONNECT',method='CONNECT',
                                         host=self.path,time_ns=time.monotonic_ns()))
        try:
            self.send_error(403)
        except OSError:
            pass

    def do_GET(self):
        site=self.server
        route=site.route
        path=urlsplit(self.path).path
        body=self.rfile.read(int(self.headers.get('Content-Length',0)))
        cookie=self.headers.get('Cookie','')
        site.requests.append(dict(route=route,path=path,method=self.command,cookie=cookie,
                                  body=body.decode('ascii','replace'),time_ns=time.monotonic_ns()))
        if path in self.offline:
            self.close_connection=True
            return
        if path.startswith('/redirect'):
            self.send_response(307)
            self.send_header('Location','/after')
            self.end_headers()
            return
        if path=='/ws-probe':
            return transport.reply(self)
        if path.startswith('/socket-page/'):
            mime='text/html; charset=utf-8'
            data=transport.page(route,self.tls_ports)
        elif path in ('/icon.png','/probe-image.png'):
            data=bytes.fromhex('89504e470d0a1a0a0000000d49484452000000100000001008060000001ff3ff610000001b49444154789c63109abdea3f259861d4805103460df83f4c0c00009023561f71b708e90000000049454e44ae426082')
            mime='image/png'
        elif path=='/pattern.webm':
            mime='video/webm'
            data=self.media
        elif path=='/t09-codec.webm':
            mime='video/webm'
            data=b'invalid compatibility sample'
        elif path in playback.CASES:
            mime='text/html; charset=utf-8'
            data=playback.page(playback.CASES[path])
        elif path in ('/gm-sample','/gm-large'):
            mime='text/plain; charset=utf-8'
            data=b'sample' if path=='/gm-sample' else b'n'*262145
        elif path in ('/input-fixture/1','/input-fixture/2'):
            mime='text/html; charset=utf-8'
            data=portable.PAGE
        elif path in ('/palette-light','/palette-night'):
            mime='text/html; charset=utf-8'
            data=portable.palette(path.endswith('night'))
        elif path=='/viewer.pdf' and self.pdf:
            mime='application/pdf'
            data=self.pdf
        elif path=='/download-links':
            mime='text/html; charset=utf-8'
            data=b'''<!doctype html><meta charset=utf-8><title>native downloads</title>
            <style>a{display:block;height:64px;width:224px}</style>
            <a href="/native.txt?case=saved" download>Save fixture</a>
            <a href="/native.txt?case=canceled" download>Cancel fixture</a>
            <a href="/native.txt?case=collision" download>Late collision fixture</a>'''
        elif path=='/native.txt':
            mime='application/octet-stream'
            data=dialogs.PAYLOAD
        elif path=='/failed-post-form':
            mime='text/html; charset=utf-8'
            data=b'''<!doctype html><form method=post action="/receipt">
            <input type=hidden name=answer value=fiction></form>
            <script>setTimeout(()=>document.forms[0].submit(),80)</script>'''
        elif path=='/file-fetches':
            mime='text/html; charset=utf-8'
            data=b'''<!doctype html><script>
            Promise.all(['/sample.TXT','/weekly','/code.md','/payload','/status?api=ignored.txt',
                         '/status-json?x=.json','/status-message','/report.JSON','/json-export','/map.geojson']
            .map(k=>fetch(k).then(r=>r.text()))).then(()=>document.title='resources done');
            </script>'''
        elif path in ('/default-canvas','/page-canvas'):
            mime='text/html; charset=utf-8'
            data=b'<!doctype html><title>canvas</title>'
            if path=='/page-canvas':
                data+=b'<style>body{background:#14283c;color:white}</style>'
            data+=b'<p style="font-size:24px">Browser paper and authored colour.</p>'
        elif path=='/native-click':
            mime='text/html; charset=utf-8'
            data=b'''<!doctype html><title>single</title>
            <input style="width:185px;height:56px;font-size:24px">
            <script>
            let clicks=[];
            document.querySelector('input').onclick=e=>{
              clicks.push(e.detail);document.title='click:'+clicks.join('/')
            };
            document.querySelector('input').oninput=e=>document.title='input:'+e.target.value;
            </script>'''
        elif path in ('/sample.TXT','/weekly','/code.md','/payload','/status'):
            mime={'/weekly':'text/csv','/code.md':'text/markdown'}.get(path,'text/plain')
            data=b'local,fixture'
        elif path in ('/status-json','/status-message','/report.JSON','/json-export','/map.geojson'):
            mime={'/status-message':'application/problem+json','/map.geojson':'application/geo+json'}.get(path,'application/json')
            data=b'{"example":true}'
        elif path=='/media':
            mime='text/html; charset=utf-8'
            data=b'''<!doctype html><meta charset=utf-8>
            <style>button{display:block;height:40px;width:180px}video{display:block}</style>
            <video id=v width=240 height=136 muted autoplay playsinline loop src="/pattern.webm"></video>
            <button id=full>Fullscreen</button><button id=perm>Notify?</button>
            <script>
            v.addEventListener('playing',()=>document.title='playing ROUTE');
            v.addEventListener('ratechange',()=>document.title='rate: '+v.playbackRate+' volume: '+v.volume);
            v.addEventListener('enterpictureinpicture',()=>document.title='pip');
            v.addEventListener('leavepictureinpicture',()=>document.title='returned');
            full.onclick=()=>document.fullscreenElement?document.exitFullscreen():document.documentElement.requestFullscreen();
            perm.onclick=async()=>{document.title='permission: '+await Notification.requestPermission()};
            </script>'''.replace(b'ROUTE',route.encode())
        elif path=='/translate':
            mime='text/html; charset=utf-8'
            data='''<!doctype html><meta charset=utf-8><title>fixture translate</title>
            <main><p id="source">山间的一行文字</p><p>Open air</p>
            <nav>OMIT nav</nav><code>OMIT code</code><form>OMIT form</form>
            <p hidden>OMIT hidden</p><p>OMIT password</p></main>'''.encode()
        elif path=='/login-fixture':
            mime='text/html; charset=utf-8'
            data=b'''<!doctype html><meta charset=utf-8><title>fixture form</title>
            <form action="/never-submit" method="post">
            <input type="text" autocomplete="username">
            <input type="password" autocomplete="current-password">
            </form>
            <script>document.querySelector("form").oninput=()=>document.title="input received"</script>'''
        elif path.startswith('/filter'):
            mime='text/html; charset=utf-8'
            data=b'''<!doctype html><meta charset=utf-8><img src="/probe-image.png"
            onload="document.title='allowed'" onerror="document.title='blocked'">'''
        else:
            html='''<!doctype html><html lang="zh-CN"><head><meta charset=utf-8><meta name=author content="合成作者">
<link rel="icon" href="/icon.png"><style>
body{background:#eaf4fb;color:#183655;font:17px "Microsoft YaHei";margin:24px}
h1{font-size:26px;color:#145b79}input,button{font:16px "Microsoft YaHei";padding:8px}
p{max-width:28em;line-height:1.8} table,td{border:1px solid #5b8e9e}
</style></head><body>
<h1>智浏览器 · 测试线路 ROUTE</h1><input type=text id=answer placeholder="记录短语" autocomplete=off>
<button type=button id=increment>计数</button><main><p>沿着雪线查找原句。登录标识只属于自己的浏览环境。</p>
<table><thead><tr><th>站点</th><th>语言</th></tr></thead><tbody><tr><td>示例</td><td>中文</td></tr></tbody></table>
<p id=status></p>
<form method="POST" target="_blank" action="/redirect"><input type=hidden name=probe value="only">
<button id=post>POST 打开新页</button></form>
<a href="/next">后续资料</a><div style="height:200vh"></div><p>最后的段落。</p>
</main><script>
if(location.pathname==='/init') {localStorage.setItem('account','ROUTE')}
if(location.pathname==='/sleep-veto'){
  addEventListener('beforeunload',e=>{e.preventDefault();e.returnValue=true});
}
if(location.pathname==='/gesture'){
  let count=0;
  addEventListener('keydown',e=>{
    if(e.key==='Escape' && e.isTrusted && count++===0){
      e.preventDefault();document.title='site handled escape';
    }
  });
}
if(location.pathname==='/fresh'){
  const extra=document.createElement('section');
  extra.style.cssText='position:absolute;right:0;top:155px;width:180px';
  extra.innerHTML='<button type=button aria-label="检查">确认删除</button>'+
    '<button type=button style="width:160px;overflow:hidden;white-space:nowrap">'+'测试'.repeat(110)+'发送</button>'+
    '<input type=text value="private fixture" placeholder="普通标签" autocomplete=off>';
  document.body.append(extra);
}
let clicks=0; let wheels=0;
function update(){document.title=['ROUTE',location.pathname,document.cookie,localStorage.getItem('account')||'-',clicks,wheels,answer.value].join('|');
document.getElementById('status').textContent=document.title}
addEventListener('pointerdown',()=>{clicks++;update()});
addEventListener('wheel',()=>{wheels++;update()});
answer.addEventListener('input',update); update();
</script></body></html>'''
            data=html.replace('ROUTE',route).encode()
            mime='text/html; charset=utf-8'
        size=len(data)
        partial=path=='/pattern.webm' and self.headers.get('Range','').startswith('bytes=')
        if partial:
            first,last=self.headers['Range'][6:].split('-',1)
            start=int(first)
            stop=min(size,int(last)+1 if last else size)
            data=data[start:stop]
            self.send_response(206)
            self.send_header('Content-Range',f'bytes {start}-{stop-1}/{size}')
        else:
            self.send_response(200)
        if path=='/pattern.webm':
            self.send_header('Accept-Ranges','bytes')
        if path=='/native.txt':
            self.send_header('Content-Disposition','attachment; filename="native-fixture.txt"')
        if path in ('/payload','/json-export'):
            self.send_header('Content-Disposition','Attachment; filename="not-shared.txt"')
        if path=='/init':
            self.send_header('Set-Cookie', f'id={route}; Path=/; Max-Age=3600; SameSite=Lax')
        self.send_header('Cache-Control','no-store')
        self.send_header('Content-Type',mime)
        self.send_header('Content-Length',str(len(data)))
        self.end_headers()
        try:
            if path=='/native.txt':
                for pos in range(0,len(data),8192):
                    self.wfile.write(data[pos:pos+8192])
                    self.wfile.flush()
                    time.sleep(.08)
            else:self.wfile.write(data)
        except (ConnectionAbortedError,ConnectionResetError,BrokenPipeError):
            pass


def serve(stack,route,requests):
    s=ThreadingHTTPServer(('127.0.0.1',0),Fixture)
    s.route=route
    s.requests=requests
    threading.Thread(target=s.serve_forever, daemon=True).start()
    stack.callback(s.server_close)
    stack.callback(s.shutdown)
    return f'http://127.0.0.1:{s.server_port}'


def socks_fixture(stack,site,requests,route='S'):
    class LoopbackOnly(socketserver.BaseRequestHandler):
        def handle(self):
            # No relay. Only answer the synthetic HTTP site's exact destination.
            connection=self.request
            connection.settimeout(4)
            def take(n):
                result=bytes()
                while len(result)<n:
                    part=connection.recv(n-len(result))
                    if not part:
                        raise EOFError
                    result+=part
                return result
            try:
                version,count=take(2)
                if version!=5 or 0 not in take(count):
                    return
                connection.sendall(b'\x05\x00')
                version,command,_,kind=take(4)
                if (version,command)!=(5,1):
                    return
                if kind==1:
                    host=socket.inet_ntoa(take(4))
                elif kind==3:
                    host=take(take(1)[0]).decode('ascii','replace')
                else:
                    return
                port=int.from_bytes(take(2),'big')
                allowed=host=='127.0.0.1' and (port==urlsplit(site).port or port in Fixture.tls_ports.values())
                connection.sendall(bytes((5,0 if allowed else 2,0,1,127,0,0,1,0,0)))
                if allowed and port in Fixture.tls_ports.values():
                    transport.record_tls(connection,requests,route,port)
                elif allowed:
                    Fixture(connection,self.client_address,self.server)
            except (EOFError,OSError):
                return
    server=socketserver.ThreadingTCPServer(('127.0.0.1',0),LoopbackOnly)
    server.daemon_threads=True
    server.requests=requests
    server.route=route
    threading.Thread(target=server.serve_forever,daemon=True).start()
    stack.callback(server.server_close)
    stack.callback(server.shutdown)
    return 'socks5://127.0.0.1:'+str(server.server_address[1])


class Driver:
    def __init__(self, run, *args):
        require_desktop(real_input=True)
        self.run=run
        (run/'fixture').touch()
        self.events=[]
        self.cursor=0
        self.index=0
        self.seq=0
        env=os.environ.copy()
        env['ZHI_ENGINE_PROBE']=str(run)
        # Match the actual root chosen by the Rust fixture. Secondary
        # relaunches keep the exact original arguments under test.
        if not args:
            profile=make_scratch(run/'profile')
            args=(f'--profile-root={profile}',)
        else:
            profile=run.parent/'profile'
        with (run/'out.log').open('wb') as f:
            self.proc=subprocess.Popen([str(EXE),*args],cwd=EXE.parent,env=env,stdout=f,stderr=f,
                                       creationflags=subprocess.CREATE_NO_WINDOW)
            watch_process(profile,self.proc)
        (run/'pid').write_text(str(self.proc.pid))

    def read(self):
        path=self.run/'events.jsonl'
        if not path.exists():
            return
        with path.open('rb') as stream:
            stream.seek(self.cursor)
            for line in stream:
                if not line.endswith(b'\n'):
                    return
                self.events.append(json.loads(line))
                self.cursor+=len(line)

    def wait(self,kind,tab=None,match=lambda e:True,timeout=15,start=0):
        deadline=time.monotonic()+timeout
        while time.monotonic()<deadline:
            self.read()
            for e in self.events[start:]:
                if (kind is None or e['kind']==kind) and (tab is None or tab==e.get('tab')) and match(e):
                    return e
            if self.proc.poll() is not None:
                raise RuntimeError(f'early exit {self.proc.returncode} waiting for {kind}')
            time.sleep(.015)
        raise TimeoutError(f'missing {kind} tab={tab} events={len(self.events)}')

    def command(self,cmd,**fields):
        temp=self.run/'next.tmp'
        temp.write_bytes(b'exit' if cmd=='exit' else json.dumps(dict(cmd=cmd,**fields)).encode())
        temp.rename(self.run/f'{self.seq}.cmd')
        self.seq+=1

    def page(self,tab,op,lease=0,event='result',doc=None,request=None,**params):
        self.read()
        first=len(self.events)
        if doc is None:
            doc=next(e['doc'] for e in reversed(self.events)
                     if e['kind']=='document' and e['tab']==tab)
        if request is None:
            request=self.seq+100
        self.command('page',tab=tab,doc=doc,request=request,lease=lease,action=dict(op=op,**params))
        response=self.wait(None,tab,lambda e:e.get('request')==request,start=first,timeout=25)
        assert response['kind']==event, (op, event, str(response)[:250])
        return response['data']

    def script(self,tab,origin,script,style='',event='result',**package):
        self.read()
        first=len(self.events)
        doc=next(e['doc'] for e in reversed(self.events)
                 if e['kind']=='document' and e['tab']==tab)
        request=self.seq+100
        url=package.pop('url',None) or next(e['data']['url'] for e in reversed(self.events)
                 if e['kind'] in ('document','address') and e['tab']==tab and e['doc']==doc)
        self.command('package' if package else 'site_script',tab=tab,doc=doc,request=request,
                     origin=origin,url=url,script=script,style=style,**package)
        e=self.wait(None,tab,lambda e:e.get('request')==request,start=first)
        assert e['kind']==event,e
        return e['data']

    def route(self,env,rev,proxy,ready=True):
        self.read()
        first=len(self.events)
        self.command('route',env=env,revision=rev,proxy=proxy)
        e=self.wait('route',match=lambda e:e['env']==env and e['data']['revision']==str(rev),start=first)
        assert e['data']['ready']==ready,e

    def navigate(self,tab,url,title=None):
        self.read()
        first=len(self.events)
        self.command('navigate',tab=tab,url=url)
        self.wait('loaded',tab,lambda e:e['data']['url']==url,start=first)
        if title is not None:
            self.wait('title',tab,lambda e:e['data']['title'].startswith(title),start=first)

    def close(self):
        if self.proc.poll() is None:
            self.command('exit')
            try:
                self.proc.wait(timeout=20)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
                raise
        self.read()
        if self.proc.returncode:
            raise RuntimeError(f'exit status {self.proc.returncode}')
        assert self.events[-1]=={'kind':'shutdown','error':None}


def probe(driver,summary,site,routes,socks):
    windows=driver.wait('windows',timeout=30)
    summary['windows']=windows
    port=driver.wait('ready')['data']['offline_port']
    assert isinstance(port,int) and 0<port<=65535
    with socket.socket() as held:
        try:
            held.bind(('127.0.0.1',port))
        except OSError as err:
            assert err.winerror in (10013,10048),err
        else:
            raise AssertionError('offline endpoint did not own the port')
    assert not any(c.status==psutil.CONN_LISTEN and c.laddr.port==port
                   for c in psutil.Process(driver.proc.pid).net_connections(kind='tcp4'))
    summary['checks'].append('offline proxy destination is exclusively bound and never listens')
    selected=driver.run/'合成 静态页.HTML'
    selected.write_text('<!doctype html><title>仅作参数核对</title>',encoding='utf-8')
    for index,(args,expect) in enumerate([
        ([site+'/duplicate'],{'url':site+'/duplicate'}),
        (['zhi://downloads','zhi://settings'],{'url':'zhi://downloads'}),
        (['--',str(selected)],{'path':str(selected)}),
        (['--','zhi://unknown','zhi://settings'],{}),
        (['--private-test=fixture','zhi://scripts?write=1','zhi://unrecognized',
          site+'/?access_token=fixture','file://invalid','about:blank',str(selected.parent/'NUL.svg')],{}),
    ]):
        start=len(driver.events)
        duplicate=driver.run/f'duplicate-{index}'
        duplicate.mkdir()
        second=Driver(duplicate,*args)
        try:
            result=second.wait('start_failure',timeout=12)
            assert result['code']==24,result
            assert second.proc.wait(timeout=10)==0
            notice=driver.wait('relaunch',timeout=6,start=start)
            assert notice.get('data',{})==expect,notice
            assert not any(e['kind']=='created' for e in driver.events[start:])
        finally:
            if second.proc.poll() is None:
                second.command('exit')
                second.proc.wait(timeout=15)
    summary['checks'].append('CEF single instance status 24, one validated web/internal/path target, no raw arguments')
    advanced.prepare(driver,summary,routes[0])
    for i,route in enumerate(routes,1):
        v=dict(parent=windows['parents'][i//3],x=590*((i-1)%2),y=80,
               width=580,height=530,visible=True)
        driver.command('open',tab=i,env=i,private=False,revision=1,
                       proxy=route,url=site+'/init',viewport=v,osr=i==2)
    for tab in range(1,4):
        driver.wait('loaded',tab)
        driver.wait('title',tab,lambda e:'|/init|id=' in e['data']['title'])
    driver.wait('paint',2)
    driver.wait('icon',1,lambda e:e['data']['png'].startswith('iVBOR'))
    summary['processes']=children(driver.proc)
    renderers=[p for p in summary['processes'] if p.get('kind')=='renderer']
    assert len(renderers)>=3 and all(not p['no_sandbox'] and p['restricted'] and p['integrity']<=4096 for p in renderers), renderers
    summary['renderer_tabs']={}
    for tab in (1,2,3):
        doc=advanced.current_doc(driver,tab)
        report=driver.wait('renderer',tab,lambda e:e['doc']==doc)
        pid=int(report['data']['pid'])
        assert pid in {p['pid'] for p in renderers},(tab,pid)
        summary['renderer_tabs'][tab]=pid
    summary['checks'].append('reported renderer PID matches a restricted child of this fixture')
    assert [r['route'] for r in summary['requests'] if r['path']=='/init'] and not any(
        r['route']=='origin' for r in summary['requests'])
    for i,name in enumerate(['A','B','C'],1):
        title=f'{name}|/init|id={name}|{name}|0|0|'
        driver.wait('title',i,lambda e:e['data']['title']==title)
    summary['checks']+=['3 routes: first request, cookie and localStorage','OSR frame','sandboxed renderers']
    ui=HitTest(driver,windows,summary)
    if summary['input_focus']:
        portable.probe(driver,summary,ui,site)
        return
    if summary['media_focus']:
        advanced.credentials(driver,summary,site)
        playback.probe(driver,summary,ui,site,Fixture.offline)
        return
    advanced.swaps(driver,summary,site,routes[0],ui)
    if summary['file_focus']:
        advanced.preview_network(driver,summary,ui)
        advanced.selected_files(driver,summary,ui,site)
        advanced.web_pdf(driver,summary,ui,site,Fixture)
        advanced.addon(driver,summary,ui,site)
        return
    if summary['failure_focus']:
        advanced.scoped_filter(driver,summary,site)
        advanced.failures(driver,summary,site,routes,Fixture.offline)
        advanced.documents(driver,summary,site)
        advanced.canvas(driver,summary,site,ui)
        advanced.split_click(driver,summary,site,ui)
        return
    if summary['sleep_focus']:
        lifecycle(driver,summary,ui,site)
        return
    if summary['dialog_focus']:
        if not summary['native_dialogs']:
            raise RuntimeError('Focused dialog QA also requires --native-dialogs')
        dialogs.policy(driver,summary,site)
        dialogs.verify(driver,summary,ui,site)
        return
    ui.run_menus()
    advanced.regions(driver,summary,ui)
    for tab in (1,2):
        driver.wait('activity',tab,lambda e:e['data']['scroll']==0)
        data=driver.page(tab,'capture',event='capture')
        assert data.get('author')=='合成作者' and data.get('original_url')==data['url']==site+'/init',data
        assert '雪线' in data['text'] and data['links']==[{'title':'后续资料','url':site+'/next'}],data
        assert data['tables']==[[['站点','语言'],['示例','中文']]],data
        data=driver.page(tab,'locate',text='沿着雪线查找原句。',scroll=0)
        assert data['matched'], data
        data=driver.page(tab,'capture',event='capture')
        assert data['selection']=='沿着雪线查找原句。',data
        height=0
        for full in (False, True):
            png=driver.page(tab,'screenshot',event='screenshot',full=full)['png']
            path=driver.run/f'page-{tab}-{"full" if full else "viewport"}.png'
            path.write_bytes(base64.b64decode(png,validate=True))
            with Image.open(path) as im:
                assert im.width>=200 and im.height>height
                height=im.height
                im.verify()
            if full:
                with Image.open(path) as im:
                    mid=im.crop((0,height//2,im.width,height*3//4))
                    tail=im.crop((0,height-84,im.width,height))
                    assert all(lo==hi for lo,hi in mid.getextrema()),'repeated viewport in long screenshot'
                    assert any(lo!=hi for lo,hi in tail.getextrema()),'missing final paragraph'
        driver.page(tab,'scroll',dx=0,dy=800)
        driver.wait('activity',tab,lambda e:e['data']['scroll']>=700)
        driver.page(tab,'scroll',dx=0,dy=-2000)
        driver.page(tab,'dark',enabled=True)
        driver.page(tab,'dark',enabled=False)
        driver.page(tab,'media',event='error',volume=.5,rate=1.25)
    summary['checks']+=['native + OSR: text, links, table, selection, exact quote, scroll, dark, no media',
                         'native + OSR: viewport and full screenshots']
    ui.input()
    for tab,account in ((1,'A'),(2,'B')):
        first=len(driver.events)
        mark=len(summary['requests'])
        ui.web_click(tab,84,342)
        popup=driver.wait('popup',tab,start=first,timeout=6)
        child=popup['data']['child']
        created=driver.wait('created',child,start=first)
        assert created['env']==tab and created['data']['osr']==(tab==2)
        driver.command('place',tab=child,viewport=dict(parent=windows['parents'][1],x=590,y=80,
                                                       width=580,height=530,visible=True))
        driver.wait('title',child,lambda e:e['data']['title'].startswith(
            f'{account}|/after|id={account}|{account}'),start=first)
        chain=[r for r in summary['requests'][mark:] if r['path'] in ('/redirect','/after')]
        assert [r['path'] for r in chain]==['/redirect','/after'],chain
        assert all(r['route']==account and r['method']=='POST' and
                   r['cookie']=='id='+account and r['body']=='probe=only' for r in chain),chain
        driver.command('close',tab=child)
        driver.wait('closed',child,start=first)
    summary['checks'].append('native + OSR user POST target blank, 307 method/body retention, opener context on a second window')
    driver.navigate(1,site+'/fresh','A|/fresh|id=A|A')
    driver.navigate(2,site+'/fresh','B|/fresh|id=B|B')
    doc=next(e['doc'] for e in reversed(driver.events) if e['kind']=='document' and e['tab']==1)
    lease=18446744073709551615
    driver.command('grant',tab=1,doc=doc,lease=lease,ttl_ms=20000,write=True)
    driver.wait('granted',1,lambda e:e['doc']==doc)
    driver.page(1,'screenshot',lease=lease,event='error',full=False)
    driver.page(1,'screenshot',event='error',full=False)
    advanced.invoke(driver,1,'permission_state','error',origin=site)
    seen=driver.page(1,'observe',lease=lease,event='observe')
    assert len(seen['elements'])==2 and 'POST' not in str(seen['elements']),seen
    assert not seen['links'], 'HTTP fixture must never expose Agent HTTPS links'
    assert all(row in [['站点','语言'],['示例','中文']] for table in seen['tables'] for row in table)
    restricted=driver.page(1,'capture',lease=lease,event='capture')
    assert 'author' not in restricted and 'original_url' not in restricted
    assert not any(restricted[key] for key in ('elements','tables','links'))
    assert '登录标识' not in restricted['text'] and '最后的段落' not in restricted['text']
    assert restricted['title'].startswith('127.0.0.1:'),restricted['title']
    target=next(e['element'] for e in seen['elements'] if e['tag']=='input')
    driver.page(1,'fill',lease=lease,element=target,text='不可自动提交\n',event='error')
    seen=driver.page(1,'observe',lease=lease,event='observe')
    target=next(e['element'] for e in seen['elements'] if e['tag']=='input')
    driver.page(1,'fill',lease=lease,element=target,text='智浏览器试写')
    driver.wait('activity',1,lambda e:e['data']['dirty'])
    driver.wait('title',1,lambda e:e['data']['title'].endswith('|智浏览器试写'))
    driver.page(1,'fill',lease=lease,element=target,text='不应写入',event='error')
    driver.command('grant',tab=1,doc=doc,lease=0,ttl_ms=0,write=False)
    driver.wait('takeover',1)
    driver.page(1,'scroll',lease=lease,dx=1,dy=20,event='error')
    driver.page(1,'capture',doc=doc+99,event='error')
    summary['checks'].append('Agent observation, input, dirty, replay, revoke and stale document')
    m=len(driver.events)
    driver.command('grant',tab=1,doc=doc,lease=lease,ttl_ms=5000,write=True)
    driver.wait('error',1,start=m)
    driver.script(1,site.replace('127.0.0.1','localhost'),"document.title='wrong origin'",event='error')
    driver.script(1,site,"document.title='wrong path'",url=site+'/not-authorized',event='error')
    driver.script(1,site,"if(typeof __zhiActivity!=='undefined' || typeof update!=='undefined') throw new Error();document.title='isolated-script'",'body {color:#154;}')
    driver.wait('title',1,lambda e:e['data']['title']=='isolated-script')
    driver.script(1,site,'if (',event='error')
    driver.navigate(1,site+'/script-exit','A|/script-exit|id=A|A')
    summary['checks'].append('consented user script and style isolated from site and native activity, origin rejection, syntax error and reload')
    m=len(driver.events)
    driver.command('privacy',env=1,third_party=True,english=True)
    response=driver.wait('privacy',0,start=m)
    assert response['data']['ok'],response
    summary['checks'].append('per-context third-party cookie control and selected language preference acknowledged')
    result=driver.script(1,site,"if(typeof GM_deleteValue!=='undefined'||typeof __zhiActivity!=='undefined')throw new Error();await GM.setValue('next',GM_getValue('n')+1)",
        grants=['GM_getValue','GM.setValue'],values={'n':11},manifest=None,messages={})
    assert result['storage']=={'n':11,'next':12},result
    result=driver.script(1,site,"""// ==UserScript==
// @name fixture
// @resource key data:text/plain,%E9%9B%AA
// ==/UserScript==
const values=await GM.getValues({n:11,other:2});
if(GM_info.script.name!=='fixture'||GM.getValue!==undefined)throw new Error();
await GM.setValues({label:GM_getResourceText('key'),count:values.n+values.other});
await GM.deleteValues(['n']);
""",grants=['GM.getValues','GM.setValues','GM.deleteValues','GM_getResourceText'],
        values={'n':8},manifest=None,messages={})
    assert result['storage']=={'label':'雪','count':10},result
    mark=len(summary['requests'])
    result=driver.script(1,site,"""
if((await GM_cookie('list',{})).length)throw new Error();
await GM.cookie.set({name:'scope',value:'ok'});
const prefs=await GM_cookie('list',{name:'scope'});
if(!prefs[0].isolated || prefs[0].value!=='ok')throw new Error();
const sample=await GM.xmlHttpRequest({url:'/gm-sample'});
if(sample.status!==200 || sample.responseText!=='sample')throw new Error();
for(const details of [
  {url:'/redirect/gm'},
  {url:'/gm-large'},
  {url:'http://127.0.0.1:1/never'},
  {url:'/gm-sample',method:'POST'},
  {url:'/gm-sample',headers:{'X-test':'denied'}},
  {url:'/gm-sample'}
]){
  let blocked=false;try{await GM.xmlHttpRequest(details)}catch{blocked=true}
  if(!blocked)throw new Error();
}
await GM.setValue('visible',await GM.listValues());
""",grants=['GM_cookie','GM.cookie','GM.xmlHttpRequest','GM.setValue','GM.listValues'],
        values={},manifest=None,messages={})
    assert result['storage']['visible']==[] and len(result['storage'])==2,result
    queried=[(r['path'],r['method'],r['cookie']) for r in summary['requests'][mark:]
             if r['path'] in ('/gm-sample','/redirect/gm','/gm-large','/never','/after')]
    assert queried==[(p,'GET','') for p in ['/gm-sample','/redirect/gm','/gm-large']],queried
    summary['checks'].append('same-origin anonymous GM GET excludes cookies, redirects, headers, POST, cross-origin, large data and over-budget requests; isolated preference jar')
    mark=len(summary['requests'])
    result=driver.script(1,site,"""
if(!GM_notification('阅读建议').pending ||
   !(await GM.openInTab('/proposal')).pending ||
   !GM_download({url:'/proposal.pdf'}).pending ||
   !(await GM.setClipboard('合成文本','text/plain')).pending)throw new Error();
let full=false;
try{GM_notification('第五项')}catch{full=true}
if(!full)throw new Error();
""",grants=['GM_notification','GM.openInTab','GM_download','GM.setClipboard'],
        values={},manifest=None,messages={})
    assert result['offers']==[dict(kind='notice',text='阅读建议'),dict(kind='open',text=site+'/proposal'),
                              dict(kind='download',text=site+'/proposal.pdf'),dict(kind='copy',text='合成文本')]
    for js in ("GM_download('/proposal.zip')","GM_download('/proposal.pdf?id=1')",
               "GM_openInTab('http://127.0.0.1:1/never')","GM_openInTab('/proposal#test')",
               "GM_setClipboard('bad\\nline')","GM_download({url:'/proposal.pdf',headers:{}})"):
        driver.script(1,site,js,event='error',grants=['GM_download','GM_openInTab','GM_setClipboard'],
                      values={},manifest=None,messages={})
    assert not any(r['path'].startswith(('/proposal','/never')) for r in summary['requests'][mark:])
    summary['checks'].append('four declarative GM suggestions, no automatic navigation or download, malformed, mixed-source and over-limit proposals rejected')
    driver.script(1,site,"await GM.setValues({ok:1,constructor:2})",event='error',
                  grants=['GM.setValues'],values={},manifest=None,messages={})
    result=driver.script(1,site,"const {n}=await chrome.storage.local.get('n');await chrome.storage.local.set({name:chrome.i18n.getMessage('label'),n:n+2,m:chrome.runtime.getManifest().manifest_version});",
        grants=['storage'],values={'n':3},manifest={'manifest_version':3},messages={'label':'snow'})
    assert result['storage']=={'n':5,'name':'snow','m':3},result
    driver.script(1,site,"await chrome.storage.local.clear()",event='error',
        grants=[],values={},manifest={'manifest_version':3},messages={})
    summary['checks'].append('isolated GM and MV3 content-script storage, manifest, i18n and ungranted storage rejection')
    result=driver.page(1,'tune',font='Microsoft YaHei',size=19,width=720,hidden=['table'],preview='h1')
    assert result['found']==1 and not result['missing'],result
    for item in ('body','input','main','form input','h1::before'):
        driver.page(1,'tune',font='',size=0,width=0,hidden=[item],preview='',event='error')
    driver.script(1,site,"""
const table=document.querySelector('table'),field=document.createElement('input');
const hidden=()=>getComputedStyle(table).display==='none';
if(!hidden())throw new Error();
table.append(field);
if(hidden())throw new Error();
field.remove();
if(!hidden())throw new Error();
""")
    driver.page(1,'tune',font='',size=0,width=0,hidden=[],preview='')
    summary['checks'].append('CSS tuning, preview, protected element and ancestor rejection, dynamic form exclusion and reset')
    advanced.translated(driver,summary,site)
    advanced.credentials(driver,summary,site)

    first=len(driver.events)
    driver.command('filter',env=1,blocked=['127.0.0.1'],exceptions=[])
    driver.wait('filtered',0,lambda e:e['env']==1,start=first)
    mark=len(summary['requests'])
    driver.navigate(1,site+'/filter-off','blocked')
    driver.wait('blocked',1,lambda e:e['data']['host']=='127.0.0.1',start=first)
    assert not any(r['path']=='/probe-image.png' for r in summary['requests'][mark:])
    driver.command('filter',env=1,blocked=['127.0.0.1'],exceptions=['127.0.0.1'])
    driver.navigate(1,site+'/filter-on','allowed')
    assert any(r['path']=='/probe-image.png' for r in summary['requests'][mark:])
    driver.command('filter',env=1,blocked=[],exceptions=[])
    summary['checks'].append('subresource block with host feedback, site exception, actual request count')
    advanced.scoped_filter(driver,summary,site)
    advanced.permission_settings(driver,summary,site)
    advanced.gestures(driver,summary,ui,site)
    advanced.preview_network(driver,summary,ui)
    advanced.selected_files(driver,summary,ui,site)
    advanced.web_pdf(driver,summary,ui,site,Fixture)
    advanced.addon(driver,summary,ui,site)

    for i,account in ((1,'A'),(2,'B')):
        m=len(driver.events)
        driver.navigate(i,site+'/media','playing '+account)
        driver.wait('activity',i,lambda e:e['data']['playing'],start=m)
        media=driver.page(i,'media',rate=1.25,volume=.4)
        assert media['volume']==40 and media['rate']==125,media
        driver.wait('title',i,lambda e:e['data']['title']=='rate: 1.25 volume: 0.4',start=m)
        changed=driver.page(i,'media',rate=-1,volume=.5)
        assert changed['volume']==50 and changed['rate']==125,changed
        changed=driver.page(i,'media',rate=1.5,volume=-1)
        assert changed['volume']==50 and changed['rate']==150,changed
        driver.page(i,'playback',command='pause')
        driver.page(i,'playback',command='play')
        driver.page(i,'playback',command='captions',event='error')
        driver.wait('resource',i,lambda e:e['data']['mime']=='video/webm',start=m)
        ui.web_click(i,63,164)
        driver.wait('fullscreen',i,lambda e:e['data']['enabled'],start=m,timeout=5)
        ui.web_click(i,63,164)
        driver.wait('fullscreen',i,lambda e:not e['data']['enabled'],start=m,timeout=5)
    ui.image('06-media')
    summary['checks'].append('native + OSR parallel VP8 Opus playback, media sniff, rate and full screen return')
    m=len(driver.events)
    ui.web_click(1,63,204)
    permission=driver.wait('permission',1,start=m,timeout=5)
    driver.command('permission',tab=1,doc=permission['doc'],request=permission['request'],allow=False)
    driver.wait('permission_done',1,lambda e:not e['data']['allowed'],start=m)
    summary['checks'].append('site permission prompt denied explicitly')
    advanced.media(driver,summary,site)
    playback.probe(driver,summary,ui,site,Fixture.offline)
    dialogs.policy(driver,summary,site)
    if summary['native_dialogs']:
        dialogs.verify(driver,summary,ui,site)

    driver.route(1,2,routes[1])
    driver.navigate(1,site+'/switch','B|/switch|id=A|A')
    driver.navigate(2,site+'/still-B','B|/still-B|id=B|B')
    driver.navigate(3,site+'/still-C','C|/still-C|id=C|C')
    with socket.socket() as bound:
        bound.bind(('127.0.0.1',0))
        driver.route(1,3,'http://127.0.0.1:'+str(bound.getsockname()[1]))
        m=len(driver.events)
        driver.command('navigate',tab=1,url=site+'/must-not-connect')
        driver.wait('error',1,lambda e:e['data'].get('url','').endswith('/must-not-connect'),start=m)
    driver.route(1,4,'pause',ready=False)
    m=len(driver.events)
    driver.command('navigate',tab=1,url=site+'/paused')
    driver.wait('error',1,start=m)
    driver.route(1,5,routes[0])
    m=len(driver.events)
    driver.command('route',env=1,revision=4,proxy='')
    driver.wait('error',0,lambda e:e['env']==1,start=m)
    driver.navigate(1,site+'/recovered','A|/recovered|id=A|A')
    assert not any(r['route']=='origin' or r['path'] in ['/paused','/must-not-connect'] for r in summary['requests'])
    summary['checks'].append('route change in one context, dead proxy, pause gate, stale revision and recovery')
    driver.route(1,6,socks)
    driver.navigate(1,site+'/socks','S|/socks|id=A|A')
    driver.command('route',env=1,revision=7,proxy=routes[1])
    driver.route(1,8,routes[0])
    pos=len(driver.events)
    driver.navigate(1,site+'/stabilized','A|/stabilized|id=A|A')
    assert not any(e['kind']=='route' and e['env']==1 and int(e['data']['revision'])<8 for e in driver.events[pos:])
    summary['checks'].append('SOCKS5 isolated endpoint, two consecutive route changes; older revisions do not release traffic')
    advanced.failures(driver,summary,site,routes,Fixture.offline)
    advanced.documents(driver,summary,site)
    advanced.canvas(driver,summary,site,ui)
    advanced.split_click(driver,summary,site,ui)

    cleared=advanced.invoke(driver,0,'clear','cleared',env=1,cookies=True,cache=True)
    assert cleared['count']>=1 and cleared['cookies'] and cleared['cache'],cleared
    driver.navigate(1,site+'/cleared','A|/cleared||A')
    driver.navigate(2,site+'/retained','B|/retained|id=B|B')
    summary['checks'].append('cookie and HTTP cache clear, other environment retained, localStorage untouched')
    advanced.origin_clear(driver,summary,site)
    driver.command('close',tab=3)
    driver.wait('closed',3)
    assert all(C.windll.user32.IsWindow(h) for h in windows['parents'])
    driver.navigate(1,site+'/sibling')
    summary['checks'].append('independent closes')

    for i,path in enumerate(['/init','/private']):
        first=len(driver.events)
        v=dict(parent=windows['parents'][1],x=10,y=80,width=580,height=530,visible=True)
        driver.command('open',tab=11+i,env=9,private=True,revision=1,proxy=routes[0],
                       url=site+path,viewport=v,osr=bool(i))
        title='A|/init|id=A|A' if i==0 else 'A|/private||-'
        driver.wait('title',11+i,lambda e:e['data']['title'].startswith(title),start=first)
        driver.script(11+i,site,"document.title='not permitted'",event='error')
        driver.page(11+i,'screenshot',event='error',full=False)
        driver.command('close',tab=11+i)
        driver.wait('released',0,lambda e:e['env']==9,start=first)
    assert not (driver.run/'profile/env-9').exists()
    summary['checks'].append('private environment automatically discarded and fresh on reopen')
    lifecycle(driver,summary,ui,site)


def lifecycle(driver,summary,ui,site):
    driver.navigate(1,site+'/sleep-veto')
    mark=len(driver.events)
    ui.web_click(1,44,38)
    driver.wait('title',1,lambda e:e['data']['title'].endswith('|1|0|'),start=mark)
    advanced.park(driver,summary,ui)
    advanced.suspend(driver,summary,ui,site)


def execute():
    # Every mode of this probe uses native focus or physical hit testing.
    require_desktop(real_input=True)
    name=time.strftime('%Y%m%d-%H%M%S-')+uuid.uuid4().hex[:6]
    run=WORK/'runs'/name
    run.mkdir(parents=True)
    print(run,flush=True)
    summary={'build':{}, 'requests':[], 'checks':[], 'skip_wgc':'--skip-wgc' in sys.argv[1:],
             'native_dialogs':'--native-dialogs' in sys.argv[1:],
             'dialog_focus':'--dialog-focus' in sys.argv[1:],
             'sleep_focus':'--sleep-focus' in sys.argv[1:],
             'failure_focus':'--failure-focus' in sys.argv[1:],
             'socket_focus':'--socket-focus' in sys.argv[1:],
             'media_focus':'--media-focus' in sys.argv[1:],
             'input_focus':'--input-focus' in sys.argv[1:],
             'file_focus':'--file-focus' in sys.argv[1:],
             'passed':False,'full_probe':False}
    try:
        if not __debug__:
            raise RuntimeError('Assertions must remain enabled for the CEF probe')
        summary['build']={file:digest(EXE.parent/file) for file in ('zhi5.exe','zhi5.dll','zhi_ui.dll','libcef.dll')}
        if summary['input_focus']:
            summary['build']['fixture_only']=digest(WORK/'build/zhi_fixture_input.dll')
        expected=Path(__file__).parent/'target/debug/zhi_engine_probe.dll'
        if (summary['build']['zhi_ui.dll']!=digest(expected) or
                summary['build']['zhi5.dll']!=digest(WORK/'build/zhi5.dll')):
            raise RuntimeError('Probe DLL or CEF bridge mismatch, refusing to launch')
        Fixture.media=media_fixture(run)
        with ExitStack() as stack:
            site=serve(stack,'origin',summary['requests'])
            routes=[serve(stack,r,summary['requests']) for r in 'ABC']
            socks=socks_fixture(stack,site,summary['requests'])
            d=Driver(run)
            try:
                if not summary['socket_focus']:
                    probe(d,summary,site,routes,socks)
                if summary['socket_focus'] or not any(value for key,value in summary.items() if key.endswith('_focus')):
                    Fixture.tls_ports={key:transport.tls_sink(stack,summary['requests']) for key in ['web','socket']}
                    gate=socks_fixture(stack,site,summary['requests'],'W')
                    next_gate=socks_fixture(stack,site,summary['requests'],'Z')
                    transport.probe(d,summary,site,routes[0],socks,gate,next_gate,Fixture.tls_ports)
            finally:
                d.close()
            if not summary['socket_focus']:
                port=d.wait('ready')['data']['offline_port']
                with socket.socket() as released:
                    released.bind(('127.0.0.1',port))
                summary['checks'].append('offline proxy reservation released at shutdown')
            summary['checks'].append('CEF shutdown')
        summary['passed']=True
        summary['full_probe']=not any(value for key,value in summary.items() if key.endswith('_focus')) and not summary['skip_wgc'] and summary['native_dialogs']
        print(summary['checks'])
    except Exception as exc:
        summary['error']=repr(exc)
        raise
    finally:
        write_json(run/'report.json',summary)


if __name__=='__main__':
    execute()
