"""Offline real-model probe or temporary loopback endpoint for UI tests.

By default the existing verified project-local cache is required. The
component acceptance run instead starts with its own new empty directory.
Every invocation creates an isolated user profile and a new random port.
With --serve N a stop file named STOP in the printed run directory or
expiry of N seconds closes this QA instance and its children.
"""
import argparse
import ctypes
from ctypes import wintypes
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from codex_probe import HERE, EVIDENCE, FLAGS, isolated
from qa_cleanup import make_scratch
from fetch_model import MODEL, MANIFEST, ROOT, cache


@contextmanager
def job():
    # Windows x64 JOBOBJECT_EXTENDED_LIMIT_INFORMATION.
    if ctypes.sizeof(ctypes.c_void_p) != 8:
        raise RuntimeError("Windows x64 required")
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateJobObjectW.restype = wintypes.HANDLE
    kernel.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
    kernel.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    h = kernel.CreateJobObjectW(None, None)
    if not h:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        limits = (wintypes.DWORD * 36)()
        limits[4] = 0x2000  # LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if not kernel.SetInformationJobObject(h, 9, ctypes.byref(limits), ctypes.sizeof(limits)):
            raise ctypes.WinError(ctypes.get_last_error())

        def own(proc):
            if not kernel.AssignProcessToJobObject(h, int(proc._handle)):
                error = ctypes.get_last_error()
                proc.terminate()
                proc.wait(5)
                raise ctypes.WinError(error)
        yield own
    finally:
        kernel.CloseHandle(h)


def get(port, path):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
    try:
        conn.request("GET", path)
        result = conn.getresponse()
        if result.status != 200:
            raise RuntimeError("unexpected fixture status")
        return json.loads(result.read(100_000))
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--serve", type=int, default=0)
    parser.add_argument("--private-empty", action="store_true",
                        help="serve an empty, disposable store for the component test")
    args = parser.parse_args()
    if args.serve < 0 or args.serve > 1800:
        raise ValueError("fixture may run up to 1800 seconds")
    binary = shutil.which("ollama.exe")
    if not binary:
        raise RuntimeError("Ollama not installed")
    if args.private_empty and not args.serve:
        raise ValueError("--private-empty requires --serve")
    if not args.private_empty:
        cache()
    root = Path(tempfile.mkdtemp(prefix="ollama-", dir=EVIDENCE))
    env = isolated(root)
    models = ROOT
    model, manifest = MODEL, MANIFEST
    if args.private_empty:
        models = root / "empty-models"
        make_scratch(models)
        model = manifest = None
    with socket.socket() as addr:
        addr.bind(("127.0.0.1", 0))
        port = addr.getsockname()[1]
    endpoint = f"http://127.0.0.1:{port}"
    env.update({
        "OLLAMA_HOST": endpoint,
        "OLLAMA_NO_CLOUD": "1", "OLLAMA_MODELS": str(models),
        "OLLAMA_KEEP_ALIVE": "30s", "OLLAMA_NUM_PARALLEL": "1",
        "OLLAMA_MAX_LOADED_MODELS": "1", "OLLAMA_CONTEXT_LENGTH": "2048",
        "CUDA_VISIBLE_DEVICES": "-1", "ROCR_VISIBLE_DEVICES": "-1",
    })

    def emit(**data):
        line = json.dumps(data, ensure_ascii=True)
        print(line, flush=True)
        with (root / "evidence.ndjson").open("a", encoding="utf-8") as out:
            out.write(line + "\n")

    emit(phase="start", run=root.name, endpoint=endpoint, model=model, digest=manifest)
    with (root / "server.log").open("wb") as logs:
        proc = None
        try:
            with job() as own:
                proc = subprocess.Popen([binary, "serve"], env=env, cwd=root, stdin=subprocess.DEVNULL,
                                        stdout=logs, stderr=logs, creationflags=FLAGS)
                own(proc)
                until = time.monotonic() + 30
                while proc.poll() is None and time.monotonic() < until:
                    try:
                        version = get(port, "/api/version")["version"]
                        break
                    except (OSError, http.client.HTTPException):
                        time.sleep(.2)
                else:
                    raise RuntimeError("isolated Ollama unavailable")
                tags = get(port, "/api/tags")["models"]
                if args.private_empty and tags != []:
                    raise RuntimeError("isolated model directory is not empty")
                if not args.private_empty and (len(tags) != 1 or tags[0]["name"] != MODEL or tags[0]["digest"] != MANIFEST):
                    raise RuntimeError("unexpected model cache")
                emit(phase="ready", run=root.name, pid=proc.pid, ollama=version, model=model,
                     endpoint=endpoint, lifetime_seconds=args.serve)
                if args.serve:
                    until = time.monotonic() + args.serve
                    while time.monotonic() < until and not (root / "STOP").exists():
                        if proc.poll() is not None:
                            raise RuntimeError("unexpected server exit")
                        time.sleep(.15)
                else:
                    runner = HERE / "target/debug/examples/local_model.exe"
                    raw = subprocess.run([runner, str(port)], env=env, cwd=root,
                                         capture_output=True, timeout=180, creationflags=FLAGS)
                    for line in raw.stdout.splitlines():
                        emit(phase="rust", **json.loads(line))
                    if raw.returncode:
                        raise RuntimeError(raw.stderr.decode("utf-8", errors="replace")[:250])
        finally:
            if proc is not None:
                proc.wait(8)
                with socket.socket() as test:
                    test.settimeout(1)
                    closed = test.connect_ex(("127.0.0.1", port)) != 0
                    emit(phase="stopped", pid=proc.pid, port_closed=closed)
                    if not closed:
                        raise RuntimeError("fixture port did not close")
    emit(phase="complete")


if __name__ == "__main__":
    main()
