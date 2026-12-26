"""Exercise subscription ingestion without contacting a provider or selecting a node."""
import argparse
import base64
import json
from pathlib import Path
from desktop_guard import require_desktop
from flows import Handler, Site, Session, tool, visible, wait
from network import edit


class Feed(Handler):
    def do_GET(self):
        self.server.clients.append(self.headers.get('User-Agent'))
        super().do_GET()


def check(args):
    if require_desktop() != 'background':
        raise RuntimeError('A dedicated background desktop is required')
    secret = 'FIXTURE_PRIVATE_VALUE_603714'
    vmess = dict(v='2', ps='Video', add='127.0.0.1', port='443',
                 id='00000000-0000-4000-8000-000000000001', aid='0', net='ws',
                 host='site.invalid', path='/video', tls='tls')
    ss = base64.urlsafe_b64encode(('aes-256-gcm:' + secret).encode()).decode().rstrip('=')
    links = [
        'ss://' + ss + '@127.0.0.1:441#%E6%97%A5%E6%9C%AC',
        'vmess://' + base64.b64encode(json.dumps(vmess).encode()).decode(),
        'trojan://' + secret + '@127.0.0.1:443?sni=site.invalid#Audio',
        'vless://' + vmess['id'] + '@127.0.0.1:444?type=grpc&security=tls&serviceName=a#Text',
        'hy2://' + secret + '@127.0.0.1:445?sni=site.invalid#File',
        'trojan://' + secret + '@127.0.0.1:446?allowInsecure=1#Unsafe',
        'not-a-protocol://ignored',
    ]
    with Site('ALPHA') as site, Session(args.src, args.run) as app:
        site.clients = []
        site.RequestHandlerClass = Feed
        def serve(body):
            site.files = {'/feed': (body, 'text/plain')}
        feed = '\r\n'.join(links).encode()
        serve(base64.b64encode(feed))
        app.resize(1440, 886)
        tool(app, 'Proxy')
        app.state(lambda s: s['route'])
        app.panel_click('Net(To(Sources))')
        edit(app, 'Net(1)', '33')
        edit(app, 'Subscription', site.url + '/feed?token=' + secret)
        app.panel_click('Net(Import(false))')
        wait(lambda: len(site.clients) == 1)
        row = app.state(lambda s: s['network']['waiting'] == 0, 20)
        app.shot('01-import')
        app.report('feed', clients=site.clients, network=row['network'])
        assert row['network']['sources'] == 1 and row['network']['nodes'] == 5
        source = visible(app, 'Net(To(Source(')
        assert source
        key = int(source.split('Source(')[1].split(')')[0])
        app.panel_click(source)
        for i, (body, expected) in enumerate([
            (b'<html><body>login</body></html>', 5),
            ('\n'.join(links[:2]).encode(), 2),
            (base64.urlsafe_b64encode(feed).rstrip(b'='), 5),
            (b'proxies: [{name: Fixture, type: http, server: 127.0.0.1, port: 4444}]', 1),
        ], 2):
            serve(body)
            app.panel_click(f'Net(Refresh({key}))')
            wait(lambda: len(site.clients) == i)
            row = app.state(lambda s: s['network']['waiting'] == 0, 20)
            app.shot(f'0{i}-refresh')
            assert row['network']['nodes'] == expected and row['network']['sources'] == 1
            app.report('refresh', request=i, nodes=expected)
        assert site.clients == ['clash.meta'] * 5
        assert not any(r['pid'] for r in row['network']['routes'])
        for name in ('library.sqlite3', 'local-sealed.sqlite3', 'qa-window-1.json'):
            assert secret.encode() not in (app.root / name).read_bytes()
    print('PASS subscription import, protected refresh, raw links and YAML')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--src', type=Path, required=True)
    parser.add_argument('--run', type=Path, required=True)
    check(parser.parse_args())
