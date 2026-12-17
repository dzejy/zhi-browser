"""Windows-only lifetime containment for local QA subprocesses.

Only our pipe-gated worker may be assigned to this private, unnamed Job Object.
The worker cannot launch a compiler, fixture or application until assignment
has succeeded. Timeouts never search for processes by executable name.
"""
from __future__ import annotations

import ctypes as C
import os
import re
import subprocess
import sys
import tempfile
import time
from ctypes import wintypes as W
from pathlib import Path

if sys.platform != "win32":
    raise RuntimeError("Windows x64 required")

kernel = C.WinDLL("kernel32", use_last_error=True)


class Limits(C.Structure):
    _fields_ = [
        ("process_time", C.c_longlong), ("job_time", C.c_longlong),
        ("flags", W.DWORD), ("min_set", C.c_size_t), ("max_set", C.c_size_t),
        ("processes", W.DWORD), ("affinity", C.c_size_t),
        ("priority", W.DWORD), ("scheduler", W.DWORD),
    ]


class Extended(C.Structure):
    _fields_ = [
        ("basic", Limits), ("io", C.c_ulonglong * 6),
        ("process_memory", C.c_size_t), ("job_memory", C.c_size_t),
        ("peak_process", C.c_size_t), ("peak_job", C.c_size_t),
    ]


class Accounting(C.Structure):
    _fields_ = [
        ("times", C.c_longlong * 4), ("faults", W.DWORD),
        ("total", W.DWORD), ("active", W.DWORD), ("terminated", W.DWORD),
    ]


def bind(name, signature, result=W.BOOL):
    fn = getattr(kernel, name)
    fn.argtypes = signature
    fn.restype = result
    return fn


create = bind("CreateJobObjectW", [C.c_void_p, W.LPCWSTR], W.HANDLE)
limit = bind("SetInformationJobObject", [W.HANDLE, C.c_int, C.c_void_p, W.DWORD])
assign = bind("AssignProcessToJobObject", [W.HANDLE, W.HANDLE])
query = bind("QueryInformationJobObject", [W.HANDLE, C.c_int, C.c_void_p, W.DWORD, C.c_void_p])
terminate = bind("TerminateJobObject", [W.HANDLE, W.UINT])
close = bind("CloseHandle", [W.HANDLE])
open_process = bind("OpenProcess", [W.DWORD, W.BOOL, W.DWORD], W.HANDLE)
member = bind("IsProcessInJob", [W.HANDLE, W.HANDLE, C.POINTER(W.BOOL)])
image_name = bind("QueryFullProcessImageNameW", [W.HANDLE, W.DWORD, W.LPWSTR, C.POINTER(W.DWORD)])

# Deliberately no shell, environment expansion or command parser. A log is
# already open when this worker starts, and stdout/stderr remain redirected.
WORKER = """
import subprocess,sys
if sys.stdin.buffer.readline() != b'run\\n':
    raise SystemExit(125)
flags = subprocess.CREATE_NO_WINDOW
if sys.argv[1] == 'low':
    flags |= subprocess.BELOW_NORMAL_PRIORITY_CLASS
child = subprocess.run(sys.argv[2:], stdin=subprocess.DEVNULL, check=False, creationflags=flags)
raise SystemExit(child.returncode)
"""


def evidence(parent, prefix):
    """Use a fresh directory known to the batch parent even if the worker times out."""
    tag = os.environ.get("ZHI_DATA_RUN_TAG")
    if not tag:
        return Path(tempfile.mkdtemp(prefix=prefix, dir=parent))
    if not re.fullmatch(r"[0-9a-f]{8}", tag):
        raise ValueError("unexpected data QA run tag")
    path = parent / (prefix + tag)
    path.mkdir()
    return path


def checked(ok):
    if not ok:
        raise C.WinError(C.get_last_error())
    return ok


def accounting(job):
    row = Accounting()
    checked(query(job, 1, C.byref(row), C.sizeof(row), None))
    return row


def drain(job, seconds):
    end = time.monotonic() + seconds
    while (state := accounting(job)).active and time.monotonic() < end:
        time.sleep(0.05)
    return state


def residual_images(job):
    """Log only basenames belonging to our own job, never search by name."""
    class Processes(C.Structure):
        _fields_ = [("assigned", W.DWORD), ("count", W.DWORD), ("pids", C.c_size_t * 256)]

    items = Processes()
    if not query(job, 3, C.byref(items), C.sizeof(items), None):
        return ["unavailable"]
    result = []
    for pid in items.pids[:items.count]:
        process = open_process(0x1000, False, pid)
        if not process:
            continue
        try:
            belongs = W.BOOL()
            buf = C.create_unicode_buffer(32768)
            size = W.DWORD(len(buf))
            if (member(process, job, C.byref(belongs)) and belongs.value
                    and image_name(process, 0, buf, C.byref(size))):
                result.append(classify_image(Path(buf.value)))
        finally:
            close(process)
    return result


def classify_image(path):
    # link.exe may keep the Visual C++ telemetry worker alive after a build.
    # Recognize only the one installed under the local Microsoft toolchain,
    # never a process with a matching basename in the workspace.
    for key in ("ProgramFiles(x86)", "ProgramFiles"):
        if os.getenv(key):
            root = Path(os.environ[key]) / "Microsoft Visual Studio"
            if path.is_relative_to(root) and re.fullmatch(
                    r"[0-9]+/BuildTools/VC/Tools/MSVC/[0-9.]+/bin/Hostx64/x64/vctip\.exe",
                    path.relative_to(root).as_posix(), re.IGNORECASE):
                return "MSVC/vctip.exe"
    return path.name


def run(args, *, env: dict[str, str], cwd: Path, log: Path, seconds: int, below_normal=False):
    if not Path(args[0]).is_absolute() or not cwd.is_absolute() or seconds <= 0:
        raise ValueError("expected a named local executable and finite timeout")
    job = checked(create(None, None))
    child = None
    attached = False
    timed_out = False
    try:
        limits = Extended()
        limits.basic.flags = 0x00002000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        checked(limit(job, 9, C.byref(limits), C.sizeof(limits)))
        with log.open("xb", buffering=0) as output:
            child = subprocess.Popen(
                [sys.executable, "-I", "-X", "utf8", "-c", WORKER,
                 "low" if below_normal else "normal", *map(os.fspath, args)],
                stdin=subprocess.PIPE, stdout=output, stderr=subprocess.STDOUT,
                cwd=cwd, env=env, close_fds=True, creationflags=subprocess.CREATE_NO_WINDOW,
            )
            checked(assign(job, int(child._handle)))
            attached = True
            child.stdin.write(b"run\n")
            child.stdin.close()
            try:
                code = child.wait(timeout=seconds)
            except subprocess.TimeoutExpired:
                timed_out = True
                checked(terminate(job, 124))
                code = child.wait(timeout=10)
            state = drain(job, 10)
            residual = state.active
            images = residual_images(job) if residual else []
            if residual:
                checked(terminate(job, 125))
                state = drain(job, 10)
            if state.active:
                raise RuntimeError("child shutdown was not confirmed")
            high = Extended()
            checked(query(job, 9, C.byref(high), C.sizeof(high), None))
            return {
                "exit_code": code, "timeout": timed_out, "descendants_after_exit": residual,
                "residual_images": images,
                "processes": state.total, "active_after_cleanup": state.active,
                "job_peak_commit_bytes": high.peak_job,
            }
    finally:
        try:
            if child is not None:
                if child.stdin and not child.stdin.closed:
                    child.stdin.close()
                if attached and accounting(job).active:
                    checked(terminate(job, 125))
                elif not attached and child.poll() is None:
                    # The worker is still at the read gate. Only our handle is touched.
                    child.terminate()
                if child.poll() is None:
                    child.wait(timeout=10)
        finally:
            checked(close(job))
