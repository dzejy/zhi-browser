"""Independent, read-only verification of a Zhi 5 x64 runtime and an installed slot."""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import os
import re
import stat
import struct
from dataclasses import dataclass
from pathlib import Path

MANIFEST = "build-manifest.json"
LEDGER = ".zhi-install.json"
REQUIRED = frozenset({
    "zhi5.exe", "zhi5.dll", "zhi_ui.dll", "zhi-bridge.exe", "mihomo.exe",
    "libcef.dll", "icudtl.dat", "resources.pak", "locales/zh-CN.pak",
})
VERSION = re.compile(r"5\.(0|[1-9]\d{0,4})\.(0|[1-9]\d{0,4})(?:-(?:alpha|beta|rc)\.(0|[1-9]\d{0,4}))?", re.ASCII)
SHA = re.compile(r"[0-9a-f]{64}")
if os.name == "nt":
    drive_type = ctypes.WinDLL("kernel32", use_last_error=True).GetDriveTypeW
    drive_type.argtypes = [ctypes.c_wchar_p]
    drive_type.restype = ctypes.c_uint


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def supported(version):
    match = VERSION.fullmatch(version) if isinstance(version, str) else None
    return bool(match and int(match[1]) <= 65535 and int(match[2]) <= 65535
                and int(match[3] or 0) <= 15999)


def regular(path: Path) -> Path:
    require(path.is_absolute() and ".." not in path.parts, "expected absolute path")
    if os.name == "nt":
        require(re.fullmatch(r"[a-zA-Z]:", path.drive) and drive_type(path.anchor) in (2, 3, 6),
                "a local drive is required")
    for part in (*reversed(path.parents), path):
        info = part.lstat()
        require(not stat.S_ISLNK(info.st_mode) and not (getattr(info, "st_file_attributes", 0) & 0x400),
                "reparse point in product path")
    return path


def digest(path: Path) -> str:
    value = hashlib.sha256()
    with regular(path).open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def read_json(path: Path):
    def checked(pairs):
        obj = dict(pairs)
        require(len(obj) == len(pairs), "duplicate JSON key")
        return obj

    require(regular(path).stat().st_size <= 16 * 1024 * 1024, "oversized metadata")
    return json.loads(path.read_text("utf-8-sig"), object_pairs_hook=checked)


def machine(path: Path) -> int:
    with regular(path).open("rb") as f:
        require(f.read(2) == b"MZ", "missing DOS header")
        f.seek(0x3C)
        offset, = struct.unpack("<I", f.read(4))
        f.seek(offset)
        require(f.read(4) == b"PE\x00\x00", "missing PE header")
        return struct.unpack("<H", f.read(2))[0]


def legal(path: str):
    require(isinstance(path, str) and 0 < len(path) < 230, "invalid package path")
    for name in path.split("/"):
        require(name and not name.endswith((" ", ".")) and not re.search(r'[\\:*?"<>|\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]', name),
                "unsafe package path")
        device = name.partition(".")[0].strip().upper()
        require(not re.fullmatch(r"(CON(IN\$|OUT\$)?|AUX|NUL|PRN|CLOCK\$|COM[0-9¹²³]|LPT[0-9¹²³])",
                                 device), "reserved device name")


def inventory(root: Path, directory: Path, names, directories):
    for item in regular(directory).iterdir():
        regular(item)
        key = item.relative_to(root).as_posix()
        if item.is_dir():
            require(key in directories, "unlisted runtime directory")
            inventory(root, item, names, directories)
        else:
            require(item.is_file() and key in names, "unlisted runtime file")


@dataclass(frozen=True)
class Release:
    root: Path
    version: str
    edition: str
    sha256: str
    count: int
    size: int

    def identity(self):
        return {"version": self.version, "edition": self.edition,
                "arch": "x64", "manifest_sha256": self.sha256, "files": self.count,
                "bytes_including_manifest": self.size}

    def slot(self):
        return {"version": self.version, "sha256": self.sha256}


def runtime(root: Path, pin: str | None = None) -> Release:
    manifest = regular(root / MANIFEST)
    sha = digest(manifest)
    if pin:
        require(pin == sha, "unexpected manifest digest")
    data = read_json(manifest)
    require(data["arch"] == "x64" and data["edition"] == "Default"
            and supported(data["version"]), "invalid runtime identity")
    rows = data["files"]
    require(type(rows) is list and 0 < len(rows) < 32_768, "invalid file inventory")
    names = {MANIFEST}
    insensitive = {MANIFEST.upper()}
    size = manifest.stat().st_size
    dirs = set()
    for row in rows:
        name = row["path"]
        legal(name)
        require(name.upper() not in insensitive, "colliding file name")
        names.add(name)
        insensitive.add(name.upper())
        dirs.update(p.as_posix() for p in Path(name).parents if str(p) != ".")
        file = regular(root / name)
        require(type(row["size"]) is int and row["size"] == file.stat().st_size,
                "runtime file length mismatch")
        require(SHA.fullmatch(row["sha256"]) and digest(file) == row["sha256"],
                "runtime file digest mismatch")
        if name in REQUIRED:
            require(row["size"] > 0, "empty required runtime file")
            if name.endswith((".dll", ".exe")):
                require(machine(file) == 0x8664, "expected x64 runtime executable")
        size += row["size"]
    require(REQUIRED.issubset(names) and any(r["path"].startswith("licenses/") and r["size"] > 0 for r in rows),
            "missing executable, resource or license")
    inventory(root, root, names, dirs)
    require(digest(manifest) == sha, "runtime changed during verification")
    return Release(root, data["version"], data["edition"], sha, len(names), size)


def installed(root: Path, expected: Release, *, slots=None, active=None):
    state = read_json(root / LEDGER)
    require(state["schema"] == 1 and state["mode"] == "isolated" and state["link"] is None
            and state.get("link_pending") is None and state.get("uninstaller_pending") is None,
            "a dedicated isolated installation is required")
    require(Path(state["root"]) == root and state["edition"] == expected.edition
            and not state["removing"] and state["pending"] is None, "unfinished installation")
    require(state["active"] == (active or expected.version), "unexpected active version")
    require(state["slots"][-1] == expected.slot(), "highest version mismatch")
    if slots:
        require(state["slots"] == [s.slot() for s in slots], "unexpected install history")
    require(state["uninstaller"] == digest(root / "Uninstall.exe"), "changed uninstaller")
    for row in state["slots"]:
        require(supported(row["version"]) and SHA.fullmatch(row["sha256"]), "invalid slot")
        actual = runtime(root / "versions" / row["version"], row["sha256"])
        require(row == actual.slot() and actual.edition == expected.edition, "installed files differ")
    require(any(row["version"] == state["active"] for row in state["slots"]), "missing active slot")
    require(state == read_json(root / LEDGER), "installation changed during verification")
    return {"mode": state["mode"], "active": state["active"], "slots": state["slots"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--installation", type=Path)
    parser.add_argument("--manifest-sha256")
    parser.add_argument("--setup", type=Path)
    parser.add_argument("--setup-sha256")
    args = parser.parse_args()
    release = runtime(args.runtime, args.manifest_sha256)
    result = {"runtime": release.identity()}
    if args.installation:
        result["installation"] = installed(args.installation, release)
    if args.setup:
        value = digest(args.setup)
        if args.setup_sha256:
            require(value == args.setup_sha256, "unexpected installer digest")
        result["installer"] = {"size": args.setup.stat().st_size, "sha256": value,
                               "stub_machine": hex(machine(args.setup))}
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
