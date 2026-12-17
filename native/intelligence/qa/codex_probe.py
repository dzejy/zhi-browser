"""Isolated Codex app-server -> actual MCP tools. Never starts a model turn.

No commands, cookies or credentials are passed to Codex. Requires an explicitly
launched test browser or the synthetic host example. Output is redacted JSON.
"""
import argparse
import hashlib
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import contextmanager
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE.parent / "qa"))
from qa_cleanup import make_scratch
EVIDENCE = HERE.parents[1] / "tmp" / "v5" / "intelligence"
if "ZHI_QA_RESULTS" in os.environ:
    candidate=Path(os.environ["ZHI_QA_RESULTS"]).resolve(strict=True)
    if not candidate.is_dir() or not candidate.is_relative_to(EVIDENCE.parent.resolve()):
        raise ValueError("evidence must stay within tmp/v5")
    EVIDENCE=candidate
FLAGS = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def isolated(root):
    # Whitelist OS essentials instead of cloning a developer's environment.
    home = root / "environment"
    make_scratch(home)
    env = {k: v for k, v in os.environ.items() if k.upper() in {
        "PATH", "PATHEXT", "SYSTEMDRIVE", "SYSTEMROOT", "WINDIR", "COMSPEC",
        "PROGRAMFILES", "PROGRAMFILES(X86)", "PROGRAMW6432", "PROCESSOR_ARCHITECTURE",
        "NUMBER_OF_PROCESSORS", "OS",
    }}
    for key, sub in {
        "USERPROFILE": "user", "HOME": "user", "APPDATA": "roaming",
        "LOCALAPPDATA": "local", "TEMP": "temporary", "TMP": "temporary",
        "CODEX_HOME": "codex", "CLAUDE_CONFIG_DIR": "claude",
        "HERMES_HOME": "hermes", "XDG_CONFIG_HOME": "config", "XDG_CACHE_HOME": "cache",
    }.items():
        target = home / sub
        target.mkdir(exist_ok=True)
        env[key] = str(target)
    env.update({
        "GIT_CEILING_DIRECTORIES": str(root),
        "HTTP_PROXY": "http://127.0.0.1:1",
        "HTTPS_PROXY": "http://127.0.0.1:1",
        "ALL_PROXY": "http://127.0.0.1:1", "NO_PROXY": "127.0.0.1,localhost",
        "DISABLE_AUTOUPDATER": "1", "DO_NOT_TRACK": "1",
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        "PYTHONUTF8": "1", "PYTHONNOUSERSITE": "1", "PYTHONDONTWRITEBYTECODE": "1",
    })
    return env


def close_child(proc):
    if proc.stdin:
        proc.stdin.close()
    try:
        proc.wait(timeout=6)
    except subprocess.TimeoutExpired:
        proc.terminate()
        proc.wait(timeout=5)


def records(stream, events):
    try:
        for line in stream:
            events.put(json.loads(line))
    finally:
        events.put(None)


@contextmanager
def instance(args, root):
    if args.instance is not None:
        if not re.fullmatch("[a-f0-9]{32}", args.instance):
            raise ValueError("invalid isolated instance")
        yield args.instance
        return
    host = args.host.resolve(strict=True)
    with (root / "host.log").open("wb") as log:
        args.wait_cancelled=threading.Event()
        args.session_lost=threading.Event()
        command=[host,args.bridge,"--exit-on-eof"]
        if args.lifecycle:command.append("--lifecycle")
        proc = subprocess.Popen(
            command, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=log, creationflags=FLAGS,
        )
        try:
            lines = queue.Queue()

            def reader():
                for line in proc.stdout:
                    if line.startswith(b"instance "):
                        lines.put(line.decode().split()[1])
                    else:
                        log.write(line)
                        log.flush()
                        if line.strip()==b"fixture-wait-blocked":args.wait_cancelled.set()
                        if line.strip().endswith(b"disconnected=true"):args.session_lost.set()
            threading.Thread(target=reader, daemon=True).start()
            yield lines.get(timeout=8)
        finally:
            close_child(proc)


class Codex:
    def __init__(self, root, bridge, instance_id, emit):
        self.emit = emit
        self.root = root
        env = isolated(root)
        self.work = root / "synthetic"
        make_scratch(self.work)
        home = Path(env["CODEX_HOME"])
        # No login, no default provider, no cloud service and no turn/start.
        config = """
model = "offline-fixture"
model_provider = "synthetic"
cli_auth_credentials_store = "file"
mcp_oauth_credentials_store = "file"
web_search = "disabled"
check_for_update_on_startup = false
sandbox_mode = "read-only"
approval_policy = "on-request"
[analytics]
enabled = false
[model_providers.synthetic]
name = "Unreachable model endpoint for protocol-only probe"
base_url = "http://127.0.0.1:1/v1"
wire_api = "responses"
[mcp_servers.zhi_qa]
command = {command}
args = ["--instance", "{instance_id}", "mcp"]
startup_timeout_sec = 12
tool_timeout_sec = 20
""".format(command=json.dumps(str(bridge), ensure_ascii=False), instance_id=instance_id)
        (home / "config.toml").write_text(config, encoding="utf-8")
        self.next_id = 0
        self.events = queue.Queue()
        binary = shutil.which("codex.exe")
        if not binary:
            raise RuntimeError("Codex not installed")
        version = subprocess.check_output([binary, "--version"], cwd=self.work, env=env,
                                          creationflags=FLAGS, timeout=35).decode().strip()
        self.emit("client", version=version, executable=Path(binary).name)
        self.stderr = (root / "app-server.log").open("wb")
        self.proc = subprocess.Popen([binary, "app-server"], cwd=self.work, env=env, stdin=subprocess.PIPE,
                                    stdout=subprocess.PIPE, stderr=self.stderr, creationflags=FLAGS)
        threading.Thread(target=records, args=(self.proc.stdout, self.events), daemon=True).start()

    def close(self):
        close_child(self.proc)
        self.stderr.close()

    def send(self, payload):
        self.proc.stdin.write(json.dumps(payload).encode() + b"\n")
        self.proc.stdin.flush()

    def call(self, method, params, timeout=25):
        if method not in {"initialize", "thread/start", "thread/unsubscribe",
                          "mcpServerStatus/list", "mcpServer/tool/call"}:
            raise ValueError("unsupported test action")
        self.next_id += 1
        self.send({"id": self.next_id, "method": method, "params": params})
        deadline = time.monotonic() + timeout
        while True:
            msg = self.events.get(timeout=max(.01, deadline - time.monotonic()))
            if msg is None:
                raise RuntimeError(f"app-server closed during {method}")
            if msg.get("id") == self.next_id and "method" not in msg:
                if "error" in msg:
                    raise RuntimeError(f"{method} {msg['error'].get('code')} {msg['error'].get('message', '')[:240]}")
                return msg["result"]
            if "method" in msg and "id" in msg:
                # Do not grant any unsolicited app-server capabilities.
                self.send({"id": msg["id"], "error": {"code": -32601, "message": "not supported"}})

    def start(self):
        self.call("initialize", {
            "clientInfo": {"name": "zhi_qa", "version": "5.0.0"},
            "capabilities": {"experimentalApi": True},
        })
        self.send({"method": "initialized", "params": {}})
        self.emit("initialized")
        t = self.call("thread/start", {
            "cwd": str(self.work), "sandbox": "read-only", "ephemeral": True,
            "modelProvider": "synthetic", "model": "offline-fixture",
        })
        self.thread = t["thread"]["id"]
        self.emit("ephemeral-thread", model_turns=0)
        state = self.call("mcpServerStatus/list", {"serverName": "zhi_qa", "threadId": self.thread})
        rows = state.get("data", [])
        server = next((r for r in rows if r.get("name") == "zhi_qa"), None)
        if not server:
            raise RuntimeError("no matching MCP server in Codex status")
        tools = sorted(server.get("tools", {}))
        self.emit("discovered", tools=tools)
        if not all(any(name.endswith(tool) for name in tools)
                   for tool in ["zhi_status", "zhi_observe", "zhi_release", "zhi_tabs", "zhi_wait", "zhi_tasks"]):
            raise RuntimeError("MCP discovery incomplete")

    def tool(self, name, args=None, denied=False):
        result = self.call("mcpServer/tool/call", {
            "threadId": self.thread, "server": "zhi_qa", "tool": name, "arguments": args or {},
        })
        error=bool(result.get("isError"))
        if denied is not None and error != denied:
            raise RuntimeError(f"unexpected success state for {name}, errors expected={denied}")
        return None if error else json.loads(result["content"][0]["text"])

    def check(self, args):
        check_document(self, args)
        self.call("thread/unsubscribe", {"threadId": self.thread})


def authorized(self,args):
    deadline = time.monotonic() + args.timeout
    while True:
        status = self.tool("zhi_status")
        if status.get("state") == "authorized":
            break
        if status.get("state") == "no_access" or time.monotonic() > deadline:
            raise RuntimeError("test document not authorized")
        time.sleep(.15)
    return status


def interrupt_and_drop(client,root,args,instance_id,emit):
    """No production profiles or writes. The fixture host cancels an observed
    wait. A second grant is then deliberately left active at client exit."""
    first=root/"interrupt"
    first.mkdir()
    session=client(first,args.bridge,instance_id,emit)
    try:
        session.start()
        emit("awaiting-grant")
        old=authorized(session,args)["lease"]
        session.tool("zhi_wait",{"lease":old,"milliseconds":10000},denied=True)
        if not args.wait_cancelled.wait(4):
            raise RuntimeError("host did not confirm cancellation of queued wait")
        session.tool("zhi_observe",{"lease":old},denied=True)
        emit("cancelled-in-flight",old_lease_denied=True)
        session.tool("zhi_request_access",{"goal":"合成任务重新申请"})
        fresh=authorized(session,args)["lease"]
        if fresh==old:
            raise RuntimeError("renewal reused revoked lease")
        session.tool("zhi_observe",{"lease":old},denied=True)
        if args.expect not in session.tool("zhi_observe",{"lease":fresh}).get("text",""):
            raise RuntimeError("renewed grant was not bound to the fixture")
        args.session_lost.clear()
    finally:
        session.close()
    if not args.session_lost.wait(10):
        raise RuntimeError("host did not invalidate disconnected client")
    emit("lease-returned-on-disconnect")
    return old,fresh


def check_document(self, args):
    status=authorized(self,args)
    lease = status["lease"]
    self.emit("granted", write=status["write"], tab=status["tab"], document=status["document"])
    if args.prior_leases:
        for prior in args.prior_leases:
            if lease==prior:raise RuntimeError("reconnected client inherited previous lease")
            self.tool("zhi_observe",{"lease":prior},denied=True)
        self.emit("reconnected",prior_leases_denied=len(args.prior_leases))
    permissions = status.get("permissions", {})
    if any(permissions.get(k) is not False for k in
           ("screenshot", "material", "open", "pair", "navigate", "download")):
        raise RuntimeError("unexpected extended privileges in default grant")
    self.tool("zhi_observe", {"lease": "wrong-document"}, denied=True)
    self.emit("wrong-target-denied")
    tabs = self.tool("zhi_tabs", {"lease": lease})["tabs"]
    if tabs != [{k: status[k] for k in ("workspace", "environment", "tab", "document", "write")}]:
        raise RuntimeError("authorized tab list contained extra metadata or targets")
    waited = self.tool("zhi_wait", {"lease": lease, "milliseconds": 25})
    if waited != {"waited_ms": 25, "document": status["document"]}:
        raise RuntimeError("bounded wait crossed the document grant")
    history = self.tool("zhi_tasks", {"lease": lease})["recent"]
    if len(history) != 2 or any(set(row) != {"request", "action", "state", "time_ms"} or
                                not isinstance(row["time_ms"], int) or row["time_ms"] <= 0 or
                                row["state"] != "completed" for row in history):
        raise RuntimeError("task receipts leaked data or unexpected earlier lease")
    self.emit("scope-checked", authorized_tabs=1, local_receipts=len(history))
    doc = self.tool("zhi_observe", {"lease": lease})
    if not doc.get("text") or args.expect not in doc["text"]:
        raise RuntimeError("expected synthetic text absent")
    self.emit("read", synthetic_marker=True,
              text_sha256=hashlib.sha256(doc["text"].encode()).hexdigest(),
              elements=len(doc.get("elements", [])))
    if args.write:
        if not status["write"] or urlsplit(doc.get("url", "")).hostname not in {"synthetic.invalid", "127.0.0.1", "localhost"}:
            raise RuntimeError("test writes require authorized loopback fixture")
        element = next((e["element"] for e in doc["elements"] if e["type"] == "text"), None)
        if not element:
            raise RuntimeError("fixture missing ordinary input")
        command = {"lease": lease, "operation": "test-" + os.urandom(8).hex(),
                   "element": element, "text": "ZHITEST-首个输入"}
        if not self.tool("zhi_fill", command).get("ok"):
            raise RuntimeError("write not acknowledged")
        if not self.tool("zhi_fill", command).get("already_completed"):
            raise RuntimeError("duplicate not recognized")
        self.emit("write-receipt", duplicate_suppressed=True)
    if args.await_revoke:
        self.emit("awaiting-revoke")
        result=self.tool("zhi_wait",{"lease":lease,"milliseconds":10000},denied=None)
        self.emit("wait-at-takeover",ten_second_wait_completed=result is not None)
        deadline = time.monotonic() + args.timeout
        while self.tool("zhi_status").get("state") == "authorized":
            if time.monotonic() > deadline:
                raise RuntimeError("revoke not observed")
            time.sleep(.15)
    else:
        self.tool("zhi_release")
    self.tool("zhi_observe", {"lease": lease}, denied=True)
    self.tool("zhi_tasks", {"lease": lease}, denied=True)
    self.emit("revoked", old_lease_denied=True)


def options():
    p = argparse.ArgumentParser()
    p.add_argument("--bridge", type=Path, default=HERE / "target/debug/zhi-bridge.exe")
    group = p.add_mutually_exclusive_group(required=True)
    group.add_argument("--host", type=Path)
    group.add_argument("--instance")
    p.add_argument("--expect", required=True)
    p.add_argument("--write", action="store_true")
    p.add_argument("--timeout", type=float, default=45)
    p.add_argument("--await-revoke", action="store_true")
    p.add_argument("--declare-task",action="store_true",help="send fixture goal before browser approval")
    p.add_argument("--lifecycle", action="store_true", help="synthetic host only, interrupt then reconnect")
    args = p.parse_args()
    args.bridge = args.bridge.resolve(strict=True)
    args.prior_leases=()
    if args.lifecycle and (not args.host or args.await_revoke):
        p.error("--lifecycle requires a dedicated synthetic host")
    if args.declare_task and not args.instance:
        p.error("--declare-task requires a dedicated browser instance")
    if args.bridge.name != "zhi-bridge.exe" or not args.expect.strip():
        raise ValueError("paired bridge and synthetic marker required")
    return args


def main(client=Codex, prefix="codex"):
    args = options()
    EVIDENCE.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix=f"{prefix}-", dir=EVIDENCE))
    events = root / "evidence.ndjson"
    start = time.monotonic()

    def emit(phase, **fields):
        item = {"phase": phase, "ms": round((time.monotonic() - start) * 1000), **fields}
        line = json.dumps(item, ensure_ascii=True)
        print(line, flush=True)
        with events.open("a", encoding="utf-8") as output:
            output.write(line + "\n")

    emit("begin", run=root.name, fixture=bool(args.host),
         bridge_sha256=hashlib.sha256(args.bridge.read_bytes()).hexdigest())
    try:
        with instance(args, root) as instance_id:
            if args.lifecycle:
                args.prior_leases=interrupt_and_drop(client,root,args,instance_id,emit)
            c = client(root, args.bridge, instance_id, emit)
            try:
                c.start()
                if args.declare_task:
                    goal="读取合成网页并在空白测试字段填写一次" if args.write else "只读核对当前合成网页"
                    result=c.tool("zhi_request_access",{"goal":goal})
                    if result!={"state":"pending"}:
                        raise RuntimeError("fixture goal not queued for explicit authorization")
                emit("awaiting-grant",declared=args.declare_task)
                c.check(args)
            finally:
                c.close()
    except Exception as e:
        # A TimeoutExpired message normally includes the full child command,
        # installation path and sometimes this run's instance identifier.
        detail = (f"local process exceeded {e.timeout}s" if isinstance(e,subprocess.TimeoutExpired)
                  else str(e).replace(str(root), "<run>"))
        for key in ("APPDATA","LOCALAPPDATA","USERPROFILE"):
            if path:=os.environ.get(key):
                detail=detail.replace(path,"<profile>").replace(path.replace(chr(92), "/"),"<profile>")
        emit("failed", kind=type(e).__name__, detail=detail[:400])
        return 1
    emit("complete", model_turns=0)
    return 0


if __name__ == "__main__":
    sys.exit(main())
