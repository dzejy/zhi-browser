"""Serial local acceptance for the data workspaces and their native tool windows.

The default group uses synthetic component fixtures only. Desktop, frozen QA,
and installer groups must be selected explicitly by the integration runner.
No product root, testing key, release flag or registry default is inferred.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import secrets
import struct
import sys
import tempfile
import time
import traceback
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path

import owned

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
INSTALLER = ROOT / "native/installer"
TMP = ROOT / "tmp/v5"
DATA = TMP / "data"
CARGO = TMP / "tools/cargo/bin/cargo.exe"
TARGET = DATA / "target"
WORKSPACES = {
    "data": HERE.parent,
    "recovery": HERE / "recovery",
    "guard": INSTALLER / "guard",
}
SUITES = ("quality", "tests", "legacy", "r9", "ui", "verify", "install")
SCENARIOS = {
    "queue": ("records-removed-files-intact", 8, 2),
    "sniff": ("resource-download", 5, 1),
    "arc": ("arc-undo", 6, 1),
    "old": ("v4-import", 5, 1),
    "backup": ("archive-restored", 2, 1),
    "portable": ("portable", 4, 2),
    "policy": ("history-policy", 3, 1),
    "local_files": ("local-file", 4, 1),
    "queue_options": ("defaults-reopened-and-folder-forgotten", 3, 2),
    "arc_scopes": ("same-name-arc-spaces", 2, 1),
    "old_controls": ("controls-and-defaults", 5, 1),
    "legacy_reopen": ("legacy-reopened", 6, 2),
    "markdown": ("markdown-export", 4, 1),
    "study_draft": ("study-checked", 4, 1),
    "study_studio": ("study-checked", 4, 1),
    "study_portal": ("study-checked", 6, 1),
    "study_attachment": ("study-checked", 6, 1),
    "protected_resources": ("resource-revocation", 5, 1),
    "external_handoff": ("external-checked", 5, 1),
    "attachment_restore": ("shot-restore-revoked", 6, 2),
    "legacy_files": ("legacy-files-checked", 4, 1),
    "legacy_rules": ("legacy-rules-checked", 7, 1),
    "legacy_visibility": ("legacy-entrypoints", 7, 1),
    "share_policy": ("share-policy-checked", 8, 1),
}
# Component cases do not attest a native window, installed product or third-party service.
BOUNDARIES = [
    "本报告按所选组记录真实运行结果。未选择组、跳过项、零用例和缺失证据均不计通过。",
    "合成下载源站、测试接收器和 QA 密钥不证明第三方应用、真实登录、生产签名或在线更新可用。",
    "4.0 使用先前生成的独立样本。双版本演练固定历史 alpha 组合，与本次 QA 窗和安装包分开。",
    "窗口截图只检查文件和尺寸。双风格美术、交互和原图对照仍需独立查看。",
    "静默安装仅限隔离副本。真实注册、默认应用、全新系统和个人长期使用均不在此报告范围。",
]
sys.path.insert(0, str(INSTALLER))
from verify import digest, read_json, regular, require
sys.path.insert(0, str(ROOT / "native/qa"))
from qa_cleanup import finish_job, make_scratch, worker_env


@dataclass
class Case:
    suite: str
    name: str
    kind: str
    seconds: int
    args: list
    validator: str
    variables: dict = field(default_factory=dict)


class Missing(Exception):
    """Missing fixture, tool or other declared prerequisite."""


def iso():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def require_file(path):
    if path is None or not path.is_file():
        raise Missing(f"缺少输入文件 {path.name if path else '未指定'}")
    return regular(path)


def relative(path):
    return path.relative_to(ROOT).as_posix()


def fixture(path):
    require(path.parent.parent == DATA and path.parent.name.startswith("fixture-")
            and path.name.startswith("zhi-e2e-"), "只接受独立的旧版合成样本")
    require_file(path / "browser-data/bookmarks.json")
    regular(path)
    return str(path)


def source_identity():
    paths = {ROOT / "native/src/transfer.rs", ROOT / "native/env.ps1", ROOT / "native/qa/qa_cleanup.py"}
    for base in WORKSPACES.values():
        paths.update((base / "Cargo.toml", base / "Cargo.lock"))
        for leaf in ("src", "tests"):
            for item in (base / leaf).rglob("*"):
                if item.suffix in (".rs", ".sql", ".json") and item.is_file():
                    paths.add(item)
    for base in (HERE, INSTALLER):
        for ext in ("*.py", "*.cjs", "*.ps1", "*.nsi"):
            paths.update(base.glob(ext))
    paths.update((ROOT / "native/src/transfer").rglob("*.rs"))
    paths.add(HERE.parent / "winfiles" / "Cargo.toml")
    paths.update((HERE.parent / "winfiles" / "src").rglob("*.rs"))
    records = {relative(p): digest(p) for p in sorted(paths)}
    value = hashlib.sha256(json.dumps(records, sort_keys=True).encode()).hexdigest()
    return {"sha256": value, "files": records}


def split(value, options):
    result = value.split(",")
    if not result or len(result) != len(set(result)) or any(x not in options for x in result):
        raise argparse.ArgumentTypeError("expected comma separated names from " + ", ".join(options))
    return result


def rust(workspace, action, *options):
    members = ["--workspace"] if workspace == "data" and action in {"build", "clippy"} else []
    return [CARGO, action, "--manifest-path", WORKSPACES[workspace] / "Cargo.toml",
            "--offline", "--locked", "-j1", *members, *options]


def test(workspace, target, suite="tests", kind="组件", *, extra=None, environment=None):
    if target == "lib":
        dest = ["--lib"]
    elif target == "guard":
        dest = ["--bin", "zhi-install-guard"]
    else:
        dest = ["--test", target]
    options = ["--test-threads=1", "--nocapture"]
    if target == "crash":
        # This helper is re-executed and killed by its parent test. Running it
        # a second time with no fixture would add a spurious successful test.
        options.extend(["--skip", "child_writer"])
    options.extend(extra or [])
    check = "r9" if suite == "r9" else "rust"
    return Case(suite, f"{workspace}-{target}", kind, 1200,
                rust(workspace, "test", *dest, "--", *options), check, environment or {})


def plan(cli):
    if "quality" in cli.stages:
        for name, folder in WORKSPACES.items():
            yield Case("quality", name + "-format", "格式", 120,
                       [CARGO, "fmt", "--manifest-path", folder / "Cargo.toml", "--all", "--", "--check"],
                       "format")
            yield Case("quality", name + "-clippy", "静态检查", 1200,
                       rust(name, "clippy", "--all-targets", "--message-format=json"), "clippy")
            yield Case("quality", name + "-release", "组件发布编译", 2400,
                       rust(name, "build", "--release", "--message-format=json"), "build")
    # Keep the compiler's process tree separate from the actual tests and
    # their child processes. A test must leave no processes of any kind.
    for name, stages in (
        ("data", ("tests", "legacy")), ("recovery", ("tests", "r9")), ("guard", ("tests",)),
    ):
        stage = next((s for s in stages if s in cli.stages), None)
        if stage:
            yield Case(stage, name + "-test-build", "只编译测试程序", 1200,
                       rust(name, "test", "--no-run", "--tests", "--message-format=json"),
                       "test-build")
    if "tests" in cli.stages:
        yield test("data", "lib")
        for src in sorted((HERE.parent / "tests").glob("*.rs")):
            if src.stem != "v4_package":
                kind = "受控回环与分片" if src.stem == "downloads" else (
                    "外部程序测试接收器" if src.stem == "handoff" else "合成资料")
                yield test("data", src.stem, kind=kind)
        yield test("recovery", "offline", kind="更新签验与合成程序")
        yield test("guard", "guard", kind="隔离安装目录逻辑")
    if "legacy" in cli.stages:
        yield test("data", "v4_package", "legacy", "4.0 独立样本只读", extra=["--ignored"])
    if "r9" in cli.stages:
        yield test("recovery", "browser", "r9", "历史 QA 双版本真窗",
                   extra=["--ignored"], environment={"ZHI_QA_R9_VERSION_B": "5.0.0-alpha.2"})
    py = [Path(sys.executable), "-B", "-X", "utf8"]
    if "ui" in cli.stages:
        for name in cli.cases:
            yield Case("ui", name, "本次 QA 窗与受控服务", 360,
                       [*py, HERE / "transfer.py", name], "ui")
    if "verify" in cli.stages:
        args = [*py, INSTALLER / "verify.py", "--runtime", cli.runtime, "--setup", cli.setup]
        if cli.manifest_sha256:
            args.extend(["--manifest-sha256", cli.manifest_sha256])
        if cli.setup_sha256:
            args.extend(["--setup-sha256", cli.setup_sha256])
        yield Case("verify", "package", "只读核对发布目录和安装包", 600, args, "verify")
    if "install" in cli.stages:
        args = [*py, INSTALLER / "exercise.py", "--runtime", cli.runtime, "--setup", cli.setup]
        for key in ("previous_runtime", "previous_setup", "other_setup"):
            if getattr(cli, key):
                args.extend(["--" + key.replace("_", "-"), getattr(cli, key)])
        if cli.launch:
            args.append("--launch")
        if cli.keep_installed:
            args.append("--keep-installed")
        kind = "隔离安装与安装槽真窗" if cli.launch else "隔离安装与卸载"
        yield Case("install", "nsis", kind, 3600, args, "install")


def prerequisites(case, cli):
    updates = dict(case.variables)
    if case.args[0] == CARGO:
        # Rustup installs its proxies as links. Allow only the sibling
        # rustup.exe for these two launchers, never for shipped artifacts.
        for proxy in (CARGO, CARGO.parent / "rustc.exe"):
            if proxy.is_symlink():
                require(proxy.resolve(strict=True) == require_file(CARGO.parent / "rustup.exe"),
                        "unexpected Rustup proxy target")
            else:
                require_file(proxy)
    else:
        require_file(case.args[0])
    if case.suite == "legacy" or (case.suite == "ui" and case.name == "old"):
        updates["ZHI_DATA_FIXTURE"] = fixture(cli.fixture)
    if case.suite == "r9":
        for tag in ("version-a", "version-b"):
            require_file(TMP / tag / "zhi5.exe")
    if case.suite == "ui":
        if not cli.ui_sha256:
            raise Missing("窗口验收须指定集成方本批 QA 的 zhi_ui.dll 摘要")
        require_file(TMP / "cef/capture.exe")
        folder = TMP / cli.ui_name
        require_file(folder / "zhi5.exe")
        require(digest(require_file(folder / "zhi_ui.dll")) == cli.ui_sha256,
                "QA 程序与本批集成标识不符")
        updates["ZHI_DATA_UI_SHA256"] = cli.ui_sha256
        updates["ZHI_DATA_UI_NAME"] = cli.ui_name
        updates["ZHI_DATA_UI_MIRROR"] = "1" if cli.ui_mirror else "0"
    if case.suite in ("verify", "install"):
        if not cli.runtime or not cli.setup:
            raise Missing("未提供该版别的运行目录和安装包")
        manifest = require_file(cli.runtime / "build-manifest.json")
        setup = require_file(cli.setup)
        require(setup.is_relative_to(ROOT) and manifest.is_relative_to(ROOT), "发布输入应位于本仓库")
        if cli.manifest_sha256:
            require(digest(manifest) == cli.manifest_sha256, "运行清单与集成标识不符")
        if cli.setup_sha256:
            require(digest(setup) == cli.setup_sha256, "安装包与集成标识不符")
        if case.suite == "install":
            if cli.previous_runtime:
                require_file(cli.previous_runtime / "build-manifest.json")
                require_file(cli.previous_setup)
            if cli.other_setup:
                require_file(cli.other_setup)
    return updates


def rust_results(log, name):
    totals = re.findall(
        r"^test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out;",
        log, re.MULTILINE)
    require(len(totals) == 1, "缺少唯一的原生测试汇总")
    passed, failed, ignored, measured, filtered = map(int, totals[0])
    require(passed > 0 and not (failed or ignored or measured)
            and filtered == int(name == "data-crash"), "零用例、失败、忽略或意外筛选")
    return {"passed": passed, "filtered_helpers": filtered}


def verify_r9(log, case):
    result = rust_results(log, case.name)
    match = re.search(r"\bevidence (r9-evidence-[a-zA-Z0-9_-]+)", log)
    require(match, "未输出双版本证据目录")
    directory = regular(DATA / match.group(1))
    for tag in ("offer-a", "offer-b"):
        offer = read_json(directory / (tag + ".json"))
        require(len(offer["signature"]) == 64 and len(json.loads(offer["message"])["files"]) == 238,
                "未找到完整的历史版本清单")
    records = {}
    for tag in ("boot-a", "boot-b", "rollback-a", "bad-b", "alpha2-deny-schema-3",
                "alpha2-deny-schema-4", "alpha2-deny-schema-5"):
        event = read_json(directory / (tag + ".json"))
        require(event["forced_exit"] is False and type(event["exit_code"]) is int,
                "试启动未能自行退出")
        rejected = tag.startswith(("bad-", "alpha2-deny-"))
        require(rejected == event["startup_error"], "启动结果与预期不符")
        if rejected:
            require(event["origin_requests"] == 0, "不兼容的资料发起了访问")
        else:
            require(event["normal_exit"] and not event["early_exit"] and event["origin_requests"] > 0,
                    "缺少正常启动、网页和退出证据")
        records[tag] = event["origin_requests"]
    require((directory / "offline-export.json").stat().st_size > 0, "未生成离线导出")
    result.update(evidence=relative(directory), origin_requests=records, grants_in_alpha1="unknown")
    return result


def ndjson(file):
    return [json.loads(line) for line in regular(file).read_text(encoding="utf8").splitlines() if line]


def verify_ui(log, name, cli):
    final, images, starts = SCENARIOS[name]
    match = re.search(r"^PASS " + re.escape(name) + r" (ui-[a-zA-Z0-9_-]+)$", log, re.MULTILINE)
    require(match and match.group(1).startswith("ui-" + name + "-"), "缺少相符的窗口结果")
    folder = regular(DATA / match.group(1))
    events = ["events.ndjson"] if name not in {"portable","attachment_restore"} else ["donor/events.ndjson", "recipient/events.ndjson"]
    count = 0
    outcomes = []
    pictures = {}
    presentations = {}
    for item in events:
        path = folder / item
        rows = ndjson(path)
        phases = [v["name"] for v in rows]
        outcomes.extend(phases)
        require(phases and phases[-1] == "exit" and "failure" not in phases
                and "abnormal-close" not in phases and "action" in phases, "缺少终态或窗口异常")
        n = phases.count("start")
        require(n and n == phases.count("ready") == phases.count("program") == phases.count("exit"),
                "窗口生命周期记录不成对")
        count += n
        for row in rows:
            if row["name"] == "exit":
                require(row["code"] == 0, "进程异常退出")
            if row["name"] == "program":
                require(row["path"] == f"tmp/v5/{cli.ui_name}/zhi5.exe"
                        and row["hashes"]["zhi_ui.dll"] == cli.ui_sha256, "程序来源不符")
            if row["name"] == "presentation":
                key = (path.parent / row["file"]).relative_to(folder).as_posix()
                pin = name=="attachment_restore" and key=="recipient/02b-pinned.png"
                if pin:
                    require(row["layers"]==0 and row["area"] is None
                            and row["pin"]
                                == next(v["dimensions"] for v in rows if v["name"]=="shot-restore-revoked"),
                            "独立置顶图像与源附件规格不符")
                require(row["style"] in ("Lumen","Elegant") and (pin or row["layers"] > 0 and row["area"]),
                        "未观察到预期风格的真实面板")
                presentations[key] = row["style"]
            if row["name"] == "shot":
                require(Path(row["file"]).name == row["file"], "截图位置异常")
                artifact = regular(path.parent / row["file"])
                with artifact.open("rb") as png:
                    head = png.read(24)
                require(head.startswith(b"\x89PNG\r\n\x1a\n") and len(head) == 24
                        and list(struct.unpack(">II", head[16:24])) == row["size"]
                        and min(row["size"]) >= 180, "截图缺失或尺寸无效")
                pictures[artifact.relative_to(folder).as_posix()] = digest(artifact)
    requests = read_json(folder / "origin.json")
    require(isinstance(requests, list) and requests, "缺少回环请求记录")
    require(count == starts and len(pictures) >= images and final in outcomes, "缺少完整场景证据")
    require(pictures.keys() == presentations.keys(), "截图与风格证明未成对")
    if name == "queue":
        require("drag-cancelled" in outcomes and "resumed-from-verified-bytes" in outcomes,
                "缺少下载恢复或拖动取消证据")
    if name == "legacy_reopen":
        visited=[row for row in requests if row["path"].startswith("/v4-")]
        require([row["path"] for row in visited] == ["/v4-tile", "/v4-alias", "/v4-bar"]
                and all(row["expected_query"] for row in visited[1:]) and "legacy-applied" in outcomes,
                "缺少快捷词、磁贴、查询内容或重启前后回执")
    if name=="share_policy":
        receipt,=[r for r in rows if r["name"]=="share-policy-checked"]
        require([r["allowed"] for r in rows if r["name"]=="share-setting"]==[False,True]
                and receipt["denied"] and receipt["edit_revoked"] and receipt["approvals"]==3
                and receipt["copied"]==2 and receipt["retained"]==receipt["removed"]==1
                and receipt["source_removed"] and not receipt["metadata"],
                "交接禁令、预览撤销、复制范围或选择性删除回执不完整")
    if name=="legacy_visibility":
        receipt, = [r for r in rows if r["name"]=="legacy-entrypoints"]
        require(receipt["hidden"]==receipt["pinned"]==2 and receipt["undos"]==3
                and receipt["changed"]==receipt["unchanged"]==1
                and receipt["alias"]=="/dl" and receipt["docks"]==receipt["launches"]==0,
                "旧按钮显示、内部入口、停靠或撤销不完整")
    if name=="legacy_rules":
        receipt, = [r for r in rows if r["name"]=="legacy-rules-checked"]
        require([r["check"] for r in rows if r["name"]=="label-verified"]==["ports","stale","repeated"]
                and receipt["selected"]==receipt["inactive"]==2 and receipt["stale_blocked"]
                and receipt["repeated"]==receipt["remaining"]==0 and receipt["old_unchanged"],
                "规则选择、停用、去重、旧版变化或撤销回执不符")
    if name=="legacy_files":
        receipt, = [r for r in rows if r["name"]=="legacy-files-checked"]
        require(receipt["verdicts"]==["长度不同","摘要不同","摘要一致","未核验完整性"]
                and receipt["created"]==0 and receipt["untouched"]
                and not any(r["path"]=="/never-replay" for r in requests),
                "旧文件核验条件不完整或重放了原下载")
    if name=="arc":
        report, = [r for r in rows if r["name"]=="arc-reasons"]
        require((report["skipped"],report["pages"],report["last_record"])==(18,3,20),
                "Arc 重复链接第三页未完成核对")
    if name == "attachment_restore":
        old, = [r for r in ndjson(folder/"donor/events.ndjson") if r["name"]=="shot-archive"]
        receipt, = [r for r in rows if r["name"]=="shot-restore-revoked"]
        require(old["image_sha256"]==receipt["image_sha256"] and
                old["dimensions"]==receipt["dimensions"] and receipt["remaining_attachments"]==0
                and receipt["remaining_notes"]==0 and receipt["automatic_visits"]==0
                and receipt["child_closed"] and receipt["pin_closed"],
                "截图副本不完整或撤销后仍有可读取的内容")
    if name == "external_handoff":
        receipt,=[r for r in rows if r["name"]=="external-checked"]
        exe,=(folder/"zhi-qa-handoff-中文 空格").glob("*.exe")
        require(receipt["arguments"]==1 and receipt["receiver_only"] and receipt["cancelled"]
                and receipt["duplicate_stopped"] and receipt["released"] and not receipt["downloaded"]
                and digest(regular(exe))==receipt["receiver_sha256"]
                and digest(regular(exe.with_suffix(".args")))==receipt["arguments_sha256"]
                and not any(r["path"]=="/external" for r in requests),
                "独立接收器、取消、防重、授权释放或参数回读缺失")
    if name == "protected_resources":
        states = [r["restricted"] for r in rows if r["name"]=="protection"]
        receipt, = [r for r in rows if r["name"]=="resource-revocation"]
        require(states==[False,True,False,True,False] and len(set(receipt["observations"]))==3
                and receipt["downloaded"]==0 and receipt["child_fields_cleared"]
                and receipt["approval_cleared"], "保护期间未清空草稿、资源或核对信息")
    if name == "markdown":
        receipt, = [x for x in rows if x["name"] == "markdown-export"]
        artifact, = (folder / "Exports").glob("note-*-v*-*.md")
        require(digest(regular(artifact)) == receipt["sha256"] and artifact.stat().st_size == receipt["bytes"]
                and receipt["existing_unchanged"] and not receipt["attachments"],
                "Markdown 回执、文件摘要或不覆盖验证失败")
    if name.startswith("study_"):
        outcome,=[r for r in rows if r["name"]=="study-checked"]
        require(outcome["case"]==name and outcome["errors"]==0,"独立复查回执范围或状态不符")
        if name=="study_portal":
            gates=[r for r in rows if r["name"]=="escape"]
            require([r["scene"] for r in gates]==["intact","revoked"]
                    and all(r["before"][1]==3 and r["after"][1]==2 for r in gates)
                    and gates[1]["before"][0]=="None" and "source-removed" in outcomes,
                    "失效后的跨窗返回或删除证据缺失")
        elif name=="study_draft":
            require("resaved-as-a-fresh-note" in outcomes,"未验证独立草稿重新保存")
        elif name=="study_studio":
            require("screenshot-resave-after-removal" in outcomes,"截图笔记撤销后未验证新记录")
        elif name=="study_attachment":
            preview,=[r for r in rows if r["name"]=="attachment-verified"]
            closed,=[r for r in rows if r["name"]=="attachment-detached"]
            require(preview["copy_equal"] and preview["top_pixels"]>0 and
                    closed["parent"][1]["size"] is None and closed["child"][1]["proof"],
                    "独立附件查看、置顶标识、像素复核或合回证据缺失")
    return {"evidence": relative(folder), "starts": count, "screenshots": pictures,
            "styles": presentations, "opener_retries": outcomes.count("opener-retry"),
            "requests": len(requests), "manual_review": "pending"}


def verify_install(log, cli):
    receipts = [json.loads(line) for line in log.splitlines() if line.startswith('{"evidence":')]
    require(len(receipts) == 1, "没有唯一的隔离安装目录")
    directory = Path(receipts[0]["evidence"])
    require(directory.parent == DATA and directory.name.startswith("nsis-"), "隔离安装目录不符")
    events = ndjson(directory / "events.ndjson")
    seen = {e["check"] for e in events}
    expected = {"begin", "reject_nonempty", "verified", "same_release", "reject_modified_manifest",
                "reject_modified_directory", "directory_rechecked", "uninstall", "reinstall", "finished"}
    if cli.previous_runtime:
        expected.update(("previous", "upgrade", "reject_downgrade", "explicit_revert",
                         "retain_high_water", "resume_current"))
    else:
        expected.update(("first", "reject_missing_previous"))
    if cli.other_setup:
        expected.add("reject_other_edition")
    if cli.launch:
        expected.update(("cold", "restart", "reopen"))
        launches = [event for event in events if event["check"] in {"cold", "restart", "reopen"}]
        require(len(launches) == 3 and all(
            e.get("cold_target_tabs") == 1 and e.get("secondary_target_tabs") == 1
            and e.get("pristine_slots") == (2 if cli.previous_runtime and e["check"] != "reopen" else 1)
            and e.get("exe_sha256") == digest(cli.runtime / "zhi5.exe")
            and e.get("db", {}).get("main") for e in launches),
            "安装启动证据缺少唯一的冷热启动标签、程序摘要或资料摘要")
    if not cli.keep_installed:
        expected.add("unrelated_files_retained")
    require(expected <= seen and "failed" not in seen and events[-1]["check"] == "finished",
            "隔离安装回执不完整")
    require(events[0]["setup_sha256"] == digest(cli.setup)
            and events[0]["manifest_sha256"] == digest(cli.runtime / "build-manifest.json"),
            "安装后运行目录或安装包已改变")
    return {"evidence": relative(directory), "events": len(events), "launched": cli.launch,
            "upgraded": bool(cli.previous_runtime), "other_edition": bool(cli.other_setup),
            "setup_sha256": events[0]["setup_sha256"], "manifest_sha256": events[0]["manifest_sha256"],
            "version": events[0]["version"], "edition": events[0]["edition"]}


def validate(case, path, cli):
    text = path.read_text("utf8", errors="replace")
    if case.validator == "format":
        # rustfmt emits no text on a clean run. The exit code and compiler
        # command are retained by the parent as the check's evidence.
        return {"checked": True}
    require(text.strip(), "缺少子进程结果")
    if case.validator in ("clippy", "build", "test-build"):
        rows = [json.loads(line) for line in text.splitlines() if line.startswith('{"reason":')]
        artifacts = [r for r in rows if r["reason"] == "compiler-artifact"]
        require(artifacts and rows[-1]["reason"] == "build-finished" and rows[-1]["success"],
                "没有完成 Cargo 检查或构建")
        warnings = sum(r["reason"] == "compiler-message" and r["message"]["level"] == "warning" for r in rows)
        if case.validator == "test-build":
            executables = [regular(Path(r["executable"])) for r in artifacts
                           if r["profile"]["test"] and r.get("executable")]
            require(executables, "测试编译未产生可核对的程序")
            return {"test_executables": {relative(f): digest(f) for f in executables},
                    "warnings": warnings}
        if case.validator == "build":
            files = [regular(Path(file)) for unit in artifacts if unit["target"]["src_path"].startswith(str(ROOT / "native"))
                     for file in unit["filenames"] if file.endswith((".exe", ".rlib"))]
            require(files, "发布构建未留下可核对的输出")
            return {"artifacts": {relative(file): digest(file) for file in files}, "warnings": warnings}
        return {"warnings": warnings}
    if case.validator == "rust":
        return rust_results(text, case.name)
    if case.validator == "r9":
        return verify_r9(text, case)
    if case.validator == "ui":
        return verify_ui(text, case.name, cli)
    if case.validator == "verify":
        found = json.loads(text)
        require(found["runtime"]["manifest_sha256"] == digest(cli.runtime / "build-manifest.json")
                and found["installer"]["sha256"] == digest(cli.setup), "核对后产物已变化")
        return found
    if case.validator == "install":
        return verify_install(text, cli)
    raise ValueError("unknown validation class")



def environment(local, updates):
    env = dict(os.environ)
    for key in list(env):
        if key.startswith("ZHI_") or key in {
            "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER",
            "CARGO_ENCODED_RUSTFLAGS", "RUSTFLAGS", "RUSTC", "PYTHONOPTIMIZE",
            "CARGO_BUILD_TARGET", "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR",
        }:
            env.pop(key, None)
    env.update(
        PATH=str(CARGO.parent) + os.pathsep + env.get("PATH", ""),
        TEMP=str(local), TMP=str(local), TMPDIR=str(local),
        CARGO_HOME=str(CARGO.parent.parent), RUSTUP_HOME=str(TMP / "tools/rustup"),
        CARGO_TARGET_DIR=str(TARGET), CARGO_BUILD_JOBS="1", CARGO_NET_OFFLINE="true",
        CARGO_INCREMENTAL="0",
        CARGO_TERM_COLOR="never", RUSTUP_NO_UPDATE_CHECK="1",
        PYTHONDONTWRITEBYTECODE="1", PYTHONUTF8="1",
    )
    if os.environ.get("ZHI_QA_KEEP_TEMP") == "1":
        env["ZHI_QA_KEEP_TEMP"] = "1"
    env.update(updates)
    return env


def write(parent, name, data):
    tmp = parent / ("." + name + ".pending")
    with tmp.open("x", encoding="utf8", newline="\n") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(tmp, parent / name)


def save(folder, report):
    rows = report["cases"]
    count = {s: sum(r["status"] == s for r in rows) for s in
             ("passed", "failed", "blocked", "timeout", "running", "pending", "interrupted")}
    report["counts"] = count
    report["rust_tests_passed"] = sum(
        row.get("result", {}).get("passed", 0) for row in rows if row["status"] == "passed")
    write(folder, "report.json", json.dumps(report, ensure_ascii=False, indent=2) + "\n")
    labels = {"passed": "通过", "failed": "失败", "timeout": "超时", "blocked": "缺少条件",
              "running": "执行中", "pending": "尚未执行", "interrupted": "中断"}
    text = [
        "# 资料与安装专项验收",
        "",
        f"集成标识 {report['build_id']}，批次 {folder.name}。本次所选项目{labels[report['status']]}。",
        f"起始时间 {report['started_utc']}，时间均为 UTC。",
        f"所选项目 {len(rows)} 组，已通过 {count['passed']} 组。通过的 Rust 测试共 {report['rust_tests_passed']} 项。",
        "",
        "未执行的独立组为 " + ("、".join(report["not_selected"]) or "无") + "。",
        "",
        "| 组别 | 范围 | 状态 | 秒 | 依据 |",
        "|---|---|---|---:|---|",
    ]
    for row in rows:
        log = row.get("log")
        evidence = row.get("result", {}).get("evidence")
        links = []
        if log:
            links.append(f"[日志]({log})")
        if evidence:
            rel = Path(evidence).relative_to("tmp/v5/data").as_posix()
            links.append(f"[证据](../{rel}/)")
        text.append(f"| {row['name']} | {row['kind']} | {labels[row['status']]} | "
                    f"{row.get('elapsed_s','—')} | {' · '.join(links) or '待核对'} |")
    text.extend(["", "## 需要复核", ""])
    notes = []
    for row in rows:
        if row.get("compiler_workers_reaped"):
            notes.append(f"* {row['name']} 编译结束后已回收本项 MSVC 编译器辅助进程，复核作业内活动进程为零。")
        if row.get("reason"):
            reason = row["reason"].replace("\r", " ").replace("\n", " ")
            notes.append(f"* {row['name']}，{reason}")
        warnings = row.get("result", {}).get("warnings", 0)
        if warnings:
            notes.append(f"* {row['name']} 有 {warnings} 项编译器警告，详见日志。")
    if report.get("source_changed"):
        notes.append("* 批次运行期间源码或锁定依赖已经变化，请按最新构建重新核对。")
    if report.get("unselected_ui"):
        notes.append("* 未选择的窗口用例有 " + "、".join(report["unselected_ui"]) + "。")
    text.extend(notes or ["暂无额外执行异常。"])
    text.extend(["", "## 范围边界", ""] + ["* " + note for note in BOUNDARIES])
    text.extend(["", "[结构化结果](report.json) · [源码与锁定依赖摘要](sources.json)", ""])
    write(folder, "REPORT.md", "\n".join(text))


def execute(cli):
    regular(ROOT)
    DATA.mkdir(parents=True, exist_ok=True)
    regular(DATA)
    folder = Path(tempfile.mkdtemp(prefix="batch-", dir=DATA))
    print(json.dumps({"evidence": str(folder)}, ensure_ascii=False), flush=True)
    before = source_identity()
    write(folder, "sources.json", json.dumps(before, ensure_ascii=False, indent=2) + "\n")
    cases = list(plan(cli))
    require(cases and len({case.name for case in cases}) == len(cases), "没有唯一的验收列表")
    report = {
        "build_id": cli.build_id or folder.name,
        "run_id": folder.name, "started_utc": iso(), "status": "running",
        "platform": platform.machine(), "python": platform.python_version(),
        "stages": cli.stages, "source_sha256": before["sha256"],
        "not_selected": [s for s in SUITES if s not in cli.stages],
        "unselected_ui": [s for s in SCENARIOS if s not in cli.cases] if "ui" in cli.stages else [],
        "qa_ui_sha256": cli.ui_sha256 if "ui" in cli.stages else None,
        "qa_ui_name": cli.ui_name if "ui" in cli.stages else None,
        "qa_ui_mirror": cli.ui_mirror if "ui" in cli.stages else None,
        "limits": BOUNDARIES,
        "cases": [{"suite": c.suite, "name": c.name, "kind": c.kind, "status": "pending",
                   "timeout_s": c.seconds} for c in cases],
    }
    save(folder, report)
    try:
        for i, (case, entry) in enumerate(zip(cases, report["cases"]), start=1):
            started = time.monotonic()
            entry.update(status="running", started_utc=iso())
            save(folder, report)
            print(f"[{i}/{len(cases)}] {case.name}", flush=True)
            log = folder / f"{i:02d}-{case.name}.log"
            try:
                updates = prerequisites(case, cli)
                local = folder / f"t{i}"
                make_scratch(local)
                entry["command"] = [str(x).replace(str(ROOT), ".") for x in case.args]
                env = environment(local, updates)
                evidence = None
                if case.validator in ("ui", "install"):
                    env = worker_env(env)
                    env["ZHI_DATA_RUN_TAG"] = secrets.token_hex(4)
                    prefix = "nsis-" if case.validator == "install" else f"ui-{case.name}-"
                    evidence = DATA / (prefix + env["ZHI_DATA_RUN_TAG"])
                    require(not evidence.exists(), "expected a new test directory")
                child = owned.run(case.args, env=env, cwd=ROOT, log=log, seconds=case.seconds)
                entry["child"] = child
                if evidence is not None:
                    entry["scratch_removed"] = finish_job(evidence, env, child)
                if child["timeout"]:
                    entry.update(status="timeout", reason="超过独立时限，已停止本项进程树")
                else:
                    require(child["exit_code"] == 0, f"退出码 {child['exit_code']}")
                    if child["descendants_after_exit"]:
                        require(case.validator in ("build", "test-build", "clippy")
                                and child["residual_images"] == ["MSVC/vctip.exe"] * child["descendants_after_exit"],
                                "子进程未按时退出，已收回")
                        entry["compiler_workers_reaped"] = child["descendants_after_exit"]
                    require(child["active_after_cleanup"] == 0 and child["processes"] >= 2,
                            "缺少本项进程执行或退出证据")
                    entry["result"] = validate(case, log, cli)
                    entry["status"] = "passed"
            except Missing as error:
                entry.update(status="blocked", reason=str(error))
            except KeyboardInterrupt:
                entry.update(status="interrupted", reason="验收入口收到中断")
                raise
            except Exception as error:
                entry.update(status="failed", reason=f"{type(error).__name__} {error}")
                with log.open("a", encoding="utf8") as output:
                    traceback.print_exc(file=output)
            finally:
                if log.is_file():
                    entry.update(log=log.name, log_sha256=digest(log))
                entry.update(elapsed_s=round(time.monotonic() - started, 3), finished_utc=iso())
                print(f"{case.name} {entry['status']} {entry['elapsed_s']}s", flush=True)
                save(folder, report)
        report["source_changed"] = before != source_identity()
        success = not report["source_changed"] and all(
            r["status"] == "passed" for r in report["cases"])
        report["status"] = "passed" if success else "failed"
    except BaseException:
        report["status"] = "interrupted"
        raise
    finally:
        report["finished_utc"] = iso()
        save(folder, report)
    print(json.dumps({"report": str(folder / "report.json"), "status": report["status"],
                      "counts": report["counts"]}, ensure_ascii=False), flush=True)
    return 0 if success else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--build-id", help="local integration identifier")
    parser.add_argument("--stages", default="tests", type=lambda s: split(s, SUITES),
                        help=", ".join(SUITES))
    parser.add_argument("--cases", default=",".join(SCENARIOS), type=lambda s: split(s, SCENARIOS),
                        help=", ".join(SCENARIOS))
    parser.add_argument("--fixture", type=Path, default=DATA / "fixture-SpCJe4" / "zhi-e2e-FKbm1K")
    parser.add_argument("--ui-sha256", type=str.lower)
    parser.add_argument("--ui-name", default="agent-transfer")
    parser.add_argument("--ui-mirror", action="store_true",
                        help="run UI scenarios with the opposite initial and secondary styles")
    parser.add_argument("--manifest-sha256", type=str.lower)
    parser.add_argument("--setup-sha256", type=str.lower)
    for key in ("runtime", "setup", "previous-runtime", "previous-setup", "other-setup"):
        parser.add_argument("--" + key, type=Path)
    parser.add_argument("--launch", action="store_true")
    parser.add_argument("--keep-installed", action="store_true")
    cli = parser.parse_args()
    if not __debug__:
        parser.error("Python assertions are required")
    if cli.build_id and not re.fullmatch(r"[A-Za-z0-9._-]{1,120}", cli.build_id):
        parser.error("build-id must be a short local identifier")
    if not re.fullmatch(r"agent-transfer|alpha[0-9]{1,4}(?:-ui)?", cli.ui_name):
        parser.error("only a named isolated QA package is accepted")
    for digest_arg in (cli.ui_sha256, cli.manifest_sha256, cli.setup_sha256):
        if digest_arg and not re.fullmatch(r"[0-9a-f]{64}", digest_arg):
            parser.error("expected a SHA-256 hex string")
    if (cli.launch or cli.keep_installed) and "install" not in cli.stages:
        parser.error("launch and keep-installed apply only to the isolated install stage")
    if bool(cli.previous_runtime) != bool(cli.previous_setup):
        parser.error("the previous release needs its runtime and setup together")
    raise SystemExit(execute(cli))


if __name__ == "__main__":
    main()
