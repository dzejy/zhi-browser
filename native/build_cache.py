"""Retire superseded Zhi UI outputs in the project's pinned Windows Cargo layout."""
from contextlib import ExitStack
import msvcrt
from pathlib import Path
import re
import shutil
import stat
import sys

ROOT = Path(__file__).resolve().parents[1]
TARGETS = (('native/target', ''), ('tmp/v5/shipping/target', 'x86_64-pc-windows-msvc'))
TAG = b'Signature: 8a477f597d28d172789f06886806bc55'
KEEP = 3
ARTIFACTS = {
    'fingerprint': {'dep-lib-zhi_ui', 'invoked.timestamp', 'lib-zhi_ui',
                    'lib-zhi_ui.json', 'output-lib-zhi_ui'},
    'out': {'libzhi_ui.rlib', 'zhi_ui.d', 'zhi_ui.dll', 'zhi_ui.dll.exp',
            'zhi_ui.dll.lib', 'zhi_ui.pdb'},
}


def regular(path):
    return (path.is_relative_to(ROOT) and path.resolve(strict=True) == path
            and not path.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT)


def size_and_time(folder):
    # Only the compiler's exact, flat library output layout is eligible.
    if not regular(folder) or {p.name for p in folder.iterdir()} != {'fingerprint', 'out'}:
        return None
    total = modified = 0
    for name, required in [('fingerprint', 'lib-zhi_ui.json'), ('out', 'zhi_ui.dll')]:
        directory = folder / name
        if not regular(directory) or not (directory / required).is_file():
            return None
        for entry in directory.iterdir():
            if entry.name not in ARTIFACTS[name] or not regular(entry) or not entry.is_file():
                return None
            info = entry.stat()
            # Cargo links the current DLL and library to the top-level output.
            if info.st_nlink != 1:
                return None
            modified = max(modified, info.st_mtime_ns)
            total += info.st_size
    return modified, total


def trim(target, triple):
    if (target.relative_to(ROOT).as_posix(), triple) not in TARGETS:
        raise ValueError('Unknown Cargo target')
    tag = target / 'CACHEDIR.TAG'
    profile = target / triple / 'release'
    builds = profile / 'build/zhi-browser'
    if not builds.is_dir() or not regular(builds) or not tag.is_file() or not regular(tag):
        return 0
    if not tag.read_bytes().startswith(TAG):
        return 0
    with ExitStack() as stack:
        # Never race a running Cargo job. Unknown Cargo layouts are left alone.
        for name in ('.cargo-lock', '.cargo-build-lock', '.cargo-artifact-lock'):
            lock = profile / name
            if not lock.is_file() or not regular(lock):
                return 0
            handle = stack.enter_context(lock.open('r+b'))
            try:
                msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
            except OSError:
                return 0
        candidates = []
        for folder in builds.iterdir():
            if folder.is_dir() and re.fullmatch('[a-f0-9]{16}', folder.name):
                details = size_and_time(folder)
                if details:
                    candidates.append((details, folder))
        removed = 0
        for details, folder in sorted(candidates, reverse=True)[KEEP:]:
            if size_and_time(folder) == details:
                shutil.rmtree(folder)
                removed += details[1]
        return removed


def main():
    for name, triple in TARGETS:
        try:
            freed = trim(ROOT / name, triple)
            if freed:
                print(f'{name}: removed {freed / 2**20:.1f} MiB of superseded UI builds')
        except OSError as error:
            print(f'Cache maintenance skipped for {name}: {error}', file=sys.stderr)


if __name__ == '__main__':
    main()
