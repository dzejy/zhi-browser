"""Exercise only locally built NSIS installers on an isolated user-level copy.

No global input. No browser starts without --launch. Release builds may
activate windows in response to secondary launches. Use a test desktop.
Keep all receipts even when a check fails. Dispose of this run's sandbox
after the last verification unless an installed copy was explicitly requested.
"""
from __future__ import annotations

import argparse
import ctypes as C
import hashlib
import json
import os
import sqlite3
import subprocess
import sys
import time
import winreg
from contextlib import closing
from ctypes import wintypes as W
from pathlib import Path

from verify import LEDGER, digest, installed, machine, read_json, regular, require, runtime

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "native" / "qa"))
from desktop_guard import require_desktop, run_isolated
from qa_cleanup import make_scratch, watch_process
sys.path.insert(0, str(ROOT / "native" / "data" / "qa"))
import owned
DATA = ROOT / "tmp" / "v5" / "data"
PRODUCT = "ZhiBrowser5"


def proof(exe: Path, release=None, previous=None):
    require(regular(exe).is_relative_to(ROOT), "expected local build output")
    sha = digest(exe)
    matches = []
    for path in (DATA / "installer").glob("*/receipt.json"):
        row = read_json(path)
        if row["sha256"] == sha and row["size"] == exe.stat().st_size:
            matches.append(row)
    require(matches and machine(exe) in (0x14C, 0x8664), "missing matching local setup receipt")
    receipt = matches[0]
    if release:
        require(receipt["edition"] == release.edition
                and receipt["version"] == release.version
                and receipt["manifest_sha256"] == release.sha256, "installer and runtime mismatch")
    if previous:
        require(receipt["previous"] == previous.version
                and receipt["previous_manifest_sha256"] == previous.sha256,
                "upgrade package must explicitly pin the earlier runtime")
    return receipt


def system_witness():
    # Hash metadata only for the exact product keys and shortcuts. Nothing is
    # written under HKCU, the real profile, or the real Start Menu.
    result = {}
    product = PRODUCT
    for key in (
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\" + product,
        "Software\\Clients\\StartMenuInternet\\" + product,
        "Software\\Classes\\" + product + ".URL",
        "Software\\Classes\\" + product + ".HTML",
    ):
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key, 0,
                                winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as reg:
                result[key] = winreg.QueryInfoKey(reg)
        except FileNotFoundError:
            result[key] = None
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\RegisteredApplications", 0,
                            winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as reg:
            result[product] = winreg.QueryValueEx(reg, product)
    except FileNotFoundError:
        result[product] = None
    path = Path(os.environ["APPDATA"]) / "Microsoft/Windows/Start Menu/Programs" / (
        "智浏览器.lnk")
    result[product + ".lnk"] = path.stat().st_mtime_ns if path.is_file() else None
    return hashlib.sha256(repr(sorted(result.items())).encode("utf-8")).hexdigest()


def child_environment(root):
    values = os.environ.copy()
    for key, name in dict(TEMP="t", TMP="t", LOCALAPPDATA="local", APPDATA="roaming",
                          USERPROFILE="user").items():
        path = root / name
        path.mkdir(exist_ok=True)
        regular(path)
        values[key] = str(path)
    values["HOMEDRIVE"], values["HOMEPATH"] = os.path.splitdrive(values["USERPROFILE"])
    return values


def wait_for(fn, seconds, reason):
    start = time.monotonic()
    while time.monotonic() - start < seconds:
        result = fn()
        if result:
            return result
        time.sleep(0.12)
    raise TimeoutError(reason)


def windows_for(proc):
    windows = []
    user = C.WinDLL("user32", use_last_error=True)
    user.IsWindowVisible.argtypes = [W.HWND]
    user.GetWindowTextW.argtypes = [W.HWND, W.LPWSTR, C.c_int]
    user.GetWindowThreadProcessId.argtypes = [W.HWND, C.POINTER(W.DWORD)]

    @C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
    def callback(hwnd, _):
        pid = W.DWORD()
        user.GetWindowThreadProcessId(hwnd, C.byref(pid))
        if pid.value == proc.pid and user.IsWindowVisible(hwnd):
            name = C.create_unicode_buffer(200)
            user.GetWindowTextW(hwnd, name, 200)
            if name.value == "智浏览器 5.0":
                windows.append(hwnd)
        return True

    if proc.poll() is None:
        user.EnumWindows(callback, 0)
    return windows


def database_fingerprint(db):
    parts = {"main": digest(db)}
    for suffix in ("-wal", "-journal"):
        path = Path(str(db) + suffix)
        if path.exists():
            parts[suffix] = digest(path)
    return parts


def launch_slot(release, folder, env, profile, second):
    require_desktop()
    exe = regular(folder / "versions" / release.version / "zhi5.exe")
    pinned = digest(exe)
    args = [str(exe), "--profile-root=" + str(profile)]
    db = profile / release.edition / "library.sqlite3"
    denied = profile.parent / "ignored-argument"
    start = time.monotonic()
    # Exercise the exact separator used in the registered command, while
    # keeping the real system association and the user's default unchanged.
    cold = ["--", "zhi://about"] if second else []
    proc = subprocess.Popen(args + cold, cwd=exe.parent, env=env, stdin=subprocess.DEVNULL)
    watch_process(profile, proc)
    ready = False
    try:
        wait_for(lambda: db.is_file() and windows_for(proc), 50, "no independent installed window")
        image_path=C.WinDLL("kernel32",use_last_error=True).QueryFullProcessImageNameW
        image_path.argtypes=[W.HANDLE,W.DWORD,W.LPWSTR,C.POINTER(W.DWORD)]
        image_path.restype=W.BOOL
        size=W.DWORD(32768)
        path=C.create_unicode_buffer(size.value)
        if not image_path(int(proc._handle),0,path,C.byref(size)):
            raise C.WinError(C.get_last_error())
        require(Path(path.value)==exe and digest(Path(path.value))==pinned,
                "actual process image does not match the installed slot")
        elapsed = round((time.monotonic() - start) * 1000)
        time.sleep(1.2)
        if second:
            for value in ("zhi://network", "--profile-root=" + str(denied)):
                child = subprocess.run(args + ["--", value], cwd=exe.parent, env=env,
                                       timeout=20, stdin=subprocess.DEVNULL, check=False)
                require(child.returncode == 0 and proc.poll() is None, "second instance handoff")
                time.sleep(0.8)
        require(not denied.exists() and windows_for(proc), "untrusted launch argument escaped")
        ready = True
    finally:
        user = C.WinDLL("user32", use_last_error=True)
        user.PostMessageW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM]
        for hwnd in windows_for(proc):
            user.PostMessageW(hwnd, 0x0010, 0, 0)
        try:
            status = proc.wait(timeout=28)
        except subprocess.TimeoutExpired:
            # Only our own Popen handle, never a name- or system-wide cleanup.
            proc.terminate()
            proc.wait(timeout=8)
            raise
    require(ready and status == 0, "abnormal installed browser exit")
    regular(db)
    # A committed WAL is part of the profile. Never force immutable mode on
    # a database that might retain committed records in its journal.
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
        require(con.execute("PRAGMA quick_check").fetchone() == ("ok",), "profile damaged")
        state = con.execute("SELECT state_json FROM profile WHERE singleton=1").fetchone()[0]
        require(state and str(denied) not in state and "ignored-argument" not in state,
                "invalid external parameter was persisted")
        urls = [t["url"] for t in json.loads(state)["tabs"]]
        require(urls.count("zhi://about") == 1 and urls.count("zhi://network") == 1,
                "missing or duplicate cold/secondary URL in persisted tabs")
    return {"window_ms": elapsed, "db": database_fingerprint(db), "internal_intent": second,
            "cold_target_tabs": urls.count("zhi://about"), "secondary_target_tabs": urls.count("zhi://network"),
            "process_image":exe.relative_to(folder).as_posix(),"exe_sha256":pinned,
            "edition":release.edition,"version":release.version}


class Drive:
    def __init__(self, args):
        self.args = args
        self.runtime = runtime(args.runtime)
        self.before = runtime(args.previous_runtime) if args.previous_runtime else None
        self.receipt = proof(args.setup, self.runtime, self.before)
        self.pins = {args.setup: self.receipt["sha256"]}
        if self.before:
            require(self.before.edition == self.runtime.edition, "mixed upgrade editions")
            prior = proof(args.previous_setup, self.before)
            self.pins[args.previous_setup] = prior["sha256"]
        DATA.mkdir(parents=True, exist_ok=True)
        regular(DATA)
        self.evidence = owned.evidence(DATA, "nsis-")
        # installed_transfer.py expects a kept installation directly beside its receipt.
        self.root = self.evidence
        if not args.keep_installed:
            self.root = self.evidence / "work"
            make_scratch(self.root)
        self.folder = self.root / ("安装 位置 " + self.runtime.edition)
        self.env = child_environment(self.root)
        self.profile = self.root / "独立 资料"
        self.marker = self.profile / self.runtime.edition / "fixture-note.txt"
        self.marker.parent.mkdir(parents=True)
        with self.marker.open("x", encoding="utf-8") as f:
            f.write("合成资料 · 保留原件")
        self.original = digest(self.marker)
        self.system = system_witness()
        self.events = []
        self.start = time.monotonic()

    def event(self, what, **data):
        row = {"check": what, "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "s": round(time.monotonic() - self.start, 3), **data}
        self.events.append(row)
        with (self.evidence / "events.ndjson").open("a", encoding="utf-8") as f:
            f.write(json.dumps(row, ensure_ascii=False) + "\n")
        print(json.dumps(row, ensure_ascii=False), flush=True)

    def verify_isolation(self):
        require(digest(self.marker) == self.original, "profile fixture modified")
        require(system_witness() == self.system, "unexpected product registration or shortcut")
        require(not (self.root / "local" / "ZhiBrowser5").exists(), "default profile used")

    def run(self, exe, field, *, folder=None, reject=False, rollback=False):
        require_desktop()
        dest = folder or self.folder
        require(dest.parent == self.root and regular(self.root).is_relative_to(DATA),
                "destination outside test run")
        require(self.pins.get(exe) == digest(exe), "setup changed since receipt verification")
        switches = [str(exe), "/S", "/ISOLATED"]
        if rollback:
            switches.append("/ROLLBACK")
        # NSIS consumes the complete raw remainder after the final /D= switch,
        # including spaces. Shell tokenization would lose this guarantee.
        command = subprocess.list2cmdline(switches) + " /D=" + str(dest)
        result = subprocess.run(command, executable=str(exe), cwd=self.root, env=self.env,
                                creationflags=subprocess.CREATE_NO_WINDOW, timeout=540,
                                stdin=subprocess.DEVNULL, check=False)
        code = result.returncode
        require(code == (31 if reject else 0), f"{field} returned {code}")
        self.verify_isolation()
        self.event(field, code=code, refused=reject, rollback=rollback)

    def remove(self):
        require_desktop()
        exe = self.folder / "Uninstall.exe"
        state = read_json(self.folder / LEDGER)
        require(state["mode"] == "isolated" and Path(state["root"]) == self.folder
                and state["uninstaller"] == digest(exe), "uninstaller ownership")
        result = subprocess.run([str(exe), "/S", "/ISOLATED"], cwd=self.root, env=self.env,
                                creationflags=subprocess.CREATE_NO_WINDOW, timeout=300,
                                stdin=subprocess.DEVNULL, check=False)
        require(result.returncode == 0, "uninstaller child start failed")
        wait_for(lambda: not exe.exists() and not (self.folder / LEDGER).exists()
                 and not (self.folder / ".zhi-install.lock").exists(), 300, "uninstall incomplete")
        self.verify_isolation()
        self.event("uninstall", profile_retained=True)

    def check_driver_directory(self, slot, slots):
        # A GPU driver may create an empty log tree in the executable
        # directory. Content hashes alone would miss that mutation.
        parent = slot / "NVIDIA Corporation"
        leaf = parent / "umdlogs"
        parent.mkdir()
        leaf.mkdir()
        owned = [(path, path.stat()) for path in (leaf, parent)]
        try:
            try:
                installed(self.folder, self.runtime, slots=slots)
            except ValueError as exc:
                require(str(exc) == "unlisted runtime directory", "unexpected directory refusal")
            else:
                raise ValueError("unlisted directory accepted")
            self.run(self.args.setup, "reject_modified_directory", reject=True)
        finally:
            for path, original in owned:
                require(os.path.samestat(original, path.stat(follow_symlinks=False))
                        and os.path.samestat(original, path.stat()), "directory identity changed")
                path.rmdir()
        installed(self.folder, self.runtime, slots=slots)
        self.event("directory_rechecked", clean=True)

    def launch(self, name, slots, second=False):
        row = launch_slot(self.runtime, self.folder, self.env, self.profile, second)
        installed(self.folder, self.runtime, slots=slots)
        self.verify_isolation()
        self.event(name, pristine_slots=len(slots), **row)

    def drive(self):
        a, b, cli = self.before, self.runtime, self.args
        self.event("begin", driver_sha256=digest(Path(__file__).resolve()),
                   verifier_sha256=digest(Path(__file__).resolve().with_name("verify.py")), setup_sha256=self.receipt["sha256"], **b.identity())
        other = self.root / "已有 文件"
        other.mkdir()
        fixture = other / "private.txt"
        fixture.write_text("unrelated", encoding="utf-8")
        self.run(cli.setup, "reject_nonempty", folder=other, reject=True)
        require(list(other.iterdir()) == [fixture] and fixture.read_bytes() == b"unrelated",
                "non-product file changed")
        foreign = self.root / "历史 安装"
        foreign.mkdir()
        ledger = foreign / LEDGER
        ledger.write_text(json.dumps(dict(schema=1, root=str(foreign), edition="Legacy",
                           mode="isolated", uninstaller="0"*64, link=None, slots=[b.slot()],
                           active=b.version, pending=None, removing=False)), encoding="utf8")
        pin = digest(ledger)
        self.run(cli.setup, "reject_foreign_identity", folder=foreign, reject=True)
        require(list(foreign.iterdir()) == [ledger] and digest(ledger) == pin, "foreign ledger modified")
        old_helper = None
        prior_db = None
        if a:
            self.run(cli.previous_setup, "previous")
            installed(self.folder, a, slots=[a])
            old_helper = digest(self.folder / "Uninstall.exe")
            if cli.launch:
                row = launch_slot(a, self.folder, self.env, self.profile, True)
                installed(self.folder, a, slots=[a])
                self.verify_isolation()
                prior_db = row["db"]
                self.event("previous_launch", **row)
        self.run(cli.setup, "upgrade" if a else "first")
        slots = [a, b] if a else [b]
        self.event("verified", **installed(self.folder, b, slots=slots))
        active_helper = digest(self.folder / "Uninstall.exe")
        self.event("helper", previous=old_helper, current=active_helper)
        self.run(cli.setup, "same_release")
        installed(self.folder, b, slots=slots)
        if a:
            self.run(cli.previous_setup, "reject_downgrade", reject=True)
            installed(self.folder, b, slots=slots)
            self.run(cli.setup, "explicit_revert", rollback=True)
            installed(self.folder, b, slots=slots, active=a.version)
            self.run(cli.previous_setup, "retain_high_water", reject=True)
            installed(self.folder, b, slots=slots, active=a.version)
            self.run(cli.setup, "resume_current")
            installed(self.folder, b, slots=slots)
        else:
            self.run(cli.setup, "reject_missing_previous", reject=True, rollback=True)
            installed(self.folder, b, slots=slots)
        # Alter only the copy of our own manifest. A collision is never repaired
        # in place. Restore solely the bytes inserted by this test.
        slot = self.folder / "versions" / b.version
        manifest = regular(slot / "build-manifest.json")
        raw = manifest.read_bytes()
        require(hashlib.sha256(raw).hexdigest() == b.sha256, "unexpected independent package")
        try:
            with manifest.open("ab") as f:
                f.write(b" ")
            self.run(cli.setup, "reject_modified_manifest", reject=True)
        finally:
            require(regular(manifest).read_bytes() == raw + b" ", "unsafe fixture recovery")
            with manifest.open("r+b") as f:
                f.truncate(len(raw))
        installed(self.folder, b, slots=slots)
        self.check_driver_directory(slot, slots)
        if cli.launch:
            if prior_db:
                db = self.profile / b.edition / "library.sqlite3"
                require(database_fingerprint(db) == prior_db, "profile changed during upgrade")
                self.launch("upgrade_reopen", slots)
                clean = self.root / "全新 资料"
                require(not clean.exists(), "new profile already exists")
                row = launch_slot(b, self.folder, self.env, clean, True)
                require(not (clean / b.edition / self.marker.name).exists(), "foreign fixture appeared")
                self.event("cold", **row)
            else:
                self.launch("cold", slots, second=True)
            self.launch("restart", slots)
        db = self.profile / b.edition / "library.sqlite3"
        db_sha = database_fingerprint(db) if cli.launch else None
        self.remove()
        require(not (self.folder / "versions").exists(), "unexpected unremoved program")
        if db_sha:
            require(database_fingerprint(db) == db_sha, "uninstall modified profile")
        self.run(cli.setup, "reinstall")
        installed(self.folder, b, slots=[b])
        require(digest(self.folder / "Uninstall.exe") == active_helper,
                "upgraded uninstaller differs from a clean install of the same bundle")
        self.event("helper_rechecked", same_as_clean_install=True)
        if db_sha:
            require(database_fingerprint(db) == db_sha, "reinstall modified profile")
            self.launch("reopen", [b])
        if not cli.keep_installed:
            unknown = [self.folder / "user.note", slot / "user.note"]
            for p in unknown:
                with p.open("xb") as f:
                    f.write(b"retained")
            self.remove()
            require(all(regular(p).read_bytes() == b"retained" for p in unknown),
                    "unknown files removed")
            require(not (slot / "zhi5.exe").exists(), "executable still installed")
            self.event("unrelated_files_retained")
        else:
            installed(self.folder, b, slots=[b])
        self.verify_isolation()
        self.event("finished", kept=cli.keep_installed, installation=str(self.folder),
                   launch=cli.launch, prior_checked=bool(a))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--setup", type=Path, required=True)
    parser.add_argument("--previous-runtime", type=Path)
    parser.add_argument("--previous-setup", type=Path)
    parser.add_argument("--launch", action="store_true")
    parser.add_argument("--keep-installed", action="store_true")
    args = parser.parse_args()
    run_isolated()
    require(bool(args.previous_runtime) == bool(args.previous_setup), "previous input pair required")
    drive = Drive(args)
    print(json.dumps({"evidence": str(drive.evidence)}, ensure_ascii=False), flush=True)
    try:
        drive.drive()
    except BaseException as exc:
        drive.event("failed", kind=type(exc).__name__, detail=str(exc)[:500])
        raise


if __name__ == "__main__":
    main()
