"""Discard only scratch directories created by this test invocation.

Tests may reopen a profile several times. Standalone tests release it at
interpreter exit, while a batch owns its worker's cleanup after the Windows
job has drained (including timeouts). Logs and captures live beside profiles.
Set ZHI_QA_KEEP_TEMP=1 to retain a run explicitly for diagnosis.
"""
import atexit
import os
from pathlib import Path
import re
import secrets
import shutil
import stat
import sys
import tempfile
import time


TMP = Path(__file__).resolve().parents[2] / 'tmp/v5'
MIN_FREE = 2 * 1024**3
_OWNER = 'ZHI_QA_SCRATCH_OWNER'
_pending = {}
_processes = []


def _check(path, *, batch=False):
    if (not path.is_absolute() or '..' in path.parts or not path.is_relative_to(TMP)
            or len(path.relative_to(TMP).parts) < (1 if batch else 2) or path.resolve() != path):
        raise ValueError(f'Not a dedicated scratch directory under tmp/v5: {path}')


def _linked(info):
    return stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT


def _identity(path, *, batch=False):
    _check(path, batch=batch)
    info = path.lstat()
    if not stat.S_ISDIR(info.st_mode) or _linked(info) or not info.st_ino:
        raise ValueError(f'Expected a real scratch directory: {path}')
    return f'{info.st_dev}:{info.st_ino}:{getattr(info, "st_birthtime_ns", 0)}'


def make_scratch(path):
    """Make a new disposable directory. Never adopt an existing one."""
    path = Path(path)
    _check(path)
    path.mkdir()
    return track_scratch(path)


def track_scratch(path):
    """Call immediately after mkdtemp, before populating the new directory."""
    path = Path(path)
    identity = _identity(path)
    if any(path.iterdir()):
        raise ValueError(f'Scratch directory already in use: {path}')
    free = shutil.disk_usage(TMP).free
    if free < MIN_FREE:
        # This just-created directory has not been handed to a worker. Only
        # roll back that empty directory, never try to reclaim other runs.
        if _identity(path) == identity:
            path.rmdir()
        raise RuntimeError(f'BLOCKED: QA needs at least 2 GiB free on {TMP.anchor} '
                           f'({free / 1024**3:.2f} GiB available)')
    if os.environ.get('ZHI_QA_KEEP_TEMP') != '1':
        owner = os.environ.get(_OWNER, '')
        if re.fullmatch(r'[0-9a-f]{32}', owner):
            # Keep even the ownership record out of the pristine profile.
            record = path.with_name(f'.qa-{owner}-{path.name}')
            with record.open('x', encoding='ascii') as marker:
                marker.write(identity)
        else:
            _pending[path] = identity
    return path


def watch_process(profile, process):
    """Do not touch a standalone profile if its browser did not exit."""
    if _pending:
        _processes.append((profile, process))


def _files(path, *, skip_links=False):
    """Preflight the entire disposable tree, refusing links and junctions."""
    with os.scandir(path) as entries:
        for entry in entries:
            info = entry.stat(follow_symlinks=False)
            if _linked(info):
                if skip_links:
                    continue
                raise ValueError(f'Unexpected link in scratch directory: {entry.path}')
            if stat.S_ISDIR(info.st_mode):
                yield from _files(Path(entry.path), skip_links=skip_links)
            else:
                yield entry


def _remove_readonly(function, name, error):
    # Windows refuses to unlink read-only files. Never modify a hard-linked
    # file's attributes, which are shared with paths outside this run.
    info = os.lstat(name)
    if (function is not os.unlink or not isinstance(error, PermissionError) or
            not stat.S_ISREG(info.st_mode) or _linked(info) or info.st_nlink != 1 or
            not getattr(info, 'st_file_attributes', 0) & stat.FILE_ATTRIBUTE_READONLY):
        raise error
    _check(Path(name))
    os.chmod(name, stat.S_IWRITE)
    function(name)


def _discard(path, identity):
    if _identity(path) != identity:
        raise ValueError(f'Scratch directory replaced: {path}')
    errors = [f for f in _files(path) if f.name in ('native-errors.log', 'startup-error.txt')
              and f.stat(follow_symlinks=False).st_size]
    for entry in errors:
        with open(entry.path, 'rb') as source, tempfile.NamedTemporaryFile(
                dir=path.parent, prefix='qa-', suffix='-' + entry.name, delete=False) as evidence:
            shutil.copyfileobj(source, evidence)
    for delay in (0, .1, .4, 1):
        time.sleep(delay)
        if _identity(path) != identity:
            raise ValueError(f'Scratch directory replaced: {path}')
        try:
            if sys.version_info >= (3, 12):
                shutil.rmtree(path, onexc=_remove_readonly)
            else:
                shutil.rmtree(path, onerror=lambda fn, name, exc: _remove_readonly(fn, name, exc[1]))
            return
        except OSError:
            if delay == 1:
                raise


@atexit.register
def _finish():
    for path, identity in reversed(_pending.items()):
        try:
            if any(profile.is_relative_to(path) and proc.poll() is None for profile, proc in _processes):
                raise RuntimeError('browser still running')
            _discard(path, identity)
        except (OSError, ValueError, RuntimeError) as error:
            print(f'QA scratch retained at {path}: {error}', file=sys.stderr)
    _pending.clear()
    _processes.clear()


def worker_env(env, *, nested=False):
    # A new unguessable marker per job also distinguishes unregistered input
    # folders and earlier test runs from directories created by this worker.
    if nested and re.fullmatch(r'[0-9a-f]{32}', env.get(_OWNER, '')):
        return env
    return {**env, _OWNER: secrets.token_hex(16)}


def finish_job(root, env, result):
    """Only called after owned.run has confirmed the entire worker tree exited."""
    if result.get('active_after_cleanup') != 0:
        raise RuntimeError('Cannot discard scratch while worker exit is unconfirmed')
    if env.get('ZHI_QA_KEEP_TEMP') == '1' or not root.exists():
        return 0
    owner = env[_OWNER]
    if not re.fullmatch(r'[0-9a-f]{32}', owner):
        raise ValueError('Invalid QA scratch owner')
    _identity(root, batch=True)
    prefix = f'.qa-{owner}-'
    markers = [Path(entry.path) for entry in _files(root, skip_links=True) if entry.name.startswith(prefix)]
    failures = []
    for marker in sorted(markers, key=lambda p: len(p.parts), reverse=True):
        try:
            path = marker.with_name(marker.name.removeprefix(prefix))
            _discard(path, marker.read_text(encoding='ascii'))
            marker.unlink()
        except (OSError, ValueError, RuntimeError) as error:
            failures.append(str(error))
    if failures:
        raise RuntimeError('QA scratch cleanup failed: ' + ', '.join(failures))
    return len(markers)
