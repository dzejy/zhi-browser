"""One serial, non-interactive QA pass over an already built Windows QA app.

This driver never builds, configures clients, opens subscription sign-in
or writes the clipboard. The offline 0.5B fixture is opt-in only via --flows
local-model or local-page. Only --flows light-component explicitly downloads the official
GGUF through the QA product and imports it into a new isolated local store.
The UI driver targets only its own QA HWND with loopback page fixtures.
Result and temporary profile roots must be under this checkout's tmp/v5.
"""
from __future__ import annotations
import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode=True
from codex_probe import HERE, FLAGS
from ollama_probe import job

QA=Path(__file__).resolve().parent
TMP=(HERE.parents[1]/"tmp"/"v5").resolve()
CLIENTS=("codex","claude","hermes")
FLOWS=("local","web","research","compare","cancel","translate","capabilities","rules","workflow","watch","packages","agent")
FAIL_QUIET="passive QA window unexpectedly became foreground"


def arguments():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--src",required=True,type=Path,help="dedicated unpacked QA application under tmp/v5")
    p.add_argument("--out",required=True,type=Path,help="dedicated evidence directory under tmp/v5")
    p.add_argument("--host",type=Path,help="synthetic host.exe from the intelligence examples")
    p.add_argument("--style",choices=("Lumen","Elegant"),default="Lumen")
    p.add_argument("--no-client",action="store_true",help="skip external MCP client subprocesses")
    p.add_argument("--no-ui",action="store_true",help="do not open app windows")
    p.add_argument("--allow-native-foreground",action="store_true",
                   help="log automatic QA-window activation without activating any window")
    p.add_argument("--flows",nargs="+",choices=(*FLOWS,"local-model","local-page","study30","switch","daily","keyboard","save-race","portal","workspace","controls","empty","policy","memory","parallel","light-component","memory-index","restricted","agent-task","agent-image","export","ground","vision"),default=FLOWS)
    p.add_argument("--osr",action="store_true")
    p.add_argument("--resume-paused",help="resume this runner's own paused light-component trial, by run id")
    p.add_argument("--plan",action="store_true",help="print scenario names only, with no process or output creation")
    a=p.parse_args()
    if not a.no_client and not a.host:p.error("supply --host or --no-client")
    if a.no_ui and a.no_client:p.error("select at least one group")
    if a.resume_paused and (a.flows!=["light-component"] or not a.no_client):
        p.error("only the isolated light-component scenario can resume")
    if len(set(a.flows))!=len(a.flows):p.error("one pass per flow and style")
    a.src=a.src.resolve()
    a.out=a.out.resolve()
    if a.host:a.host=a.host.resolve()
    if not a.out.is_relative_to(TMP) or a.out==TMP or not a.src.is_relative_to(TMP):
        p.error("QA application and results must stay inside this checkout's tmp/v5")
    if a.out.is_relative_to(a.src) or a.src.is_relative_to(a.out):
        p.error("results and application must be separate")
    return a


def scenarios(a):
    if not a.no_client:
        for name in CLIENTS:
            yield name,[QA/(name+"_probe.py"),"--bridge",a.src/"zhi-bridge.exe",
                "--host",a.host,"--expect","只读测试资料","--write","--lifecycle"],180
    if not a.no_ui:
        for name in a.flows:
            entry={"agent":"agent_reviews.py","agent-task":"agent_reviews.py","agent-image":"agent_reviews.py","daily":"daily.py","keyboard":"daily.py",
                   "workspace":"daily.py","controls":"daily.py","empty":"daily.py"}.get(name,"lab_flow.py")
            command=[QA/entry,"--src",a.src]
            if entry=="lab_flow.py":command.extend(["--flow",name])
            if name=="agent-task":command.append("--task")
            if name=="agent-image":command.append("--image")
            if a.resume_paused:command.extend(["--resume-paused",a.resume_paused])
            if name in ("keyboard","workspace","controls","empty"):command.append("--"+name)
            if a.style=="Elegant":command.append("--elegant")
            if a.osr:command.append("--osr")
            yield name,command,{"study30":360,"light-component":1200}.get(name,240)


def checked(file,markers=()):
    if not file.is_file():raise FileNotFoundError(file)
    found=set()
    digest=hashlib.sha256()
    tail=b""
    with file.open("rb") as src:
        for chunk in iter(lambda:src.read(1024*1024),b""):
            digest.update(chunk)
            buf=tail+chunk
            found.update(v for v in markers if v in buf)
            tail=buf[-80:]
    if markers and not found:
        raise RuntimeError("Expected QA markers missing from "+file.name+". Validation refused.")
    return digest.hexdigest()


def available_memory():
    # MEMORYSTATUSEX. CLI checks do not need Python graphics dependencies.
    class Memory(ctypes.Structure):
        _fields_=[("length",ctypes.c_uint32),("load",ctypes.c_uint32),
                  ("total",ctypes.c_uint64),("available",ctypes.c_uint64),
                  ("remaining",ctypes.c_uint64*5)]
    value=Memory()
    value.length=ctypes.sizeof(value)
    kernel=ctypes.WinDLL("kernel32",use_last_error=True)
    kernel.GlobalMemoryStatusEx.argtypes=[ctypes.POINTER(Memory)]
    if not kernel.GlobalMemoryStatusEx(ctypes.byref(value)):
        raise ctypes.WinError(ctypes.get_last_error())
    return value.available


def environment(folder):
    # Client launchers locate installation files using the OS installation
    # roots. Each actual client receives its own empty home via isolated().
    allow={"PATH","PATHEXT","SYSTEMROOT","SYSTEMDRIVE","WINDIR","COMSPEC",
        "PROGRAMFILES","PROGRAMFILES(X86)","PROGRAMW6432","PROCESSOR_ARCHITECTURE",
        "NUMBER_OF_PROCESSORS","OS","APPDATA","LOCALAPPDATA","USERPROFILE","HOMEDRIVE","HOMEPATH"}
    env={k:v for k,v in os.environ.items() if k.upper() in allow}
    scratch=folder/"temp"
    scratch.mkdir()
    env.update(ZHI_QA_RESULTS=str(folder),ZHI_QA_QUIET="1",
        TEMP=str(scratch),TMP=str(scratch),PYTHONUTF8="1",PYTHONDONTWRITEBYTECODE="1",
        HTTP_PROXY="http://127.0.0.1:1",HTTPS_PROXY="http://127.0.0.1:1",
        ALL_PROXY="http://127.0.0.1:1",NO_PROXY="127.0.0.1,localhost")
    return env


def emit(file,**item):
    line=json.dumps(item,ensure_ascii=False)
    print(line,flush=True)
    with file.open("a",encoding="utf-8") as out:out.write(line+"\n")


def verify(a,root,name,command,timeout):
    started=time.monotonic()
    folder=root/name
    folder.mkdir()
    output=folder/"run.log"
    status="failed"
    code=None
    details=None
    try:
        # Reject a launch under memory pressure without touching other apps.
        if available_memory()<1024**3:
            return dict(case=name,result="deferred",reason="under-1-GiB-available",seconds=0)
        if name in ("local-model","local-page","light-component") and available_memory()<2*1024**3:
            return dict(case=name,result="deferred",reason="under-2-GiB-available",seconds=0)
        if name=="study30" and available_memory()<3*1024**3:
            return dict(case=name,result="deferred",reason="under-3-GiB-available",seconds=0)
        if name=="light-component" and shutil.disk_usage(root).free<2*1024**3:
            return dict(case=name,result="deferred",reason="under-2-GiB-free",seconds=0)
        if shutil.disk_usage(root).free<512*1024*1024:
            return dict(case=name,result="deferred",reason="under-512-MiB-free",seconds=0)
        with output.open("xb") as log,job() as own:
            env=environment(folder)
            if a.allow_native_foreground and name not in CLIENTS:env["ZHI_QA_AUTO_FOCUS_LOG"]="1"
            child=subprocess.Popen([sys.executable,"-X","utf8","-B",*command],
                cwd=folder,env=env,stdout=log,stderr=subprocess.STDOUT,
                stdin=subprocess.DEVNULL,creationflags=FLAGS|subprocess.BELOW_NORMAL_PRIORITY_CLASS)
            own(child)
            try:
                code=child.wait(timeout=timeout)
                status="passed" if code==0 else "failed"
            except subprocess.TimeoutExpired:
                status="timeout"
            finally:
                if child.poll() is None:
                    child.terminate()
                    child.wait(8)
        contents=output.read_text(encoding="utf-8",errors="replace")
        if FAIL_QUIET in contents:
            status="unsafe-focus"
        if status=="passed":
            entries=[]
            for line in contents.splitlines():
                try:record=json.loads(line)
                except ValueError:continue
                if isinstance(record,dict):entries.append(record)
            if name in CLIENTS:
                phases={r.get("phase") for r in entries}
                if not {"cancelled-in-flight","lease-returned-on-disconnect","reconnected","complete"}<=phases:
                    status="incomplete"
            else:
                expected={"agent":"agent-reviewed","agent-task":"agent-task-pass","agent-image":"agent-image-pass"}.get(name,"completed")
                if not any(r.get("name")==expected for r in entries) or not any(
                    r.get("name")=="exit" and r.get("code")==0 for r in entries):
                    status="incomplete"
                if not any(r.get("name")==expected and r.get("flow")==name and
                           r.get("style")==a.style for r in entries):
                    status="wrong-style"
                if name=="agent" and not any(
                    r.get("name")=="agent-site-policy" and r.get("existing_revoked")
                    and r.get("new_access_denied") and r.get("restored_with_new_lease") for r in entries):
                    status="incomplete"
                if name=="agent" and not any(
                    r.get("name")=="agent-eof" and r.get("cancelled_before_approval")
                    and r.get("post_disconnect_writes")==0 for r in entries):
                    status="incomplete"
                if name=="agent-image" and not any(
                    r.get("name")=="agent-image-pass" and r.get("delivered")==1
                    and r.get("rejected")==1 and r.get("mask_verified") and r.get("owner_selected")
                    and r.get("old_lease_denied") and r.get("metadata") is False for r in entries):
                    status="incomplete"
                if name=="agent-task" and not any(
                    r.get("name")=="request-replaced" and r.get("client_unchanged") and r.get("old_application_hidden")
                    and r.get("classification_inherited") is False and r.get("active_replacement_denied")
                    for r in entries):
                    status="incomplete"
                if name=="agent-task" and not any(
                    r.get("name")=="agent-task-pass" and r.get("writes")==1 and r.get("cancelled")==1
                    and r.get("rejected")==1 and r.get("duplicate_writes")==0 and r.get("preview_required")
                    and r.get("prior_lease_denied") and r.get("bookmark_exposed")==False for r in entries):
                    status="incomplete"
                if name=="export" and not any(
                    r.get("name")=="file-export-pass" and r.get("formats")==["html","md","json"]
                    and r.get("requests")==1 and r.get("literal") and r.get("preserved_existing")
                    and r.get("source_page")==3 and r.get("offsets_verified")
                    and r.get("body_in_references") is False and r.get("remote_refs")==0 for r in entries):
                    status="incomplete"
                if name=="vision" and not any(
                    r.get("name")=="image-protocol-pass" and r.get("requests")==2
                    and r.get("explicit_tests")==1 and r.get("analysis")==1 and r.get("preview_requests")==0
                    and r.get("mask_verified") and r.get("metadata") is False and r.get("identical_images")
                    and r.get("body_in_note") is False and r.get("marker_sent_as_text") is False for r in entries):
                    status="incomplete"
                if name=="ground" and not any(
                    r.get("name")=="grounding-pass" and r.get("same_inputs") and r.get("requests")==2
                    and r.get("literal")==1 and r.get("missing")==1 and r.get("original_retained")
                    and r.get("extra_requests")==0 and r.get("automatic_retries")==0 for r in entries):
                    status="incomplete"
                if name=="local" and not any(
                    r.get("name")=="local-packet-pass" and r.get("sources")==3 and
                    r.get("digest_verified") and r.get("comparison") and r.get("notes")==3
                    for r in entries):
                    status="incomplete"
                if name=="switch" and not any(
                    r.get("name")=="switch-stream-pass" and r.get("start")==a.style and
                    r.get("visited")!=a.style and r.get("restored") and r.get("same_study")
                    and r.get("requests")==1 and r.get("saved_notes")==1 and r.get("page_loads")==1
                    for r in entries):
                    status="incomplete"
                if name=="save-race" and not any(
                    r.get("name")=="save-race-pass" and r.get("answers")==1 and
                    r.get("tasks")==1 and r.get("requests")==1 for r in entries):
                    status="incomplete"
                if name=="local-model" and (not any(
                    r.get("name")=="local-model-result" and r.get("contains_expected_digit")
                    for r in entries) or not any(r.get("name")=="local-model-stopped" and r.get("closed")
                    for r in entries)):
                    status="incomplete"
                if name=="local-page" and not any(
                    r.get("name")=="local-page-pass" and r.get("actual_requests")==1
                    and r.get("preview_requests")==0 and r.get("answer_verified")
                    and r.get("source_verified") and r.get("saved_notes")==1
                    and r.get("document_loads")==1 and r.get("closed") for r in entries):
                    status="incomplete"
                if name=="light-component" and not any(
                    r.get("name")=="light-component-pass" and r.get("size")==491400032
                    and r.get("resume") and r.get("checked") and r.get("imported")
                    and r.get("uninstalled") and r.get("stopped") for r in entries):
                    status="incomplete"
                if name=="memory-index" and not any(
                    r.get("name")=="memory-index-pass" and r.get("pinned")==4 and r.get("selected")==3
                    and r.get("paused") and r.get("related")==1 and r.get("scope_revoked")
                    and r.get("blocked") and r.get("network_model_requests")==0 for r in entries):
                    status="incomplete"
                if name=="restricted" and not any(
                    r.get("name")=="restricted-pass" and r.get("draft_cleared")
                    and r.get("translation_blocked") and r.get("agent_blocked")
                    and r.get("fresh_capture") and r.get("after",0)>0 and r.get("after")!=r.get("before")
                    and r.get("additional_requests")==0 for r in entries):
                    status="incomplete"
                if name=="study30" and not any(
                    r.get("name")=="batch-pass" and r.get("sources")==30 and
                    r.get("retries")==1 and r.get("same_input") for r in entries):
                    status="incomplete"
                if any(r.get("name")=="abnormal-close" for r in entries):
                    status="forced-exit"
    except (OSError,ValueError,RuntimeError,subprocess.SubprocessError,ImportError) as e:
        details=f"{type(e).__name__} {str(e)[:240]}"
    return dict(case=name,result=status,exit=code,reason=details,log=str(output.relative_to(root)),
        seconds=round(time.monotonic()-started,2))


def main():
    a=arguments()
    plan=list(scenarios(a))
    if a.plan:
        print(json.dumps(dict(style=a.style,serial=True,cases=[r[0] for r in plan])))
        return 0
    if sys.platform!="win32":raise RuntimeError("Windows x64 required")
    a.out.mkdir(parents=True,exist_ok=True)
    root=Path(tempfile.mkdtemp(prefix="lab-"+a.style.lower()+"-",dir=a.out))
    file=root/"evidence.ndjson"
    hashes={}
    if not a.no_ui:
        hashes["zhi5.exe"]=checked(a.src/"zhi5.exe")
        hashes["zhi_ui.dll"]=checked(a.src/"zhi_ui.dll",(b"qa-window-",b"draft_lengths",b"owner_window"))
    if not a.no_client or any(flow in a.flows for flow in ("agent","agent-task","agent-image")):
        hashes["zhi-bridge.exe"]=checked(a.src/"zhi-bridge.exe")
    if not a.no_client:
        if a.host.name.lower()!="host.exe":raise ValueError("synthetic host.exe required")
        hashes["host.exe"]=checked(a.host,(b"fixture-wait-blocked",))
    emit(file,phase="started",root=str(root),style=a.style,hashes=hashes,serial=True,scenarios=len(plan),
         allow_native_foreground=a.allow_native_foreground)
    results=[]
    for name,command,timeout in plan:
        emit(file,phase="starting",case=name)
        row=verify(a,root,name,command,timeout)
        results.append(row)
        emit(file,phase="result",**row)
        if row["result"] in {"unsafe-focus","deferred"}:break
    passed=sum(row["result"]=="passed" for row in results)
    summary=dict(style=a.style,planned=len(plan),attempted=len(results),passed=passed,
        complete=passed==len(plan),results=results,sha256=hashes)
    (root/"summary.json").write_text(json.dumps(summary,indent=2,ensure_ascii=False),encoding="utf-8")
    emit(file,phase="finished",passed=passed,planned=len(plan),summary=str(root/"summary.json"))
    return 0 if summary["complete"] else 1


if __name__=="__main__":
    sys.exit(main())
