"""Audit T33 and temporary route expiry with synthetic session signals.
No power/session API calls. Only the private ZhiBrowser5.Session of our own
copy receives messages. The page sends a canary only to a same-origin loopback
server. A shortened lease is placed into the disposable DB while closed.
"""
from pathlib import Path
import argparse
import hashlib
import json
import sqlite3
import sys
import time

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT/'native/qa'))
from lifetime import Check, Site, state_json, tab_ready, wait

PAGE = b"""<!doctype html><meta charset="utf-8"><title>SESSION-CANARY</title>
<p>QA / lock and temporary route expiry</p>
<script>
let n=0;
setInterval(()=>fetch('/event?q=canary-'+ ++n, {cache:'no-store'})
 .catch(()=>{}),125);
</script>"""


def baseline(app, site):
    app.resize(1400, 850)
    app.ready(True)
    session = tab_ready(app)['session']
    assert session['registered'] and session['interactive']
    app.watch = session['watch']
    before = site.count('canary-')
    wait(lambda: site.count('canary-') >= before+4)
    assert app.state()['busy_tasks'] == 0


def lock_check(app, site, keep):
    if keep:
        app.settings()
        app.nav('Life(WhenLocked(true))')
        wait(lambda: state_json(app)['prefs']['continue_downloads_on_lock'])
        app.clear_layers()
    assert bool(state_json(app)['prefs']['continue_downloads_on_lock']) == keep
    assert app.state()['busy_tasks'] == 0
    app.signal(0x2b1, 7)
    try:
        locked = app.state(lambda s:s['session']['locked'] and not s['session']['interactive'])
        assert not locked['grants']
        # Exclude any requests dispatched before the session event.
        time.sleep(1.1)
        before = site.count('canary-')
        time.sleep(2.1)
        count = site.count('canary-') - before
        app.report('canary-locked', keep=keep, requests=count, jobs=locked['busy_tasks'],
                   offline=locked['session']['offline'], route=locked['route'])
    finally:
        app.signal(0x2b1, 8)
    app.state(lambda s:s['session']['interactive'] and s['route'], 12)
    before = site.count('canary-')
    wait(lambda: site.count('canary-') > before, 8)
    return count


def short_lease(app):
    assert app.proc.poll() == 0
    db = sqlite3.connect(app.root/'library.sqlite3', timeout=2)
    try:
        with db:
            s = json.loads(db.execute('SELECT state_json FROM profile WHERE singleton=1').fetchone()[0])
            assert len(s['environments']) == 1
            binding = s['environments'][0]['binding']
            assert binding['choice'] == 'System' and not binding['previous']
            end = int(time.time()*1000)+9000
            binding.update(previous='Pause', temporary_until=end)
            s['prefs']['continue_downloads_on_lock'] = False
            data = json.dumps(s, ensure_ascii=False)
            db.execute('UPDATE profile SET state_json=?,sha256=?,state_revision=state_revision+1 WHERE singleton=1',
                       (data, hashlib.sha256(data.encode('utf-8')).hexdigest()))
            return end
    finally:
        db.close()


def expiry_check(app, site, end):
    baseline(app, site)
    assert int(time.time()*1000)+1200 < end, 'lease too short for this test machine'
    app.signal(0x218, 4)
    try:
        app.state(lambda s:s['session']['sleep'] and s['session']['offline'] and not s['route'])
        time.sleep(max(0, end/1000+.45-time.time()))
        before = site.count('canary-')
    finally:
        app.signal(0x218, 18)
    app.state(lambda s:s['session']['interactive'])
    time.sleep(2.5)
    count = site.count('canary-') - before
    route = app.state()['route']
    wait(lambda: state_json(app)['environments'][0]['binding']['choice']=='Pause', 6)
    app.report('canary-expired', requests=count, route=route, previous='Pause')
    return count or int(bool(route))


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument('--src', type=Path, required=True)
    cli.add_argument('--run', type=Path, required=True)
    args = cli.parse_args()
    assert not args.run.exists() and args.run.resolve().is_relative_to((ROOT/'tmp/v5').resolve())
    with Site('ALPHA') as site:
        site.files = {'/heartbeat': (PAGE, 'text/html; charset=utf-8')}
        with Check(args.src, args.run, args=[site.url+'/heartbeat']) as app:
            baseline(app, site)
            counts = {'default_locked':lock_check(app, site, False),
                      'allow_downloads_no_jobs':lock_check(app, site, True)}
        end = short_lease(app)
        with Check(args.src, args.run, args=[site.url+'/heartbeat']) as app:
            counts['expired_during_sleep'] = expiry_check(app, site, end)
        assert not site.blocked
        (args.run/'canary.json').write_text(json.dumps(counts, indent=2), encoding='utf-8')
        assert not any(counts.values()), counts


if __name__ == '__main__':
    main()
