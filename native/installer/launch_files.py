"""QA-only file launch checks against a pinned local browser, never ShellExecute.

No system default, real registry key, clipboard or global input is involved.
The HTTP fixture binds only the loopback interface. Every accepted connection
is counted, even when the request never reaches a GET handler.
"""
from __future__ import annotations

import argparse
import base64
import ctypes as C
from ctypes import wintypes as W
import hashlib
import http.client
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DATA = ROOT / "tmp" / "v5" / "data"
sys.path.insert(0, str(ROOT / "native" / "data" / "qa"))
TITLE = "智浏览器 · 本机只读预览"
INK = (26, 154, 129)
BAD = (250, 62, 29)


class Sink(BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.partition('?')[0]
        self.server.requests.append(path if path in ('/verify','/script','/image','/frame','/style') else '(unexpected)')
        self.send_response(204)
        self.end_headers()

    def log_message(self, *args):
        pass


class Server(ThreadingHTTPServer):
    allow_reuse_address = False

    def get_request(self):
        connection, peer = super().get_request()
        self.connections.append(time.monotonic())
        connection.settimeout(2)
        return connection, peer


@contextmanager
def loopback():
    with Server(("127.0.0.1", 0), Sink) as server:
        server.connections = []
        server.requests = []
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            test = http.client.HTTPConnection(*server.server_address, timeout=3)
            try:
                test.request("GET", "/verify")
                assert test.getresponse().status == 204 and len(server.connections) == 1
            finally:
                test.close()
            yield server
        finally:
            server.shutdown()
            thread.join(3)
            assert not thread.is_alive()


class InputStamp(C.Structure):
    _fields_ = [("cbSize", W.UINT), ("dwTime", W.DWORD)]


def require_quiet(seconds):
    if not seconds:
        return
    user = C.WinDLL("user32", use_last_error=True)
    kernel = C.WinDLL("kernel32", use_last_error=True)
    kernel.GetTickCount.restype = W.DWORD
    event = InputStamp(C.sizeof(InputStamp), 0)
    if not user.GetLastInputInfo(C.byref(event)):
        raise C.WinError(C.get_last_error())
    elapsed = (kernel.GetTickCount() - event.dwTime) & 0xffffffff
    if elapsed < seconds*1000:
        raise RuntimeError("physical input detected, skipping popup")


def verify_passive(app):
    user = C.WinDLL("user32", use_last_error=True)
    user.GetForegroundWindow.restype = W.HWND
    if app.owns(user.GetForegroundWindow()):
        raise RuntimeError("focus unexpectedly entered the preview process")


def create_documents(folder, server):
    endpoint = "http://%s:%d" % server.server_address
    document = f"""<!doctype html><meta charset="utf-8">
<title>文档预览合成样本</title>
<style>
body {{margin:0; background:white; font-family:"Microsoft YaHei";}}
#color {{height:175px; background:rgb(26,154,129); color:white; padding:32px;}}
p {{margin:32px; font-size:20px;}}
</style>
<div id="color"><h1>冬日 · 本机文档</h1></div>
<p>只读预览保留这条绿色色带。文件中的脚本和外部资源仅指向回环测试服务。</p>
<script>
document.getElementById('color').style.background='rgb(250,62,29)';
fetch('{endpoint}/script');
</script>
<img width="20" height="20" alt="" src="{endpoint}/image">
<iframe width="20" height="20" src="{endpoint}/frame"></iframe>
<link rel="stylesheet" href="{endpoint}/style">
"""
    source = folder / "资料① & 计划 + 50% 有空格.html"
    source.write_bytes(document.encode("utf-8"))
    archive = folder / "资料② 中文 · 档案.MHTML"
    archive.write_bytes(
        b'MIME-Version: 1.0\r\nContent-Type: multipart/related;\r\n'
        b' boundary="zhi_test"\r\n\r\n--zhi_test\r\n'
        b'Content-Type: text/html; charset=utf-8\r\n'
        b'Content-Transfer-Encoding: base64\r\n\r\n'
        + base64.encodebytes(source.read_bytes()).replace(b'\n', b'\r\n')
        + b'--zhi_test\r\nContent-Type: text/plain\r\n\r\nunused\r\n--zhi_test--\r\n'
    )
    svg = folder / "资料③ 中文 · 示意图.svg"
    svg.write_text(f"""<svg xmlns="http://www.w3.org/2000/svg" width="820" height="310">
<rect id="color" width="820" height="260" fill="#1a9a81"/>
<text x="32" y="80" fill="white" font-size="36">本机矢量图 · 只读预览</text>
<image width="20" height="20" href="{endpoint}/image"/>
<script>document.getElementById("color").setAttribute("fill","#fa3e1d");
fetch("{endpoint}/script");</script>
</svg>""", encoding="utf-8")
    return source, archive, svg


def handoff(app, target, label):
    assert app.owns(app.hwnd)
    args = [str(app.bin), "--profile-root=" + str(app.profile), "--", str(target)]
    with (app.folder / "secondary.log").open("ab") as log:
        status = subprocess.run(args, cwd=app.bin.parent, stdin=subprocess.DEVNULL,
                                stdout=log, stderr=log, timeout=22, check=False).returncode
    assert status == 0 and app.owns(app.hwnd)
    app.report("secondary", case=label, status=status)


def exercise(ui, folder, mirror, quiet):
    from window import capture, wait, winlist

    with loopback() as server:
        source, archive, svg = create_documents(folder, server)
        def fingerprints():
            return {item.suffix.lower(): hashlib.sha256(item.read_bytes()).hexdigest()
                    for item in (source, archive, svg)}
        before = fingerprints()
        app = ui(folder)
        app.args.extend(["--", str(source)])

        def previews():
            return [h for h, _, title in winlist(app.proc.pid)
                    if h != app.hwnd and title == TITLE and app.owns(h)]

        def consent():
            app.state(lambda row: row["top"] == "打开本地文档" and not row["loading"], 14)
            app.seen("PreviewFile")
            assert not previews() and len(server.connections) == 1

        def preview(tag):
            verify_passive(app)
            require_quiet(quiet)
            app.nav("PreviewFile")
            hwnd, = wait(lambda: previews(), 16, "expected one private read-only preview")
            try:
                for delay in (.9, 1.1, 2.1):
                    time.sleep(delay)
                    verify_passive(app)
                    assert app.owns(hwnd) and previews() == [hwnd]
                    image = capture.grab(hwnd).convert("RGB")
                    colors = image.getcolors(1 << 22)
                    assert colors
                    def count(sample):
                        return sum(n for n, color in colors
                                   if all(abs(a-b) < 8 for a,b in zip(color,sample)))
                    green, red = count(INK), count(BAD)
                    if green > 16000:
                        break
                image.save(folder / (tag+".png"))
                assert green > 16000 and red == 0
                verify_passive(app)
                time.sleep(.8)
                app.report("transport", requests=server.requests,
                           connection_ms=[round((t-server.connections[0])*1000) for t in server.connections])
                assert len(server.connections) == 1
                app.report("read-only-preview", file=tag+".png", size=image.size,
                           style=app.state()["style"], green=green, red=red, connections=0)
            finally:
                if app.owns(hwnd) and hwnd in previews():
                    app.msg(0x0010, h=hwnd)
                wait(lambda: not previews(), 12, "read-only preview left open")

        require_quiet(quiet)
        with app:
            consent()
            verify_passive(app)
            app.shot_safe("01-cold")
            app.nav("Dismiss")
            app.state(lambda row: row["top"] != "打开本地文档")
            app.ready()
            assert app.state()["style"] == ("Elegant" if mirror else "Lumen")
            assert not previews()
            denied = folder / "unused-profile"
            handoff(app, "--profile-root=" + str(denied), "invalid-after-separator")
            time.sleep(.44)
            assert not denied.exists() and not previews() and not app.has("PreviewFile")
            handoff(app, source, "document")
            consent()
            app.shot_safe("02-secondary")
            preview("03-first")
            handoff(app, source, "same-document-again")
            consent()
            preview("04-repeat")
            for kind, target, picture in (("mhtml", archive, "05-archive"), ("svg", svg, "06-vector")):
                verify_passive(app)
                require_quiet(quiet)
                handoff(app, target, kind)
                consent()
                preview(picture)
            verify_passive(app)
            assert app.state()["error_count"] == 0
            assert not denied.exists() and not previews()
        assert len(server.connections) == 1, "local file opened a connection"
        assert fingerprints() == before
        app.report("file-launch-checked", sha256=before[".html"], fingerprints=before, local_connections=0,
                   control_connections=1, secondary_previews=4, source_unchanged=True, observed_focus=False)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--ui", required=True)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--mirror", action="store_true")
    parser.add_argument("--idle-seconds",type=int,default=0)
    args = parser.parse_args()
    if not __debug__:
        raise RuntimeError("strict assertions required")
    assert re.fullmatch(r"alpha[0-9]{1,4}(?:-ui)?", args.ui)
    assert re.fullmatch("[a-f0-9]{64}", args.sha256)
    os.environ.update(ZHI_DATA_UI_NAME=args.ui, ZHI_DATA_UI_SHA256=args.sha256,
                      ZHI_DATA_UI_MIRROR=str(int(args.mirror)))
    from transfer import UI
    folder = Path(tempfile.mkdtemp(prefix="launch-", dir=DATA))
    print(json.dumps({"evidence": str(folder)}), flush=True)
    exercise(UI, folder, args.mirror, args.idle_seconds)


if __name__ == "__main__":
    main()
