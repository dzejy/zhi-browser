"""CEF 158 selection of the WebSocket-specific proxy for each route.
Every listener in this fixture answers only locally and never forwards.
"""
import base64
import hashlib
import socket
import socketserver
import threading
import time
from urllib.parse import urlsplit


def record_tls(connection,requests,route,port):
    # Refuse the test TLS session after its first record-type byte. Never
    # install a certificate, accept a TLS exception or store a handshake.
    connection.settimeout(3)
    if connection.recv(1)==bytes([22]):
        requests.append(dict(method='TLS',route=route,path='TLS',host='127.0.0.1:'+str(port),
                             time_ns=time.monotonic_ns()))


def tls_sink(stack,requests):
    class Sink(socketserver.BaseRequestHandler):
        def handle(self):
            try:
                record_tls(self.request,requests,'origin',self.server.server_address[1])
            except OSError:
                pass
    server=socketserver.ThreadingTCPServer(('127.0.0.1',0),Sink)
    server.daemon_threads=True
    threading.Thread(target=server.serve_forever,daemon=True).start()
    stack.callback(server.server_close)
    stack.callback(server.shutdown)
    return server.server_address[1]


def page(route,ports):
    # The first component comes from the HTTP endpoint. The second is the
    # first short text frame from its WebSocket endpoint. Both are controlled.
    return ("""<!doctype html><title>opening</title><script>
    const web='%s';
    const marker=new Promise(resolve=>{
      const ws=new WebSocket('ws://'+location.host+'/ws-probe');
      ws.onerror=()=>resolve('blocked');
      ws.onmessage=e=>{resolve(e.data);ws.close()};
    });
    const secure=new Promise(resolve=>{
      const wss=new WebSocket('wss://127.0.0.1:%d/qa');
      wss.onerror=()=>resolve(true);
      wss.onopen=()=>resolve(false);
    });
    const plain=fetch('https://127.0.0.1:%d/qa').then(()=>false,()=>true);
    Promise.all([marker,secure,plain]).then(([value,b,c])=>{
      document.title=web+'|'+(b&&c?value:'unexpected TLS success')
    });
    </script>""" % (route,ports['socket'],ports['web'])).encode('ascii')


def reply(handler):
    key=handler.headers.get('Sec-WebSocket-Key','')
    if handler.headers.get('Upgrade','').lower()!='websocket' or not key:
        return handler.send_error(400)
    encoded=(key+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').encode('ascii')
    accept=base64.b64encode(hashlib.sha1(encoded).digest()).decode('ascii')
    handler.send_response_only(101,'Switching Protocols')
    handler.send_header('Upgrade','websocket')
    handler.send_header('Connection','Upgrade')
    handler.send_header('Sec-WebSocket-Accept',accept)
    handler.end_headers()
    msg=handler.server.route.encode('ascii')
    handler.wfile.write(bytes([0x81,len(msg)])+msg)
    handler.wfile.flush()
    handler.close_connection=True


def probe(d,summary,site,http,socks,gate,next_gate,ports):
    windows=d.wait('windows',timeout=30)
    d.wait('ready')
    view=dict(parent=windows['parents'][0],x=0,y=80,width=580,height=530,visible=True)
    env=84
    tab=84
    def prepare(revision,proxy,port,valid=True):
        d.read()
        first=len(d.events)
        d.command('prepare',env=env,revision=revision,private=False,proxy=proxy,socket_port=port)
        reply=d.wait('route',0,lambda e:e['env']==env and e['data']['revision']==str(revision),start=first)
        data=reply['data']
        assert data['applied']==valid and data['ready']==(valid and proxy!='pause'),data
        assert data['proxy']==proxy and data['socket_port']==port,data

    initial=urlsplit(gate).port
    later=urlsplit(next_gate).port
    with socket.socket() as dead:
        dead.bind(('127.0.0.1',0))
        unavailable=dead.getsockname()[1]
        cases=[('','origin',initial,'W'),(http,'A',later,'Z'),(socks,'S',initial,'W'),
               (socks,'S',unavailable,'blocked'),('','origin',unavailable,'blocked'),(http,'A',unavailable,'blocked')]
        for i,(proxy,web,wire,expected) in enumerate(cases):
            rev=2*i+1
            if i:prepare(rev-1,'pause',0)
            prepare(rev,proxy,wire)
            if not i:
                prepare(rev,proxy,later,False)
                prepare(rev,proxy,wire)
            path='/socket-page/'+str(rev)
            start=len(d.events)
            first=len(summary['requests'])
            if not i:
                d.command('open',tab=tab,env=env,private=False,revision=rev,
                          proxy=proxy,url=site+path,viewport=view,osr=False)
            else:
                d.command('navigate',tab=tab,url=site+path)
            title=d.wait('title',tab,lambda e:'|' in e['data']['title'],start=start)
            assert title['data']['title']==web+'|'+expected,(i,title)
            records=summary['requests'][first:]
            assert [x['route'] for x in records if x['path']==path]==[web],records
            actual=[x['route'] for x in records if x['path']=='/ws-probe']
            assert actual==([] if expected=='blocked' else [expected]),records
            def tls_routes(name):
                return {x['route'] for x in records if x.get('host')=='127.0.0.1:'+str(ports[name])}
            assert tls_routes('web')=={web},records
            assert tls_routes('socket')==(set() if expected=='blocked' else {expected}),records
    d.command('close',tab=tab)
    d.wait('closed',tab)
    d.command('release',env=env)
    d.wait('released',0,lambda e:e['env']==env)
    summary['checks']+=['HTTP direct, HTTP proxy and SOCKS5 retain their usual path while WebSocket uses a revision-owned endpoint',
                        'WSS first TLS packet follows the WebSocket endpoint; HTTPS uses its own transport on every route',
                        'same-revision port replacement rejected; unavailable WebSocket endpoint has no DIRECT or HTTP fallback']
