"""Exercise shutdown while an owner's accessibility client is reading.

No diagnostic command, input injection, external application or user profile.
Only the dedicated browser, loopback page and read-only UIA tree are used.
The OS may revoke the provider on shutdown. Such a UIA reply is allowed.
The browser process must still exit successfully without a panic.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import threading
import time
from shipping import PublicUI, Site, TMP, available_memory, digest, job, view, wait


def close_with_reader(app, offset):
    start=threading.Event()
    stop=threading.Event()
    results=[]
    def read():
        while not stop.is_set() and app.owns(app.hwnd) and len(results)<5:
            start.set()
            try:
                results.append(len(view(app)))
            except (RuntimeError,AssertionError,OSError,subprocess.TimeoutExpired,ValueError):
                results.append(None)
                return
    reader=threading.Thread(target=read,daemon=True)
    reader.start()
    try:
        assert start.wait(2)
        time.sleep(offset)
        assert app.owns(app.hwnd)
        assert reader.is_alive(), "UIA reader finished before window shutdown"
        app.msg(16)
        app.report("close-sent",reader_active=True,delay_ms=round(offset*1000))
        result=app.proc.wait(35)
    finally:
        stop.set()
        reader.join(12)
        app.report("read-response",rows=results)
    assert not reader.is_alive()
    return result


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--src",required=True,type=Path)
    parser.add_argument("--out",required=True,type=Path)
    parser.add_argument("--style",choices=("Lumen","Elegant"),default="Elegant")
    parser.add_argument("--attempts",type=int,choices=range(1,9),default=4)
    args=parser.parse_args()
    src=args.src.resolve(strict=True)
    out=args.out.resolve()
    assert out.is_relative_to(TMP) and out!=TMP and not out.is_relative_to(src)
    assert not src.is_relative_to(out)
    out.mkdir(parents=True,exist_ok=True)
    root=Path(tempfile.mkdtemp(prefix="uia-exit-"+args.style.lower()+"-",dir=out))
    data=dict(style=args.style,attempts=args.attempts,complete=False,results=[],root=str(root),
              source=str(src),sha256={name:digest(src/name) for name in ("zhi_ui.dll","zhi5.exe")})
    def save():
        (root/"summary.json").write_text(json.dumps(data,ensure_ascii=False,indent=2),encoding="utf8")
    save()
    print(json.dumps(data),flush=True)
    for step in range(args.attempts):
        if available_memory()<1536*1024**2:raise RuntimeError("low memory, launch deferred")
        record=dict(run=step+1,passed=False)
        app=None
        try:
            with Site("ALPHA") as site,job() as own:
                app=PublicUI(src,root/str(step+1),site.url+"/first",own)
                with app:
                    app.resize(1420,856)
                    wait(lambda:site.count("owner:")==1,15,"missing loopback page")
                    if args.style=="Elegant":app.elegant()
                    app.tool("Ai")
                    app.seek("选择模型或添加服务",False)
                    app.clear()
                    app.no_dialog()
                    record["exit"]=close_with_reader(app,(.045,.001,.087,.13)[step%4])
                assert not site.blocked and not site.count("click") and not site.count("wheel")
            record["passed"]=True
        except Exception as exc:
            record["error"]=type(exc).__name__
        finally:
            err=app.root/"native-errors.log" if app else None
            if err and err.exists():
                record["passed"]=False
                record["native_errors"]=str(err.relative_to(root))
                record["invalid_handle"]="0x80070578" in err.read_text("utf8",errors="replace")
            data["results"].append(record)
            save()
            print(json.dumps(record),flush=True)
        if not record["passed"]:
            raise SystemExit(1)
    data["complete"]=True
    save()


if __name__=="__main__":
    main()

