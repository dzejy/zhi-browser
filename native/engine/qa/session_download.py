"""Lock one isolated QA session with a real authorized download and a web
canary. A second scenario simulates sleep during lock. The app receives
synthetic signals only at its private test HWND. No system session changes.
"""
from pathlib import Path
import argparse
import hashlib
import time

from session_routes import Check, Site, PAGE, baseline, state_json, wait
from lifetime import Origin, SHA, tool
from qa_cleanup import make_scratch


def check(app, web, download, sleep):
    baseline(app, web)
    app.settings()
    app.nav('Life(WhenLocked(true))')
    wait(lambda: state_json(app)['prefs']['continue_downloads_on_lock'])
    app.clear_layers()
    directory = app.folder/'files'
    make_scratch(directory)
    dest = directory/'验证下载.bin'
    tool(app, 'Downloads')
    app.nav('Transfer(Page(Downloads(New)))')
    app.enter(1, download.url+'/sample.bin')
    app.enter(2, dest.name)
    app.enter(3, str(directory))
    app.nav('Transfer(Download(Preview))')
    assert not download.events
    download.resume.clear()
    try:
        app.nav('Transfer(Download(Start))')
        app.job('Running')
        wait(lambda: app.jobs()[1]['received'] > 0, 10)
        app.clear_layers()
        app.state(lambda s:s['busy_tasks']>0)
        before = web.count('canary-')
        wait(lambda:web.count('canary-') >= before+3, 6)
        app.signal(0x2b1, 7)
        try:
            locked = app.state(lambda s:s['session']['locked'] and s['session']['offline'])
            assert not locked['route'] and not locked['grants'] and not locked['session']['interactive']
            time.sleep(.9)
            start = web.count('canary-')
            status = app.job('Running',timeout=4)
            if sleep:
                app.signal(0x218, 4)
                app.state(lambda s:s['session']['sleep'] and s['session']['locked'])
                app.job('Paused',timeout=8)
                download.resume.set()
                time.sleep(1.1)
                assert not dest.exists()
            else:
                download.resume.set()
                finished = app.job('Completed')
                assert finished['received'] > status['received']
                assert finished['sha256'] == SHA and hashlib.sha256(dest.read_bytes()).hexdigest()==SHA
            count = web.count('canary-') - start
            row = app.state()
            app.report('download-under-lock', sleep=sleep, requests=count, file=dest.exists(),
                       doc=row['doc'], phase=app.jobs()[1]['phase'], busy=row['busy_tasks'])
            assert not count and not row['route'] and row['session']['locked']
        finally:
            app.signal(0x2b1, 8)
            if sleep:
                # The half-return does not necessarily invalidate the window
                # since it is still offline. Force a fresh trace from our HWND.
                try:
                    app.resize(1398,850)
                    app.state(lambda s:s['session']['sleep'] and not s['session']['locked']
                              and s['session']['offline'] and not s['route'])
                finally:
                    app.signal(0x218, 18)
        resumed = app.state(lambda s:s['session']['interactive'] and s['route'])
        assert not resumed['grants']
        start = web.count('canary-')
        wait(lambda:web.count('canary-')>=start+2, 6)
        app.shot('01-resumed')
        if sleep:
            app.job('Paused',timeout=3)
            tool(app, 'Downloads')
            app.nav('Transfer(Page(Downloads(List)))')
            app.nav('Transfer(Page(Downloads(Item(1))))')
            app.nav('Transfer(Download(Apply(1, Resume)))')
            if app.has('Transfer(Download(Confirm))'):
                app.nav('Transfer(Download(Confirm))')
            app.job('Completed')
        assert not download.gate_failed.is_set()
        assert not any(e['login'] for e in download.events)
        assert not web.blocked and hashlib.sha256(dest.read_bytes()).hexdigest()==SHA
        app.report('verified-transfer', sha256=SHA, reopened=sleep,
                   requests=len(download.events), logged_in=False)
    finally:
        download.resume.set()


def main():
    cli=argparse.ArgumentParser()
    cli.add_argument('--src',type=Path,required=True)
    cli.add_argument('--run',type=Path,required=True)
    cli.add_argument('--sleep',action='store_true')
    args=cli.parse_args()
    root=Path(__file__).resolve().parents[3]
    assert not args.run.exists() and args.run.resolve().is_relative_to((root/'tmp/v5').resolve())
    with Site('ALPHA') as web, Origin() as download:
        web.files={'/heartbeat':(PAGE,'text/html; charset=utf-8')}
        with Check(args.src,args.run,args=[web.url+'/heartbeat']) as app:
            check(app,web,download,args.sleep)


if __name__=='__main__':
    main()
