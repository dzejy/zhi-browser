"""Real signed Bitwarden/Muse CRXs, disposable profile only, no account or form data.
The store cache is input, never an authorization. Only the app can write grants.
Use an isolated non-input desktop and a matching staged/installed build.
"""
import argparse, ctypes as C, ctypes.wintypes as W, json, shutil, time, zipfile
from pathlib import Path
from installed import Client, Site, TMP, view, find, tool, wait, surface, submit, saved, correct
from window import capture, require_desktop, u, winlist

PRODUCTS = [
    ('Bitwarden', 'Bitwarden', 'nngceckbapebfimnlniiiahkandclblb'),
    ('Meta Muse', 'Muse', 'jnakhhjmpmoohbjgfccbccfoifnmbdjd'),
]
CALLBACK = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
u.IsChild.argtypes = [W.HWND, W.HWND]
u.GetDlgCtrlID.argtypes = [W.HWND]
u.GetDlgCtrlID.restype = C.c_int
u.GetWindowTextW.argtypes = [W.HWND, W.LPWSTR, C.c_int]
u.EnumChildWindows.argtypes = [W.HWND, CALLBACK, W.LPARAM]
u.IsWindowVisible.argtypes = [W.HWND]
u.GetWindowRect.argtypes = [W.HWND, C.POINTER(W.RECT)]

def header(app, title):
    result = []
    @CALLBACK
    def collect(h, _):
        if u.IsWindowVisible(h) and u.GetDlgCtrlID(h) == 1997 and app.owns(h):
            name = C.create_unicode_buffer(120)
            u.GetWindowTextW(h, name, len(name))
            if title in name.value:
                result.append(h)
        return True
    u.EnumChildWindows(app.hwnd, collect, 0)
    return result[0] if len(result) == 1 else None

def seek(app, label):
    for _ in range(14):
        items = view(app)
        for item in items:
            if (label in item['name'] and item['id'].startswith('zhi.action.2.')
                    and item['enabled'] and not item['off'] and item['r'][3] >= 18):
                app.operate(item)
                return
        close = find(items, 'zhi.dismiss.2')
        if not close:
            break
        x, y = app.point_for(close)
        app.wheel(x - 48, y + 94, -2, pause=.26)
    app.save_access('missing')
    raise AssertionError('missing action ' + label)

def details(app, title):
    tool(app, 'Extensions')
    if any(n['id'].startswith('zhi.action.2.') and '返回' in n['name'] for n in view(app)):
        seek(app, '返回')
    seek(app, title)

def leave(app):
    seek(app, '返回')
    app.clear()
    app.no_dialog()

def check_login_entry(app, owner, h, service):
    # Only for a brand new, disposable, logged-out QA profile at 1440x920.
    # No keys, passwords or third-party page contents are collected.
    dpi = u.GetDpiForWindow(app.hwnd)/96
    box = W.RECT()
    assert u.GetWindowRect(h, C.byref(box))
    # The header belongs to Zhi and can appear several seconds before the
    # signed extension paints. Wait for the logged-out page's blue action,
    # not just an empty child HWND. Check only a small window-relative strip
    # on the synthetic profile. Never read any account or editable content.
    def painted(y_offset, half_width):
        require_desktop(hwnd=app.hwnd)
        assert app.owns(h) and header(app,service)==h and u.IsChild(owner,h)
        rect=W.RECT()
        assert u.GetWindowRect(app.hwnd,C.byref(rect))
        image=capture.grab(app.hwnd)
        assert image.size==(rect.right-rect.left,rect.bottom-rect.top)
        mid=(box.left+box.right)//2-rect.left
        y=round(box.bottom-rect.top+y_offset*dpi)
        radius=round(half_width*dpi)
        strip=image.crop((mid-radius,y-round(7*dpi),mid+radius,y+round(7*dpi)))
        ready=sum(b>=195 and b>=r+75 and g>=100 for r,g,b in strip.get_flattened_data())
        if ready > strip.width*strip.height*.45:
            return True
        time.sleep(.4)
        return False
    welcome=(357,100) if service=='Bitwarden' else (502,19)
    wait(lambda:painted(*welcome),30,'painted login action '+service)
    app.shot('login-ready-'+service)
    pos = W.POINT((box.left+box.right)//2, box.bottom)
    assert u.ScreenToClient(app.hwnd,C.byref(pos))
    child,x,y = app.child_at(pos.x/dpi, pos.y/dpi+(410 if service=='Bitwarden' else 502))
    assert child not in (app.hwnd,h) and u.IsChild(owner,child)
    coord = (x&65535)|((y&65535)<<16)
    before = {hw for hw,_,_ in winlist(app.proc.pid)}
    for msg in (512,513,514):
        app.msg(msg,int(msg==513),coord,child)
    if service == 'Muse':
        wait(lambda: any(hw not in before and cls.startswith('Chrome_WidgetWin')
                        for hw,cls,_ in winlist(app.proc.pid)),15,'Muse sign-in window')
    else:
        wait(lambda:painted(270,100),15,'Bitwarden email step')
        app.shot('check-Bitwarden-sign-in')
    app.report('sign-in-entry',product=service)

def run(args):
    folder = args.run.resolve()
    assert folder.is_relative_to(TMP.resolve()) and folder != TMP.resolve()
    folder.mkdir()
    root = folder/'profile'/'Default'/'Services'
    client = Client(args.src, folder)
    client.uia_timeout = 35  # Allow initial UIA discovery of Chrome's child hierarchy.
    def grant(key):
        return root/'Native'/key/'enabled-v1.json'
    def check_exit():
        assert client.proc.returncode == 0, client.proc.returncode
    for _, _, key in PRODUCTS:
        if args.store:
            continue
        crx = args.catalogue/(key+'.crx')
        with zipfile.ZipFile(crx) as z:
            version = json.loads(z.read('manifest.json'))['version']
        assert version.isascii() and all(part.isdigit() for part in version.split('.'))
        packages = root/'1'/key/'Packages'
        packages.mkdir(parents=True)
        shutil.copyfile(crx, packages/(version+'.crx'))
        assert not grant(key).exists()
    with client as app:
        app.item('zhi.field.address', timeout=30)
        app.resize(1440, 920)
        for title, short, key in PRODUCTS:
            details(app, title)
            assert not grant(key).exists()
            action = '从官方商店获取或更新' if args.store else '核验并启用本机包'
            seek(app, action)
            app.shot('consent-'+short)
            seek(app, '取消')
            assert not grant(key).exists()
            seek(app, action)
            seek(app, '同意并获取签名包，启用普通标签' if args.store else '同意并启用本机签名包')
            wait(lambda: grant(key).is_file(), 110 if args.store else 45, 'approval ' + title)
            record = json.loads(grant(key).read_text('utf8'))
            assert record['id'] == key
            app.report('approved', product=short, version=record['version'])
            leave(app)
    check_exit()
    import flows
    flows.PAGE = flows.PAGE.replace('<input id="ordinary"',
        '<form onsubmit="return false"><input autocomplete="username" placeholder="QA Username">'
        '<input type="password" autocomplete="current-password" placeholder="QA Password"></form>'
        '<input id="ordinary"', 1)
    with Site('ALPHA') as site:
        client.args = client.args[:2]+[site.url+'/first']
        with client as app:
            app.item('zhi.field.address',timeout=50)
            app.resize(1440,920)
            correct(site)
            wait(lambda:surface(app), 10)
            time.sleep(3)
            app.shot('ordinary')
            for title, short, key in PRODUCTS:
                state = saved(app, lambda s: True, 'prior tabs')
                before = [(t['id'], t['url']) for t in state['tabs']]
                parent = surface(app)
                details(app, title)
                app.shot('ready-'+short)
                seek(app, '在当前标签打开 '+short)
                app.no_dialog()
                h = wait(lambda: header(app, short), 12, 'in-tab header '+short)
                time.sleep(7)
                app.shot('panel-'+short)
                assert parent == surface(app)
                assert header(app, short) == h and u.IsChild(parent, h)
                assert [(t['id'],t['url']) for t in saved(app,lambda s: True,'same tab')['tabs']] == before
                app.report('in-tab',product=short,owner=parent,header=h)
                if args.login_entry:
                    check_login_entry(app,parent,h,short)
                app.resize(1210,810)
                assert header(app,short) == h
                if short == 'Bitwarden':
                    app.msg(245,0,0,h)
                    wait(lambda:not header(app,short), 6,'header close')
                else:
                    app.operate('zhi.tab-new.0')
                    wait(lambda:not header(app,short), 6,'switch hides pane')
                    submit(app,site.url+'/second')
                    correct(site,1)
                app.resize(1440,920)
            for title, short, key in PRODUCTS:
                details(app,title)
                seek(app,'禁用普通标签扩展')
                wait(lambda: not grant(key).exists(), 8,'revoked')
                leave(app)
            app.report('revoked',count=2)
        check_exit()
        client.args = client.args[:2]
        with client as app:
            app.item('zhi.field.address',timeout=40)
            app.resize(1440,920)
            for title,short,key in PRODUCTS:
                details(app,title)
                items = view(app)
                assert not any('在当前标签打开 '+short in x['name'] for x in items)
                assert not grant(key).exists()
                app.shot('disabled-'+short)
                leave(app)
        check_exit()
    print('PASS signed packages, user consent, in-tab UI, resize, switching, revocation and restart',flush=True)

if __name__ == '__main__':
    p=argparse.ArgumentParser()
    origin=p.add_mutually_exclusive_group(required=True)
    origin.add_argument('--store',action='store_true')
    origin.add_argument('--catalogue',type=Path)
    p.add_argument('--login-entry',action='store_true')
    for name in ('src','run'):
        p.add_argument('--'+name,required=True,type=Path)
    run(p.parse_args())
