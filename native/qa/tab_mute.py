"""A tab's mute choice must survive reload and a change of origin.
Only silent HTTP fixtures and our verified private test window are used.
"""
import argparse
import contextlib
import http.server
import json
from pathlib import Path
import threading
import time

import psutil
from desktop_guard import require_desktop
from installed import Client, state, tool, has, wait


def check(src, folder):
    if require_desktop() != 'background':
        raise RuntimeError('Expected a dedicated non-input desktop')
    hits=[]
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path not in ('/first','/second'):
                self.send_error(404)
                return
            hits.append([self.headers.get('Host'),self.path])
            self.send_response(200)
            self.send_header('Content-Type','text/html')
            self.send_header('Cache-Control','no-store')
            self.end_headers()
            self.wfile.write(f'<title>Silent {len(hits)}</title><a style="position:fixed;inset:0;background:#acf" href="{second}">Local silent page {len(hits)}</a>'.encode())
    with http.server.HTTPServer(('127.0.0.1',0),Handler) as server, contextlib.ExitStack() as cleanup:
        first=f'http://127.0.0.1:{server.server_port}/first'
        second=f'http://localhost:{server.server_port}/second'
        threading.Thread(target=server.serve_forever,daemon=True).start()
        cleanup.callback(server.shutdown)
        with Client(src,folder,args=[first]) as app:
            app.uia_timeout=20
            def guard():
                assert require_desktop(hwnd=app.hwnd)=='background' and app.owns(app.hwnd)
                p=psutil.Process(app.proc.pid)
                assert Path(p.exe()).samefile(src/'zhi5.exe') and '--profile-root='+str(app.profile) in p.cmdline()
            def loaded(url,n):
                guard()
                row=state(app)
                if row:
                    return next((t['id'] for t in row['tabs'] if t['id']==row['workspaces'][0]['active'] and t['url']==url and t['title']==f'Silent {n}'),None)
            guard()
            app.resize(1320,860)
            tab=wait(lambda:loaded(first,1),15,'first')
            tests=[]
            def panel(label,url,n,toggle=False):
                assert wait(lambda:loaded(url,n),16,label)==tab
                guard()
                tool(app,'Media')
                time.sleep(.45)
                items=app.save_access(label)
                action=next(i for i in items if has(i,'zhi.action.2') and i['name'].strip() in ('静音','取消静音'))
                muted=action['name'].strip()=='取消静音'
                tests.append(dict(label=label,url=url,tab=tab,muted=muted,button=action['name'],hits=list(hits)))
                (folder/'results.json').write_text(json.dumps(tests,ensure_ascii=False,indent=2),'utf8')
                app.report('mute',**tests[-1])
                app.shot(label)
                guard()
                if toggle:
                    app.operate(action)
                app.clear()
                app.no_dialog()
                return muted
            assert not panel('baseline',first,1,True)
            assert panel('muted',first,1)
            guard()
            app.operate('zhi.tool.Reload.0')
            assert panel('reload',first,2)
            guard()
            leaf,x,y=app.child_at(380,430)
            assert leaf!=app.hwnd and app.owns(leaf)
            point=x|(y<<16)
            for msg, button in [(512,0),(513,1),(514,0)]:
                app.msg(msg,button,point,leaf)
            assert panel('cross',second,3)
            time.sleep(3)
            assert panel('later',second,3,True)
            assert not panel('unmuted',second,3)
            app.operate('zhi.tool.Reload.0')
            assert not panel('still-unmuted',second,4)


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('--src',type=Path,required=True)
    parser.add_argument('--run',type=Path,required=True)
    args=parser.parse_args()
    check(args.src.resolve(),args.run)
