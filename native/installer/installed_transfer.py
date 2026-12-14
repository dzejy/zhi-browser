"""Exercise public Windows controls on one local, verified, isolated install.

No QA trace or in-process command channel. Only the disposable receiver's
SQLite state is opened read-only. Each posted action belongs to this driver.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time

from exercise import DATA, LEDGER, ROOT, child_environment, proof
from verify import digest, installed, read_json, regular, require, runtime, supported
from launch_files import require_quiet, verify_passive

sys.path[:0] = [str(ROOT / "native" / "qa"), str(ROOT / "native" / "data" / "qa")]
from accessible import Client, PROBE, view, wait
from transfer import BODY, Origin, SAMPLE, SHA, rows

OLD = DATA / "fixture-SpCJe4" / "zhi-e2e-FKbm1K"
TMP = ROOT / "tmp" / "v5"
MODULES = ("zhi5.exe", "zhi5.dll", "zhi_ui.dll", "libcef.dll")


def pin(args):
    if args.ui:
        require(not args.setup and args.sha256 and re.fullmatch(r"(?:alpha|beta)[0-9]{1,4}(?:-ui)?", args.ui),
                "a pinned rehearsal directory is required")
        path = regular(TMP / args.ui)
        require(digest(path / "zhi_ui.dll") == args.sha256, "rehearsal UI changed")
        identity = {"mode": "rehearsal", "build": args.ui, "edition": "Default"}
    else:
        root = regular(args.installation)
        require(args.setup and not args.sha256 and root.parent.parent == DATA
                and root.parent.name.startswith("nsis-"), "expected --keep-installed destination")
        ledger = read_json(root / LEDGER)
        require(ledger["mode"] == "isolated" and supported(ledger["active"]), "not an isolated slot")
        path = regular(root / "versions" / ledger["active"])
        app = runtime(path)
        receipt = proof(args.setup, app)
        state = installed(root, app)
        require(root.name == "安装 位置 " + app.edition, "unexpected installation path")
        events = [json.loads(line) for line in regular(root.parent / "events.ndjson").read_text("utf-8").splitlines()]
        require(events[0]["setup_sha256"] == receipt["sha256"] and events[-1]["check"] == "finished"
                and events[-1]["kept"] and Path(events[-1]["installation"]) == root,
                "missing installation proof")
        identity = {**app.identity(), **state, "setup_sha256": receipt["sha256"]}
    identity["files"] = {name: digest(regular(path / name)) for name in MODULES}
    return path, identity


def source_tree():
    result = {}
    def scan(folder):
        for path in regular(folder).iterdir():
            item = regular(path)
            if item.is_dir():
                scan(item)
            else:
                result[item.relative_to(OLD).as_posix()] = digest(item)
    scan(OLD)
    require(len(result) >= 4, "incomplete 4.0 fixture")
    return result


def panel(node):
    return node["enabled"] and not node["off"] and min(node["r"][2:]) > 6 and (
        ".2." in node["id"] and node["id"].startswith(("zhi.action.", "zhi.tool.", "zhi.style."))
        or node["id"].startswith("zhi.field.transfer-")
    )


class Task(Client):
    def __init__(self, suite, case, url=None):
        self.suite = suite
        super().__init__(suite.src, suite.folder / case, args=[url] if url else [])
        self.web = bool(url)
        self.start_index = len(suite.site.events)

    def start(self):
        require_quiet(self.suite.idle)
        super().start()
        self.check()
        self.item("zhi.workspace-new", timeout=16)
        if self.web:
            wait(lambda: len([r for r in self.suite.site.events[self.start_index:] if r["path"] == "/book.txt"]) >= 2,
                 18, "local page")
        time.sleep(.45)
        self.resize(1440, 920)
        self.check()
        self.tool("Style")
        next_style = self.item("zhi.style.2")["name"].strip()
        if next_style == "应用" + self.suite.style:
            self.operate("zhi.style.2")
            self.clear()
            self.tool("Style")
            next_style = self.item("zhi.style.2")["name"].strip()
        require(next_style == ("应用炫" if self.suite.style == "雅" else "应用雅"),
                "style did not persist")
        self.clear()
        self.report("style", active=self.suite.style)
        return self

    def check(self):
        require(self.owns(self.hwnd), "window is gone")
        if self.suite.rehearsal:
            verify_passive(self)
        else:
            require(not (self.root / "qa-window-1.json").exists(), "instrumented installation")

    def shot(self, name):
        self.check()
        self.save_access(name)
        return super().shot(name)

    def operate(self, item, pause=.32, button="left"):
        self.check()
        super().operate(item, pause=pause, button=button)

    def tool(self, name):
        key = "zhi.tool." + name
        if any(n["id"].startswith(key + ".0.") and n["enabled"] and not n["off"] for n in view(self)):
            self.operate(key + ".0")
            return
        if name == "Sniff":
            self.operate("zhi.tool.More.0")
            if any(panel(n) and n["id"].startswith(key + ".2.") for n in view(self)):
                self.operate(key + ".2")
                return
            self.clear()
        self.operate("zhi.tool.Menu.0")
        self.operate(self.locate(key=key + ".2"))

    def locate(self, text=None, key=None, prefix=False):
        def matches(v):
            if not panel(v):
                return False
            if key:
                return v["id"] == key or v["id"].startswith(key + ".")
            name = v["name"].strip()
            return name.startswith(text) if prefix else name == text
        previous = None
        for i in range(16):
            tree = view(self)
            hits = [n for n in tree if matches(n)]
            if hits:
                require(len(hits) == 1, "ambiguous control " + str(key or text))
                return hits[0]
            controls = [v for v in tree if panel(v)]
            if i < 2 or not controls:
                time.sleep(.33)
                continue
            positions = [(v["id"], v["r"]) for v in controls]
            if previous == positions:
                break
            previous = positions
            centre = sorted(controls, key=lambda v: v["r"][1])[len(controls)//2]
            self.wheel(*self.point_for(centre), -3, pause=.32)
        self.save_access("missing")
        raise AssertionError("control unreachable: " + str(key or text))

    def choose(self, text, prefix=False):
        self.operate(self.locate(text=text, prefix=prefix))

    def enter(self, field, value):
        node = self.locate(key=f"zhi.field.transfer-{field}")
        self.operate(node)
        self.type(str(value))

    def db(self, query):
        return rows(self.root / "library.sqlite3", query)

    def jobs(self):
        payload = rows(self.root / "transfers" / "queue.sqlite3", "SELECT id,payload FROM jobs ORDER BY id")
        return {i: json.loads(data)["job"] for i, data in payload}

    def job(self, phase, timeout=35):
        def current():
            value = self.jobs().get(1)
            if value and value["phase"] == phase:
                return value
        row = wait(current, timeout, "download " + phase)
        self.report("download", phase=phase, received=row["received"], parts=len(row["parts"]))
        return row



class Suite:
    def __init__(self, args):
        self.args = args
        self.src, self.identity = pin(args)
        self.rehearsal = bool(args.ui)
        self.style = "雅" if args.mirror else "炫"
        self.idle = args.idle_seconds
        self.folder = Path(tempfile.mkdtemp(prefix="uia-transfer-", dir=DATA))
        self.results = {}
        self.site = None
        print(json.dumps({"evidence": str(self.folder)}, ensure_ascii=False), flush=True)

    def queue(self):
        directory = self.folder / "普通下载"
        directory.mkdir()
        original = directory / "冬日 样本.bin"
        original.write_bytes(b"occupied")
        site = self.site
        pending = site.url + "/sample.bin"
        page = site.url + "/page"
        start = len(site.events)
        with Task(self, "queue", page) as app:
            app.tool("Downloads")
            app.choose("新建下载")
            app.enter(1, pending)
            app.enter(2, original.name)
            app.enter(3, directory)
            app.choose("核对下载")
            app.locate("确认公开且有权下载")
            app.shot("01-before")
            require(not app.jobs() and not any(r["path"] == "/sample.bin" for r in site.events[start:]),
                    "download began before approval")
            site.resume.clear()
            try:
                app.choose("确认公开且有权下载")
                wait(lambda: app.jobs().get(1, {}).get("received", 0) > 0, 14, "fragment progress")
                app.choose("暂停")
                stopped = app.job("Paused")
                require(0 < stopped["received"] < len(BODY) and len(stopped["parts"]) == 4,
                        "unexpected pause boundary")
            finally:
                site.resume.set()
            require(not site.gate_failed.is_set(), "server gate timed out")
            app.shot("02-paused")
            app.clear()
        first = len(site.events)
        with Task(self, "queue", page) as app:
            app.tool("Downloads")
            require(app.job("Paused")["received"] == stopped["received"],
                    "verified progress changed on restart")
            require(not any(r["path"] == "/sample.bin" for r in site.events[first:]),
                    "automatic restart")
            app.choose("继续")
            if any(panel(v) and v["name"].strip() == "确认" for v in view(app)):
                app.choose("确认")
            done = app.job("Completed", 50)
            app.shot("03-finished")
            output = regular(Path(done["path"]))
            require(output.parent == directory and output != original and digest(output) == done["sha256"] == SHA
                    and original.read_bytes() == b"occupied", "wrong file, collision or checksum")
        requests = [r for r in site.events[start:] if r["path"] == "/sample.bin"]
        again = [r for r in site.events[first:] if r["path"] == "/sample.bin"]
        require(len(requests) >= 8 and not any(r["login"] for r in requests)
                and any(r["range"] and r["validator"] == '"fixture-v1"' for r in again),
                "public transfer used a session or missed conditional resume")
        return {"resumed_from": stopped["received"], "segments": len(stopped["parts"]),
                "sha256": SHA, "requests": len(requests), "original_retained": True}

    def sniff(self):
        directory = self.folder / "资源保存"
        directory.mkdir()
        site = self.site
        start = len(site.events)
        with Task(self, "sniff", site.url + "/page") as app:
            wait(lambda: len([r for r in site.events[start:] if r["path"] == "/book.txt"]) >= 2,
                 15, "two browser resource requests")
            incoming = [r for r in site.events[start:] if r["path"] == "/book.txt"]
            require(any(r["login"] for r in incoming), "missing synthetic browser cookie")
            app.tool("Sniff")
            app.locate("book.txt", prefix=True)
            app.shot("01-resources")
            first = len(site.events)
            app.choose("book.txt", prefix=True)
            app.choose("下载 1 项")
            app.enter(19, directory)
            app.choose("预览任务")
            app.locate("已核对公开权限，加入队列")
            app.shot("02-unapproved")
            require(len(site.events) == first and not app.jobs(), "unexpected replay before consent")
            app.choose("已核对公开权限，加入队列")
            done = app.job("Completed")
            file = regular(Path(done["path"]))
            require(file.parent == directory and file.read_bytes() == SAMPLE, "incorrect document bytes")
            calls = site.events[first:]
            require(calls and all(v["path"] == "/book.txt" and not v["login"] for v in calls),
                    "credentials or an unapproved resource escaped")
            app.shot("03-queued")
        return {"browser_requests": len(incoming), "anonymous_requests": len(calls),
                "sha256": digest(file), "saved": 1}

    def migrate(self, arc):
        site = self.site
        if arc:
            source = self.folder / "Arc Data Export.md"
            source.write_text(
                f"# Arc Data Export\n## 旧空间\n### Favorites\n- [合成甲]({site.url}/never-first)\n"
                f"### Pinned Tabs\n- 文件夹：\n  - [合成乙]({site.url}/never-next)\n"
                f"- [重复]({site.url}/never-next)\n- [不可用](javascript:void)\n",
                encoding="utf-8")
            fingerprint = lambda: {"arc": digest(source)}
            expected = 2
            label = "Arc"
        else:
            source, fingerprint, expected, label = OLD, source_tree, 4, "4.0"
        before = fingerprint()
        start = len(site.events)
        with Task(self, "arc" if arc else "legacy") as app:
            app.tool("Import")
            app.enter(5, source)
            app.choose("只读盘点")
            app.item("zhi.action.2", timeout=14, where=lambda v: v["name"].strip() == "选择资料")
            app.shot("01-plan")
            app.choose("选择资料")
            app.choose("全选筛选项")
            app.choose("选择导入位置")
            app.choose("核对选择")
            app.locate("确认写入所选资料")
            app.shot("02-approval")
            query = "SELECT title,folder FROM records WHERE batch IS NOT NULL ORDER BY id"
            require(not app.db(query), "records appeared before approval")
            app.choose("确认写入所选资料")
            values = wait(lambda: app.db(query), 12, "imported records")
            require(len(values) == expected, "unexpected number of records")
            if arc:
                require([item[0] for item in values] == ["合成甲", "合成乙"]
                        and "文件夹" in values[1][1] and "Pinned Tabs" in values[1][1],
                        "lost Arc ordering or hierarchy")
            app.choose("查看本次批号及撤销")
            app.choose(label + " ·", prefix=True)
            app.shot("03-revert")
            app.choose("撤销本批")
            wait(lambda: not app.db(query) and not app.db("SELECT batch FROM imports"), 12, "undo")
            app.shot("04-removed")
        require(not site.events[start:] and before == fingerprint(), "unexpected visit or source mutation")
        return {"records": expected, "undone": expected, "source_files": len(before),
                "unchanged": True, "automatic_visits": 0}

    def run(self):
        # The current Python process and its own children alone use this
        # temporary profile. No persistent user or system defaults are changed.
        os.environ.update(child_environment(self.folder))
        report = {"build": self.identity, "style": self.style, "checks": self.results,
                  "requested": self.args.cases, "trace_used": False,
                  "driver_sha256": digest(Path(__file__).resolve()), "uia_sha256": digest(PROBE),
                  "runtime_unchanged": False, "success": False}
        try:
            with Origin() as self.site:
                for case in self.args.cases:
                    print(json.dumps({"case": case}, ensure_ascii=False), flush=True)
                    self.results[case] = self.migrate(case == "arc") if case in ("arc", "legacy") else getattr(self, case)()
            require(set(self.results) == set(self.args.cases), "not all requested checks ran")
            evidence = {}
            for case in self.args.cases:
                folder = self.folder / case
                files = [regular(folder / "events.ndjson")]
                pictures = list(folder.glob("*.png"))
                require(len(pictures) == (4 if case in ("legacy", "arc") else 3),
                        "incomplete screenshots")
                for picture in pictures:
                    files.extend((picture, picture.with_suffix(".uia.json")))
                for item in files:
                    evidence[item.relative_to(self.folder).as_posix()] = digest(item)
            report["evidence_sha256"] = evidence
            report["success"] = True
        finally:
            try:
                require(pin(self.args) == (self.src, self.identity), "installed files changed")
                report["runtime_unchanged"] = True
            finally:
                report["success"] = report["success"] and report["runtime_unchanged"]
                if self.site:
                    (self.folder / "origin.json").write_text(
                        json.dumps(self.site.events, ensure_ascii=False, indent=2), encoding="utf-8")
                (self.folder / "report.json").write_text(
                    json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
                print(json.dumps({"evidence": str(self.folder), "success": report["success"]}), flush=True)


def main():
    if not __debug__:
        raise RuntimeError("strict assertions required")
    parser = argparse.ArgumentParser()
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--installation", type=Path)
    source.add_argument("--ui")
    parser.add_argument("--setup", type=Path)
    parser.add_argument("--sha256", type=str.lower)
    parser.add_argument("--mirror", action="store_true")
    parser.add_argument("--idle-seconds", type=int, default=0)
    choices = ("queue", "sniff", "arc", "legacy")
    parser.add_argument("--cases", nargs="+", choices=choices, default=choices)
    args = parser.parse_args()
    require(len(set(args.cases)) == len(args.cases) and args.idle_seconds >= 0, "invalid scenario options")
    Suite(args).run()


if __name__ == "__main__":
    main()
