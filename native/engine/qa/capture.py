"""Capture one Zhi QA window by HWND using PrintWindow or WGC.

The native helper is built by qa/build.ps1. No monitor or desktop fallback.
"""
import argparse
import ctypes as C
from ctypes import wintypes as W
from pathlib import Path
import struct
import subprocess
import sys

from PIL import Image
import psutil

ROOT=Path(__file__).resolve().parents[3]
QA=ROOT/'tmp/v5'
BINARY=QA/'cef/capture.exe'
sys.path.insert(0,str(ROOT/'native/qa'))
from desktop_guard import require_desktop


def command(hwnd,pid,*video):
    if require_desktop(hwnd=hwnd)=='background':
        cmd=[sys.executable,'-B','-X','utf8',str(Path(__file__).with_name('print_window.py'))]
    else:
        cmd=[str(QA/'tools/frames.exe' if video else BINARY)]
    return [*cmd,str(hwnd),str(pid),*map(str,video)]


def checked_pid(hwnd):
    u=C.WinDLL('user32',use_last_error=True)
    handle=W.HWND(hwnd)
    pid=W.DWORD()
    u.GetWindowThreadProcessId(handle,C.byref(pid))
    if not pid.value:
        raise ValueError('No window with this HWND')
    proc=psutil.Process(pid.value)
    if Path(proc.exe()).name.casefold()!='zhi5.exe':
        raise ValueError('Only a Zhi QA window is allowed')
    cls=C.create_unicode_buffer(128)
    u.GetClassNameW(handle,cls,len(cls))
    if cls.value!='Zhi.Probe.Frame':
        args=proc.cmdline()
        root=next((s.partition('=')[2] for s in args if s.startswith('--profile-root=')),None)
        if not root and '--profile-root' in args:
            root=args[args.index('--profile-root')+1]
        if not root or not (Path(proc.cwd())/root).resolve().is_relative_to(QA.resolve()):
            raise ValueError('Expected an isolated --profile-root in tmp/v5')
    return proc.pid


def grab(hwnd):
    pid=checked_pid(hwnd)
    result=subprocess.run(command(hwnd,pid),capture_output=True,
                          creationflags=subprocess.CREATE_NO_WINDOW,timeout=20)
    if result.returncode:
        raise RuntimeError(f'Window capture returned {result.returncode}: {result.stderr[-300:]!r}')
    data=result.stdout
    w,h=struct.unpack('<II',data[:8])
    if w*h*4!=len(data)-8 or not w or not h:
        raise RuntimeError('incomplete capture')
    image=Image.frombytes('RGB',(w,h),data[8:],'raw','BGRX')
    if all(low==high for low,high in image.getextrema()):
        raise RuntimeError('Empty QA window capture')
    return image


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('hwnd',type=lambda v:int(v,0))
    parser.add_argument('output',type=Path)
    args=parser.parse_args()
    if args.output.suffix.lower() not in ('.png','.jpg','.jpeg'):
        parser.error('expected a PNG or JPEG output')
    image=grab(args.hwnd)
    args.output.parent.mkdir(parents=True,exist_ok=True)
    image.save(args.output,quality=96)
    print(image.size, args.output)


if __name__=='__main__':
    main()
