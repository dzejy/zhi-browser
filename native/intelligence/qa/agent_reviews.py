"""Isolated packaged CLI -> real Zhi approval panel and loopback CEF fixture.

No global keystrokes, credential files, system clipboard or external AI. Every
process and document is created by this run. Synthetic actions have no external
effects. No attempt is made to authorize any unrelated page or client.
"""
from __future__ import annotations
import argparse
import json
from pathlib import Path
import queue
import re
import subprocess
import tempfile
import threading
from lab_flow import Session, Site, find, sql, tool, wait, ROOT_QA, activate_elegant
from flows import PAGE
from codex_probe import FLAGS, isolated


class Cli:
    def __init__(self, app, instance):
        self.counter = 0
        self.replies = queue.Queue()
        self.pending = {}
        home = Path(tempfile.mkdtemp(prefix="isolated-cli-", dir=app.folder))
        self.child = subprocess.Popen(
            [app.src / "zhi-bridge.exe", "--instance", instance, "cli"],
            cwd=home, env=isolated(home), creationflags=FLAGS,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        def reader():
            try:
                for line in self.child.stdout:
                    self.replies.put(json.loads(line))
            finally:
                self.replies.put(None)
        self.reader = threading.Thread(target=reader, daemon=True)
        self.reader.start()

    def send(self, name, **arguments):
        self.counter += 1
        obj = {"id": self.counter}
        if name == "cancel" and set(arguments)=={"id"}:
            obj["cancel"] = arguments["id"]
        else:
            obj.update(tool="zhi_" + name, arguments=arguments)
        self.child.stdin.write((json.dumps(obj) + "\n").encode())
        self.child.stdin.flush()
        return self.counter

    def receive(self, number, denied=False):
        while number not in self.pending:
            reply = self.replies.get(timeout=10)
            if reply is None:
                raise RuntimeError("isolated bridge closed early")
            self.pending[reply["id"]] = reply
        reply = self.pending.pop(number)
        if ("error" in reply) != denied:
            raise AssertionError("unexpected client decision")
        return reply.get("result")

    def call(self, name, denied=False, **arguments):
        return self.receive(self.send(name, **arguments), denied)

    def __enter__(self):
        return self

    def __exit__(self, err, *args):
        self.child.stdin.close()
        try:
            result = self.child.wait(6)
        except subprocess.TimeoutExpired:
            self.child.kill()
            self.child.wait(6)
            raise AssertionError("local bridge did not exit after input closed") from None
        finally:
            self.reader.join(2)
        if err is None:
            assert result == 0


def panel(app):
    state = app.state()
    if state["popup"]:
        return
    # A response can invalidate the window in parallel with opening More.
    # Wait for the menu's controls before resolving the target, even on a
    # slow frame. Never dismiss a popup on the basis of the preceding frame.
    direct = {a for _,a,_,d in state["hits"] if d == 0}
    if "Tool(Agent)" in direct:
        app.click("Tool(Agent)", 0)
    elif "Tool(More)" in direct:
        app.click("Tool(More)", 0)
        app.state(lambda s: s["popup"] and any(d == 2 and a == "Tool(Agent)"
                                               for _,a,_,d in s["hits"]), 6)
        app.click("Tool(Agent)", 2)
    else:
        tool(app, "Agent")
    app.state(lambda s: s["popup"] and any(d == 2 and a.startswith(("Bridge(", "Lab(Agent("))
                                           for _,a,_,d in s["hits"]), 6)


def grant(app, cli, advanced, classify=False):
    assert cli.call("request_access", goal="合成页面交互与本地摘录")["state"] == "pending"
    panel(app)
    label = find(app, "Lab(Agent(Settings(", False)
    client = int(re.search(r"Settings\((\d+)\)", label).group(1))
    if advanced:
        app.click(label, 2)
        find(app, f"Lab(Agent(Duration({client}, 180)))")
        find(app, f"Lab(Agent(Scope({client}, 5)))")
        if classify:
            find(app, f"Lab(Agent(Scope({client}, 10)))")
    find(app, f"Grant({client}, true)")
    app.state(lambda s: s["grants"] == 1 and not s["popup"])
    status = cli.call("status")
    assert status["state"] == "authorized" and status["write"]
    assert status["permissions"]["material"] is advanced
    assert status["permissions"].get("classify",False) is classify
    assert all(not status["permissions"][k] for k in ("screenshot", "open", "pair", "navigate", "download"))
    return status["lease"]


def decide(app, yes):
    panel(app)
    label = find(app, "Decide(", False)
    request = int(re.search(r"Decide\((\d+),", label).group(1))
    find(app, f"Decide({request}, {str(yes).lower()})")


def exclude_fixture(app, blocked):
    """Change only the test profile's exact loopback-host policy."""
    app.clear_layers()
    tool(app, "History")
    find(app,"Transfer(Manage)",depth=None)
    # The first (loading) panel is shorter and anchored higher or lower,
    # depending on the workspace. Wait for the actual statistics response
    # before reading the hit rectangle of the host field.
    app.state(lambda s:any(a=="Transfer(Import(Policy(Settings)))" and d>0
                           for _,a,_,d in s["hits"]),8)
    find(app,"Focus(Transfer(20))",depth=None)
    app.state(lambda s:s["focus"]=="Some(Transfer(20))")
    app.type("127.0.0.1")
    find(app,"Transfer(Import(Policy(Find)))",depth=None)
    find(app,"Transfer(Page(Import(Policy(ConfirmBlock))))",depth=None)
    find(app,"Transfer(Import(Policy(Block)))",depth=None)
    wait(lambda:sql(app,"SELECT host FROM exclusions")==([("127.0.0.1",)] if blocked else []),
         7,"fixture policy was not committed")
    app.clear_layers()


def scenario(app, site):
    app.resize(1420, 856)
    initial = app.state(lambda s:s["doc"] and not s["loading"] and s["web"], 16)
    wait(lambda: site.count("owner:"), 8, "missing loopback document")
    tool(app, "Agent")
    find(app, "Bridge(true)")
    instance = app.state(lambda s:s["hub"])["hub"]
    first_operation = "fixture-click-01"
    body = "公开说明\nsecret=hide-me\nexample@fixture.invalid"
    with Cli(app, instance) as cli:
        lease = grant(app, cli, True)
        cli.call("screenshot", denied=True, lease=lease)
        cli.call("open", denied=True, lease=lease, link="https://example.invalid/", operation="invalid-01")
        doc = cli.call("observe", lease=lease)
        assert "ZHIDOC" in doc["text"] and not doc["links"]  # HTTP cannot provide actionable links
        assert "286" in json.dumps(doc["tables"])
        button = next(e["element"] for e in doc["elements"] if e["tag"] == "button")
        args = dict(lease=lease, operation=first_operation, element=button)
        req = cli.send("click", **args)
        decide(app, True)
        assert cli.receive(req)["ok"]
        wait(lambda:site.count("click:mark") == 1, 4, "missing confirmed click")
        assert cli.call("click", **args)["already_completed"]
        cli.call("click", denied=True, **dict(args, element="different"))
        assert site.count("click:mark") == 1
        req = cli.send("note", lease=lease, operation="fixture-note-reject", body=body)
        decide(app, False)
        cli.receive(req, denied=True)
        assert not sql(app, "select id from records where kind=3")
        req = cli.send("note", lease=lease, operation="fixture-note-cancel", body=body)
        panel(app)
        find(app, "Decide(", False)
        assert cli.call("cancel", id=req)["cancelled"]
        cli.receive(req, denied=True)
        assert not sql(app, "select id from records where kind=3")
        app.clear_layers()
        req = cli.send("note", lease=lease, operation="fixture-note-save", body=body)
        decide(app, True)
        assert cli.receive(req)["ok"]
        assert cli.call("note", lease=lease, operation="fixture-note-save", body=body)["already_completed"]
        notes = sql(app, "select body from records where kind=3")
        assert notes == [(body,)]
        req = cli.send("material", lease=lease)
        panel(app)
        find(app, "Lab(Agent(Records(")
        find(app, "Lab(Agent(Pick(")
        true = lambda:next((a for _,a,r,d in app.state()["hits"] if d==2 and
                           a.startswith("Decide(") and a.endswith(", true)")), None)
        wait(true, 7, "material not ready")
        app.shot("01-agent-text-review")
        decide(app, True)
        result = cli.receive(req)
        assert set(result) == {"text"} and "公开说明" in result["text"]
        assert all(s not in result["text"] for s in ("hide-me", "example@", "127.0.0.1"))
        req = cli.send("note", lease=lease, operation="fixture-note-drop", body="不应写入")
        panel(app)
        find(app, "Decide(", False)
        # Half-close CLI input before approval. The pending request must
        # return its own cancellation and release the page without waiting.
        cli.child.stdin.close()
        cli.receive(req, denied=True)
    app.state(lambda s:s["grants"] == 0)
    assert sql(app, "select body from records where kind=3") == [(body,)]
    app.report("agent-eof",cancelled_before_approval=True,post_disconnect_writes=0)
    with Cli(app, instance) as cli:
        assert cli.call("status")["state"] == "pending"
        cli.call("observe", denied=True, lease=lease)
        fresh = grant(app, cli, False)
        assert fresh != lease
        cli.call("material", denied=True, lease=fresh)
        assert cli.call("click", lease=fresh, operation=first_operation, element=button)["already_completed"]
        assert site.count("click:mark") == 1
        req = cli.send("wait", milliseconds=10000, lease=fresh)
        app.click(f"Takeover({initial['active']})", 0)
        cli.receive(req, denied=True)
        assert cli.call("status")["state"] == "no_access"
        # The database callback must also revoke a valid existing lease,
        # and an excluded origin must not be granted again until unblocked.
        before_block=grant(app,cli,False)
        exclude_fixture(app,True)
        app.state(lambda s:s["grants"]==0)
        assert cli.call("status")["state"]=="no_access"
        cli.call("observe",denied=True,lease=before_block)
        assert cli.call("request_access",goal="复核站点限制")["state"]=="pending"
        panel(app)
        find(app,"Grant(")
        app.state(lambda s:not s["popup"])
        wait(lambda:cli.call("status")["state"]=="no_access",6,"excluded host incorrectly granted")
        assert app.state()["grants"]==0
        exclude_fixture(app,False)
        restored=grant(app,cli,False)
        assert restored not in (fresh,before_block,lease)
        cli.call("observe",denied=True,lease=before_block)
        assert "ZHIDOC" in cli.call("observe",lease=restored)["text"]
        cli.call("release")
        app.state(lambda s:s["grants"]==0)
        app.report("agent-site-policy",existing_revoked=True,new_access_denied=True,
                   restored_with_new_lease=True)
    tool(app, "Agent")
    find(app, "Bridge(false)")
    app.state(lambda s:not s["grants"] and not s["hub"])
    app.shot("02-agent-stopped")
    assert app.state()["doc"] == initial["doc"]
    assert site.count("click") == 1 and not site.count("wheel") and not site.blocked
    assert not any(e["path"] == "/download" for e in site.events)
    app.report("agent-reviewed", flow="agent", style=app.state()["style"], notes=1, clicks=1, cancellations=1, post_disconnect_writes=0,
               duplicate_writes=0, credential_sent=False, transfers=0)


def task_review(app,site):
    """Two local-only permissions. A caller cannot see the owner's bookmarks."""
    app.resize(1420,856)
    initial=app.state(lambda s:s["doc"] and not s["loading"] and s["web"],16)
    wait(lambda:site.count("owner:")==1,8)
    app.click("Tool(Star)")
    app.click("SaveStar")
    app.state(lambda s:s.get("marks")==1)
    def marks():
        return sql(app,"select id,version,folder,title,url from records where kind=1 order by id")
    original=marks()
    assert len(original)==1 and original[0][4]==site.url+"/first"
    app.clear_layers()
    tool(app,"Agent")
    find(app,"Bridge(true)")
    instance=app.state(lambda s:s["hub"])["hub"]
    folder="下周阅读"
    with Cli(app,instance) as cli:
        # The same process may change its goal before a rendered decision.
        # A replacement application must never inherit previous extra powers.
        assert cli.call("request_access",goal="核对此页书签")["state"]=="pending"
        old=find(app,"Lab(Agent(Settings(",False)
        old_id=int(re.search(r"Settings\((\d+)\)",old).group(1))
        app.click(old,2)
        find(app,f"Lab(Agent(Scope({old_id}, 10)))")
        assert cli.call("release")["state"]=="no_access"
        assert cli.call("request_access",goal="合成页面交互与本地摘录")["state"]=="pending"
        app.state(lambda s:any(a.startswith("Lab(Agent(Settings(") and a!=old
                               for _,a,_,d in s["hits"] if d==2),5)
        assert all(str(old_id) not in a for _,a,_,d in app.state()["hits"] if d==2)
        first=grant(app,cli,False)
        cli.call("request_access",goal="改用本机资料",denied=True)
        assert cli.call("status")["lease"]==first
        app.report("request-replaced",client_unchanged=True,old_application_hidden=True,
                   classification_inherited=False,active_replacement_denied=True)
        cli.call("classify",lease=first,operation="not-allowed",folder=folder,denied=True)
        assert cli.call("progress",lease=first)["pending"]==[]
        assert marks()==original
        cli.call("release")
        app.state(lambda s:s["grants"]==0)
        lease=grant(app,cli,True,classify=True)
        assert lease!=first
        cli.call("progress",lease=first,denied=True)
        for i,invalid in enumerate(["../invalid","ok/secret","x\ny","普通目录\u202e","A"*25]):
            cli.call("classify",lease=lease,operation="invalid-op-"+str(i),folder=invalid,denied=True)
        assert cli.call("progress",lease=lease)["pending"]==[]
        assert marks()==original
        def proposal(operation):
            incoming=cli.send("classify",operation=operation,lease=lease,folder=folder)
            wait(lambda:any(row["state"]=="awaiting_confirmation"
                            for row in cli.call("progress",lease=lease)["pending"]),6)
            panel(app)
            button=find(app,"Lab(Agent(Bookmark(",False)
            request=re.search(r"Bookmark\((\d+)\)",button).group(1)
            report=cli.call("progress",lease=lease)
            assert len(report["pending"])==1
            info=report["pending"][0]
            assert info["request"]==request and info["state"]=="awaiting_confirmation"
            raw=json.dumps(report,ensure_ascii=False)
            assert not any(s in raw for s in (operation,folder,site.url,original[0][3]))
            assert not any("Decide("+request+", true)"==a for _,a,_,_ in app.state()["hits"])
            app.click(button,2)
            find(app,"Decide("+request+", true)",False)
            return incoming,request
        req,a=proposal("bookmark-cancel")
        app.shot("11-bookmark-preview")
        cancelled=cli.call("cancel",lease=lease,request=a)
        assert cancelled["state"]=="blocked" and cancelled["cancelled"]
        cli.receive(req,denied=True)
        assert not cli.call("cancel",lease=lease,request=a)["cancelled"]
        assert marks()==original
        app.clear_layers()
        req,b=proposal("bookmark-denied")
        assert b!=a
        decide(app,False)
        cli.receive(req,denied=True)
        assert marks()==original
        app.clear_layers()
        req,c=proposal("bookmark-commit")
        assert c not in (a,b)
        decide(app,True)
        assert cli.receive(req)=={"ok":True}
        changed=marks()
        row=original[0]
        assert changed==[(row[0],row[1]+1,folder,row[3],row[4])]
        assert cli.call("classify",operation="bookmark-commit",lease=lease,folder=folder)["already_completed"]
        cli.call("classify",operation="bookmark-commit",lease=lease,folder="改投",denied=True)
        report=cli.call("progress",lease=lease)
        assert report["pending"]==[]
        assert [r["state"] for r in report["recent"]]==["blocked","blocked","completed"]
        assert cli.call("cancel",lease=lease,request=c)["state"]=="completed"
        assert marks()==changed
        app.shot("12-bookmark-committed")
        cli.call("release")
        app.state(lambda s:s["grants"]==0)
        cli.call("progress",denied=True,lease=lease)
    panel(app)
    find(app,"Bridge(false)")
    app.state(lambda s:not s["grants"] and not s["hub"])
    assert app.state()["doc"]==initial["doc"] and not site.count("click") and not site.blocked
    assert not sql(app,"select id from records where kind=3")
    app.report("agent-task-pass",flow="agent-task",style=app.state()["style"],proposals=3,
               writes=1,cancelled=1,rejected=1,duplicate_writes=0,preview_required=True,
               prior_lease_denied=True,bookmark_exposed=False)


def image_review(app, site):
    """The client can only receive pixels explicitly chosen by this owner."""
    import base64
    import hashlib
    import io
    from PIL import Image
    from screen import click, drag, inspect, cleanup
    app.resize(1360,830)
    initial=app.state(lambda s:s["doc"] and not s["loading"] and s["web"],20)
    wait(lambda:site.count("owner:")==1,8)
    tool(app,"Screenshot")
    click(app,"Region")
    area=inspect(app,choosing=True)
    assert area["owner"]==[initial["active"],initial["doc"]]
    drag(app,(.12,.10),(.65,.73))
    click(app,"Confirm")
    crop=inspect(app,choosing=False,edits=0)
    assert max(crop["size"])<=1280 and min(crop["size"])>=160
    click(app,"Brush(Mask)")
    drag(app,(.1,.1),(.41,.41))
    inspect(app,edits=1)
    click(app,"Preview")
    inspect(app,proof=True,edits=1)
    app.shot("21-selected-mask")
    click(app,"Agent")
    assert inspect(app,False)["selected"]
    app.clear_layers()
    tool(app,"Agent")
    find(app,"Bridge(true)")
    instance=app.state(lambda s:s["hub"])["hub"]
    with Cli(app,instance) as cli:
        assert cli.call("request_access",goal="复核打码后的局部截图")["state"]=="pending"
        label=find(app,"Lab(Agent(Settings(")
        key=re.search(r"Settings\((\d+)\)",label).group(1)
        find(app,f"Lab(Agent(Scope({key}, 4)))")
        find(app,f"Grant({key}, true)")
        app.state(lambda s:s["grants"]==1 and not s["popup"])
        status=cli.call("status")
        lease=status["lease"]
        assert status["permissions"]["screenshot"]
        assert not status["permissions"]["material"]
        def proposal():
            req=cli.send("screenshot",lease=lease)
            panel(app)
            label=find(app,"Lab(Agent(Preview(",False)
            review=re.search(r"Preview\((\d+)\)",label).group(1)
            approved=f"Decide({review}, true)"
            assert not any(a==approved for _,a,_,_ in app.state()["hits"])
            app.click(label,2)
            find(app,approved,False)
            assert cli.replies.empty()
            return req
        rejected=proposal()
        decide(app,False)
        cli.receive(rejected,denied=True)
        app.clear_layers()
        req=proposal()
        app.shot("22-client-review")
        decide(app,True)
        result=cli.receive(req)
        assert set(result)=={"data","width","height","mimeType"}
        raw=base64.b64decode(result["data"],validate=True)
        assert result["mimeType"]=="image/png" and len(raw)<=448*1024
        with Image.open(io.BytesIO(raw)) as image:
            assert not image.info and image.format=="PNG"
            assert image.size==tuple(crop["size"])==(result["width"],result["height"])
            pixel=image.convert("RGBA").getpixel((image.width//4,image.height//4))
            assert pixel==(29,33,43,255),pixel
        cli.call("release")
        app.state(lambda s:s["grants"]==0)
        cli.call("screenshot",lease=lease,denied=True)
    panel(app)
    find(app,"Bridge(false)")
    app.state(lambda s:not s["grants"] and not s["hub"])
    cleanup(app)
    app.clear_layers()
    assert app.state()["doc"]==initial["doc"] and not app.state()["studio"]["selected"]
    assert site.count("owner:")==1 and not site.count("click") and not site.count("wheel") and not site.blocked
    assert not sql(app,"select id from records where kind=3")
    app.report("agent-image-pass",flow="agent-image",style=app.state()["style"],rejected=1,
               delivered=1,owner_selected=True,old_lease_denied=True,mask_verified=True,
               dimensions=crop["size"],metadata=False,sha256=hashlib.sha256(raw).hexdigest())

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--src", required=True, type=Path)
    parser.add_argument("--osr", action="store_true")
    parser.add_argument("--elegant", action="store_true")
    parser.add_argument("--task",action="store_true")
    parser.add_argument("--image",action="store_true")
    args = parser.parse_args()
    folder = Path(tempfile.mkdtemp(prefix="lab-agent-", dir=ROOT_QA))
    with Site("ALPHA") as site:
        page = PAGE.replace("%ZONE%", "ALPHA").replace("%TONE%", "#145980").replace("%PAPER%", "#eff9fc")
        page = page.replace('<button id="mark">记录点击', '<button id="mark" type="button">显示说明')
        site.files = {"/first": (page.encode(), "text/html; charset=utf-8")}
        with Session(args.src, folder, args.osr, args=[site.url + "/first"]) as app:
            if args.elegant:
                activate_elegant(app)
            if args.image:image_review(app,site)
            elif args.task:task_review(app,site)
            else:scenario(app, site)


if __name__ == "__main__":
    main()
