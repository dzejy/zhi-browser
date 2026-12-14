"""Exercise default and explicit routes in disposable profiles with loopback servers only.
The machine's Windows proxy settings are never written.
"""
from fixture import Seed, add_tabs, record
from flows import Site
from window import Session, TMP, wait
import argparse


def run(src, out):
    seed = Seed(src, out)
    assert seed.initial['environments'][0]['binding']['choice'] == 'System'
    with Site('ALPHA') as origin, Site('BRAVO', origin.server_port) as fixed:
        for mode in ('legacy', 'direct', 'fixed', 'pause'):
            def configure(state):
                add_tabs(state, [origin.url + '/first'])
                e = state['environments'][0]
                b = e['binding']
                if mode == 'legacy':
                    b.update(choice='Direct')
                    b.pop('direct_selected', None)
                elif mode == 'direct':
                    b.update(choice='Direct', direct_selected=True)
                elif mode == 'fixed':
                    e['proxy'] = fixed.proxy
                    b.update(choice={'Local': fixed.proxy})
                else:
                    b.update(choice='Pause')
                    e['proxy'] = 'pause'

            origin.events.clear()
            fixed.events.clear()
            with seed.prepare(mode, configure, kind=Session) as app:
                if mode == 'pause':
                    row = app.state(lambda s: not s['route'] and not s['web'] and not s['loading'], 12)
                    assert not origin.events and not fixed.events
                else:
                    row = app.state(lambda s: s['route'] and s['doc'] and s['web'] and not s['loading'], 25)
                    seen, blocked = (fixed, origin) if mode == 'fixed' else (origin, fixed)
                    wait(lambda: seen.count('owner:' + seen.zone), 8)
                    assert not blocked.events
                route = row['network']['routes'][0]
                assert route['system'] == (mode == 'legacy')
                if mode in ('direct','fixed'):
                    assert route['proxied'] == (mode == 'fixed')
                app.report('verified', mode=mode, system=route['system'], proxied=route['proxied'])
            state = record(app.root/'library.sqlite3')
            env = state['environments'][0]
            if mode == 'legacy':
                assert env['binding']['choice'] == 'System' and env['proxy'] == ''
            if mode == 'direct':
                assert env['binding']['choice'] == 'Direct' and env['binding']['direct_selected']


        # A test-only, profile-scoped source drives the same Windows watcher.
        def initial(state):
            add_tabs(state, [origin.url + '/first'])

        app = seed.prepare('changes', initial, kind=Session, args=['--qa-system-proxy'])
        fixture = app.root / 'qa-system-proxy.txt'

        def change(value):
            staging = fixture.with_suffix('.tmp')
            staging.write_text(value, encoding='utf8')
            staging.replace(fixture)

        def active(row, revision, enabled):
            route = row['network']['routes'][0]
            return (route['system'] and route['ready'] and route['revision'] > revision
                    and route['proxied'] == enabled)

        change(fixed.proxy + '\n127.*;localhost;<local>')
        origin.events.clear()
        fixed.events.clear()
        with app:
            row = app.state(lambda s: active(s, 0, True) and s['doc'] and not s['loading'], 25)
            wait(lambda: origin.count('owner:ALPHA'), 10)
            assert not fixed.events
            rev = row['network']['routes'][0]['revision']
            change('off')
            row = app.state(lambda s: active(s, rev, False), 14)
            rev = row['network']['routes'][0]['revision']
            change(fixed.proxy + '\n<-loopback>')
            row = app.state(lambda s: active(s, rev, True), 14)
            rev = row['network']['routes'][0]['revision']
            # A route change must retain the same site's existing cookie.
            # Check which server received the document, independently of it.
            app.click('Tool(Reload)')
            wait(lambda: any(e['path'] == '/first' and e['account'] == 'who=ALPHA' for e in fixed.events), 15)
            change('127.0.0.1:0')
            row = app.state(lambda s: s['network']['routes'][0]['fault'] and not s['route'], 14)
            assert row['network']['routes'][0]['revision'] > rev
            before = len(origin.events)
            change('off')
            app.state(lambda s: active(s, rev, False), 14)
            app.report('changed', verified=True, origin_before_recovery=before)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--src', required=True)
    parser.add_argument('--id', required=True)
    args = parser.parse_args()
    run(args.src, TMP / args.id)
