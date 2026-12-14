"""Check the registry declarations of locally built NSIS bundles.

prepare runs the same compiler in preprocess-only mode. check needs no installer
or elevation. All key handles are relative to a new, private RegLoadAppKeyW
hive. This does not execute NSIS control flow, assign a default or access any
user registry root.
"""
from __future__ import annotations

import argparse
import ctypes as C
import hashlib
import json
import os
import re
import shlex
import shutil
import subprocess
import tempfile
import winreg as reg
from contextlib import contextmanager
from ctypes import wintypes as W
from pathlib import Path

BASE = Path(__file__).resolve().parent
DATA = BASE.parents[1] / "tmp" / "v5" / "data"
SCRIPT = BASE / "setup.nsi"
LABELS = ("old", "current")
COMMANDS = {"WriteRegStr", "WriteRegDWORD", "DeleteRegKey", "DeleteRegValue"}
REGISTERED = r"Software\RegisteredApplications"


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check(ok, message):
    if not ok:
        raise ValueError(message)


def inside(base, name, pattern):
    check(re.fullmatch(pattern, name) is not None, "unexpected fixture identifier")
    path = base / name
    check(path.is_dir() and path.resolve() == path.absolute(), "expected plain fixture folder")
    return path


def prepare(args):
    compiler = args.makensis or (Path(os.environ["LOCALAPPDATA"]) /
                                 "electron-builder/Cache/nsis/nsis-3.0.4.1/makensis.exe")
    check(compiler.is_absolute() and compiler.is_file(), "missing NSIS")
    out = Path(tempfile.mkdtemp(prefix="registration-", dir=DATA))
    print(out, flush=True)
    for label in LABELS:
        source = inside(DATA / "installer", getattr(args, label), "[0-9a-f]{32}")
        receipt = json.loads((source / "receipt.json").read_text("utf-8-sig"))
        check(sha(compiler) == receipt["makensis_sha256"], "compiler identity changed")
        check(sha(source/"setup.nsi") == sha(SCRIPT) == receipt["script_sha256"],
              "use installer receipts from the current script")
        check(receipt["edition"] == "Default", "edition")
        config = (source / "release.nsh").read_text("utf-8-sig")
        # Reject any other preprocessor statements in a staged release.
        lines = config.splitlines()
        fields = {}
        for line in lines:
            m = re.fullmatch(r'!define ([A-Z_]+) "([^"$\x00-\x1f]*)"', line)
            check(m is not None and m[1] not in fields, "unknown release statement")
            fields[m[1]] = m[2]
        check(set(fields) == {"RUNTIME","GUARD","EDITION","VERSION","FILE_VERSION","OUTPUT",
                              "SHA","PREVIOUS","PREVIOUS_SHA","APP_ICON"}, "unknown release fields")
        check(fields["EDITION"] == receipt["edition"] and fields["VERSION"] == receipt["version"],
              "different version in compiler settings")
        icon = BASE.parents[1] / "icon.ico"
        check(Path(fields["APP_ICON"]) == icon and sha(icon) == receipt["icon_sha256"], "icon mismatch")
        check(fields["SHA"] == receipt["manifest_sha256"], "manifest pin")
        if label == "old":
            previous = receipt
        else:
            check(fields["PREVIOUS"] == previous["version"] and
                  fields["PREVIOUS_SHA"] == previous["manifest_sha256"], "prior pin")
        for key in ("GUARD", "RUNTIME", "OUTPUT"):
            check(Path(fields[key]).is_absolute() and not fields[key].startswith("\\"),
                  "expected a local build path")
        config_dir = out / label
        config_dir.mkdir()
        shutil.copyfile(SCRIPT, config_dir / "setup.nsi")
        shutil.copyfile(source / "release.nsh", config_dir / "release.nsh")
        result = subprocess.run(
            [str(compiler), "/V2", "/PPO", "/INPUTCHARSET", "UTF8", "/OUTPUTCHARSET", "UTF8",
             str(config_dir/"setup.nsi")], cwd=config_dir, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60, check=True)
        check(not result.stderr.strip(), "compiler diagnostic")
        preprocessed = config_dir / "expanded.nsi"
        preprocessed.write_bytes(result.stdout)
        record = dict(receipt=source.name, version=receipt["version"], edition=receipt["edition"],
                      script=sha(SCRIPT), expanded=sha(preprocessed), installer=receipt["sha256"])
        (config_dir / "plan.json").write_text(json.dumps(record,indent=2),encoding="utf8")
        print(json.dumps(record), flush=True)


def words(line):
    result = []
    for part in shlex.split(line, posix=False):
        if part[0] in ("'", '"'):
            check(part[-1] == part[0], "unmatched quote")
            part = part[1:-1]
        result.append(part)
    return result


class Plan:
    def __init__(self, folder, label):
        path = folder / label
        info = json.loads((path / "plan.json").read_text("utf8"))
        expanded = path / "expanded.nsi"
        check(sha(SCRIPT)==info["script"] and sha(expanded)==info["expanded"], "changed plan")
        self.info = info
        self.release = info["version"]
        self.edition = info["edition"]
        self.product = "ZhiBrowser5"
        self.root = folder / ("安装 路径 & 测试 " + self.edition)
        self.app = self.root / "versions" / self.release / "zhi5.exe"
        self.arp = r"Software\Microsoft\Windows\CurrentVersion\Uninstall" + "\\" + self.product
        self.client = r"Software\Clients\StartMenuInternet" + "\\" + self.product
        self.cap = self.client + "\\Capabilities"
        self.classes = "Software\\Classes\\" + self.product
        self.writes, self.deletes = {}, []
        apps = []
        read = match = None
        for line in expanded.read_text("utf-8-sig").splitlines():
            line = line.strip()
            if line.startswith("StrCpy $App "):
                apps.append(words(line)[2].replace("$INSTDIR", str(self.root)))
                continue
            if line.startswith(("ReadRegStr $4 HKCU ", "ReadRegDWORD $4 HKCU ")):
                cmd, _, _, regkey, value_name = words(line)
                read = regkey, value_name, reg.REG_SZ if cmd=="ReadRegStr" else reg.REG_DWORD
                match = None
                continue
            if read and line.startswith("StrCmp " + chr(96) + "$4" + chr(96) + " "):
                raw = line.split(chr(96))[3].replace('$\\"', '"')
                match = raw.replace("$App", str(self.app)).replace("$INSTDIR", str(self.root))
                continue
            if not line.lower().startswith(("writereg","deletereg")):
                continue
            op, *parts = words(line)
            check(op in COMMANDS, "unknown registry operation")
            key_only = op=="DeleteRegKey"
            if key_only:
                check(parts.pop(0)=="/ifempty","non-empty key deletion")
            check(parts.pop(0)=="HKCU","unexpected registry scope")
            key = parts.pop(0)
            check("userchoice" not in key.lower() and "$" not in key
                  and (key in (REGISTERED,self.arp) or
                       any(key==p or key.startswith(p+"\\")
                           for p in (self.client,self.classes+".URL",self.classes+".HTML"))),
                  "unexpected product key")
            if op.startswith("Write"):
                name, raw = parts
                value = raw.replace("$App", str(self.app)).replace("$INSTDIR", str(self.root))
                check("$" not in value and (key,name) not in self.writes, "ambiguous registry value")
                self.writes[(key,name)] = ((int(value),reg.REG_DWORD) if op=="WriteRegDWORD"
                                           else (value,reg.REG_SZ))
            else:
                check(len(parts)==(0 if key_only else 1), "ambiguous deletion")
                if not key_only:
                    written, kind = self.writes[(key,parts[0])]
                    check(read == (key,parts[0],kind) and match == str(written),
                          "removal must compare the exact installation value")
                    read = match = None
                self.deletes.append((key, None if key_only else parts[0]))
        check(apps == [str(self.app)]*2, "unexpected installation or removal command target")
        remove = [k for k in self.deletes if k[1] is not None]
        check(len(self.writes)==len(remove)==37 and set(remove)==set(self.writes),
              "registered and removed value sets differ")
        check(sum(k==self.arp for k,_ in self.writes)==9, "unexpected ARP declarations")

@contextmanager
def hive(path):
    # RegLoadAppKeyW creates a separate application hive at a new path.
    # Never fall back to a predefined key, even if creation fails.
    load = C.WinDLL("advapi32", use_last_error=True).RegLoadAppKeyW
    load.argtypes = [W.LPCWSTR, C.POINTER(W.HKEY), W.DWORD, W.DWORD, W.DWORD]
    load.restype = W.LONG
    handle = W.HKEY()
    status = load(str(path), C.byref(handle), reg.KEY_READ | reg.KEY_WRITE, 1, 0)
    if status:
        raise C.WinError(status)
    check(handle.value and 0 < handle.value < 0x80000000, "expected an application hive handle")
    try:
        check(path.is_file() and path.resolve() == path.absolute(), "private hive not created")
        yield handle.value
    finally:
        reg.CloseKey(handle.value)


def snapshot(handle, prefix=""):
    child_count, value_count, _ = reg.QueryInfoKey(handle)
    values = {}
    for i in range(value_count):
        name, data, kind = reg.EnumValue(handle, i)
        values[(prefix,name)] = (data, kind)
    for i in range(child_count):
        name = reg.EnumKey(handle,i)
        child_path = prefix + "\\" + name if prefix else name
        with reg.OpenKey(handle,name) as child:
            values.update(snapshot(child,child_path))
    return values


def write(handle, values):
    for (key,name),(value,kind) in values.items():
        with reg.CreateKeyEx(handle,key,0,reg.KEY_WRITE) as child:
            reg.SetValueEx(child,name,0,kind,value)


def delete(handle, plan):
    for key,name in plan.deletes:
        with reg.OpenKey(handle,key,0,reg.KEY_READ|reg.KEY_WRITE) as child:
            if name is not None:
                if reg.QueryValueEx(child,name)==plan.writes[(key,name)]:
                    reg.DeleteValue(child,name)
                continue
            empty = reg.QueryInfoKey(child)[:2] == (0,0)
        if empty:
            reg.DeleteKey(handle,key)


def split_command(raw):
    parse = C.WinDLL("shell32",use_last_error=True).CommandLineToArgvW
    parse.restype = C.POINTER(W.LPWSTR)
    parse.argtypes = [W.LPCWSTR,C.POINTER(C.c_int)]
    release = C.WinDLL("kernel32",use_last_error=True).LocalFree
    release.argtypes, release.restype = [W.HLOCAL], W.HLOCAL
    count = C.c_int()
    argv = parse(raw,C.byref(count))
    if not argv:
        raise C.WinError(C.get_last_error())
    try:
        return [argv[i] for i in range(count.value)]
    finally:
        release(argv)


def inspect(values, plan, optional=True):
    get = lambda key,name="": values[(key,name)][0]
    check(get(plan.arp,"DisplayVersion") == plan.release, "wrong ARP version")
    check(get(plan.arp,"DisplayName") == "智浏览器", "wrong program name")
    uninstall = split_command(get(plan.arp,"UninstallString"))
    check(uninstall == [str(plan.root/"Uninstall.exe")], "uninstall command")
    if not optional:
        check((REGISTERED,plan.product) not in values, "association opt-in bypassed")
        return
    cap = get(REGISTERED, plan.product)
    check(cap == plan.cap, "wrong capabilities")
    check(split_command(get(plan.client+r"\shell\open\command")) == [str(plan.app)],
          "client executable")
    for group,targets,kind in (
        ("URLAssociations", ("http","https","zhi"), "URL"),
        ("FileAssociations", (".htm",".html",".mht",".mhtml",".svg"), "HTML")
    ):
        for fmt in targets:
            prog = get(cap+"\\"+group,fmt)
            check(prog == plan.product+"."+kind, "candidate association")
            path = "Software\\Classes\\"+prog
            if kind=="URL":
                check(get(path, "URL Protocol")=="","protocol marker")
            command = get(path+r"\shell\open\command")
            check(command.count("%1")==1, "target placeholder")
            argument = (str(plan.root / ("文档 & 目录 50%"+fmt)) if fmt[0]=="." else
                        "zhi://about" if fmt=="zhi" else fmt+"://example.test/%E9%9B%AA?x=1&y=2")
            check(split_command(command.replace("%1",argument)) == [str(plan.app),"--",argument],
                  "command does not preserve the external argument")


def exercise(args):
    plans = inside(DATA, args.check, r"registration-[a-zA-Z0-9_-]{8,48}")
    old, current = (Plan(plans,label) for label in LABELS)
    check(old.edition == current.edition == "Default" and old.release != current.release,
          "expected two builds of the unified product")
    run = Path(tempfile.mkdtemp(prefix="hive-",dir=DATA))
    print(run, flush=True)
    path = run / "private.dat"
    check(not path.exists() and run.resolve()==run.absolute(), "new plain hive required")
    defaults = dict.fromkeys((
        (r"QA\UnrelatedDefaults\http","Application"),
        (r"QA\UnrelatedDefaults\.html","Application"),
        (r"Software\Classes\.html",""),
        (r"Software\Classes\http\shell\open\command",""),
        (REGISTERED,"Unrelated"),
        (REGISTERED,"ZhiBrowser5-Legacy"),
        (old.arp + "-Legacy", "DisplayVersion"),
    ), ("IndependentOwner",reg.REG_SZ))
    arp = {k:v for k,v in old.writes.items() if k[0]==old.arp}
    extra = {(current.classes+r".HTML\shell\open\command","Other"):("retain",reg.REG_SZ)}

    def persist(name, expected, write_values=None, remove=None, selected=(), no_assoc=False):
        with hive(path) as private:
            if write_values:
                write(private,write_values)
            if remove:
                delete(private,remove)
        # Release the last handle before reloading. Only persisted content counts.
        with hive(path) as private:
            values = snapshot(private)
        check(values==expected, f"{name} differs from the expected private hive")
        for plan in selected:
            inspect(values,plan,optional=not no_assoc)
        event = {"stage":name,"values":len(values),"synthetic_defaults_intact":True,
                 "editions":[p.edition for p in selected],"hive_sha256":sha(path)}
        print(json.dumps(event),flush=True)
        with (run/"events.ndjson").open("a",encoding="utf8") as file:
            file.write(json.dumps(event)+"\n")

    persist("seed",defaults,defaults)
    persist("base-only",defaults|arp,arp,selected=(old,),no_assoc=True)
    persist("opt-in",defaults|old.writes,old.writes,selected=(old,))
    persist("upgrade",defaults|current.writes,current.writes,selected=(current,))
    persist("foreign-value",defaults|current.writes|extra,extra,selected=(current,))
    replaced = {(current.cap+r"\URLAssociations","https"):("OtherCandidate",reg.REG_SZ)}
    persist("uninstall",defaults|extra|replaced,write_values=replaced,remove=current)
    report = dict(plans=plans.name, receipts=[x.info for x in (old,current)], passed=True,
                  phases=6, user_defaults_written=False, system_integration_verified=False)
    (run/"result.json").write_text(json.dumps(report,indent=2),encoding="utf8")


def main():
    parser = argparse.ArgumentParser()
    option = parser.add_mutually_exclusive_group(required=True)
    option.add_argument("--prepare", action="store_true")
    option.add_argument("--check")
    parser.add_argument("--makensis",type=Path)
    for label in LABELS:
        parser.add_argument("--"+label)
    args=parser.parse_args()
    if args.prepare:
        check(all(getattr(args,label) for label in LABELS), "missing installer receipt")
        prepare(args)
    else:
        exercise(args)


if __name__=="__main__":
    main()
