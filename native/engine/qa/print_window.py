"""Still/stream helper for a disposable Zhi HWND on a non-input desktop.

WGC cannot open a window on that desktop. PrintWindow asks the window to
paint itself into a memory bitmap, even when the display is busy elsewhere.
It cannot measure presentation latency. Never capture a screen or monitor.
"""
import ctypes as C
from ctypes import wintypes as W
from pathlib import Path
import struct
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'qa'))
from desktop_guard import require_desktop
from capture import checked_pid


def bind(dll, name, result, *args):
    func = getattr(dll, name)
    func.restype, func.argtypes = result, args
    return func


user, gdi, kernel = (C.WinDLL(name, use_last_error=True) for name in ('user32', 'gdi32', 'kernel32'))
H = W.HANDLE
rect = bind(user, 'GetWindowRect', W.BOOL, W.HWND, C.POINTER(W.RECT))
paint = bind(user, 'PrintWindow', W.BOOL, W.HWND, H, W.UINT)
owner = bind(user, 'GetWindowThreadProcessId', W.DWORD, W.HWND, C.POINTER(W.DWORD))
create_dc = bind(gdi, 'CreateCompatibleDC', H, H)
create_bitmap = bind(gdi, 'CreateDIBSection', H, H, C.c_void_p, W.UINT, C.POINTER(C.c_void_p), H, W.DWORD)
select = bind(gdi, 'SelectObject', H, H, H)
delete_bitmap = bind(gdi, 'DeleteObject', W.BOOL, H)
delete_dc = bind(gdi, 'DeleteDC', W.BOOL, H)
peek = bind(kernel, 'PeekNamedPipe', W.BOOL, H, C.c_void_p, W.DWORD,
            C.c_void_p, C.POINTER(W.DWORD), C.c_void_p)
input_pipe = bind(kernel, 'GetStdHandle', H, W.DWORD)(-10)


def recording():
    size = W.DWORD()
    return peek(input_pipe, None, 0, None, C.byref(size), None) and not size.value


def geometry(hwnd, pid):
    r, p = W.RECT(), W.DWORD()
    if (not owner(hwnd, C.byref(p)) or p.value != pid or not rect(hwnd, C.byref(r))
            or not 1 <= r.right-r.left <= 8192 or not 1 <= r.bottom-r.top <= 8192):
        raise RuntimeError('Lost QA window or invalid size')
    return r.right-r.left, r.bottom-r.top


def frames(hwnd, pid, fps=0, seconds=0):
    if require_desktop(hwnd=hwnd) != 'background' or checked_pid(hwnd) != pid:
        raise RuntimeError('Unexpected desktop or QA process')
    if (fps, seconds) != (0, 0) and not (1 <= fps <= 60 and 1 <= seconds <= 300):
        raise ValueError('Invalid recording duration or sample rate')
    user.SetProcessDpiAwarenessContext(C.c_void_p(-4))
    width, height = geometry(hwnd, pid)
    # Top-down 32bpp BI_RGB uses the same stream format as the WGC helper.
    header = (W.DWORD * 10)(40, width, -height, 1 | (32 << 16))
    bits = C.c_void_p()
    dc = create_dc(None)
    bitmap = previous = None
    try:
        bitmap = create_bitmap(dc, C.byref(header), 0, C.byref(bits), None, 0) if dc else None
        previous = select(dc, bitmap) if bitmap else None
        if not previous or not bits.value:
            raise RuntimeError('Cannot allocate test-window bitmap')
        start, count = time.monotonic(), 0
        while not fps or (recording() and time.monotonic() < start+seconds):
            if require_desktop(hwnd=hwnd) != 'background':
                raise RuntimeError('Unexpected desktop change')
            w, h = geometry(hwnd, pid)
            if (w, h) != (width, height):
                # A smaller window must not leave pixels from a previous frame.
                C.memset(bits, 0, width*height*4)
            if not paint(hwnd, dc, 2) or not gdi.GdiFlush() or geometry(hwnd, pid) != (w, h):
                raise RuntimeError('Could not paint a stable QA frame')
            timestamp = time.monotonic()
            if not count:
                sys.stdout.buffer.write(struct.pack('<II', width, height))
            sys.stdout.buffer.write(C.string_at(bits, width*height*4))
            sys.stdout.buffer.flush()
            if not fps:
                return
            print(count, round((timestamp-start)*1000), width, height, w, h,
                  sep=',', file=sys.stderr, flush=True)
            count += 1
            time.sleep(max(0, timestamp + 1/fps - time.monotonic()))
        if count < 2:
            raise RuntimeError('No complete recording')
    finally:
        if previous:
            select(dc, previous)
        if bitmap:
            delete_bitmap(bitmap)
        if dc:
            delete_dc(dc)


if __name__ == '__main__':
    frames(*map(int, sys.argv[1:]))
