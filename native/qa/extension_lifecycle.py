"""Exercise the web accessibility tree and normal shutdown with verified CRXs.

Always create an empty profile. Never use real credentials or the input desktop.
Run from a disposable QA job, with --src <runtime> --run <empty evidence folder>.
"""
import argparse
import time
from pathlib import Path

from accessible import snapshot
from desktop_guard import require_desktop
from extension_toolbar import BUTTONS, PRODUCTS, closed, enable, header
from installed import Client, Site, TMP, correct, find, u, view, wait


class TimedClient(Client):
    uia_timeout = 35

    def close(self):
        if not self.proc or not self.hwnd or not self.owns(self.hwnd):
            return super().close()
        require_desktop(hwnd=self.hwnd)
        start = time.monotonic()
        self.msg(16, h=self.hwnd)
        hidden = None
        try:
            # Leave a slow exit observable beyond the normal 9 s test deadline.
            while self.proc.poll() is None and time.monotonic() - start < 20:
                if hidden is None and (not self.owns(self.hwnd) or not u.IsWindowVisible(self.hwnd)):
                    hidden = round(time.monotonic() - start, 3)
                time.sleep(.04)
            elapsed = round(time.monotonic() - start, 3)
            self.report('close-timing', seconds=elapsed, hidden=hidden, code=self.proc.poll())
            assert self.proc.poll() == 0 and elapsed <= 9, (elapsed, self.proc.poll())
        finally:
            super().close()


def exercise(src, out, catalogue, mode, delayed):
    require_desktop()
    if not __debug__ or out.resolve() != out or not out.is_relative_to(TMP) or out == TMP:
        raise ValueError('Expected a new QA evidence directory under tmp/v5')
    out.mkdir(exist_ok=True)
    if any(out.iterdir()):
        raise ValueError('Refusing to reuse a test profile')
    products = {'both': PRODUCTS, 'bitwarden': PRODUCTS[:1], 'muse': PRODUCTS[1:], 'none': []}[mode]
    enable(TimedClient(src, out), catalogue, products)
    with Site('ALPHA') as site:
        with TimedClient(src, out, args=[site.url + '/first']) as app:
            correct(site)
            app.resize(1440, 920)
            # Include delayed UIA discovery, after Chromium has attached its child.
            if delayed:
                time.sleep(5)
            documents = 0
            for step in range(8):
                require_desktop(hwnd=app.hwnd)
                tree = snapshot(app)
                assert find(tree['nodes'], 'zhi.field.address')
                documents = max(documents, tree['documents'])
                app.report('web-uia', step=step, mode=mode, documents=tree['documents'])
                time.sleep(.35)
            assert documents, 'web document missing from Windows accessibility tree'
            for turn in range(2):
                for _, name, _ in products:
                    app.operate(BUTTONS[name])
                    h = wait(lambda: header(app, name), 12, 'panel ' + name)
                    assert u.IsChild(app.hwnd, h) and header(app, '') == h
                    assert find(view(app), 'zhi.field.address')
                    app.report('extension-visible', product=name, turn=turn)
                    if not turn:
                        app.operate(BUTTONS[name])
                        closed(app)
            assert site.count('owner:') == 1 and not site.count('click:') and not site.blocked
            # The final close intentionally leaves the last panel open.


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--src', required=True, type=Path)
    parser.add_argument('--run', required=True, type=Path)
    parser.add_argument('--catalogue', type=Path, default=TMP / 'b3catalog')
    parser.add_argument('--mode', choices=['both', 'bitwarden', 'muse', 'none'], default='both')
    parser.add_argument('--delayed', action='store_true')
    args = parser.parse_args()
    exercise(args.src, args.run.absolute(), args.catalogue, args.mode, args.delayed)
