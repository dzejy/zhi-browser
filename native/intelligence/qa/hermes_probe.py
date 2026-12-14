"""Exercise the installed Hermes Agent MCP connector without model turns.

This is deliberately a connector test, not the personalized Hermes chat UI.
Only the installed code/runtime paths are read. Execution is in the fixture
directory with an isolated home, blocked external proxies and no inherited keys.
"""
import asyncio
from importlib import metadata
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import threading

sys.dont_write_bytecode = True
from codex_probe import FLAGS, check_document, close_child, isolated, main, records


def installation():
    directory = Path(os.environ["LOCALAPPDATA"]) / "hermes"
    code = directory / "hermes-agent"
    if not (code / "tools/mcp_tool.py").is_file():
        raise RuntimeError("Hermes Agent MCP connector not installed")
    envs = directory.glob("installs/*/environments/*/venv/Scripts/python.exe")
    python = next((p for p in sorted(envs, key=lambda p: p.stat().st_mtime, reverse=True)
                   if (p.parents[1] / "Lib/site-packages/mcp").is_dir()), None)
    if not python:
        raise RuntimeError("No installed Hermes Agent environment with MCP support")
    return python, code


async def connector(code, command, instance_id):
    sys.path.insert(0, code)
    from tools import mcp_tool
    from hermes_cli import __version__, __release_date__
    if not mcp_tool._ensure_mcp_sdk():
        raise RuntimeError("MCP SDK not available to installed Hermes")
    task = mcp_tool.MCPServerTask("zhi_qa")
    try:
        await asyncio.wait_for(task.start({
            "command": command, "args": ["--instance", instance_id, "mcp"],
            "timeout": 12, "connect_timeout": 10,
        }), timeout=20)
        print(json.dumps({"version": __version__, "release": __release_date__,
                          "mcp": metadata.version("mcp"),
                          "tools": sorted(t.name for t in task._tools)}), flush=True)
        while True:
            line = await asyncio.to_thread(sys.stdin.readline)
            if not line:
                break
            item = json.loads(line)
            if item["name"] not in {"zhi_status", "zhi_observe", "zhi_fill", "zhi_release",
                                    "zhi_tasks", "zhi_tabs", "zhi_wait", "zhi_request_access"}:
                raise ValueError("unapproved test action")
            async with task._rpc_lock:
                result = await asyncio.wait_for(
                    task.session.call_tool(item["name"], arguments=item["args"]), timeout=20)
            error = bool(getattr(result, "is_error", getattr(result, "isError", False)))
            print(json.dumps({"denied": error,
                              "data": json.loads(result.content[0].text) if not error else None}),
                  flush=True)
    finally:
        await task.shutdown()


class Hermes:
    def __init__(self, root, bridge, instance_id, emit):
        self.emit = emit
        python, code = installation()
        self.events = queue.Queue()
        self.stderr = (root / "hermes.log").open("wb")
        self.proc = subprocess.Popen(
            [python, "-B", str(Path(__file__).resolve()), "--connector", code, bridge, instance_id],
            env=isolated(root), cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=self.stderr, creationflags=FLAGS)
        threading.Thread(target=records, args=(self.proc.stdout, self.events), daemon=True).start()

    def start(self):
        # Allow a cold Python import without extending live tool timeouts.
        status = self.events.get(timeout=50)
        if status is None or "zhi_status" not in status["tools"]:
            raise RuntimeError("Hermes Agent MCP connection or tool discovery failed")
        self.emit("discovered", **status)

    def tool(self, name, args=None, denied=False):
        self.proc.stdin.write(json.dumps({"name": name, "args": args or {}}).encode() + b"\n")
        self.proc.stdin.flush()
        result = self.events.get(timeout=25)
        if result is None or (denied is not None and result["denied"] != denied):
            raise RuntimeError(f"unexpected success state for {name}, errors expected={denied}")
        return result["data"]

    def check(self, args):
        check_document(self, args)

    def close(self):
        close_child(self.proc)
        self.stderr.close()


if __name__ == "__main__":
    if sys.argv[1:2] == ["--connector"]:
        asyncio.run(connector(*sys.argv[2:]))
    else:
        sys.exit(main(Hermes, "hermes"))
