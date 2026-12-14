"""T33: same-origin transport closure with a dedicated worker, an actively
controlled service worker, a streaming response and an existing WebSocket.
The fixture binds loopback only. It counts tiny constant local test frames
and never receives any account information or connects to other endpoints.
"""
from pathlib import Path
import argparse
import base64
import hashlib
import socketserver
import time
from urllib.parse import urlsplit

from session_routes import Check, Site, wait
from flows import Handler, open_url, psutil, tool

PAGE = b"""<!doctype html><meta charset=utf-8><title>Session channels</title>
<p>QA: same-origin transport closure</p>
<script>
let n=0;
setInterval(()=>fetch('/event?q=main-'+ ++n, {cache:'no-store'}).catch(()=>{}),170);
const jobs=new Worker('/worker.js');
navigator.serviceWorker.register('/sw.js').then(async reg=>{
 const active=await navigator.serviceWorker.ready;
 active.active.postMessage('begin');
});
function subscribe(){
 const stream=new EventSource('/events');
 stream.onerror=()=>{stream.close();setTimeout(subscribe,330)};
}
subscribe();
function begin(){
 const socket=new WebSocket('ws://'+location.host+'/channel');
 let pulse;
 socket.addEventListener('open',()=>{
  pulse=setInterval(()=>{if(socket.readyState===WebSocket.OPEN)socket.send('Q')},170);
 });
 socket.addEventListener('close',()=>{clearInterval(pulse);setTimeout(begin,330)});
}
begin();
</script>"""
WORKER = b"""let n=0;
setInterval(()=>fetch('/event?q=dedicated-'+ ++n,{cache:'no-store'}).catch(()=>{}),170);"""
SERVICE = b"""let n=0;
self.addEventListener('install',e=>e.waitUntil(self.skipWaiting()));
self.addEventListener('activate',e=>e.waitUntil(self.clients.claim()));
self.addEventListener('message',e=>{
 if(e.data!='begin')return;
 e.waitUntil(new Promise(resolve=>{
  const clock=setInterval(()=>{
   fetch('/event?q=service-'+ ++n,{cache:'no-store'}).catch(()=>{});
   if(n>280){clearInterval(clock);resolve()}
  },170);
 }));
});"""


class Counter(Handler):
    def do_GET(self):
        path=urlsplit(self.path).path
        if path not in ('/channel', '/events'):
            return super().do_GET()
        site=self.server
        if ((urlsplit(self.path).netloc or site.authority)!=site.authority or
            self.headers.get('Host')!=site.authority or self.headers.get('Origin',site.url)!=site.url):
            self.send_error(403)
            return
        self.close_connection=True
        self.connection.settimeout(4)
        try:
            if path=='/events':
                self.send_response(200)
                self.send_header('Content-Type','text/event-stream')
                self.send_header('Cache-Control','no-store')
                self.send_header('Connection','close')
                self.end_headers()
                for _ in range(300):
                    self.wfile.write(b'data: Q\n\n')
                    self.wfile.flush()
                    site.stream_count+=1
                    time.sleep(.17)
            else:
                # This one-purpose fixture accepts only our page's single
                # masked ASCII character. It does not echo or store the input.
                key=self.headers.get('Sec-WebSocket-Key','')
                if self.headers.get('Upgrade','').lower()!='websocket' or not key:
                    self.send_error(400)
                    return
                encoded=(key+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').encode('ascii')
                ack=base64.b64encode(hashlib.sha1(encoded).digest()).decode('ascii')
                self.send_response(101,'Switching Protocols')
                self.send_header('Upgrade','websocket')
                self.send_header('Connection','Upgrade')
                self.send_header('Sec-WebSocket-Accept',ack)
                self.end_headers()
                for _ in range(300):
                    if self.rfile.read(2)!=b'\x81\x81':return
                    payload=self.rfile.read(5)
                    if len(payload)!=5 or payload[0]^payload[4]!=ord('Q'):return
                    site.ws_count+=1
        except (TimeoutError,OSError):
            pass


class SocksSite(Site):
    @property
    def proxy(self):
        return 'socks5://127.0.0.1:'+str(self.server_port)


class SocksCounter(socketserver.BaseRequestHandler):
    """Terminate the protocol locally. Never open an outbound connection."""
    def handle(self):
        sock=self.request
        sock.settimeout(4)

        def take(n):
            buf=b''
            while len(buf)<n:
                value=sock.recv(n-len(buf))
                if not value:raise EOFError
                buf+=value
            return buf

        try:
            if take(3)!=b'\x05\x01\x00':return
            sock.sendall(b'\x05\x00')
            version,command,reserved,kind=take(4)
            if (version,command,reserved)!=(5,1,0):return
            if kind==1:
                host='.'.join(str(v) for v in take(4))
            elif kind==3:
                host=take(take(1)[0]).decode('ascii','replace')
            else:
                return
            port=int.from_bytes(take(2),'big')
            match=host=='127.0.0.1' and f'{host}:{port}'==self.server.authority
            sock.sendall(bytes((5,0 if match else 2,0,1,127,0,0,1,0,0)))
            if not match:
                self.server.blocked+=1
                return
            self.server.tunnels+=1
            Counter(sock,self.client_address,self.server)
        except (EOFError,OSError):
            pass


def counters(site):
    return dict(main=site.count('main-'),worker=site.count('dedicated-'),service=site.count('service-'),
                stream=site.stream_count,ws=site.ws_count)


def active_channels(app):
    snapshot=app.state()
    route=next(r for r in snapshot['network']['routes'] if r['id']==snapshot['env'])
    result=route.get('channels')
    if result is not None:
        if not result[0]:
            # Traffic alone does not invalidate the GPUI snapshot. Request
            # a paint on our own test window to read the live socket counts.
            app.report('before-refresh',env=route['id'],revision=route['revision'],channels=result)
            app.resize(1390 if snapshot['size'][2]!=1390 else 1392,840)
            snapshot=app.state()
            route=next(r for r in snapshot['network']['routes'] if r['id']==snapshot['env'])
            result=route['channels']
        app.report('channels',env=route['id'],revision=route['revision'],active=result[0],denied=result[1])
        assert result[0]>0 and not result[1],result


def audit(app,site):
    app.ready(True)
    app.watch=app.state()['session']['watch']
    wait(lambda:min(counters(site).values())>=5, 7,'all five transports must run')
    app.report('transport-baseline',**counters(site))
    active_channels(app)
    app.signal(0x2b1,7)
    try:
        app.state(lambda s:s['session']['locked'] and s['session']['offline'] and not s['route'])
        time.sleep(1.35)
        begin=counters(site)
        time.sleep(2.6)
        blocked={k:v-begin[k] for k,v in counters(site).items()}
        app.report('transport-locked',**blocked)
    finally:
        app.signal(0x2b1,8)
    app.state(lambda s:s['session']['interactive'] and s['route'])
    begin=counters(site)
    wait(lambda:all(v-begin[k]>=2 for k,v in counters(site).items()),11,'all five transports recover')
    active_channels(app)
    app.report('transport-resumed',**counters(site))
    assert not any(blocked.values()),blocked


def import_nodes(app,sites):
    feed='proxies:\n'+''.join(
        f'  - {{name: {s.zone}, type: http, server: 127.0.0.1, port: {s.server_port}}}\n'
        for s in sites[1:])
    sites[0].files['/feed']=(feed.encode(),'application/yaml')
    tool(app,'Proxy')
    app.nav('Net(To(Sources))')
    app.nav('Focus(Net(1))')
    app.type('回环验证')
    app.nav('Focus(Subscription)')
    app.type(sites[0].url+'/feed')
    app.nav('Net(Import(false))')
    app.state(lambda s:s['network']['sources']==1 and s['network']['nodes']==2,25)
    app.clear_layers()


def turn(app,site,index):
    app.clear_layers()
    before=app.state()
    env=before['env']
    def revision(row):
        return next((v['revision'] for v in row['network']['routes'] if v['id']==env),0)
    tool(app,'Proxy')
    if index is None:
        app.nav('Net(To(Manual))')
        app.nav('Focus(Line)')
        app.key('end')
        for _ in range(38):app.key('back',.008)
        app.type(site.proxy)
        app.nav(f'ApplyRoute({env})')
    else:
        app.nav('Net(Filter(2))')
        def nodes(s):
            return [v[1] for v in s['hits'] if v[1].startswith('Net(Pick(Node(')]
        row=app.state(lambda s:len(nodes(s))==2)
        app.nav(nodes(row)[index])
    ready=app.state(lambda s:s['route'] and revision(s)>revision(before),22)
    assert ready['active']==before['active'] and ready['doc']==before['doc']
    if index is not None:
        pid=next(v['pid'] for v in ready['network']['routes'] if v['id']==env)
        child=psutil.Process(pid)
        assert child.ppid()==app.proc.pid and Path(child.exe()).samefile(app.src/'mihomo.exe')
        app.report('owned-service',zone=site.zone,pid=pid)
    app.clear_layers()
    app.report('route-applied',revision=revision(ready),zone=site.zone)


def route_test(app,sites,managed):
    app.resize(1390,840)
    app.ready(True)
    app.watch=app.state()['session']['watch']
    origin=sites[0]
    wait(lambda:min(counters(origin).values())>=5,7,'initial transport baseline')
    active_channels(app)
    if managed:import_nodes(app,sites)
    for index,site in enumerate(sites[1:]):
        turn(app,site,index if managed else None)
        wait(lambda:site.count('main-')>=4 and site.stream_count>=2,12,'page and stream recover')
        time.sleep(.6)
        app.report('connected',site=site.zone,tunnels=site.tunnels,**counters(site))
        prior={s.zone:counters(s) for s in sites}
        time.sleep(2)
        for candidate in sites:
            delta={k:v-prior[candidate.zone][k] for k,v in counters(candidate).items()}
            app.report('route-check',expected=site.zone,actual=candidate.zone,**delta)
            if candidate==site:
                assert min(delta.values())>0
            else:
                assert not any(delta.values()),delta
        assert site.tunnels>0
        active_channels(app)
    assert sum(e['path']=='/index' for s in sites for e in s.events)==1
    audit(app,sites[-1])
    assert not any(s.blocked for s in sites)


def dual_test(app,sites):
    """Keep two live documents at the same authority. Changes in one
    environment must not disturb its sibling, including after a lock."""
    origin,first,second=sites
    app.resize(1440,886)
    app.ready(True)
    initial=app.state()
    app.watch=initial['session']['watch']
    wait(lambda:min(counters(origin).values())>=5,8,'direct baseline')
    import_nodes(app,sites)
    turn(app,first,0)
    wait(lambda:min(counters(first).values())>=5,8,'first environment baseline')
    active_channels(app)
    app.click('Show(Create)')
    app.type('独立阅览')
    app.click('Create')
    # A new native home page may not have created a web context yet.
    other=app.state(lambda s:s['ws']!=initial['ws'] and not s['web'])
    assert other['env']!=initial['env']
    turn(app,second,1)
    other=open_url(app,origin.url+'/index')
    wait(lambda:min(counters(second).values())>=5,8,'second environment baseline')
    active_channels(app)
    snapshot=app.state()
    pids={v['pid'] for v in snapshot['network']['routes'] if v['ready']}
    assert len(pids)==2 and all(pids)
    records=[event for event in second.events if event['path']=='/index']
    assert len(records)==1 and not records[0]['account']
    assert all(event['account']=='who=ALPHA' for event in first.events if event['q'])
    assert all(event['account']=='who=CHARLIE' for event in second.events if event['q'])
    app.report('identities',first=initial['env'],second=other['env'],services=len(pids),
               no_cross_cookie=True)

    def select(target,online):
        app.clear_layers()
        app.click(f"Space({target['ws']})")
        row=app.state(lambda s:s['env']==target['env'] and s['route']==online)
        assert row['active']==target['active'] and row['doc']==target['doc']

    def measure(phase,inactive,required):
        time.sleep(1.1)
        begin=[counters(s) for s in sites]
        time.sleep(2.5)
        for s,before in zip(sites,begin):
            delta={k:v-before[k] for k,v in counters(s).items()}
            app.report('dual-check',phase=phase,zone=s.zone,**delta)
            if s in inactive:assert not any(delta.values()),delta
            if s in required:assert min(delta.values())>0,delta

    measure('both-live',[origin],[first,second])
    select(initial,True)
    active_channels(app)
    tool(app,'Proxy')
    app.click(f"ChangeRoute({initial['env']}, pause)",2)
    app.state(lambda s:not s['route'] and not s['web'])
    app.clear_layers()
    select(other,True)
    active_channels(app)
    measure('first-paused',[origin,first],[second])
    app.signal(0x2b1,7)
    try:
        app.state(lambda s:s['session']['locked'] and not s['route'])
        measure('locked',sites,[])
    finally:
        app.signal(0x2b1,8)
    app.state(lambda s:s['session']['interactive'] and s['route'],18)
    measure('unlocked',[origin,first],[second])
    active_channels(app)
    select(initial,False)
    turn(app,first,0)
    measure('first-restored',[origin],[first,second])
    active_channels(app)
    assert sum(e['path']=='/index' for s in sites for e in s.events)==2
    assert not any(s.blocked for s in sites)


def configure(site):
    site.stream_count=site.ws_count=site.tunnels=0
    site.tunnel=True
    site.RequestHandlerClass=SocksCounter if isinstance(site,SocksSite) else Counter
    site.files={'/index':(PAGE,'text/html; charset=utf-8'),'/worker.js':(WORKER,'text/javascript'),
                '/sw.js':(SERVICE,'text/javascript')}


def main():
    cli=argparse.ArgumentParser()
    cli.add_argument('--src',type=Path,required=True)
    cli.add_argument('--run',type=Path,required=True)
    paths=cli.add_mutually_exclusive_group()
    paths.add_argument('--routes',action='store_true',help='direct to HTTP to HTTP')
    paths.add_argument('--socks',action='store_true',help='direct to HTTP to SOCKS5')
    paths.add_argument('--managed',action='store_true',help='two app-managed loopback nodes')
    paths.add_argument('--dual',action='store_true',help='two concurrent isolated workspaces')
    args=cli.parse_args()
    root=Path(__file__).resolve().parents[3]
    assert not args.run.exists() and args.run.resolve().is_relative_to((root/'tmp/v5').resolve())
    with Site('ALPHA') as site:
        configure(site)
        with Check(args.src,args.run,args=[site.url+'/index']) as app:
            if args.routes or args.socks or args.managed or args.dual:
                third=SocksSite if args.socks else Site
                with Site('BRAVO',site.server_port) as b, third('CHARLIE',site.server_port) as c:
                    configure(b)
                    configure(c)
                    try:
                        if args.dual:
                            dual_test(app,(site,b,c))
                        else:
                            route_test(app,(site,b,c),args.managed)
                    finally:
                        for target in (site,b,c):
                            app.report('transport-summary',zone=target.zone,
                                       refused=target.blocked,tunnels=target.tunnels,**counters(target))
            else:
                audit(app,site)
        assert not site.blocked


if __name__=='__main__':
    main()
