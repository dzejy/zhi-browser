"""Exercise title-bar restore and minimize on a disposable background window."""
import argparse
from pathlib import Path

from accessible import Client, C, W, u, wait
from desktop_guard import DesktopBlocked, require_desktop

u.IsZoomed.argtypes = u.IsIconic.argtypes = [W.HWND]
SW_SHOWNOACTIVATE = 4


def check(app):
    h = app.hwnd

    def placement():
        if not app.owns(h) or require_desktop(hwnd=h) != 'background':
            raise DesktopBlocked('Lost the isolated test window')
        r = W.RECT()
        assert u.GetWindowRect(h, C.byref(r))
        return bool(u.IsZoomed(h)), bool(u.IsIconic(h)), (r.left, r.top, r.right, r.bottom)

    def toggle(maximize):
        app.operate('zhi.maximize.0')
        wait(lambda: placement()[:2] == (maximize, False), 5,
             'maximize' if maximize else 'restore from maximized')
        app.report('maximized' if maximize else 'restored', rect=placement()[2])

    app.item('zhi.maximize.0', timeout=24)
    if placement()[0]:  # Release builds start maximized, passive QA builds do not.
        toggle(False)
    for w, hgt in ((896, 592), (630, 450)):
        app.resize(w, hgt)
        before = placement()[2]
        toggle(True)
        assert placement()[2] != before
        toggle(False)
        wait(lambda: placement()[2] == before, 5, 'restore previous bounds')
    app.operate('zhi.minimize.0')
    wait(lambda: placement()[1], 5, 'minimize')
    assert u.ShowWindowAsync(h, SW_SHOWNOACTIVATE)
    wait(lambda: placement() == (False, False, before), 5, 'restore from minimized')
    app.item('zhi.maximize.0')
    app.report('restored-from-minimized', rect=before)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--src', type=Path, required=True)
    parser.add_argument('--run', type=Path, required=True)
    args = parser.parse_args()
    if require_desktop() != 'background':
        raise DesktopBlocked('An isolated desktop is required')
    with Client(args.src, args.run, args=['--mute-audio']) as app:
        check(app)
