"""Measure public playback through an isolated, muted MediaQa build.

Only the named public pages are visited. Each has a fresh job and profile.
Successful playback requires the requested tab, a matching page title and
progress in both media time and the frame counter on that tab. Inspect the
corresponding window capture for site-specific interstitials or prerolls.
"""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import sys
import time
from urllib.parse import parse_qs, urlsplit

from desktop_guard import require_desktop
import qa_cleanup

ROOT = Path(__file__).resolve().parents[2]
TMP = ROOT / 'tmp/v5'
sys.path.insert(0, str(ROOT / 'native/data/qa'))
import owned

SITES = {
    'bilibili': ('https://www.bilibili.com/video/BV1E5UTzoEoC/', '齐天大圣'),
    'cctv': ('https://tv.cctv.com/2026/05/04/VIDEch9mk94YMqx1JJIhPXHQ260504.shtml', '新安江'),
    'youtube': ('https://www.youtube.com/watch?v=jNQXAC9IVRw', 'Me at the zoo'),
    'haokan': ('https://haokan.baidu.com/v?vid=17522079673275690750', '嘉陵江日出及云海'),
}


def guarded(src):
    if not __debug__ or require_desktop() != 'background' or os.environ.get('ZHI_QA_KEEP_TEMP') == '1':
        raise RuntimeError('Requires a disposable non-input desktop and profile')
    if src != src.resolve() or not src.is_relative_to(TMP) or src == TMP:
        raise ValueError('Expected an isolated MediaQa build under tmp/v5')
    dll = src / 'zhi5.dll'
    if dll.resolve() != dll or (src / 'zhi5.exe').resolve() != src / 'zhi5.exe':
        raise ValueError('Unexpected build link')
    bridge = dll.read_bytes()
    for text in ('media-qa.ndjson', 'mute-audio'):
        if not any(text.encode(codec) in bridge for codec in ('utf8', 'utf-16le')):
            raise RuntimeError('Missing muted MediaQa bridge. Refusing a public page launch.')
    return hashlib.sha256(bridge).hexdigest()


def matches(tab, url, title):
    expected, actual = urlsplit(url), urlsplit(tab.get('url', ''))
    if (actual.scheme, actual.netloc, actual.path.rstrip('/')) != (
            expected.scheme, expected.netloc, expected.path.rstrip('/')):
        return False
    if any(parse_qs(actual.query).get(k) != v for k, v in parse_qs(expected.query).items()):
        return False
    return ''.join(title.split()).lower() in ''.join(tab.get('title', '').split()).lower()


def samples(file):
    if not file.exists():
        return []
    if file.resolve() != file or file.stat().st_size > 256 * 1024:
        raise ValueError('Unexpected telemetry path or size')
    fields = ('time', 'frames', 'width', 'height', 'wall', 'ready', 'paused', 'tab')
    data = []
    for line in file.read_bytes().splitlines(keepends=True):
        if not line.endswith(b'\n'):
            break
        item = json.loads(line)
        if all(isinstance(item.get(k), (float, int)) and math.isfinite(item[k]) for k in fields):
            data.append({k: item[k] for k in fields})
    return data


def playback(rows, tab):
    """Reject jumps, stale frames, paused media and unrelated player tabs."""
    previous = None
    first = None
    for sample in rows:
        if (sample['tab'] != tab or sample['paused'] or sample['ready'] < 2
                or sample['width'] < 240 or sample['height'] < 120):
            previous = first = None
            continue
        if previous is not None:
            elapsed = (sample['wall'] - previous['wall']) / 1000
            advance = sample['time'] - previous['time']
            if (not 0 < elapsed <= 4 or advance < 0 or advance > 2 * elapsed + .65
                    or sample['frames'] < previous['frames']):
                first = None
        if first is None:
            first = sample
        previous = sample
        elapsed = (sample['wall'] - first['wall']) / 1000
        seconds = sample['time'] - first['time']
        frames = sample['frames'] - first['frames']
        if elapsed >= 4 and 4 <= seconds <= elapsed * 1.6 + .5 and frames >= 48:
            return dict(elapsed=round(elapsed, 3), seconds=round(seconds, 3),
                        frames=frames, width=sample['width'], height=sample['height'])
    return None


def start_paused_media(app):
    """Click only the browser's own play control, never a blind website target."""
    from installed import tool, view, has
    require_desktop(hwnd=app.hwnd)
    if not app.owns(app.hwnd):
        raise RuntimeError('Window ownership changed')
    app.uia_timeout = 25
    tool(app, 'Media')
    try:
        for _ in range(5):
            actions = [v for v in view(app) if has(v, 'zhi.action.2')]
            item = next((v for v in actions if v['name'].strip() in ('播放', '播放 已暂停')), None)
            if item:
                app.operate(item)
                return True
            time.sleep(.25)
        return False
    finally:
        close = next((v for v in view(app) if has(v, 'zhi.dismiss.2')), None)
        if close:
            app.operate(close)


def check(src, folder, site, timeout):
    from installed import Client, state
    guarded(src)
    if not re.fullmatch('[0-9a-f]{32}', os.environ.get('ZHI_QA_SCRATCH_OWNER', '')):
        raise RuntimeError('A dedicated worker job is required')
    folder.mkdir()
    url, title = SITES[site]
    evidence = dict(site=site, url=url, expected=title, title_match=False, playback=None)
    with Client(src, folder, args=['--mute-audio', url]) as app:
        evidence.update(pid=app.proc.pid, hwnd=app.hwnd)
        app.resize(1440, 920)
        deadline = time.monotonic() + timeout
        attempted = False
        path = app.root / 'media-qa.ndjson'
        while time.monotonic() < deadline:
            time.sleep(.65)
            if not app.owns(app.hwnd) or require_desktop(hwnd=app.hwnd) != 'background':
                raise RuntimeError('Lost isolated test window')
            rows = samples(path)
            record = state(app)
            if not record or len(record['workspaces']) != 1:
                continue
            active = record['workspaces'][0]['active']
            tab = next((v for v in record['tabs'] if v['id'] == active), None)
            if not tab or not matches(tab, url, title):
                continue
            evidence.update(title_match=True, tab=active)
            evidence['playback'] = playback(rows, active)
            if evidence['playback']:
                break
            if (not attempted and len(rows) >= 3 and all(r['tab'] == active and r['paused']
                                                        for r in rows[-3:])):
                attempted = True
                evidence['play_requested'] = start_paused_media(app)
        evidence['samples'] = samples(path)
        app.shot('playing' if evidence['playback'] else 'not-confirmed')
    (folder / 'evidence.json').write_text(json.dumps(evidence, ensure_ascii=False, indent=2), 'utf8')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--src', type=Path, required=True)
    parser.add_argument('--id', required=True)
    parser.add_argument('--sites', nargs='+', choices=SITES, default=['bilibili', 'cctv', 'youtube'])
    parser.add_argument('--seconds', type=int, default=45)
    parser.add_argument('--worker', choices=SITES, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not re.fullmatch('[a-zA-Z0-9][a-zA-Z0-9_-]{1,47}', args.id) or not 15 <= args.seconds <= 120:
        parser.error('Use a unique batch ID and 15 to 120 seconds per page')
    src = args.src.absolute()
    sha = guarded(src)
    out = TMP / args.id
    if out != out.resolve():
        raise ValueError('Refusing a linked report folder')
    if args.worker:
        check(src, out / args.worker, args.worker, args.seconds)
        return
    out.mkdir()
    with (src / 'libcef.dll').open('rb') as cef:
        report = dict(bridge_sha256=sha, libcef_sha256=hashlib.file_digest(cef, 'sha256').hexdigest(),
                      items=[])
    for site in dict.fromkeys(args.sites):
        env = qa_cleanup.worker_env({**os.environ, 'PYTHONDONTWRITEBYTECODE': '1'})
        args_worker = [sys.executable, '-B', '-X', 'utf8', str(Path(__file__).resolve()),
                       '--src', str(src), '--id', args.id, '--worker', site, '--seconds', str(args.seconds)]
        job = owned.run(args_worker, env=env, cwd=ROOT, log=out / (site + '.log'),
                        seconds=args.seconds + 100)
        job['scratch_removed'] = qa_cleanup.finish_job(out / site, env, job)
        file = out / site / 'evidence.json'
        info = json.loads(file.read_text('utf8')) if file.exists() else {}
        clean = job['scratch_removed'] == 1 and not any(job[k] for k in (
            'exit_code', 'timeout', 'active_after_cleanup', 'descendants_after_exit'))
        item = dict(site=site, job=job, playback=info.get('playback'), title_match=info.get('title_match'),
                    passed=bool(clean and info.get('playback') and info.get('title_match')))
        report['items'].append(item)
        (out / 'report.json').write_text(json.dumps(report, indent=2), 'utf8')
        print(site, 'PASS' if item['passed'] else 'NOT CONFIRMED', item['playback'], flush=True)
    if not all(v['passed'] for v in report['items']):
        raise SystemExit(1)


if __name__ == '__main__':
    main()
