"""Check the two title-bar launchers on real signed CRXs without signing in.

Uses a new temporary profile, an HTTP loopback fixture and window-scoped clicks.
The app must verify both CRXs and write the grants itself.
"""
import argparse
import json
import shutil
import tempfile
import time
import zipfile
from pathlib import Path

from installed import (Client, Site, TMP, correct, find, saved, submit, surface,
                       switch_style, u, view, wait)
from native_extensions import PRODUCTS, details, header, leave, seek


BUTTONS = {'Bitwarden': 'zhi.extension-bitwarden.0', 'Muse': 'zhi.extension-muse.0'}


def enable(client, catalogue, products=PRODUCTS):
    services = client.root / 'Services'
    for _, _, key in products:
        source = catalogue / (key + '.crx')
        with zipfile.ZipFile(source) as archive:
            version = json.loads(archive.read('manifest.json'))['version']
        assert version.isascii() and all(part.isdigit() for part in version.split('.'))
        packages = services / '1' / key / 'Packages'
        packages.mkdir(parents=True)
        shutil.copyfile(source, packages / (version + '.crx'))
    with client as app:
        app.item('zhi.field.address', timeout=30)
        app.resize(1440, 920)
        for title, short, key in products:
            grant = services / 'Native' / key / 'enabled-v1.json'
            assert not grant.exists()
            details(app, title)
            seek(app, '核验并启用本机包')
            seek(app, '同意并启用本机签名包')
            wait(grant.is_file, 45, 'approval ' + title)
            record = json.loads(grant.read_text('utf8'))
            assert record['id'] == key
            app.report('approved', product=short, version=record['version'])
            leave(app)


def placement(app, label, wide):
    items = app.save_access(label)
    first, second = [find(items, key) for key in BUTTONS.values()]
    assert first and second, ('missing title-bar launchers', label)
    x, y, w, h = first['r']
    xx, yy, ww, hh = second['r']
    assert x + w <= xx + 1 and abs(y + h/2 - yy - hh/2) <= 2, (first, second)
    anchor = next((n for key in ('Private', 'Light', 'Theme', 'Extensions', 'Settings', 'Menu')
                   if (n := find(items, 'zhi.tool.' + key + '.0'))), None)
    assert anchor, 'no other title-bar control'
    rx, ry, _, rh = anchor['r']
    assert xx + ww <= rx + 1 and ry <= yy + hh/2 <= ry + rh, (second, anchor)
    if wide:
        assert find(items, 'zhi.tool.Private.0') or find(items, 'zhi.tool.Theme.0')
    app.report('placement', layout=label, buttons=[first['r'],second['r']], anchor=anchor['id'])


def closed(app):
    wait(lambda: all(not header(app, name) for name in BUTTONS), 8, 'closed extension sidebar')


def exercise(app, site, style, url):
    switch_style(app, style)
    state = saved(app, lambda s: any(t['url'] == url for t in s['tabs']), 'fixture document')
    current = next(t['id'] for t in state['tabs'] if t['url'] == url)
    tab = f'zhi.tab.{current}.0'
    before = [(t['id'], t['url']) for t in state['tabs']]
    host = wait(lambda: surface(app), 12, 'current CEF surface')
    loads = site.count('owner:')

    def check_page():
        app.no_dialog()
        app.item(tab, where=lambda item: item['selected'] == 1)
        assert surface(app) == host, 'web host replaced'
        now = saved(app, lambda s: True, 'tab identity')
        assert [(t['id'], t['url']) for t in now['tabs']] == before
        assert site.count('owner:') == loads, 'toolbar caused a reload'
        assert not site.count('click:'), 'click leaked through to page'

    def click(product, show, shot=None):
        app.operate(BUTTONS[product])
        if show:
            h = wait(lambda: header(app, product), 10, 'embedded ' + product)
            assert u.IsChild(host, h) and header(app, '') == h, 'unexpected sidebar owner or count'
        else:
            closed(app)
        check_page()
        if shot:
            time.sleep(1.5)
            app.shot(style + '-' + shot)
        if show:
            assert header(app, product) == h
        app.report('toolbar', style=style, product=product, opened=show, tab=current)

    placement(app, style + '-wide', True)
    app.shot(style + '-wide')
    click('Bitwarden', True, 'bitwarden')
    click('Bitwarden', False)
    click('Muse', True, 'muse')
    click('Bitwarden', True)
    click('Muse', True)
    click('Muse', False)
    app.resize(980, 780)
    placement(app, style + '-narrow', False)
    click('Bitwarden', True, 'narrow-bitwarden')
    click('Muse', True, 'narrow-muse')
    app.resize(1440, 920)
    assert header(app, 'Muse')
    app.operate('zhi.tab-new.0')
    closed(app)
    submit(app, site.url + '/next-' + style)
    correct(site, loads)
    app.operate(tab)
    app.item(tab, where=lambda item: item['selected'] == 1)
    closed(app)
    assert wait(lambda: surface(app), 10) == host
    app.report('switch-back', style=style, tab=current)


def home(src, folder):
    # A new native homepage must not need a web tab to initialize its route.
    with Client(src, folder) as app:
        app.uia_timeout = 35
        app.item('zhi.field.address', timeout=45)
        app.resize(1320, 840)
        app.item('zhi.field.home')
        for product in ('Bitwarden', 'Muse'):
            app.operate(BUTTONS[product])
            h = wait(lambda: header(app, product), 12, 'home ' + product)
            assert header(app, '') == h and u.IsChild(app.hwnd, h)
            time.sleep(2)
            assert header(app, product) == h
            app.shot('home-' + product)
            app.report('home-open', product=product)
        app.resize(980, 780)
        assert header(app, 'Muse') == h
        app.msg(245, 0, 0, h)
        closed(app)
        app.operate(BUTTONS['Bitwarden'])
        wait(lambda: header(app, 'Bitwarden'), 8, 'reopen on home')
        app.operate('zhi.tab-new.0')
        closed(app)
        app.item('zhi.field.home')
        app.report('home-switch')


def run(args):
    if args.run:
        folder = args.run.resolve()
        assert folder != TMP.resolve() and folder.is_relative_to(TMP.resolve())
        folder.mkdir()
    else:
        folder = Path(tempfile.mkdtemp(prefix='extension-toolbar-', dir=TMP))
    client = Client(args.src, folder)
    client.uia_timeout = 35
    enable(client, args.catalogue)
    home(args.src, folder)
    with Site('ALPHA') as site:
        url = site.url + '/first'
        with Client(args.src, folder, args=[url]) as app:
            app.uia_timeout = 35
            app.item('zhi.field.address', timeout=45)
            app.resize(1440, 920)
            correct(site)
            for style in ('Lumen', 'Elegant'):
                exercise(app, site, style, url)
    print('PASS installed extension toolbar, home, toggles, swap, resize, switching, both styles', folder)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--src', required=True, type=Path)
    parser.add_argument('--run', type=Path)
    parser.add_argument('--catalogue', type=Path, default=TMP / 'b3catalog')
    run(parser.parse_args())
