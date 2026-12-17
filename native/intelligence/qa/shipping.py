"""Exercise a private production instance through its visible Windows UIA.

Use an unpacked version directory, never the launcher of an existing profile.
Each case creates a fresh profile and only talks to a loopback fixture. No
QA command, diagnostic JSON, system clipboard, focus or global keyboard API.
"""
from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
from pathlib import Path
import queue
import re
import subprocess
import sys
import tempfile
import threading
import time

sys.dont_write_bytecode=True
from lab_flow import ROOT, ROOT_QA, Site, local_model, sql, wait
from accessible import Client, view
from window import u, winlist
from codex_probe import FLAGS, isolated
from ollama_probe import job
from verify_once import available_memory, environment
from desktop_guard import require_desktop
from qa_cleanup import watch_process

PROBES=("codex","claude","hermes")
SAFE_ID=re.compile(r"--instance\s+([a-f0-9]{32})\b")
TMP=(ROOT/"tmp"/"v5").resolve()


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()


def clean(row):
    return {**row,"name":SAFE_ID.sub("--instance [hidden]",row["name"])}


def usable(row):
    return row["enabled"] and not row["off"] and min(row["r"][2:])>0


class PublicUI(Client):
    """Use accessible.Client on the one executable this process launched."""
    def __init__(self,src,folder,url,own):
        assert folder.is_relative_to(TMP) and not (folder/"profile").exists()
        super().__init__(src,folder,args=[url])
        self.own=own

    def start(self):
        require_desktop()
        self.t0=time.perf_counter()
        env=isolated(self.folder)
        with (self.folder/"app.log").open("ab") as log:
            self.proc=subprocess.Popen(self.args,cwd=self.folder,env=env,stdout=log,stderr=log,
                creationflags=FLAGS|subprocess.BELOW_NORMAL_PRIORITY_CLASS,stdin=subprocess.DEVNULL)
        watch_process(self.profile, self.proc)
        watch_process(self.folder/"environment", self.proc)
        self.own(self.proc)
        self.report("start",pid=self.proc.pid)
        def ready():
            if self.proc.poll() is not None:raise RuntimeError("dedicated instance exited early")
            return next((h for h,c,t in winlist(self.proc.pid) if "智浏览器" in t),None)
        self.hwnd=wait(ready,40,"missing owned window")
        require_desktop(hwnd=self.hwnd)
        self.item("zhi.field.address",timeout=28)
        self.report("ready",hwnd=self.hwnd,dpi=u.GetDpiForWindow(self.hwnd))
        return self

    def close(self):
        if not self.proc:return
        if self.proc.poll() is None and self.hwnd and self.owns(self.hwnd):
            self.msg(16)
            until=time.monotonic()+18
            accepted=False
            while self.proc.poll() is None and time.monotonic()<until:
                if not accepted and self.owns(self.hwnd):
                    try:
                        # The sole browser in this job has a fresh profile,
                        # one loopback page and at most one synthetic edit.
                        prompt=[v for v in view(self) if v["id"].startswith("zhi.accept.2.")
                                and usable(v) and any(s in v["name"] for s in ("退出","关闭","确认"))]
                        if len(prompt)==1:
                            self.operate(prompt[0])
                            accepted=True
                            self.report("confirmed-synthetic-exit")
                    except (RuntimeError,AssertionError,OSError,subprocess.TimeoutExpired):
                        pass
                time.sleep(.17)
        if self.proc.poll() is None:
            self.report("abnormal-close")
            self.proc.terminate()
            self.proc.wait(8)
        self.report("exit",code=self.proc.returncode)
        assert self.proc.returncode==0, f"browser exit {self.proc.returncode}"
        assert not (self.root/"native-errors.log").exists(), "native-errors.log appeared during test"

    def save_access(self,name,items=None):
        # Never persist the bridge instance, even if a check fails while
        # its owner has explicitly expanded the temporary command line.
        rows=[clean(v) for v in (items if items is not None else view(self))]
        (self.folder/(name+".uia.json")).write_text(json.dumps(rows,ensure_ascii=False,indent=1),encoding="utf8")
        return rows

    def shot(self,name):
        if not self.proc or self.proc.poll() is not None:return None
        if any(SAFE_ID.search(v["name"]) for v in view(self)):
            self.report("image-skipped",reason="local-instance-visible")
            return None
        return super().shot(name)

    def tool(self,name):
        direct="zhi.tool."+name+".0."
        node=next((v for v in view(self) if v["id"].startswith(direct) and usable(v)),None)
        if node:
            self.operate(node)
        else:
            self.operate("zhi.tool.More.0")
            self.operate("zhi.tool."+name+".2")

    def seek(self,label,click=True,timeout=12,exact=False):
        end=time.monotonic()+timeout
        previous=()
        direction=-1
        turns=0
        while time.monotonic()<end:
            rows=[v for v in view(self) if usable(v)]
            panel=[v for v in rows if ".2." in v["id"] and v["r"][3]>=24]
            target=[v for v in panel if (v["name"].strip()==label if exact else v["name"].strip().startswith(label))]
            if len(target)==1:
                if click:self.operate(target[0])
                return target[0]
            if len(target)>1:raise AssertionError("ambiguous UIA action "+label)
            actions=[v for v in panel if not v["id"].startswith(("zhi.dismiss.","zhi.float.","zhi.dock-"))]
            if not actions:
                time.sleep(.17)
                continue
            current=tuple((v["id"],tuple(v["r"])) for v in actions)
            if previous==current:
                turns+=1
                direction*=-1
                if turns>7:break
            previous=current
            # A wheel message is sent only inside a visible command row of
            # this dialog, never at the current pointer or an underlying page.
            row=sorted(actions,key=lambda r:r["r"][1])[len(actions)//2]
            x,y=self.point_for(row)
            self.wheel(x,y,direction*2,.20)
        self.save_access("not-found")
        raise AssertionError("missing visible UIA action "+label)

    def enter(self,field,text):
        key="zhi.field."+field
        if field in ("model","endpoint"):
            items=view(self)
            # Alpha 19 had duplicate ids. Only use the fallback when all
            # three connection fields are simultaneously visible.
            if not any(n["id"]==key for n in items):
                group=sorted((n for n in items if n["id"]=="zhi.field.text" and usable(n)),key=lambda n:n["r"][1])
                if len(group)!=3:
                    self.save_access("connection-fields",items)
                    raise AssertionError("connection fields not individually identifiable")
                self.operate(group[1 if field=="endpoint" else 2])
            else:self.operate(key)
        else:self.operate(key)
        self.type(text)

    def elegant(self):
        self.invoke_style()
        self.operate("zhi.style.2")
        self.clear()
        self.no_dialog()


def research(app,site):
    with local_model() as model:
        app.tool("Ai")
        app.seek("选择模型或添加服务")
        app.seek("自定义",exact=True)
        app.enter("endpoint",model.base)
        app.enter("model","fixture-alpha")
        app.seek("限本机处理")
        app.seek("仅在本机保存")
        app.seek("本次使用")
        question="请根据本页核对馆址"
        app.enter("question",question)
        app.seek("本页",exact=True)
        app.seek("预览本轮发送内容")
        app.seek("确认发送",False)
        assert not model.requests and not model.gets
        app.shot("01-review")
        app.seek("取消",exact=True)
        assert not model.requests
        app.seek("预览本轮发送内容")
        app.seek("确认发送")
        wait(lambda:len(model.requests)==1,9,"missing local request")
        packet=model.requests[0]
        assert packet["stream"] and not packet["credential"] and not packet["cookie"]
        assert question in packet["text"] and "ZHIDOC" in packet["text"]
        app.seek("保存笔记",exact=True)
        records=wait(lambda:sql(app,"select body from records where kind=3"),10,"no synthetic note")
        assert len(records)==1 and len(model.requests)==1
        response,source=records[0][0].split("\n## 本轮来源\n",1)
        assert "雪山图书馆位于杭州。" in response and "已收到服务响应" in response
        assert site.url+"/first" in source and "ZHIDOC" in source
        assert not model.writes and not model.inventory
        app.shot("02-note")
        out=app.root/"Exports"
        assert out.resolve().is_relative_to(app.folder) and not list(out.glob("*"))
        app.seek("另存报告或引用清单")
        app.seek("确认另存为新文件",False)
        assert not list(out.glob("*"))
        app.shot("03-export-preview")
        app.seek("确认另存为新文件")
        html=wait(lambda:next(out.glob("研究报告-*.html"),None),10,"no local HTML report")
        assert html.resolve().parent==out.resolve() and html.is_file()
        page=html.read_text("utf8")
        assert all(s in page for s in ("default-src 'none'",question,site.url+"/first","ZHIDOC","雪山图书馆位于杭州。"))
        assert not any(s in page for s in ("<script","<img","<iframe",model.base))
        app.seek("引用清单")
        app.seek("确认另存为新文件")
        refs=wait(lambda:next(out.glob("引用清单-*.json"),None),10,"no reference list")
        assert refs.resolve().parent==out.resolve() and refs.is_file()
        content=refs.read_text("utf8")
        obj=json.loads(content)
        assert obj["schema"]=="zhi.references.v1" and html.stem=="研究报告-"+obj["task"]
        assert obj["task"]==refs.stem.split("-")[1] and len(obj["sources"])==1
        assert obj["sources"][0]["url"]==site.url+"/first"
        assert not any(s in content for s in (question,"ZHIDOC",model.base,"雪山图书馆位于杭州。"))
        assert set(out.iterdir())=={html,refs} and len(model.requests)==1
        app.shot("04-ref-list")
        import zipfile,xml.etree.ElementTree as ET
        app.seek("Excel")
        app.seek("确认另存为新文件")
        xlsx=html.with_suffix(".xlsx")
        wait(xlsx.is_file,10,"missing local workbook")
        with zipfile.ZipFile(xlsx) as book:
            assert book.testzip() is None and len(book.namelist())==5
            xml=ET.fromstring(book.read("xl/worksheets/sheet1.xml"))
            assert len(xml.findall(".//{*}f"))==0
            full="".join(xml.itertext())
            assert "ZHIDOC" in full and "雪山图书馆位于杭州。" in full and model.base not in full
        app.seek("PDF")
        app.seek("确认另存为新文件")
        pdf=html.with_suffix(".pdf")
        wait(pdf.is_file,10,"missing local PDF")
        data=pdf.read_bytes()
        assert data.startswith(b"%PDF-") and data.rstrip().endswith(b"%%EOF")
        assert b"/JavaScript" not in data and "雪山图书馆".encode("utf-16be").hex().upper().encode() in data
        assert set(out.iterdir())=={html,refs,xlsx,pdf} and len(model.requests)==1
        app.report("portable",pdf_sha256=digest(pdf),xlsx_sha256=digest(xlsx))
        app.clear()
        app.report("research-passed",preview_requests=0,confirmed_requests=1,credential_sent=False,
                   saved_notes=1,source_verified=True,answer_verified=True,
                   html_sha256=digest(html),references_sha256=digest(refs),body_in_references=False)


class ClientLink:
    def __init__(self,app,instance,name,write):
        self.app=app
        self.name=name
        root=app.folder/"probe"
        root.mkdir()
        script=Path(__file__).with_name(name+"_probe.py")
        args=[sys.executable,"-X","utf8","-B",script,"--instance",instance,
              "--bridge",app.src/"zhi-bridge.exe","--expect","ZHIDOC","--await-revoke","--declare-task"]
        if write:args.append("--write")
        self.queue=queue.Queue()
        with (root/"stderr.log").open("wb") as log:
            self.proc=subprocess.Popen(args,cwd=root,env=environment(root),stdout=subprocess.PIPE,
                stderr=log,stdin=subprocess.DEVNULL,creationflags=FLAGS|subprocess.BELOW_NORMAL_PRIORITY_CLASS)
        app.own(self.proc)
        def listen():
            try:
                for line in self.proc.stdout:self.queue.put(json.loads(line))
            finally:self.queue.put(None)
        self.reader=threading.Thread(target=listen,daemon=True)
        self.reader.start()

    def phase(self,phase):
        deadline=time.monotonic()+75
        while True:
            obj=self.queue.get(timeout=max(.2,deadline-time.monotonic()))
            if obj is None:raise RuntimeError(self.name+" stopped before "+phase)
            self.app.report("client",client=self.name,event=obj)
            if obj.get("phase")==phase:return obj
            if obj.get("phase")=="failed":raise RuntimeError(self.name+" failed")

    def __enter__(self):return self
    def __exit__(self,problem,*_):
        if problem and self.proc.poll() is None:
            with contextlib.suppress(Exception):
                owned=next((v for v in view(self.app) if v["id"].startswith("zhi.take-back.0.") and usable(v)),None)
                if owned:self.app.operate(owned)
        try:self.proc.wait(25 if problem else 18)
        except subprocess.TimeoutExpired:
            self.proc.terminate()
            self.proc.wait(8)
            raise
        finally:self.reader.join(2)
        if not problem:assert self.proc.returncode==0


def client_check(app,site,name,write=True):
    marker="value:ZHITEST-首个输入"
    assert site.count(marker)==0
    app.tool("Agent")
    app.seek("开启本机连接")
    app.seek("查看本次连接编号")
    hidden=app.seek("--instance ",False)
    instance=SAFE_ID.fullmatch(hidden["name"].strip())
    assert instance is not None
    app.operate(hidden)
    app.seek("查看本次连接编号",False)
    assert not any(SAFE_ID.search(v["name"]) for v in view(app))
    with ClientLink(app,instance.group(1),name,write) as client:
        assert client.phase("awaiting-grant")["declared"]
        caption="自定 90 秒" if write else "只读 180 秒"
        app.seek(caption,False)
        app.shot("11-approval")
        app.seek(caption)
        granted=client.phase("granted")
        assert granted["write"]==write and int(granted["document"])>0
        current=app.item("zhi.tab."+str(granted["tab"])+".0")
        assert current["selected"]==1
        client.phase("wrong-target-denied")
        assert client.phase("read")["synthetic_marker"]
        if write:
            assert client.phase("write-receipt")["duplicate_suppressed"]
            wait(lambda:site.count(marker)==1,5,"controlled fixture not updated")
        client.phase("awaiting-revoke")
        app.shot("12-controlled")
        app.operate("zhi.take-back.0")
        assert client.phase("revoked")["old_lease_denied"]
        client.phase("complete")
    assert site.count(marker)==int(write)
    app.tool("Agent")
    app.seek("停止本机连接并撤权")
    app.seek("开启本机连接",False)
    app.shot("13-returned")
    app.clear()
    app.report("agent-passed",client=name,write=write,observed=True,mutations=site.count(marker),
               returned=True,old_grant_denied=True)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--src",type=Path,required=True,help="unpacked version directory containing zhi5.exe")
    parser.add_argument("--out",type=Path,required=True)
    parser.add_argument("--style",choices=["Lumen","Elegant"],default="Lumen")
    parser.add_argument("--cases",nargs="+",choices=["ai",*PROBES],default=["ai",*PROBES])
    parser.add_argument("--production",action="store_true",help="reject instrumented app binaries")
    parser.add_argument("--read-only",action="store_true",help="skip the synthetic field write")
    args=parser.parse_args()
    source=args.src.resolve(strict=True)
    parent=args.out.resolve()
    assert parent.is_relative_to(TMP) and parent!=TMP and not parent.is_relative_to(source)
    assert not source.is_relative_to(parent)
    parent.mkdir(parents=True,exist_ok=True)
    root=Path(tempfile.mkdtemp(prefix="ui-"+args.style.lower()+"-",dir=parent))
    binaries=["zhi5.exe","zhi5.dll","zhi_ui.dll","libcef.dll","zhi-bridge.exe"]
    assert all((source/name).is_file() and (source/name).resolve().parent==source for name in binaries)
    hashes={key:digest(source/key) for key in binaries}
    if args.production:
        data=(source/"zhi_ui.dll").read_bytes()
        if any(mark in data for mark in (b"qa-window-",b"draft_lengths",b"owner_window")):
            raise AssertionError("QA-only marker detected")
        del data
    rows=[]
    def save():
        value=dict(root=str(root),source=str(source),style=args.style,production=args.production,sha256=hashes,
                   cases=args.cases,results=rows,complete=len(rows)==len(args.cases) and all(r["passed"] for r in rows))
        (root/"summary.json").write_text(json.dumps(value,ensure_ascii=False,indent=2),encoding="utf8")
    save()
    print(json.dumps(dict(root=str(root),style=args.style,cases=args.cases)),flush=True)
    for case in args.cases:
        begin=time.monotonic()
        record=dict(case=case,passed=False)
        folder=root/case
        folder.mkdir()
        try:
            if available_memory()<1536*1024**2:raise RuntimeError("low memory, launch deferred")
            with Site("ALPHA") as site,job() as own:
                app=PublicUI(source,folder,site.url+"/first",own)
                with app:
                    app.resize(1420,856)
                    wait(lambda:site.count("owner:")==1,15,"missing loopback page")
                    if args.style=="Elegant":app.elegant()
                    if case=="ai":research(app,site)
                    else:client_check(app,site,case,not args.read_only)
                    assert not site.blocked and not site.count("click") and not site.count("wheel")
                    assert site.count("owner:")==1
                if args.production:assert not next(app.root.glob("qa-window-*"),None)
            record["passed"]=True
        except Exception as exc:
            record["error"]=SAFE_ID.sub("--instance [hidden]",type(exc).__name__+" "+str(exc))[:270]
        finally:
            record["seconds"]=round(time.monotonic()-begin,2)
            rows.append(record)
            save()
            print(json.dumps(record,ensure_ascii=False),flush=True)
    return 0 if all(r["passed"] for r in rows) else 1


if __name__=="__main__":sys.exit(main())

