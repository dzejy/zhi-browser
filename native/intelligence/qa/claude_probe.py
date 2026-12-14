"""Claude Code -> Zhi MCP, via an offline deterministic Messages fixture.

Only the allowlisted QA tools are requested. No model provider is contacted.
Run in print + bare mode, with no built-in tools, session, personal
configuration, account, hooks, developer keys or real model quota.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import threading
import time

sys.dont_write_bytecode = True
from codex_probe import FLAGS, check_document, close_child, isolated, main

PREFIX = "mcp__zhi_qa__"
ALLOWED = ["zhi_status", "zhi_observe", "zhi_release", "zhi_fill", "zhi_tasks", "zhi_tabs", "zhi_wait", "zhi_request_access"]
SENTINEL = "synthetic-local-only-non-credential"


class Messages(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass  # Never log upstream request text, metadata, auth or document data.

    def response(self, data):
        body = json.dumps(data).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        size = int(self.headers.get("Content-Length", "0"))
        if (self.headers.get("x-api-key") != SENTINEL or size not in range(1, 2_000_001)
                or not self.path.startswith("/v1/messages")):
            self.send_error(403)
            return
        if self.path.startswith("/v1/messages/count_tokens"):
            self.rfile.read(size)
            self.response({"input_tokens": 30})
            return
        data = json.loads(self.rfile.read(size))
        tools = sorted(t["name"] for t in data.get("tools", []))
        last = data.get("messages", [{}])[-1].get("content", [])
        results = [c for c in last if isinstance(c, dict) and c.get("type") == "tool_result"]
        self.server.events.put({"tools": tools, "results": results})
        command = self.server.commands.get(timeout=30)
        if command:
            req_id, tool, arguments = command
            block = {"type": "tool_use", "id": req_id, "name": PREFIX + tool, "input": arguments}
            reason = "tool_use"
            delta = {"type": "input_json_delta", "partial_json": json.dumps(arguments)}
            initial = {**block, "input": {}}
        else:
            block = {"type": "text", "text": "ZHI_LOCAL_CHECK_DONE"}
            reason = "end_turn"
            delta = {"type": "text_delta", "text": block["text"]}
            initial = {"type": "text", "text": ""}
        message = {
            "id": "msg_" + os.urandom(10).hex(), "type": "message", "role": "assistant",
            "model": data["model"], "usage": {"input_tokens": 30, "output_tokens": 1},
            "content": [], "stop_reason": None, "stop_sequence": None,
        }
        if not data.get("stream"):
            self.response({**message, "content": [block], "stop_reason": reason})
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        events = [
            ("message_start", {"message": message}),
            ("content_block_start", {"index": 0, "content_block": initial}),
            ("content_block_delta", {"index": 0, "delta": delta}),
            ("content_block_stop", {"index": 0}),
            ("message_delta", {"delta": {"stop_reason": reason, "stop_sequence": None},
                               "usage": {"output_tokens": 20}}),
            ("message_stop", {}),
        ]
        for name, fields in events:
            payload = json.dumps({"type": name, **fields})
            self.wfile.write(f"event: {name}\ndata: {payload}\n\n".encode())
        self.wfile.flush()


class Claude:
    def __init__(self, root, bridge, instance_id, emit):
        self.emit = emit
        binary = Path(os.environ["APPDATA"]) / "npm/node_modules/@anthropic-ai/claude-code/bin/claude.exe"
        if not binary.is_file():
            raise RuntimeError("Claude Code npm executable missing")
        self.api = ThreadingHTTPServer(("127.0.0.1", 0), Messages)
        self.api.events = queue.Queue()
        self.api.commands = queue.Queue()
        self.number = 0
        env = isolated(root)
        env.update({
            "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{self.api.server_port}",
            "ANTHROPIC_API_KEY": SENTINEL,
            "DISABLE_TELEMETRY": "1", "DISABLE_ERROR_REPORTING": "1",
            "ENABLE_TOOL_SEARCH": "false", "CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1",
        })
        config = {"mcpServers": {"zhi_qa": {"type": "stdio", "command": str(bridge),
                                             "args": ["--instance", instance_id, "mcp"]}}}
        (root / "local.json").write_text(json.dumps(config), encoding="utf-8")
        version = subprocess.check_output([binary, "--version"], env=env, cwd=root,
                                          creationflags=FLAGS, timeout=35).decode().strip()
        self.emit("client", version=version, executable=binary.name, messages_fixture=True)
        self.stderr = (root / "client.log").open("wb")
        self.proc = subprocess.Popen(
            [binary, "-p", "--bare", "--strict-mcp-config", "--mcp-config", str(root / "local.json"),
             "--tools", "", "--allowedTools", ",".join(PREFIX + name for name in ALLOWED),
             "--setting-sources", "project", "--no-session-persistence", "--model", "sonnet",
             "--system-prompt", "Offline synthetic MCP integration. Follow only fixture commands.",
             "--output-format", "text", "Check only the authorized synthetic document."],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=self.stderr,
            env=env, cwd=root, creationflags=FLAGS)
        threading.Thread(target=self.api.serve_forever, daemon=True).start()

    def next_message(self):
        # Native client cold startup can include a first-run executable
        # scan. Only extend initialization, never live command deadlines.
        deadline = time.monotonic() + (45 if self.number == 0 else 25)
        while self.proc.poll() is None:
            try:
                return self.api.events.get(timeout=.2)
            except queue.Empty:
                if time.monotonic() > deadline:
                    raise RuntimeError("local Messages fixture timed out")
        raise RuntimeError(f"Claude Code exited with code {self.proc.returncode}")

    def start(self):
        payload = self.next_message()
        tools = payload["tools"]
        self.emit("discovered", tools=tools)
        if any(PREFIX + name not in tools for name in ALLOWED):
            raise RuntimeError("Claude Code MCP discovery incomplete")

    def tool(self, name, args=None, denied=False):
        if name not in ALLOWED:
            raise RuntimeError("tool not approved for fixture")
        self.number += 1
        req_id = f"toolu_zhi_{self.number}"
        self.api.commands.put((req_id, name, args or {}))
        results = self.next_message()["results"]
        if len(results) != 1 or results[0].get("tool_use_id") != req_id:
            raise RuntimeError("missing tool result")
        result = results[0]
        error=bool(result.get("is_error"))
        if denied is not None and error != denied:
            raise RuntimeError(f"unexpected success state for {name}, errors expected={denied}")
        if error:
            return None
        value = result.get("content", "")
        if isinstance(value, list):
            value = next((item["text"] for item in value if item.get("type") == "text"), "")
        return json.loads(value)

    def check(self, args):
        check_document(self, args)
        self.api.commands.put(None)
        stdout, _ = self.proc.communicate(timeout=12)
        if self.proc.returncode != 0 or b"ZHI_LOCAL_CHECK_DONE" not in stdout:
            raise RuntimeError("client did not acknowledge final fixture message")
        self.emit("loopback-receipts", tool_calls=self.number)

    def close(self):
        self.api.commands.put(None)
        close_child(self.proc)
        self.api.shutdown()
        self.api.server_close()
        self.stderr.close()


if __name__ == "__main__":
    sys.exit(main(Claude, "claude"))
