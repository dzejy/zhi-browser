"""Only a staged QA build, disposable --profile-root, and loopback fixtures.
No global keyboard, cursor, clipboard, or foreground manipulation. The script
submits WM_CHAR and pointer events to the HWND that belongs to our child.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sqlite3
import sys
import threading
import time
from urllib.parse import parse_qs
from contextlib import closing
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import psutil
import owned

ROOT = Path(__file__).resolve().parents[3]
TMP = ROOT / "tmp" / "v5"
DATA = TMP / "data"
sys.path.insert(0, str(ROOT / "native" / "qa"))
from window import Session, wait
from flows import tool
from qa_cleanup import make_scratch

PACKAGE_NAME = os.environ.get("ZHI_DATA_UI_NAME", "agent-transfer")
assert re.fullmatch(r"agent-transfer|alpha[0-9]{1,4}(?:-ui)?", PACKAGE_NAME)
PACKAGE = TMP / PACKAGE_NAME
MIRROR = os.environ.get("ZHI_DATA_UI_MIRROR") == "1"


def style_for(name):
    if MIRROR:
        return {"Lumen":"Elegant", "Elegant":"Lumen"}[name]
    return name
BODY = bytes(range(251)) * 16384
SHA = hashlib.sha256(BODY).hexdigest()
SAMPLE = "冬日资料 · 合成样本\n".encode() * 200
PAGE = """<!DOCTYPE html><meta charset=utf-8><title>合成 · 雪山资料</title>
<link rel=icon href="data:,">
<style>body{background:#eff4fa;margin:7%;font:20px 'Microsoft YaHei UI';color:#163964}
h1{font:38px 'Microsoft YaHei UI'}</style>
<h1>冬日资料室</h1>
<p>此处使用独立测试资料，下载不会离开本机。</p>
<script>
fetch("/book.txt").then(r=>r.text()).then(()=>fetch("/book.txt")).catch(()=>{});
fetch("/excluded.txt?token=synthetic").catch(()=>{});
</script>""".encode()


RESTRICTED_PAGE = """<!doctype html><meta charset=utf-8><title>合成 · 资源保护</title>
<link rel=icon href="data:,">
<style>body{background:#eff4fa;margin:7%;font:20px 'Microsoft YaHei UI';color:#163964}</style>
<h1>本机资源保护</h1>
<p>画面从合成图形生成，无需摄像头和麦克风。</p>
<canvas width=96 height=48></canvas><video muted playsinline></video>
<script>
const canvas = document.querySelector('canvas'), media = document.querySelector('video');
const ctx = canvas.getContext('2d');
let last = 0, stream, timer;
const trigger = path => fetch(path,{cache:'no-store'}).then(res=>res.text());
async function update() {
  const n = Number(await trigger('/phase'));
  if (n === last) return;
  last=n;
  if (n%2) {
    stream = canvas.captureStream(10);
    timer = setInterval(() => {
      ctx.fillStyle='#75a5c7';
      ctx.fillRect(0,0,96,48);
    },100);
    media.srcObject = stream;
    await media.play();
  } else {
    stream.getTracks().forEach(t => t.stop());
    media.srcObject=null;
    clearInterval(timer);
  }
  await new Promise(resolve=>setTimeout(resolve,900));
  await trigger('/sample-'+n+'.txt');
}
(async()=>{
  await trigger('/sample-0.txt');
  try {
    for (;;) {
      await update();
      await new Promise(resolve=>setTimeout(resolve,250));
    }
  } catch (e) { await trigger('/fixture-error'); }
})();
</script>""".encode()

class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.headers.get("Host") != self.server.peer:
            self.send_error(403)
            return
        path = self.path.partition("?")[0]
        item = dict(path=path, range=self.headers.get("Range", ""), validator=self.headers.get("If-Range", ""),
                    login=bool(self.headers.get("Cookie") or self.headers.get("Authorization")))
        self.server.events.append(item)
        if path == "/page":
            body, mime = PAGE, "text/html; charset=utf-8"
        elif path == "/protected":
            body, mime = RESTRICTED_PAGE, "text/html; charset=utf-8"
        elif path == "/phase":
            # Keep the fixture controller out of the list being tested.
            body, mime = str(self.server.phase).encode(), "text/plain; charset=utf-8"
        elif re.fullmatch(r"/sample-[0-4]\.txt",path):
            body, mime = SAMPLE, "text/plain; charset=utf-8"
        elif path in ("/v4-alias","/v4-bar","/v4-tile"):
            item["expected_query"] = parse_qs(self.path.partition("?")[2]) == {"q":["合成词"]}
            body, mime = PAGE, "text/html; charset=utf-8"
        elif path == "/sample.bin":
            body, mime = BODY, "application/octet-stream"
        elif path in ("/book.txt", "/excluded.txt"):
            # B19 recognizes explicitly named text documents. A similar
            # signed URL still requires a browser-owned session.
            body, mime = SAMPLE, "text/plain; charset=utf-8"
        else:
            self.send_error(404)
            return
        total = len(body)
        m = re.fullmatch(r"bytes=(\d+)-(\d+)", item["range"])
        if m:
            start, end = map(int, m.groups())
            if not 0 <= start <= end < total:
                self.send_error(416)
                return
            body = body[start:end + 1]
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{end}/{total}")
        else:
            self.send_response(200)
        if path == "/page":
            self.send_header("Set-Cookie", "fixture=yes; Path=/; SameSite=Lax; HttpOnly")
        self.send_header("ETag", '"fixture-v1"')
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Type", mime)
        self.send_header("Connection", "close")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        try:
            for n in range(0, len(body), 8192):
                if path=="/sample.bin" and n>=65536 and not self.server.resume.wait(25):
                    self.server.gate_failed.set()
                    return
                self.wfile.write(body[n:n+8192])
                if path == "/sample.bin" and len(body) > 1:
                    time.sleep(0.052)
        except (ConnectionResetError, ConnectionAbortedError, BrokenPipeError, OSError):
            pass


class Origin(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.peer = "127.0.0.1:" + str(self.server_port)
        self.url = "http://" + self.peer
        self.events = []
        self.phase = 0
        self.resume = threading.Event()
        self.resume.set()
        self.gate_failed = threading.Event()

    def __enter__(self):
        self.thread = threading.Thread(target=self.serve_forever, daemon=True)
        self.thread.start()
        return self

    def __exit__(self, *exc):
        self.resume.set()
        self.shutdown()
        self.server_close()
        self.thread.join(3)
        assert not self.thread.is_alive()


def rows(path, stmt, *args):
    if not path.is_file():
        return []
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro",uri=True,timeout=1)) as db:
        return list(db.execute(stmt, args))


class UI(Session):
    def __init__(self, folder, url=None):
        assert PACKAGE.resolve() == (TMP.resolve() / PACKAGE_NAME)
        assert folder.resolve().is_relative_to(DATA.resolve())
        super().__init__(src=PACKAGE, folder=folder, args=(url,) if url else ())
        self.fresh = not (self.root / "library.sqlite3").exists()

    def start(self):
        # Capture the actual program identity, not just the requested command.
        def digest(p):
            with p.open("rb") as f:
                h=hashlib.sha256()
                for b in iter(lambda:f.read(1024*1024),b""):
                    h.update(b)
                return h.hexdigest()
        pins={n:digest(PACKAGE/n) for n in ("zhi5.exe","zhi5.dll","zhi_ui.dll","libcef.dll")}
        expected=os.environ.get("ZHI_DATA_UI_SHA256")
        if expected:
            assert expected==pins["zhi_ui.dll"]
        super().start()
        actual=Path(psutil.Process(self.proc.pid).exe()).resolve(strict=True)
        assert actual==self.bin.resolve(strict=True)
        assert self.owns(self.hwnd)
        self.report("program", path=actual.relative_to(ROOT).as_posix(), hashes=pins)
        return self

    def has(self, label):
        state = self.read()
        return state and any(a == label and r[3] > 3 for _, a, r, d in state["hits"])

    def seen(self, label, seconds=8):
        wait(lambda: self.has(label), seconds, label)

    def click_at(self, x, y, button="left", pause=.24):
        # Leave the real pointer and foreground untouched. Send the down/up
        # pair together so the OS cannot insert an unrelated capture move
        # during a synthetic held button on an inactive test window.
        dpi = self.state()["scale"]
        pos = round(x*dpi) | (round(y*dpi) << 16)
        down, up, mask = {"left": (513,514,1), "right": (516,517,2), "middle": (519,520,16)}[button]
        self.msg(512,0,pos)
        time.sleep(.05)
        self.msg(down,mask,pos)
        self.msg(up,0,pos)
        time.sleep(pause)

    def click(self, label, depth=None, index=0, button="left", pause=.24):
        # Opening an empty tool surface may lose the first posted pair while
        # CEF hands back focus. Repeat the opener only on an unchanged empty
        # surface. A save, confirmation or other action is never repeated.
        origin=self.state()
        super().click(label,depth,index,button,pause)
        openers = {"Tool(Downloads)","Tool(Style)","Tool(Menu)","Tool(More)","Tool(Star)"}
        if label in openers and not origin["layers"] and button=="left":
            def unchanged():
                now=self.state()
                return not now["layers"] and all(now[k]==origin[k] for k in ("doc","active","ws","env","style","focus"))
            if unchanged():
                time.sleep(.5)
                if unchanged():
                    self.report("opener-retry",intent=label)
                    super().click(label,depth,index,button,pause)

    def nav(self, label):
        """Seek a visible row in the live popup, without mapping private data."""
        # A storage receipt may change the anchor and row heights just after
        # a file has been published. Use the settled position of the control.
        time.sleep(.12)
        for direction in (-2, 2):
            last = None
            for _ in range(24):
                state = self.state()
                rows = [(a,r,d) for _,a,r,d in state["hits"] if d > 0]
                entry = next(((a,r,d) for a,r,d in rows if a == label and r[3] >= 12), None)
                if entry:
                    time.sleep(.08)
                    if not any(a == label and r == entry[1] and d == entry[2]
                               for _,a,r,d in self.state()["hits"]):
                        continue
                    _, (x,y,w,h), d = entry
                    self.report("action", intent=label, depth=d, origin=[round(x),round(y)])
                    self.click_at(x+w/2, y+h/2, pause=.26)
                    return
                if last == rows or not state["popup"]:
                    break
                last = rows
                x,y,w,h = state["popup"]
                self.wheel(x+w*.6, y+h*.57, direction)
        self.report("unreachable", wanted=label, visible=[a for a,r,d in rows])
        raise AssertionError(f"cannot reach {label}")

    def enter(self, idx, text):
        self.nav(f"Focus(Transfer({idx}))")
        self.state(lambda s: s["focus"] == f"Some(Transfer({idx}))")
        self.type(str(text))

    def back(self):
        self.nav("Transfer(Back)")

    def style(self, name):
        name = style_for(name)
        self.clear_layers()
        if self.state()["style"] != name:
            tool(self, "Style")
            self.nav("Pick(Style)")
            self.state(lambda s: s["style"] == name and not s.get("writing_prefs"), 10)
            self.clear_layers()
        self.report("style", value=name)

    def jobs(self):
        rs=rows(self.root/"transfers"/"queue.sqlite3","SELECT id,payload FROM jobs ORDER BY id")
        return {i:json.loads(data)["job"] for i,data in rs}

    def saved_options(self):
        db=self.root/"transfers"/"queue.sqlite3"
        if not rows(db,"SELECT name FROM sqlite_schema WHERE type='table' AND name='transfer_defaults'"):
            return []
        return [json.loads(v) for v, in rows(db,"SELECT payload FROM transfer_defaults")]

    def browser(self):
        values=self.db("SELECT state_json FROM profile WHERE singleton=1")
        return json.loads(values[0][0]) if values and values[0][0] else {}

    def prefs(self):
        return self.browser().get("prefs", {})

    def job(self, phase, jid=1, timeout=24):
        def alive():
            j=self.jobs().get(jid)
            return j if j and j["phase"]==phase else None
        try:
            j=wait(alive,timeout,f"job {jid} should reach {phase}")
        except TimeoutError:
            self.report("timeout", states={i:v["phase"] for i,v in self.jobs().items()})
            raise
        self.report("phase", job=jid, phase=phase, received=j["received"],parts=len(j["parts"]))
        return j

    def db(self, stmt, *params):
        return rows(self.root/"library.sqlite3",stmt,*params)

    def ready(self, web=False):
        # An empty internal start page is usable offline and may have no route.
        def ready_state(s):
            if s["loading"]:
                return False
            return bool(s["route"] and s["web"] and s["doc"]) if web else not s["web"]
        self.state(ready_state,18)
        # CEF posts the initial hand-off of focus after load completion.
        time.sleep(.64)
        assert self.state()["grants"]==0
        if self.fresh:
            self.fresh=False
            assert self.state()["style"]=="Lumen"
            if MIRROR:
                self.style("Lumen")

    def shot_safe(self,name):
        before = self.state()
        assert before["focus"] != "Some(Transfer(7))"
        name = re.sub(r"-(lumen|elegant)-", "-"+before["style"].lower()+"-", name)
        self.report("presentation", style=before["style"], file=name+".png",
                    document=before["doc"], layers=before["layers"], area=before["popup"],
                    pin=before["studio"]["size"] if before["studio"]["pin"] else None)
        self.shot(name)
        return before

    def safe_trace(self, *needles):
        def strings(value):
            if isinstance(value, str):
                yield value
            elif isinstance(value, dict):
                for item in value.values():
                    yield from strings(item)
            elif isinstance(value, list):
                for item in value:
                    yield from strings(item)
        state=self.state()
        for value in strings(state):
            assert all(str(needle) not in value for needle in needles)
        assert state["grants"]==0 and state["error_count"]==0

    def start_download(self):
        tool(self,"Downloads")
        self.seen("Transfer(Page(Downloads(New)))")
        return self.state()

    def __exit__(self,*err):
        if err[0] and self.proc.poll() is None:
            state=self.read()
            if state:
                self.report("failure", style=state["style"], focus=state["focus"], top=state["top"],
                            items=[a for _,a,r,d in state["hits"] if d>0])
                if state["focus"]=="Some(Transfer(7))":
                    self.close()
                    return
        super().__exit__(*err)


def queue(folder, site):
    dest=folder/"files"
    make_scratch(dest)
    occupied=dest/"样本 文件.bin"
    occupied.write_bytes(b"keep me")
    url=site.url+"/sample.bin"
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        before=app.state()["web"]
        app.start_download()
        assert app.state()["web"]==before
        app.shot_safe("01-lumen-downloads")
        app.nav("Transfer(Page(Downloads(New)))")
        app.enter(1,url)
        app.enter(2,occupied.name)
        app.enter(3,dest)
        app.nav("Transfer(Download(Preview))")
        app.seen("Transfer(Download(Start))")
        app.safe_trace(url, str(dest), occupied.name)
        assert not [r for r in site.events if r["path"]=="/sample.bin"]
        app.shot_safe("02-public-confirmation")
        # The real server stops at an explicit per-part boundary. A slow GPU
        # capture should not let the transfer finish before pause is exercised.
        site.resume.clear()
        app.nav("Transfer(Download(Start))")
        app.job("Running")
        app.seen("Transfer(Download(Apply(1, Pause)))")
        wait(lambda:app.jobs()[1]["received"]>0,10)
        app.shot_safe("03-lumen-progress")
        app.nav("Transfer(Download(Apply(1, Pause)))")
        stopped=app.job("Paused")
        site.resume.set()
        assert not site.gate_failed.is_set()
        assert 0<stopped["received"]<len(BODY)
        assert len(stopped["parts"])==4
        app.clear_layers()
        app.style("Elegant")
        app.start_download()
        app.shot_safe("04-elegant-paused")
        app.nav("Transfer(Page(Downloads(Item(1))))")
        app.nav("Transfer(Page(Downloads(Parts(1))))")
        app.shot_safe("05-elegant-fragments")
        app.clear_layers()
        app.safe_trace(url)
    first=len(site.events)
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        assert app.state()["style"]==style_for("Elegant")
        app.start_download()
        paused=app.job("Paused")
        assert paused["received"]==stopped["received"]
        app.nav("Transfer(Download(Apply(1, Resume)))")
        if app.has("Transfer(Download(Confirm))"):
            app.nav("Transfer(Download(Confirm))")
        app.job("Running")
        app.shot_safe("06-elegant-resumed")
        done=app.job("Completed")
        out=Path(done["path"])
        assert done["sha256"]==SHA
        assert hashlib.sha256(out.read_bytes()).hexdigest()==SHA
        assert out.name=="样本 文件 (1).bin" and occupied.read_bytes()==b"keep me"
        hits=[r for r in site.events if r["path"]=="/sample.bin"]
        assert all(not r["login"] for r in hits)
        partial=[str(p["start"]+p["written"])+"-" for p in paused["parts"] if p["written"]]
        assert any(r["range"].removeprefix("bytes=").startswith(tuple(partial)) and r["validator"]=='"fixture-v1"'
                   for r in site.events[first:] if r["path"]=="/sample.bin")
        app.report("resumed-from-verified-bytes", sha256=SHA, ranged=len(hits),
                   source_cookie=any(r["login"] for r in site.events if r["path"]=="/book.txt"),
                   download_credentials=False)
        app.nav("Transfer(Page(Downloads(Item(1))))")
        # Verify the real drag preparation without sending anything to another
        # application or simulating desktop input. No bytes may be changed.
        app.nav("Transfer(Page(Downloads(DragFile(1))))")
        app.nav("Transfer(Download(PrepareDrag(1)))")
        app.seen("Transfer(Download(Drag(1)))")
        try:
            with out.open("r+b"):
                raise AssertionError("verified drag source did not exclude writers")
        except PermissionError:
            pass
        app.shot_safe("07-drag-ready")
        app.nav("Transfer(Download(CancelDrag(1)))")
        with out.open("r+b") as released:
            assert hashlib.sha256(released.read()).hexdigest()==SHA
        app.report("drag-cancelled", held=True, released=True, external_drop=False)
        app.back()
        app.nav("Transfer(Download(Move(1)))")
        app.shot_safe("08-reversible-move")
        app.nav("Transfer(Download(Recover))")
        wait(lambda:not out.exists(),8)
        recovered=Path(app.jobs()[1]["path"])
        assert hashlib.sha256(recovered.read_bytes()).hexdigest()==SHA
        time.sleep(.6)
        app.nav("Transfer(Download(Move(1)))")
        app.nav("Transfer(Download(Recover))")
        wait(lambda:out.exists() and not recovered.exists(),8)
        time.sleep(.6)
        app.nav("Transfer(Download(Apply(1, Forget)))")
        app.nav("Transfer(Download(Confirm))")
        wait(lambda:not app.jobs(),8)
        assert hashlib.sha256(out.read_bytes()).hexdigest()==SHA and occupied.read_bytes()==b"keep me"
        app.safe_trace(url)
        app.report("records-removed-files-intact", count=2)


def sniff(folder,site):
    dest=folder/"resources"
    make_scratch(dest)
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        wait(lambda:len([r for r in site.events if r["path"]=="/book.txt"])>=2)
        time.sleep(.7)
        before=app.state()
        tool(app,"Sniff")
        app.shot_safe("01-lumen-resources")
        app.nav("Transfer(Page(Sniff(Search)))")
        app.enter(18,"book")
        app.nav("Transfer(Resource(Search))")
        app.shot_safe("02-resource-results")
        state=app.state()
        assert state["web"]==before["web"]
        selections=[a for _,a,r,d in state["hits"] if a.startswith("Transfer(Resource(Select(")]
        assert len(selections)==1,selections
        rid=int(re.search(r"Select\((\d+)\)",selections[0])[1])
        app.nav(f"Transfer(Page(Sniff(Detail({rid}))))")
        app.shot_safe("03-resource-detail")
        start=len(site.events)
        app.nav(selections[0])
        app.back()
        app.nav("Transfer(Page(Sniff(Save)))")
        app.enter(19,dest)
        app.nav("Transfer(Resource(Review))")
        app.safe_trace(site.url+"/book.txt","synthetic")
        app.shot_safe("04-resource-confirm")
        assert len(site.events)==start
        app.nav("Transfer(Resource(Save))")
        done=app.job("Completed")
        assert Path(done["path"]).read_bytes()==SAMPLE
        assert not any(r["login"] for r in site.events[start:])
        app.report("resource-download", metadata_replay=False, credentials_forwarded=False)
        app.nav("Transfer(Page(Sniff(Clear)))")
        app.nav("Transfer(Resource(Clear))")
        assert not any("Resource(Select(" in a for _,a,r,d in app.state()["hits"])
        assert Path(done["path"]).read_bytes()==SAMPLE
        app.clear_layers()
        app.style("Elegant")
        tool(app,"Sniff")
        app.shot_safe("05-elegant-cleared")
        app.safe_trace(site.url+"/book.txt")

def external_handoff(folder,site):
    """Use an isolated non-networking receiver instead of any installed program."""
    import subprocess
    path=folder/"zhi-qa-handoff-中文 空格"
    path.mkdir()
    receiver=path/"接收 样本.exe"
    pending=path/"暂存.exe"
    source=ROOT/"native/data/tests/fixtures/receiver.rs"
    compiler=TMP/"tools/cargo/bin/rustc.exe"
    assert source.is_file() and compiler.is_file()
    subprocess.run([str(compiler),"--edition=2024",str(source),"-o",str(pending)],
                   creationflags=subprocess.CREATE_NO_WINDOW,stdin=subprocess.DEVNULL,
                   check=True,timeout=90)
    original=hashlib.sha256(pending.read_bytes()).hexdigest()
    args=receiver.with_suffix(".args")
    url=site.url+"/external?mode=only&copies=1"
    prepare="Transfer(Download(Prepare))"
    confirm="Transfer(Download(Handoff))"
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        app.start_download()
        app.nav("Transfer(Page(Downloads(New)))")
        app.enter(1,url)
        app.enter(2,"合成与空格 样本.txt")
        app.nav("Transfer(Page(Downloads(External)))")
        app.nav("Transfer(Download(Program(Custom)))")
        app.enter(8,receiver)
        app.safe_trace(str(receiver),url)
        app.nav(prepare)
        time.sleep(.9)
        assert not app.has(confirm) and not args.exists()
        app.shot_safe("01-missing")
        pending.rename(receiver)
        app.nav(prepare)
        app.seen(confirm)
        app.shot_safe("02-boundary")
        app.back()
        assert not args.exists()
        app.nav(prepare)
        app.seen(confirm)
        receiver.rename(pending)
        try:
            app.nav(confirm)
            time.sleep(.9)
            assert not args.exists() and not app.has(confirm)
            app.shot_safe("03-disappeared")
        finally:
            assert not receiver.exists()
            pending.rename(receiver)
        app.back()
        app.nav(prepare)
        app.seen(confirm)
        app.nav(confirm)
        wait(lambda:args.is_file() and args.read_text("utf-8")==url,9,"argv changed")
        app.nav("Transfer(Page(Downloads(ConfirmReceipt(1))))")
        app.shot_safe("04-receipt")
        app.back()
        app.nav(prepare)
        time.sleep(.65)
        assert not app.has(confirm)
        app.shot_safe("05-duplicate")
        app.nav("Transfer(Page(Downloads(ConfirmReceipt(1))))")
        app.nav("Transfer(Download(ReleaseHandoff(1)))")
        app.nav(prepare)
        app.seen(confirm)
        app.back()
        assert not app.jobs()
        assert hashlib.sha256(receiver.read_bytes()).hexdigest()==original
        assert not any(v["path"]=="/external" for v in site.events)
        app.safe_trace(url,str(receiver))
        app.report("external-checked", receiver_sha256=original, arguments=1,
                   arguments_sha256=hashlib.sha256(args.read_bytes()).hexdigest(),
                   cancelled=True, rechecked=True, duplicate_stopped=True, released=True,
                   receiver_only=True, downloaded=0)


def protected_resources(folder,site):
    """Revoke an unsent download and an independently approved resource list."""
    dest=folder/"pending"
    make_scratch(dest)
    with UI(folder,site.url+"/protected") as app:
        app.ready(True)
        def phase(n):
            site.phase=n
            app.state(lambda s:s["restricted"]==(n%2==1),12)
            paths=lambda: [r["path"] for r in site.events]
            wait(lambda:f"/sample-{n}.txt" in paths() or "/fixture-error" in paths(),
                 9, f"synthetic resource phase {n}")
            assert "/fixture-error" not in paths()
            time.sleep(.5)
            app.report("protection", phase=n, restricted=app.state()["restricted"])
        def ids(state):
            return [int(m[1]) for _,label,area,_ in state["hits"]
                    if area[3]>8 and (m:=re.fullmatch(r"Transfer\(Resource\(Select\((\d+)\)\)\)",label))]
        def current():
            row=app.state(lambda s:len(ids(s))==1,7)
            return ids(row)[0]
        def empty():
            return not any(n for field,n in app.state()["draft_lengths"]
                           if field in ("Transfer(1)","Transfer(2)","Transfer(3)","Transfer(19)"))
        phase(0)
        tool(app,"Sniff")
        first=current()
        app.nav(f"Transfer(Page(Sniff(Detail({first}))))")
        app.nav(f"Transfer(Resource(New({first})))")
        app.seen("Focus(Transfer(1))")
        assert not empty()
        app.nav("Float")
        try:
            app.switch_window(2)
            app.seen("Focus(Transfer(1))")
            assert not empty()
            app.shot_safe("01-child-draft")
            phase(1)
            wait(empty,4,"revoked source fields still present")
            assert not app.has("Transfer(Download(Preview))")
            app.shot_safe("02-child-revoked")
            phase(2)
            assert empty() and not app.has("Transfer(Download(Preview))")
            app.nav("Panel(Merge)")
            app.switch_window(1)
        finally:
            if app.id==2:
                if app.owns(app.hwnd):
                    app.msg(16)
                    time.sleep(.4)
                app.switch_window(1)
        app.clear_layers()
        tool(app,"Sniff")
        second=current()
        assert first!=second
        app.nav(f"Transfer(Resource(Select({second})))")
        app.nav("Transfer(Page(Sniff(Save)))")
        app.enter(19,dest)
        app.nav("Transfer(Resource(Review))")
        app.seen("Transfer(Resource(Save))")
        app.shot_safe("03-awaiting-confirmation")
        phase(3)
        app.state(lambda s:not ids(s))
        assert not app.has("Transfer(Resource(Save))") and empty()
        app.shot_safe("04-protected")
        phase(4)
        third=current()
        assert len(set((first,second,third)))==3
        assert not app.has("Transfer(Resource(Save))")
        app.shot_safe("05-new-only")
        samples=[r["path"] for r in site.events if r["path"].startswith("/sample-")]
        assert samples==[f"/sample-{i}.txt" for i in range(5)]
        assert not app.jobs() and not any(dest.iterdir())
        app.safe_trace(site.url+"/sample-")
        app.report("resource-revocation", observations=[first,second,third], restricted_attempts=2,
                   child_fields_cleared=True, approval_cleared=True, downloaded=0)

def arc(folder,site):
    file=folder/"Arc Data Export.md"
    file.write_text(("# Arc Data Export\n## 空间 甲\n### Favorites\n- [文献甲]({}/never-1)\n"
                     "### Pinned Tabs\n- 文件夹：\n  - [文献乙]({}/never-2)\n- [重复]({}/never-1)\n"
                     "## 空间 乙\n- [不安全](javascript:alert)\n### Tabs\n- [文献丙]({}/never-3)\n")
                    .format(*(site.url for _ in range(4)))+
                    "".join(f"- [重名 {i}]({site.url}/never-2)\n" for i in range(17)),
                    encoding="utf-8")
    wanted=hashlib.sha256(file.read_bytes()).hexdigest()
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        app.style("Elegant")
        tool(app,"Import")
        app.enter(5,file)
        app.nav("Transfer(Import(Preview))")
        app.seen("Transfer(Page(Import(Records)))")
        app.shot_safe("01-arc-preview")
        app.nav("Transfer(Page(Import(Records)))")
        app.nav("Transfer(Import(SelectFiltered))")
        app.shot_safe("02-arc-order")
        app.nav("Transfer(Page(Import(Destination)))")
        app.nav("Transfer(Import(Approve))")
        app.nav("Transfer(Page(Import(Issues)))")
        app.nav("Transfer(Import(IssueOffset(1)))")
        app.nav("Transfer(Import(IssueOffset(2)))")
        app.seen("Transfer(Page(Import(Record(20))))")
        app.shot_safe("02b-skipped-full")
        app.nav("Transfer(Page(Import(Record(20))))")
        app.shot_safe("02c-last-duplicate")
        app.back()
        app.back()
        app.report("arc-reasons", skipped=18, pages=3, last_record=20)
        app.nav("Transfer(Import(Commit))")
        app.seen("Transfer(Page(Home))")
        app.shot_safe("03-arc-report")
        records=app.db("SELECT title,folder FROM records WHERE batch IS NOT NULL ORDER BY id")
        assert len(records)==3,records
        assert [a for a,b in records]==["文献甲","文献乙","文献丙"]
        assert "文件夹" in records[1][1] and "Pinned Tabs" in records[1][1]
        assert not any(r["path"].startswith("/never") for r in site.events)
        assert hashlib.sha256(file.read_bytes()).hexdigest()==wanted
        app.report("arc-order",titles=[v[0] for v in records],captured=len(records),automatic_visits=0)
        app.nav("Transfer(Import(Batches))")
        app.seen("Transfer(Page(Import(Undo(0))))")
        app.nav("Transfer(Page(Import(Undo(0))))")
        app.nav("Transfer(Import(Undo(0)))")
        wait(lambda:not app.db("SELECT * FROM imports"))
        assert not app.db("SELECT id FROM records WHERE batch IS NOT NULL")
        assert hashlib.sha256(file.read_bytes()).hexdigest()==wanted
        app.safe_trace(str(file),"不安全")
        app.shot_safe("04-arc-undone")
        app.report("arc-undo",source_sha256=wanted)


def share_policy(folder,site):
    """Reproduce the stale approval, then delete just one of two copies."""
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        owner=app.state()["ws"]
        app.click("Show(Create)")
        app.type("Scene B")
        app.click("Create")
        dest=app.state(lambda s:s["ws"]!=owner and not s["popup"])["ws"]
        app.click(f"Space({owner})")
        app.state(lambda s:s["ws"]==owner and not s["popup"])
        original="ALPHA / BETA"
        tool(app,"Note")
        app.type(original)
        app.nav("SaveNote")
        row=wait(lambda:app.db("SELECT id FROM records WHERE workspace=? AND kind=3 AND body=?",
                               owner,original),8)[0][0]

        def copies():
            return app.db("SELECT id,body,url,tab,document FROM records "
                          "WHERE workspace=? AND kind=4 ORDER BY id",dest)
        def policy_toggle(allow,snap):
            app.clear_layers()
            tool(app,"History")
            app.nav("Transfer(Manage)")
            app.nav("Transfer(Page(Import(Policy(ConfirmShare))))")
            app.shot_safe(snap)
            app.nav("Transfer(Import(Policy(Share)))")
            if not allow:
                wait(lambda:app.db("PRAGMA user_version")==[(5,)],8)
            expected=[] if allow else [(owner,)]
            wait(lambda:app.db("SELECT workspace FROM share_denials")==expected,8)
            app.report("share-setting",allowed=allow,workspace=owner)
        def start_quote(text):
            app.clear_layers()
            tool(app,"Note")
            app.nav(f"RecordOpen({row})")
            app.nav(f"Book(Show(Share({row})))")
            app.state(lambda s:s["focus"]=="Some(Quote)")
            app.type(text)
            app.nav(f"Book(Preview({dest}))")
        def approval():
            return next((a for _,a,r,d in app.state()["hits"]
                         if re.fullmatch(r"Book\(Share\(\d+\)\)",a) and d>0 and r[3]>3),None)

        policy_toggle(False,"01-disable")
        start_quote(original)
        time.sleep(.72)
        app.shot_safe("02-denied")
        assert not approval() and not copies()
        policy_toggle(True,"03-restore")
        start_quote(original)
        first=wait(approval,8)
        app.shot_safe("04-preview")
        app.nav("Focus(Quote)")
        app.key("end")
        for _ in " / BETA":
            app.key("back",.04)
        wait(lambda:not approval(),5)
        assert not copies()
        app.shot_safe("05-edited")
        app.nav(f"Book(Preview({dest}))")
        second=wait(approval,8)
        assert second!=first
        app.shot_safe("06-confirm")
        app.nav(second)
        wait(lambda:len(copies())==1,8)
        keep,=copies()
        assert keep[1:]==("ALPHA","",0,0)
        start_quote("BETA")
        third=wait(approval,8)
        assert len({first,second,third})==3
        app.nav(third)
        wait(lambda:len(copies())==2,8)
        preserve,remove=copies()
        assert preserve==keep and remove[1:]==("BETA","",0,0)
        assert len(app.db("SELECT copy FROM excerpt_origins WHERE source=?",row))==2
        app.clear_layers()
        tool(app,"Note")
        app.nav(f"RecordOpen({row})")
        app.nav(f"Book(Show(Remove({row})))")
        app.seen(f"Book(CopyRemoval({remove[0]}))")
        app.shot_safe("07-keep-all")
        app.nav(f"Book(CopyRemoval({keep[0]}))")
        app.nav(f"Book(CopyRemoval({keep[0]}))")
        app.nav(f"Book(CopyRemoval({remove[0]}))")
        app.shot_safe("08-remove-one")
        app.nav("Book(Delete)")
        wait(lambda:not app.db("SELECT id FROM records WHERE id=?",row),8)
        assert copies()==[keep] and not app.db("SELECT copy FROM excerpt_origins WHERE source=?",row)
        app.safe_trace(site.url,original)
        app.report("share-policy-checked",denied=True,edit_revoked=True,approvals=3,
                   copied=2,retained=1,removed=1,source_removed=True,metadata=False)


def legacy_visibility(folder,site):
    base=folder/"显示与固定"/"browser-data"
    make_scratch(base.parent)
    base.mkdir()
    raw={"toolbar":{"snifferButton":False,"downloadsButton":False},
         "personal":{"layout":{"name":"保留旧按钮","order":["downloads","media"]}}}
    source=base/"preferences.json"
    rollback="Transfer(Import(Layout(Undo)))"
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        def current():
            p=app.prefs()
            return (p.get("layouts") or [{}])[p.get("layout",0)]
        wait(lambda:current().get("name"))
        initial=current()
        def apply(label,first=False,override=False):
            data=json.dumps(raw,ensure_ascii=False).encode()
            source.write_bytes(data)
            app.clear_layers()
            tool(app,"Import")
            if first:
                app.enter(5,base.parent)
            app.nav("Transfer(Import(Preview))")
            app.seen("Transfer(Page(Import(Layout(Home))))")
            app.nav("Transfer(Page(Import(Layout(Home))))")
            app.nav("Transfer(Page(Import(Layout(Tools))))")
            if override:
                app.nav("Transfer(Import(Layout(ResolvePin(0, Downloads))))")
                app.shot_safe("06-override")
            app.nav("Transfer(Import(Layout(Toggle(Bar))))")
            app.nav("Transfer(Import(Layout(Preview)))")
            app.shot_safe(label)
            app.nav("Transfer(Import(Layout(Apply)))")
            wait(lambda:"保留旧按钮" in current()["name"],10)
            assert source.read_bytes()==data
            app.clear_layers()
        def undo():
            app.clear_layers()
            tool(app,"Import")
            app.nav(rollback)
            wait(lambda:current()==initial,10)
            app.clear_layers()
        apply("01-hide",first=True)
        changed=current()
        assert set(changed["hidden"])=={"Downloads","Sniff"}
        assert not any(tool_id in changed[field] for field in ("pinned","right","left","title","more")
                       for tool_id in ("Downloads","Sniff"))
        assert not app.has("Tool(Downloads)") and not app.has("Tool(Sniff)")
        app.click("NewTab")
        app.state(lambda s:s["focus"]=="Some(Address)" and not s["web"])
        app.type("/dl")
        app.key("enter")
        app.seen("Transfer(Page(Downloads(New)))")
        wait(lambda:any(t["url"]=="zhi://downloads" for t in app.browser()["tabs"]))
        app.shot_safe("02-alias")
        undo()
        # The alias is an internal center with no document. Return to the
        # original web page before asserting sniffing actions and ownership.
        web=next(t["id"] for t in app.browser()["tabs"] if t["url"]==site.url+"/page")
        app.click(f"Choose({web})")
        app.ready(True)
        raw["personal"]["layout"]["pins"]=["downloads","media"]
        apply("03-pins")
        pinned=current()
        assert pinned["pinned"]==["Downloads","Sniff"] and not pinned["hidden"]
        assert not pinned["docks"] and not pinned["dock_widths"]
        app.click("Tool(Sniff)")
        app.seen("Transfer(Page(Sniff(Search)))")
        app.shot_safe("04-sniff")
        app.clear_layers()
        app.click("Tool(Downloads)")
        app.seen("Transfer(Page(Downloads(New)))")
        app.shot_safe("05-downloads")
        undo()
        apply("07-resolved",override=True)
        mixed=current()
        assert mixed["pinned"]==["Sniff"] and mixed["hidden"]==["Downloads"]
        assert app.has("Tool(Sniff)") and not app.has("Tool(Downloads)")
        assert not mixed["docks"] and not mixed["dock_widths"]
        undo()
        assert not app.jobs()
        app.report("legacy-entrypoints",hidden=2,pinned=2,alias="/dl",launches=0,docks=0,
                   changed=1,unchanged=1,undos=3)


def legacy_rules(folder,site):
    from accessible import view
    import subprocess
    source=folder/"规则 旧资料"/"browser-data"
    make_scratch(source.parent)
    source.mkdir()
    path=source/"personal-rules.json"
    def rule(i,kind,pattern,value):
        return {"id":f"retired{i}","kind":kind,"match":pattern,"value":value,"enabled":True}
    legacy={"version":1,"paused":False,"items":[
        rule(1,"zoom","127.0.0.1","125"),rule(2,"volume","two.test","55"),
        rule(3,"folder","zip","C:\\DO_NOT_COPY"),rule(4,"route","one.test","DO_NOT_COPY"),
        rule(5,"script","one.test","DO_NOT_COPY"),rule(6,"completed","bin","notify"),
        rule(7,"reader","three.test",""),
    ]}
    original=json.dumps(legacy).encode()
    path.write_bytes(original)
    prefs={"_encryptedAiKey":"DO_NOT_COPY","_encryptedSubscription":"DO_NOT_COPY",
        "proxy":{"mixedPort":17890,"apiPort":19090,"enabled":True,"autoStart":False,"secret":"DO_NOT_COPY"},
        "ai":{"model":"DO_NOT_COPY","baseUrl":"https://DO_NOT_COPY","temperature":0.5,
              "maxInputChars":12000,"stream":True,"searchMode":"none"}}
    (source/"preferences.json").write_text(json.dumps(prefs),encoding="utf8")
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        def label(stage):
            assert app.owns(app.hwnd) and app.profile.resolve().is_relative_to(folder.resolve())
            process=psutil.Process(app.proc.pid)
            assert Path(process.exe()).samefile(app.bin)
            assert '--profile-root='+str(app.profile) in process.cmdline()
            executable=Path(os.environ["SystemRoot"])/"System32/WindowsPowerShell/v1.0/powershell.exe"
            checked=subprocess.run([str(executable),"-NoProfile","-NonInteractive","-File",
                str(Path(__file__).with_name("check_label.ps1")),"-OwnerProcess",str(app.proc.pid),
                "-WindowHandle",str(app.hwnd),"-CheckName",stage],capture_output=True,
                timeout=14,creationflags=subprocess.CREATE_NO_WINDOW)
            assert checked.returncode==0 and checked.stdout.strip()==b"PASS",(
                stage,checked.returncode,checked.stderr[:180])
            app.report("label-verified",check=stage)
        def titles():
            names=["".join(n["name"].split()) for n in view(app)]
            assert not any("DO_NOT_COPY" in value for value in names)
            return "".join(names)
        def stored():
            value=app.browser().get("lab_config") or {}
            return [r for s,rows in value.get("work",{}).get("books",[]) for r in rows]
        def choose():
            app.nav("Transfer(Import(Layout(Rule(0))))")
            app.nav("Transfer(Import(Layout(RulePage(1))))")
            app.nav("Transfer(Import(Layout(Rule(5))))")
            app.nav("Transfer(Page(Import(Layout(SubmitRules))))")
            app.seen("Transfer(Import(Layout(ApplyRules)))")
        tool(app,"Import")
        app.enter(5,source.parent)
        app.nav("Transfer(Import(Preview))")
        app.seen("Transfer(Page(Import(Layout(Home))))")
        app.nav("Transfer(Page(Import(Layout(Home))))")
        app.nav("Transfer(Page(Import(Layout(Permissions))))")
        wait(lambda:"逐条核对旧规则" in titles())
        label("ports")
        app.shot_safe("01-permissions")
        app.nav("Transfer(Page(Import(Layout(Rules))))")
        app.seen("Transfer(Import(Layout(Rule(0))))")
        assert not any(app.has(f"Transfer(Import(Layout(Rule({i}))))") for i in (2,3,4))
        app.shot_safe("02-selected")
        choose()
        assert not stored()
        app.shot_safe("03-review")
        path.write_text(json.dumps({**legacy,"paused":True}),encoding="utf8")
        app.nav("Transfer(Import(Layout(ApplyRules)))")
        label("stale")
        assert not stored()
        app.shot_safe("04-stale")
        path.write_bytes(original)
        app.nav("Transfer(Import(Layout(ApplyRules)))")
        wait(lambda:len(stored())==2,10)
        saved=stored()
        assert [(r["kind"],r["match"],r["value"]) for r in saved]==[
            ("zoom","127.0.0.1","125"),("completed","bin","notify")]
        assert all(not r["enabled"] and "retired" not in r["id"] for r in saved)
        assert "DO_NOT_COPY" not in json.dumps(app.browser())
        app.shot_safe("05-disabled")
        app.nav("Transfer(Import(Layout(RulePage(0))))")
        choose()
        app.nav("Transfer(Import(Layout(ApplyRules)))")
        label("repeated")
        assert stored()==saved
        app.shot_safe("06-duplicate")
        app.clear_layers()
        tool(app,"Rules")
        app.nav("Lab(Activity(Rule(Undo)))")
        wait(lambda:not stored(),10)
        app.shot_safe("07-undo")
        app.safe_trace("DO_NOT_COPY",str(source))
        assert path.read_bytes()==original
        app.report("legacy-rules-checked",selected=2,inactive=2,stale_blocked=True,
            repeated=0,remaining=0,old_unchanged=True)


def legacy_files(folder,site):
    from accessible import view
    source=folder/"旧下载"
    make_scratch(source)
    index=source/"downloads.json"
    index.write_text(json.dumps([{
        "id":"dl_123_abc","filename":"sample.bin","downloadedSize":7,"totalSize":7,
        "status":"completed","savePath":"DO_NOT_USE","url":site.url+"/never-replay",
    }]),encoding="utf8")
    prior=index.read_bytes()
    selected=folder/"个人 选取.bin"
    digest=hashlib.sha256(b"correct").hexdigest()
    verdicts=[]
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        tool(app,"Import")
        app.enter(5,source)
        app.nav("Transfer(Import(Preview))")
        app.seen("Transfer(Page(Import(Records)))")
        app.nav("Transfer(Page(Import(Records)))")
        app.nav("Transfer(Page(Import(Record(0))))")
        app.nav("Transfer(Import(CompareFile(0)))")
        app.enter(26,selected)
        app.enter(27,digest)
        def examine(payload,expected,label):
            selected.write_bytes(payload)
            app.nav("Transfer(Import(InspectFile(0)))")
            wait(lambda:any("再次核对" in n["name"] and expected in n["name"]
                            for n in view(app)),10,f"cannot verify {expected}")
            assert selected.read_bytes()==payload and index.read_bytes()==prior
            verdicts.append(expected)
            app.shot_safe(label)
            app.back()
        examine(b"short","长度不同","01-length")
        examine(b"invalid","摘要不同","02-digest")
        examine(b"correct","摘要一致","03-matched")
        app.back()
        app.nav("Transfer(Import(CompareFile(0)))")
        app.enter(26,selected)
        examine(b"correct","未核验完整性","04-unverified")
        assert not app.jobs() and not app.db("SELECT id FROM records WHERE batch IS NOT NULL")
        assert not any(r["path"]=="/never-replay" for r in site.events)
        app.safe_trace(str(selected),digest,"DO_NOT_USE")
        app.report("legacy-files-checked",verdicts=verdicts,untouched=True,created=0)


def old(folder,site):
    src=Path(os.environ.get("ZHI_DATA_FIXTURE",DATA/"fixture-SpCJe4"/"zhi-e2e-FKbm1K"))
    assert src.parent.parent==DATA and src.parent.name.startswith("fixture-") and src.name.startswith("zhi-e2e-")
    assert src.resolve(strict=True)==src
    def hashes():
        out={}
        def visit(path):
            for p in path.iterdir():
                assert not p.is_symlink() and not (getattr(p.lstat(),"st_file_attributes",0)&0x400)
                if p.is_dir():
                    visit(p)
                elif p.is_file():
                    out[p.relative_to(src).as_posix()]=hashlib.sha256(p.read_bytes()).hexdigest()
        visit(src)
        return out
    before=hashes()
    assert len(before)==80
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        initial=app.state()
        tool(app,"Import")
        app.enter(5,src)
        app.nav("Transfer(Import(Preview))")
        app.seen("Transfer(Page(Import(Layout(Home))))")
        app.shot_safe("01-v4-preview")
        app.nav("Transfer(Page(Import(Layout(Home))))")
        app.nav("Transfer(Page(Import(Layout(Tools))))")
        app.shot_safe("02-v4-layout")
        app.nav("Transfer(Import(Layout(Toggle(Bar))))")
        app.back()
        app.nav("Transfer(Page(Import(Layout(Look))))")
        app.nav("Transfer(Import(Layout(Toggle(Style))))")
        app.nav("Transfer(Import(Layout(Preview)))")
        app.shot_safe("03-v4-confirm")
        app.nav("Transfer(Import(Layout(Apply)))")
        app.state(lambda s:s["style"]=="Elegant")
        assert app.state()["active"]==initial["active"] and app.state()["doc"]==initial["doc"]
        app.shot_safe("04-v4-elegant")
        app.nav("Transfer(Import(Layout(Undo)))")
        app.state(lambda s:s["style"]==initial["style"])
        assert app.state()["active"]==initial["active"] and app.state()["doc"]==initial["doc"]
        app.nav("Transfer(Page(Import(Overview)))")
        app.nav("Transfer(Page(Import(Records)))")
        app.nav("Transfer(Import(SelectFiltered))")
        app.nav("Transfer(Page(Import(Destination)))")
        app.nav("Transfer(Import(Approve))")
        app.nav("Transfer(Import(Commit))")
        app.seen("Transfer(Page(Home))")
        assert len(app.db("SELECT id FROM records WHERE batch IS NOT NULL"))==4
        app.safe_trace(str(src))
        app.shot_safe("05-v4-records")
        app.report("v4-import",selected_records=4,style_round_trip=True,same_document=True)
    assert hashes()==before


def backup(folder,site):
    backup_file=folder/"资料备份.zhibackup"
    restored=folder/"恢复副本"
    key="only-test-7341"
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        app.click("Tool(Star)")
        app.click("SaveStar")
        app.state(lambda s:s.get("marks"))
        app.clear_layers()
        tool(app,"Import")
        app.nav("Transfer(Page(Import(Backup)))")
        app.enter(11,backup_file)
        app.enter(7,key)
        app.safe_trace(key,str(backup_file))
        app.nav("Transfer(Import(Backup))")
        app.seen("Transfer(Page(Import(Restore)))",25)
        app.shot_safe("01-archive-check")
        raw=backup_file.read_bytes()
        assert key.encode() not in raw and site.url.encode() not in raw
        app.nav("Transfer(Page(Import(Restore)))")
        app.enter(6,restored)
        app.enter(7,key)
        app.nav("Transfer(Import(Restore))")
        wait(lambda:(restored/"library.sqlite3").is_file(),25)
        time.sleep(.6)
        n=rows(restored/"library.sqlite3","SELECT count(*) FROM records WHERE kind=1")
        assert n==[(1,)]
        app.safe_trace(key,str(backup_file))
        app.shot_safe("02-copy-verified")
        app.report("archive-restored",bookmarks=1,bytes=len(raw))
    for p in (folder/"app.log",folder/"events.ndjson",folder/"profile/Default/qa-window-1.json"):
        assert key.encode() not in p.read_bytes()


def portable(folder,site):
    """No database seeding. A normal backup from one QA device is the input to another."""
    donor=folder/"donor"
    backup(donor,site)
    file=donor/"资料备份.zhibackup"
    raw=file.read_bytes()
    original=hashlib.sha256(raw).hexdigest()
    key="only-test-7341"
    donor_db=donor/"profile"/"Default"/"library.sqlite3"
    donor_identity=rows(donor_db,"SELECT identity FROM profile")[0][0]
    bookmark=rows(donor_db,"SELECT title,url FROM records WHERE kind=1")
    assert len(bookmark)==1
    recipient=folder/"recipient"
    with UI(recipient) as app:
        app.ready()
        app.style("Elegant")
        initial=app.state()
        identity=app.db("SELECT identity FROM profile")[0][0]
        assert identity!=donor_identity and not app.db("SELECT id FROM records WHERE kind=1")
        before=list(site.events)
        tool(app,"Import")
        app.nav("Transfer(Page(Import(Inspect)))")
        app.enter(11,file)
        app.enter(7,key)
        app.nav("Transfer(Import(Inspect))")
        app.seen("Transfer(Page(Import(ReviewDevice(0))))",25)
        assert not app.has("Transfer(Page(Import(Restore)))")
        app.nav("Transfer(Page(Import(Offline)))")
        app.enter(6,recipient)
        app.enter(7,key)
        app.nav("Transfer(Import(Offline))")
        independent=recipient/("智浏览器离线副本-"+original[:10])
        manifest=independent/"offline-manifest.json"
        wait(manifest.is_file,25,"atomic offline publish")
        info=json.loads(manifest.read_text(encoding="utf8"))
        assert info["identity"]==donor_identity
        assert info["sha256"]==hashlib.sha256((independent/"library.sqlite3").read_bytes()).hexdigest()
        assert (independent/"离线副本说明.txt").is_file()
        assert app.db("SELECT identity FROM profile")==[(identity,)]
        app.back()
        app.nav("Transfer(Page(Import(ReviewDevice(0))))")
        app.enter(7,key)
        app.nav("Transfer(Import(ReviewDevice(0)))")
        app.seen("Transfer(Import(Filter(Some(Bookmark))))",25)
        app.nav("Transfer(Import(Filter(Some(Bookmark))))")
        app.nav("Transfer(Import(SelectFiltered))")
        app.shot_safe("01-portable-selection")
        app.nav("Transfer(Page(Import(Destination)))")
        app.nav("Transfer(Import(Approve))")
        app.seen("Focus(Transfer(7))")
        assert not app.db("SELECT id FROM records WHERE batch IS NOT NULL")
        app.enter(7,key)
        app.safe_trace(key,str(file))
        app.nav("Transfer(Import(Commit))")
        wait(lambda:app.db("SELECT format,count FROM imports")==[("Archive",1)],25)
        assert app.db("SELECT title,url FROM records WHERE batch IS NOT NULL")==bookmark
        assert app.db("SELECT identity FROM profile")==[(identity,)]
        assert app.state()["active"]==initial["active"] and app.state()["style"]==style_for("Elegant")
        assert site.events==before
        app.nav("Transfer(Import(Batches))")
        app.nav("Transfer(Page(Import(Undo(0))))")
        app.nav("Transfer(Import(Undo(0)))")
        wait(lambda:not app.db("SELECT * FROM imports"))
        assert not app.db("SELECT id FROM records WHERE batch IS NOT NULL")
        app.shot_safe("02-portable-undone")
        app.safe_trace(str(file),key)
        app.report("portable",selected=1,offline_records=info["records"],undo=True,automatic_visits=0)
    assert file.read_bytes()==raw
    assert rows(donor_db,"SELECT title,url FROM records WHERE kind=1")==bookmark
    for p in (recipient/"app.log",recipient/"events.ndjson",recipient/"profile/Default/qa-window-1.json"):
        assert key.encode() not in p.read_bytes()


def attachment_restore(folder,site):
    """Real cross-device restore, display and revocation of a screenshot note."""
    from screen import cleanup, inspect
    from record_review import records
    donor, recipient = folder/"donor",folder/"recipient"
    archive=donor/"合成截图备份.zhibackup"
    password="private-qa-947"
    with UI(donor,site.url+"/page") as app:
        app.ready(True)
        tool(app,"Screenshot")
        app.nav("Screen(Visible)")
        size=inspect(app)["size"]
        app.nav("Screen(Preview)")
        app.nav("Screen(Note)")
        key=wait(lambda:records(app),8)[0][0]
        app.state(lambda s:not s["studio"]["busy"])
        encoded=app.db("select encoded from screenshots where record=?",key)[0][0]
        digest=hashlib.sha256(encoded).hexdigest()
        original=app.db("select identity from profile")[0][0]
        cleanup(app)
        app.clear_layers()
        tool(app,"Import")
        app.nav("Transfer(Page(Import(Backup)))")
        app.enter(11,archive)
        app.enter(7,password)
        app.safe_trace(password,str(archive))
        app.nav("Transfer(Import(Backup))")
        app.seen("Transfer(Page(Import(Restore)))",35)
        app.shot_safe("01-encrypted-archive")
        raw=archive.read_bytes()
        assert password.encode() not in raw and encoded not in raw
        app.report("shot-archive",bytes=len(raw),image_sha256=digest,dimensions=size)
    before=list(site.events)
    with UI(recipient) as app:
        app.ready()
        local=app.db("select identity from profile")[0][0]
        assert original!=local
        tool(app,"Import")
        app.nav("Transfer(Page(Import(Inspect)))")
        app.enter(11,archive)
        app.enter(7,password)
        app.nav("Transfer(Import(Inspect))")
        app.seen("Transfer(Page(Import(ReviewDevice(0))))",35)
        app.nav("Transfer(Page(Import(ReviewDevice(0))))")
        app.enter(7,password)
        app.nav("Transfer(Import(ReviewDevice(0)))")
        app.seen("Transfer(Import(Filter(Some(Note))))",35)
        app.nav("Transfer(Import(Filter(Some(Note))))")
        app.nav("Transfer(Import(SelectFiltered))")
        app.shot_safe("01-selected")
        app.nav("Transfer(Page(Import(Destination)))")
        app.nav("Transfer(Import(Approve))")
        app.seen("Focus(Transfer(7))")
        assert not records(app)
        app.enter(7,password)
        app.nav("Transfer(Import(Commit))")
        wait(lambda:app.db("SELECT format,count FROM imports")==[("Archive",1)],35)
        key,version,blob=app.db("SELECT records.id,records.version,screenshots.encoded "
                                "FROM records JOIN screenshots ON records.id=screenshots.record "
                                "WHERE records.batch IS NOT NULL AND records.kind=3")[0]
        assert len(records(app))==1 and hashlib.sha256(blob).hexdigest()==digest
        app.clear_layers()
        tool(app,"Note")
        app.seen(f"RecordOpen({key})")
        app.nav("Float")
        try:
            app.switch_window(2)
            app.nav(f"RecordOpen({key})")
            view=f"Screen(Attachment({key}, {version}))"
            app.nav(view)
            active=app.state(lambda s:s["top"]=="截图标注" and not s["studio"]["busy"],10)
            assert active["studio"]["size"]==size and active["studio"]["proof"]
            assert app.has("Screen(Save)") and app.has("Screen(Pin)")
            app.shot_safe("02-opened")
            app.nav("Screen(Pin)")
            pin=app.switch_window(3)
            assert pin["studio"]["pin"] and pin["studio"]["size"]==size
            pinned=app.hwnd
            app.shot_safe("02b-pinned")
            app.switch_window(1)
            tool(app,"Import")
            app.nav("Transfer(Import(Batches))")
            app.nav("Transfer(Page(Import(Undo(0))))")
            app.shot_safe("03-undo-preview")
            app.nav("Transfer(Import(Undo(0)))")
            wait(lambda:not records(app),10)
            assert not app.db("select record from screenshots")
            wait(lambda:not app.owns(pinned),10,"revoked attachment pin remained visible")
            app.switch_window(2)
            app.state(lambda s:s["studio"]["size"] is None and not s["studio"]["busy"])
            assert not any(app.has(a) for a in ("Screen(Save)","Screen(Copy)","Screen(Pin)",view))
            app.shot_safe("04-revoked")
            assert not list((app.root/"Screenshots").glob("*.png"))
        finally:
            if app.id!=2:
                app.switch_window(2)
            if app.owns(app.hwnd):
                app.msg(16)
                time.sleep(.45)
            app.switch_window(1)
        assert app.db("select identity from profile")==[(local,)]
        assert not app.db("select count from imports")
        app.safe_trace(password,str(archive))
        assert site.events==before
        assert archive.read_bytes()==raw
        assert rows(donor/"profile/Default/library.sqlite3",
                    "SELECT encoded from screenshots")==[(encoded,)]
        app.report("shot-restore-revoked",image_sha256=digest,dimensions=size,remaining_notes=0,
                   remaining_attachments=0,automatic_visits=0,child_closed=True,pin_closed=True)
    for base in (donor,recipient):
        for p in (base/"app.log",base/"events.ndjson",*list((base/"profile/Default").glob("qa-window-*.json"))):
            assert password.encode() not in p.read_bytes()


def local_files(folder,site):
    path=folder/"研究资料.txt"
    moved=folder/"已改名的研究资料.txt"
    original="未选第一页\f仅第二页核对词"
    path.write_text(original,encoding="utf-8")
    expected=hashlib.sha256(path.read_bytes()).hexdigest()
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        before=app.state()["web"]
        tool(app,"Import")
        app.nav("Transfer(Import(Local(Browse(0))))")
        app.enter(23,path)
        app.enter(24,2)
        app.nav("Transfer(Import(Local(Inspect(true))))")
        app.safe_trace(str(path),"仅第二页核对词")
        app.shot_safe("01-file-approval")
        path.write_text(original.replace("核对","变更"),encoding="utf-8")
        app.nav("Transfer(Import(Local(Apply)))")
        time.sleep(.7)
        assert not app.db("SELECT source FROM local_files")
        app.shot_safe("02-source-changed")
        path.write_text(original,encoding="utf-8")
        app.nav("Transfer(Import(Local(Apply)))")
        saved=wait(lambda:app.db("SELECT source,sha256,page,body FROM local_files f JOIN records r ON f.source=r.id"),8)
        assert len(saved)==1 and saved[0][1:]==(expected,2,"仅第二页核对词")
        rid=saved[0][0]
        assert app.state()["web"]==before
        app.clear_layers()
        app.style("Elegant")
        tool(app,"Import")
        app.nav("Transfer(Import(Local(Browse(0))))")
        app.nav(f"Transfer(Import(Local(Show({rid}))))")
        path.rename(moved)
        app.enter(23,moved)
        app.nav(f"Transfer(Import(Local(CheckMove({rid}))))")
        app.shot_safe("03-elegant-verify-move")
        app.nav("Transfer(Import(Local(Apply)))")
        wait(lambda:app.db("SELECT filename FROM local_files WHERE source=?",rid)==[(moved.name,)],8)
        app.nav(f"Transfer(Import(Local(Show({rid}))))")
        app.nav(f"Transfer(Page(Import(Local(Remove({rid})))))")
        app.shot_safe("04-revoke")
        app.nav(f"Transfer(Import(Local(Remove({rid}))))")
        wait(lambda:not app.db("SELECT id FROM records WHERE id=?",rid),8)
        assert not app.db("SELECT id FROM revisions WHERE id=?",rid)
        assert not app.db("SELECT source FROM local_files WHERE source=?",rid)
        assert not app.db("SELECT rowid FROM words WHERE words MATCH ?","第二页核对词")
        assert hashlib.sha256(moved.read_bytes()).hexdigest()==expected
        app.safe_trace(str(path),str(moved),"仅第二页核对词")
        app.report("local-file",page=2,stale_rejected=True,sha256=expected,relinked=True,revoked=True)


def policy(folder,site):
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        before=app.state()["web"]
        visits=wait(lambda:app.db("SELECT id FROM records WHERE kind=2 AND host='127.0.0.1'"),8)
        assert len(visits)==1
        rid=visits[0][0]
        tool(app,"History")
        app.nav("Transfer(Manage)")
        app.enter(20,"127.0.0.1")
        app.nav("Transfer(Import(Policy(Find)))")
        app.nav("Transfer(Page(Import(Policy(ConfirmBlock))))")
        app.shot_safe("01-block-preview")
        app.nav("Transfer(Import(Policy(Block)))")
        wait(lambda:app.db("SELECT host FROM exclusions")==[("127.0.0.1",)],8)
        assert app.state()["web"]==before
        app.clear_layers()
        app.style("Elegant")
        tool(app,"Library")
        app.nav("Transfer(Manage)")
        app.nav("Transfer(Import(Policy(Settings)))")
        app.enter(21,3)
        app.enter(22,64)
        app.nav("Transfer(Import(Policy(CheckRule)))")
        app.shot_safe("02-elegant-review")
        app.nav("Transfer(Import(Policy(ApplyRule)))")
        wait(lambda:app.db("PRAGMA user_version")==[(3,)],8)
        assert app.db("SELECT days,bytes FROM history_limits WHERE host=''")==[(3,65536)]
        app.nav(f"Transfer(Import(Policy(Select({rid}))))")
        app.nav("Transfer(Page(Import(Policy(ConfirmDelete))))")
        app.shot_safe("03-elegant-delete-preview")
        app.back()
        assert app.db("SELECT id FROM records WHERE id=?",rid)
        app.nav("Transfer(Page(Import(Policy(ConfirmDelete))))")
        app.nav("Transfer(Import(Policy(Delete)))")
        wait(lambda:not app.db("SELECT id FROM records WHERE id=?",rid),8)
        app.clear_layers()
        app.key("f5")
        wait(lambda:len([e for e in site.events if e["path"]=="/page"])>=2,12)
        app.ready(True)
        assert not app.db("SELECT id FROM records WHERE kind=2 AND host='127.0.0.1'")
        app.safe_trace(site.url)
        app.report("history-policy",hours=72,cap=65536,excluded=True,deleted=[rid],recreated=False)


def queue_options(folder,site):
    """No external tool or server is needed to verify the remembered choices."""
    dest=folder/"有空格的下载目录"
    make_scratch(dest)
    url=site.url+"/book.txt"
    prior=dest/"文档"/"课题索引.txt"
    prior.parent.mkdir()
    prior.write_bytes(b"old")
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        app.start_download()
        app.nav("Transfer(Page(Downloads(New)))")
        app.enter(1,url)
        app.enter(2,prior.name)
        app.enter(3,dest)
        app.nav("Transfer(Download(Remember(Scope, true)))")
        db=app.root/"transfers"/"queue.sqlite3"
        wait(lambda:rows(db,"SELECT rule FROM paths"),8)
        app.nav("Transfer(Download(Threads(2)))")
        app.nav("Transfer(Download(Retries(1)))")
        app.enter(17,256)
        app.nav("Transfer(Download(Organize(Type)))")
        app.nav("Transfer(Download(ProposeDefaults))")
        assert not app.saved_options()
        app.shot_safe("01-defaults-review")
        app.nav("Transfer(Download(SaveDefaults))")
        expected=dict(threads=2,retries=1,limit_kib=256,organize="Type")
        wait(lambda:app.saved_options()==[expected],8)
        app.nav("Transfer(Download(Preview))")
        assert not app.jobs()
        app.shot_safe("02-organized-target")
        app.nav("Transfer(Download(Start))")
        job=app.job("Completed")
        file=Path(job["path"])
        assert file==prior.with_name("课题索引 (1).txt") and file.read_bytes()==SAMPLE
        assert prior.read_bytes()==b"old"
        app.safe_trace(str(dest),url)
        app.report("defaults-saved-and-file-verified",options=expected,sha256=job["sha256"])
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        app.style("Elegant")
        assert app.saved_options()==[expected]
        app.start_download()
        app.nav("Transfer(Page(Downloads(Settings)))")
        app.nav("Transfer(Download(Folders))")
        app.nav("Transfer(Download(RemoveFolder(None)))")
        app.shot_safe("03-remove-prompt")
        app.back()
        assert len(rows(db,"SELECT rule FROM paths"))==1
        app.nav("Transfer(Download(RemoveFolder(None)))")
        app.nav("Transfer(Download(ConfirmFolders))")
        wait(lambda:not rows(db,"SELECT rule FROM paths"),8)
        assert file.read_bytes()==SAMPLE and prior.read_bytes()==b"old"
        app.safe_trace(str(dest),url)
        app.report("defaults-reopened-and-folder-forgotten",preserved=2)


def arc_scopes(folder,site):
    file=folder/"Arc Data Export.md"
    payload=("# Arc Data Export\n## 旧资料\n### Favorites\n- [第一项]({}/never-first)\n"
             "## 旧资料\n### Favorites\n- [第二项]({}/never-second)\n"
             "### Pinned Tabs\n- 文件夹：\n  - [第三项]({}/never-third)\n"
             "### Other Tabs\n- [第四项]({}/never-last)\n").format(*([site.url]*4))
    file.write_text(payload,encoding="utf8")
    origin=hashlib.sha256(file.read_bytes()).hexdigest()
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        source=app.state()
        tool(app,"Import")
        app.enter(5,file)
        app.nav("Transfer(Import(Preview))")
        app.nav("Transfer(Page(Import(ArcSpaces)))")
        app.shot_safe("01-space-heading-lines")
        app.nav("Transfer(Import(ArcFilter(1, true)))")
        app.nav("Transfer(Import(SelectFiltered))")
        app.nav("Transfer(Import(ReviewSelection))")
        app.shot_safe("02-selection")
        app.nav("Transfer(Page(Import(Destination)))")
        app.enter(15,"合成工作区")
        app.nav("Transfer(Import(Create))")
        app.nav("Transfer(Import(Approve))")
        app.nav("Transfer(Import(Commit))")
        records=wait(lambda:app.db("SELECT workspace,environment,title FROM records WHERE batch IS NOT NULL ORDER BY id"),10)
        assert [r[2] for r in records]==["第二项","第三项","第四项"],records
        assert len({r[:2] for r in records})==1
        assert source["active"]==app.state()["active"] and source["doc"]==app.state()["doc"]
        state=json.loads(app.db("SELECT state_json FROM profile")[0][0])
        env=next(v for v in state["environments"] if v["id"]==records[0][1])
        assert env["proxy"]=="pause"
        app.nav("Transfer(Import(Batches))")
        app.nav("Transfer(Page(Import(Undo(0))))")
        app.nav("Transfer(Import(Undo(0)))")
        wait(lambda:not app.db("SELECT batch FROM imports"),8)
        assert not app.db("SELECT id FROM records WHERE batch IS NOT NULL")
        assert not any(r["path"].startswith("/never-") for r in site.events)
        assert hashlib.sha256(file.read_bytes()).hexdigest()==origin
        app.safe_trace(str(file))
        app.report("same-name-arc-spaces",selected=3,automatic_visits=0,undone=3,source_sha256=origin)


def old_controls(folder,site):
    source=folder/"键盘与下载偏好"
    base=source/"browser-data"
    make_scratch(base.parent)
    base.mkdir()
    settings={"_schemaVersion":2,"personal":{"doubleClose":False,"wheel":True,"rightClose":True,
              "aliases":[{"word":"g","template":site.url+"/v4-alias?q=%s"}],
              "gestures":{"D":"newTab","L":"goBack"},"bandwidth":512,"retries":3,"organize":"site"},
              "search":{"defaultEngine":"custom","customEngine":{"name":"地址栏专用","urlTemplate":site.url+"/v4-bar?q=%s"}},
              "hibernation":{"enabled":True,"timeoutMinutes":31,"whitelist":[]},
              "downloader":{"defaultThreads":2,"maxConcurrent":2,"externalDownloaderPath":"DO_NOT_COPY"}}
    home={"zhi-nav-selected-engine":"首页专用","zhi-nav-engines":[{"name":"首页专用","url":site.url+"/v4-home?q="}],
          "zhi-nav-links":[{"name":"顺序与图标","links":[
              {"name":"乙","url":site.url+"/v4-page-two","icon":"雪"},
              {"name":"甲","url":site.url+"/v4-page-one","icon":site.url+"/v4-icon-DO_NOT_COPY"}
          ]}],
          "zhi-commands":{"custom":[{"name":"/oldpages","type":"quick","target":"zhi://history/"}]}}
    spaces={"workspaces":[{"id":"fixture-scope-"+k,"name":"同名资料区"} for k in ("a","b","c")]}
    session={"version":4,"activeIndex":2,"tabs":[
        {"id":"item-"+str(i),"title":"旧标签 "+str(i),"url":site.url+"/v4-tab-"+str(i),
         "workspaceId":"fixture-scope-"+k,"scrollY":i*10,"isPinned":i==0}
        for i,k in enumerate(("a","b","a","c"))
    ]}
    shortcuts={"shortcuts":[{"id":"browser:downloads","currentKey":"Ctrl+Shift+J","enabled":True},
                             {"id":"tab:new","currentKey":"Ctrl+Shift+J","enabled":True},
                             {"id":"screenshot:capture","currentKey":"Alt+A","enabled":True}]}
    for p,value in ((base/"preferences.json",settings),(source/"shortcuts.json",shortcuts),
                    (source/"zhi-home-export.json",home),(source/"workspaces.json",spaces),(base/"session.json",session)):
        p.write_text(json.dumps(value,ensure_ascii=False),encoding="utf8")
    before={p:hashlib.sha256(p.read_bytes()).hexdigest() for p in source.rglob("*.json")}
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        saved=app.prefs()
        tool(app,"Import")
        app.enter(5,source)
        app.nav("Transfer(Import(Preview))")
        app.nav("Transfer(Page(Import(Layout(Home))))")
        app.nav("Transfer(Page(Import(Layout(Keys))))")
        app.shot_safe("01-old-choices")
        for group in ("Commands","Hands","Sleep"):
            app.nav(f"Transfer(Import(Layout(Toggle({group}))))")
        app.back()
        app.nav("Transfer(Page(Import(Layout(Links))))")
        for group in ("Navigation","Search"):
            app.nav(f"Transfer(Import(Layout(Toggle({group}))))")
        app.nav("Transfer(Import(Layout(Engine(Address))))")
        app.shot_safe("01b-engine-selection")
        app.back()
        app.nav("Transfer(Page(Import(Layout(Pages))))")
        app.nav("Transfer(Import(Layout(Toggle(Pages))))")
        app.nav("Transfer(Import(Layout(Space(1, 0))))")
        app.nav("Transfer(Import(Layout(Omit(1))))")
        app.shot_safe("01c-selective-workspace")
        app.nav("Transfer(Import(Layout(Preview)))")
        app.shot_safe("02-conflict-report")
        app.nav("Transfer(Import(Layout(Apply)))")
        wait(lambda:app.prefs().get("idle_minutes")==31,10)
        after=app.prefs()
        assert not after["double_close"] and after["hands"]["wheel_tabs"]
        assert after["hands"]["right_close"] and not after["desktop_key"]
        assert [e["url"] for e in after["engines"]]==[site.url+"/v4-home?q=%s", site.url+"/v4-bar?q=%s"]
        assert after["engine"]==7
        aliases={e["name"]: e["url"] for e in after["aliases"]}
        assert aliases["g-4"]==site.url+"/v4-alias?q=%s" and aliases["g"]!=aliases["g-4"]
        assert aliases["oldpages"]=="zhi://history"
        assert after["icons"]=={site.url+"/v4-page-two":"雪"}
        assert [e["name"] for e in after["categories"][-1]["links"]]==["乙","甲"]
        assert "DO_NOT_COPY" not in json.dumps(after)
        snapshot=app.browser()
        restored=[w for w in snapshot["workspaces"] if w.get("legacy_key")]
        assert len(restored)==2 and len({w["legacy_key"] for w in restored})==2
        assert all(re.fullmatch(r"[a-f0-9]{64}",w["legacy_key"]) for w in restored)
        assert len({w["name"] for w in restored})==2 and len({w["environment"] for w in restored})==1
        assert next(e for e in snapshot["environments"] if e["id"]==restored[0]["environment"])["proxy"]=="pause"
        assert all(snapshot["active"]!=w["id"] for w in restored)
        kept=[t for t in snapshot["tabs"] if t["workspace"] in {w["id"] for w in restored}]
        assert [t["url"] for t in kept]==[site.url+"/v4-tab-"+str(i) for i in (0,2,3)]
        assert kept[0]["tier"]=="Pinned" and kept[1]["scroll"]==20 and restored[0]["active"]==kept[1]["id"]
        assert "fixture-scope-" not in json.dumps(snapshot)
        app.nav("Transfer(Import(Layout(Undo)))")
        wait(lambda:app.prefs().get("idle_minutes")==saved.get("idle_minutes",0),8)
        assert app.prefs().get("hands")==saved.get("hands",app.prefs()["hands"])
        undone=app.prefs()
        assert not undone["engines"] and undone["engine"]==saved.get("engine",0)
        assert not undone["icons"] and not any(e["name"] in ("oldpages","g-4") for e in undone["aliases"])
        assert not any(c["name"]=="顺序与图标" for c in undone["categories"])
        recycled=app.browser()
        assert not any(w.get("legacy_key") for w in recycled["workspaces"])
        assert {w["workspace"].get("legacy_key") for w in recycled["recycled"]}=={w["legacy_key"] for w in restored}
        app.nav("Transfer(Page(Import(Overview)))")
        app.nav("Transfer(Page(Import(Layout(Home))))")
        app.nav("Transfer(Import(Layout(DownloadPreferences)))")
        app.shot_safe("03-old-download-preferences")
        assert not app.saved_options()
        app.nav("Transfer(Download(SaveDefaults))")
        wait(lambda:app.saved_options()==[dict(threads=2,retries=3,limit_kib=512,organize="Site")],8)
        assert not app.jobs()
        assert not any(e["path"].startswith("/v4-") for e in site.events)
        app.safe_trace(str(source),"DO_NOT_COPY")
        app.report("controls-and-defaults",global_hotkeys=False,network_jobs=0,providers=2,
                   static_alias=True,retained_icons=1,lookup_requests=0,undo_checked=True,
                   recovered_workspaces=2,recovered_tabs=3,omitted_workspaces=1)
    assert all(hashlib.sha256(p.read_bytes()).hexdigest()==digest for p,digest in before.items())


def legacy_reopen(folder, site):
    """Review → apply → restart → use a real shortcut, tile, search and alias."""
    source=folder/"重启核验·4.0"
    base=source/"browser-data"
    make_scratch(base.parent)
    base.mkdir()
    (source/"themes").mkdir()
    first="00000001-0001-4000-90af-bb080000000a"
    second="00000002-0002-4000-80af-bb080000000b"
    index={"version":1,"items":[{"id":first,"sealed":"DO_NOT_COPY_sealed_A"},
                                {"id":second,"sealed":"DO_NOT_COPY_sealed_B"}]}
    theme={"activeThemeId":"current","themes":[
        {"id":"current","name":"冬夜 · 海松","source":"local",
         "colors":{"frame":"rgb(34, 44, 61)","ntpLink":"rgb(68, 206, 183)"},
         "path":str(source/"DO_NOT_COPY_path"),"images":{"ntpBackground":site.url+"/v4-forbidden"}}
    ]}
    prefs={"_schemaVersion":2,"themeColor":"rose","appearance":{"density":"comfortable","themeMode":"dark"},
           "personal":{"aliases":[{"word":"g","template":site.url+"/v4-alias?q=%s"}]},
           "search":{"defaultEngine":"custom","customEngine":{"name":"冬日查阅","urlTemplate":site.url+"/v4-bar?q=%s"}},
           "_encryptedAiKey":"DO_NOT_COPY_key"}
    home={"zhi.theme.current":"ocean","zhi.ui.visualMode":style_for("Elegant").lower(),
          "zhi-snow-mode":"normal", "zhi-nav-links":[{"name":"冬日藏书","links":[
              {"name":"雪山词典","url":site.url+"/v4-tile","icon":"松"},
              {"name":"未选条目","url":site.url+"/v4-unselected","icon":site.url+"/v4-forbidden"}
          ]}]}
    keys={"shortcuts":[{"id":"browser:downloads","currentKey":"F5","enabled":True},
                       {"id":"nav:reload-alt","currentKey":"Ctrl+J","enabled":True},
                       {"id":"tab:new","currentKey":"F5","enabled":True},
                       {"id":"screenshot:capture","currentKey":"Alt+A","enabled":True}]}
    for path, content in ((base/"preferences.json",prefs),(source/"zhi-home-export.json",home),
                          (source/"themes"/"_registry.json",theme),(source/"shortcuts.json",keys),
                          (base/"ai-profiles.json",index),(base/"passwords.json",{"DO_NOT_COPY":"pw"})):
        path.write_text(json.dumps(content,ensure_ascii=False),encoding="utf8")

    def hashes():
        return {p:hashlib.sha256(p.read_bytes()).hexdigest() for p in source.rglob("*") if p.is_file()}

    before=hashes()
    def apply_choices(app, first_time):
        tool(app,"Import")
        app.enter(5,source)
        app.nav("Transfer(Import(Preview))")
        app.nav("Transfer(Page(Import(Layout(Home))))")
        if first_time:
            app.nav("Transfer(Page(Import(Layout(Permissions))))")
            app.shot_safe("01-references")
            app.safe_trace(first,second,"DO_NOT_COPY",str(source))
            app.back()
        app.nav("Transfer(Page(Import(Layout(Look))))")
        for group in ("Colors","ThemeColors","Snow"):
            app.nav(f"Transfer(Import(Layout(Toggle({group}))))")
        if first_time:
            app.shot_safe("02-appearance-review")
        app.back()
        app.nav("Transfer(Page(Import(Layout(Keys))))")
        app.nav("Transfer(Import(Layout(Toggle(Commands))))")
        app.back()
        app.nav("Transfer(Page(Import(Layout(Links))))")
        for group in ("Navigation","Search"):
            app.nav(f"Transfer(Import(Layout(Toggle({group}))))")
        app.nav("Transfer(Import(Layout(Engine(Address))))")
        app.nav("Transfer(Import(Layout(Preview)))")
        if first_time:
            time.sleep(.2)
            app.shot_safe("03-approval")
        else:
            time.sleep(.35)
            app.seen("Transfer(Import(Layout(Toggle(Navigation))))")
            assert not app.has("Transfer(Import(Layout(Apply)))")
            app.shot_safe("06-repeat-no-changes")

    def check(p):
        assert p["style"]==style_for("Lumen")
        assert p["base_rgb"]==0x222c3d and p["accent_rgb"]==0x44ceb7
        assert p["dark"] and not p["system"] and p["density"]==2 and p["snow"]==2
        assert [v["url"] for v in p["engines"]]==[site.url+"/v4-bar?q=%s"]
        assert p["engine"]==6
        assert p["shortcuts"]["custom"]["browser:downloads"]=="f5"
        assert p["shortcuts"]["custom"]["nav:reload-alt"]=="ctrl+j"
        assert not p["shortcuts"]["global"] and not p["desktop_key"]
        assert sum(v["action"]=="tab:new" for v in p["shortcuts"]["conflicts"])==1
        assert [v["url"] for v in p["aliases"] if v["name"]=="g-4"]==[site.url+"/v4-alias?q=%s"]
        assert p["icons"]=={site.url+"/v4-tile":"松"}
        assert [group["name"] for group in p["categories"]].count("冬日藏书")==1
        saved=json.dumps(p,ensure_ascii=False)
        assert all(x not in saved for x in [first,second,"DO_NOT_COPY","/v4-forbidden"])
        return next(i for i,g in enumerate(p["categories"]) if g["name"]=="冬日藏书")

    def opened(app, path):
        wait(lambda:any(e["path"]==path for e in site.events),12)
        app.state(lambda s:s["web"] and s["doc"] and not s["loading"],12)

    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        apply_choices(app,True)
        assert app.state()["style"]==style_for("Lumen")
        app.nav("Transfer(Import(Layout(Apply)))")
        wait(lambda:app.prefs().get("base_rgb")==0x222c3d,10)
        check(app.prefs())
        app.safe_trace(first,second,"DO_NOT_COPY",str(source))
        assert not any(e["path"].startswith("/v4-") for e in site.events)
        app.report("legacy-applied",no_requests=True,implicit_style=False)
    assert hashes()==before
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        saved=app.prefs()
        i=check(saved)
        assert app.state()["style"]==style_for("Lumen")
        app.clear_layers()
        app.key("f5")
        app.seen("Transfer(Page(Downloads(New)))")
        app.shot_safe("04-restarted-shortcut")
        app.clear_layers()
        app.click("NewTab")
        app.state(lambda s:s["focus"]=="Some(Address)" and not s["web"])
        tile=f"Quick({i}, 0)"
        for _ in range(12):
            if app.has(tile):
                break
            app.wheel(480,510,-3)
        app.seen(tile)
        app.click(tile)
        opened(app,"/v4-tile")
        for raw,path in (("/g-4 合成词","/v4-alias"),("合成词","/v4-bar")):
            app.click("NewTab")
            app.state(lambda s:s["focus"]=="Some(Address)" and not s["web"])
            app.type(raw)
            app.key("enter")
            opened(app,path)
        app.key("f5")
        app.seen("Transfer(Page(Downloads(New)))")
        app.shot_safe("05-after-navigation")
        app.clear_layers()
        apply_choices(app,False)
        check(app.prefs())
        def selected(p):
            return {k:v for k,v in p.items() if k != "recent_tools"}
        assert selected(app.prefs())==selected(saved)
        assert updates(site)=={"/v4-tile":1,"/v4-alias":1,"/v4-bar":1}
        assert all(e["expected_query"] for e in site.events if e["path"] in ("/v4-alias","/v4-bar"))
        app.safe_trace(first,second,"DO_NOT_COPY",str(source))
        app.report("legacy-reopened",navigation=3,hotkey_uses=2,global_hotkeys=False,
                   engine="custom",duplicate_changes=0,selected_colors=True,
                   unselected_requests=0,credential_migration=False)
    assert hashes()==before


def markdown(folder, site):
    with UI(folder,site.url+"/page") as app:
        app.ready(True)
        marker="雪松笔记 <i>文字</i> ![测试](file:///forbidden)"
        tool(app,"Note")
        app.type(marker)
        app.nav("SaveNote")
        key,version = wait(lambda:app.db(
            "select id,version from records where kind=3 and purging=0 and body=?",marker
        ),8)[0]
        app.clear_layers()
        tool(app,"Note")
        app.nav(f"RecordOpen({key})")
        button=f"Book(Show(Markdown({key}, {version})))"
        app.seen(button)
        app.shot_safe("01-record")
        app.nav(button)
        app.state(lambda s:s["focus"]=="Some(Transfer(25))")
        app.shot_safe("02-path")
        pattern=f"note-{key}-v{version}-*.md"
        base=app.root/"Exports"
        assert not list(base.glob(pattern))
        save=f"Transfer(SaveMarkdown({key}, {version}))"
        app.nav(save)
        path=wait(lambda:list(base.glob(pattern)),10)[0]
        raw=path.read_bytes()
        assert "雪松笔记" in raw.decode() and f"版本 · v{version}" in raw.decode()
        assert b"<i>" not in raw and b"![" not in raw and b"&lt;i&gt;" in raw
        assert "zhi5.dpapi" not in raw.decode()
        app.shot_safe("03-written")
        app.nav(save)
        time.sleep(.48)
        assert list(base.glob(pattern))==[path] and path.read_bytes()==raw
        app.shot_safe("04-existing-protected")
        app.safe_trace(marker,str(path))
        # Acceptance verifies this export after the disposable profile is gone.
        evidence=folder/"Exports"
        evidence.mkdir()
        with (evidence/path.name).open("xb") as out:
            out.write(raw)
        app.report("markdown-export",bytes=len(raw),sha256=hashlib.sha256(raw).hexdigest(),
                   existing_unchanged=True,attachments=False)


def updates(site):
    observed={}
    for event in site.events:
        path=event["path"]
        if path.startswith("/v4-"):
            observed[path]=observed.get(path,0)+1
    return observed


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("mode",choices=["queue","sniff","protected_resources","external_handoff","arc","old","backup","policy","local_files",
                                        "queue_options","arc_scopes","old_controls","portable","legacy_reopen","markdown",
                                        "study_draft","study_studio","study_portal","study_attachment","attachment_restore",
                                        "legacy_files","legacy_rules","legacy_visibility","share_policy"])
    args=parser.parse_args()
    folder=owned.evidence(DATA,"ui-"+args.mode+"-")
    assert (PACKAGE/"zhi5.exe").is_file() and (PACKAGE/"zhi_ui.dll").is_file()
    with Origin() as site:
        try:
            if args.mode.startswith("study_"):
                import record_review
                with UI(folder,site.url+"/page") as app:
                    record_review.run(args.mode,app)
            else:
                globals()[args.mode](folder,site)
            print("PASS",args.mode,folder.name)
        finally:
            (folder/"origin.json").write_text(json.dumps(site.events,ensure_ascii=False,indent=2),encoding="utf8")


if __name__=="__main__":
    main()
