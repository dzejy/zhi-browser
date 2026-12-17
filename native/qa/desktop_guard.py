"""Windows GUI tests belong on a non-input desktop or in a dedicated guest.

The detached desktop shares the OS with the user. Never issue global input
there. Read the actual desktop at the point of use, even in a nested worker.
"""
import ctypes as C
from ctypes import wintypes as W
import os
from pathlib import Path
import re
import subprocess
import sys
import winreg


class DesktopBlocked(RuntimeError):
    """The test has no suitable desktop and did not run."""


user = C.WinDLL('user32', use_last_error=True)
user.GetThreadDesktop.argtypes = [W.DWORD]
user.GetThreadDesktop.restype = W.HANDLE
user.GetWindowThreadProcessId.argtypes = [W.HWND, C.POINTER(W.DWORD)]
user.GetWindowThreadProcessId.restype = W.DWORD
user.GetUserObjectInformationW.argtypes = [
    W.HANDLE, C.c_int, C.c_void_p, W.DWORD, C.POINTER(W.DWORD)]
user.OpenInputDesktop.argtypes = [W.DWORD, W.BOOL, W.DWORD]
user.OpenInputDesktop.restype = W.HANDLE
user.CloseDesktop.argtypes = [W.HANDLE]
THREAD_ID = C.WinDLL('kernel32').GetCurrentThreadId
THREAD_ID.restype = W.DWORD
GET_USER = C.WinDLL('advapi32', use_last_error=True).GetUserNameW
GET_USER.argtypes = [W.LPWSTR, C.POINTER(W.DWORD)]
UOI_NAME, UOI_IO, DESKTOP_READOBJECTS = 2, 6, 1


def _read(handle, index, buffer):
    needed = W.DWORD()
    if not handle or not user.GetUserObjectInformationW(
            handle, index, C.byref(buffer), C.sizeof(buffer), C.byref(needed)):
        raise DesktopBlocked('BLOCKED: cannot verify the Windows desktop')
    return buffer.value


def _desktop():
    own = user.GetThreadDesktop(THREAD_ID())
    current = user.OpenInputDesktop(0, False, DESKTOP_READOBJECTS)
    if not current:
        raise DesktopBlocked('BLOCKED: cannot identify the input desktop')
    try:
        name = _read(own, UOI_NAME, C.create_unicode_buffer(256))
        active = _read(current, UOI_NAME, C.create_unicode_buffer(256))
        receives_input = _read(own, UOI_IO, W.BOOL())
        if not name or not active or bool(receives_input) != (name.casefold() == active.casefold()):
            raise DesktopBlocked('BLOCKED: Windows desktop changed during inspection')
        return name, bool(receives_input)
    finally:
        user.CloseDesktop(current)


def _dedicated_guest():
    # The test account is provisioned only in an isolated Windows guest.
    # A hypervisor on the host, an idle interval or an environment variable
    # does not qualify. Do not log the user's machine or account identifiers.
    account = C.create_unicode_buffer(257)
    size = W.DWORD(len(account))
    if not GET_USER(account, C.byref(size)) or account.value.casefold() != 'zhibrowserqa':
        return False
    try:
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r'HARDWARE\DESCRIPTION\System\BIOS') as key:
            machine = tuple(winreg.QueryValueEx(key, field)[0].strip().casefold()
                            for field in ('SystemManufacturer', 'SystemProductName'))
    except OSError:
        return False
    return machine in {('microsoft corporation', 'virtual machine'),
                       ('vmware, inc.', 'vmware virtual platform'),
                       ('oracle corporation', 'virtualbox'),
                       ('innotek gmbh', 'virtualbox')}


def require_desktop(*, real_input=False, hwnd=None):
    if not __debug__:
        raise DesktopBlocked('BLOCKED: GUI checks require Python assertions')
    name, receives_input = _desktop()
    if hwnd is not None:
        tid = user.GetWindowThreadProcessId(hwnd, None)
        if not tid or _read(user.GetThreadDesktop(tid), UOI_NAME, C.create_unicode_buffer(256)) != name:
            raise DesktopBlocked('BLOCKED: target window belongs to another desktop')
    if not real_input and not receives_input and re.fullmatch(r'CodexQA_[0-9a-f]{32}', name):
        return 'background'
    if receives_input and name.casefold() == 'default' and _dedicated_guest():
        return 'dedicated-guest'
    raise DesktopBlocked('BLOCKED: ' + ('real input requires a dedicated QA guest' if real_input
                         else 'GUI test requires an isolated non-input desktop or dedicated QA guest'))


def run_isolated():
    """Re-enter a top-level QA runner once. Never retry a failure on the host."""
    try:
        return require_desktop()
    except DesktopBlocked:
        launcher = Path.home() / '.codex' / 'background-tools' / 'isolated_desktop.py'
        if (not __debug__ or os.environ.get('ZHI_QA_RELAUNCHED') or not launcher.is_file()
                or _desktop() != ('Default', True)):
            raise
    # The batch runners have per-case timeouts. An acceptance batch can
    # include several hour-long cases and must not inherit a short CLI limit.
    command = [sys.executable, '-B', '-X', 'utf8', str(launcher), '--timeout', '43200', '--',
               sys.executable, '-B', '-X', 'utf8', *sys.argv]
    completed = subprocess.run(command, env={**os.environ, 'ZHI_QA_RELAUNCHED': '1'},
                               stdin=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
    raise SystemExit(completed.returncode)


if __name__ == '__main__':
    if sys.argv[1:] not in ([], ['--guest-only']):
        raise SystemExit('Expected --guest-only or no options')
    try:
        print(require_desktop(real_input='--guest-only' in sys.argv))
    except DesktopBlocked as error:
        print(error, file=sys.stderr)
        raise SystemExit(125)
