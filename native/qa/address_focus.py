"""Check where the first text after an address-bar click actually goes.

Use only the test window, a fresh synthetic profile and a loopback engine.
WM_CHAR is the text-delivery path, not a physical keyboard or system IME test.
"""
import argparse
from pathlib import Path
import time
from desktop_guard import require_desktop
from fixture import Seed
from flows import Site
from accessible import u, wait


def check(src, run):
    if require_desktop() != 'background':
        raise RuntimeError('A dedicated non-input desktop is required')
    seed = Seed(src, run)
    failures = []
    with Site('ALPHA') as site:
        def configure(state):
            state['prefs'].update(system=False, engine=6, engines=[
                {'name': '本机测试', 'url': site.url + '/find?q=%s'}])

        for index, (origin, delay, edge) in enumerate([
                ('home', .22, False), ('search', .22, True),
                ('search', 0, False), ('home', 0, True)]):
            with seed.prepare('click-' + str(index), configure) as app:
                app.item('zhi.field.address', timeout=24)
                app.resize(1440, 875)
                app.operate('zhi.field.' + origin)
                node = app.item('zhi.field.address')
                x, y = app.point_for(node)
                if edge:
                    x += node['r'][2] * 48 / u.GetDpiForWindow(app.hwnd) - 3
                assert app.owns(app.hwnd) and require_desktop(hwnd=app.hwnd) == 'background'
                expected = '快查' + str(index) + 'zhitest'
                start = len(site.events)
                app.click_at(x, y, pause=delay)
                app.type(expected)
                app.key('enter')
                def received():
                    return next((e for e in site.events[start:] if e['path'] == '/find'), None)
                try:
                    request = wait(received, 5, 'address submission')
                except TimeoutError:
                    request = None
                actual = request['q'] if request else ''
                ok = actual == expected
                app.report('address-input', prior=origin, delay=delay, edge=edge,
                           expected=len(expected), received=len(actual), exact=ok)
                if not ok:
                    app.shot('miss')
                    failures.append(index)
                time.sleep(.12)
                if index == 3 and ok:
                    # Queue a real child click immediately before the next
                    # address click so its delayed CEF focus notice can race.
                    for turn, pause in enumerate((0, .005, .025)):
                        wait(lambda: site.count('owner:ALPHA') > turn, 12, 'loopback page')
                        x, y = app.point_for(app.item('zhi.field.address'))
                        child, a, b = app.child_at(360, 340)
                        assert child != app.hwnd and app.owns(child)
                        start = len(site.events)
                        pos = (a & 0xffff) | ((b & 0xffff) << 16)
                        for msg, state in [(512, 0), (513, 1), (514, 0)]:
                            app.msg(msg, state, pos, child)
                        if pause:
                            time.sleep(pause)
                        app.click_at(x, y, pause=0)
                        query = '页面返回zhitest' + str(turn)
                        app.type(query)
                        app.key('enter')
                        wait(lambda: site.count('click') > turn, 6, 'page received child click')
                        request = wait(received, 6, 'type after CEF child click')
                        assert request['q'] == query
                        app.report('page-to-address', delay=pause, exact=True)
                    app.operate('zhi.tab-new')
                    app.item('zhi.field.home', timeout=8)
                    app.operate('zhi.field.search')
                    x, y = app.point_for(app.item('zhi.field.address'))
                    start = len(site.events)
                    app.click_at(x, y, pause=0)
                    app.type('新标签zhitest')
                    app.key('enter')
                    request = wait(received, 6, 'type in new tab')
                    assert request['q'] == '新标签zhitest'
                    app.report('new-tab-address', exact=True)
    assert not failures, failures


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--src', type=Path, required=True)
    parser.add_argument('--run', type=Path, required=True)
    args = parser.parse_args()
    check(args.src, args.run)
