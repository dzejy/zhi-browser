"""Download a single pinned public QA model to the project cache only.

Run independently of offline probes. Uses no provider account or Ollama
configuration. The model, license and cache are test dependencies only and
are not distributed in the browser package.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

sys.dont_write_bytecode = True
from codex_probe import HERE, FLAGS

# The cache belongs to the checkout, not to a per-window report folder.
ROOT = HERE.parents[1] / "tmp" / "v5" / "intelligence" / "model-cache"
REGISTRY = "https://registry.ollama.ai/v2/library/qwen2.5/"
MANIFEST = "a8b0c51577010a279d933d14c2a8ab4b268079d44c5c8830c0a93900f1827c67"
INDEX = ROOT / "manifests/registry.ollama.ai/library/qwen2.5/0.5b"
MODEL = "qwen2.5:0.5b"


def digest(path):
    if not path.is_file():
        return ""
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(2**20), b""):
            h.update(block)
    return h.hexdigest()


def fetch(path, suffix, checksum, size, offline):
    if digest(path) != checksum:
        if offline:
            raise RuntimeError("missing or corrupt QA model dependency " + path.name)
        path.parent.mkdir(parents=True, exist_ok=True)
        if path.is_symlink() or ROOT.resolve() not in path.resolve().parents:
            raise ValueError("unsafe model path")
        part = path.with_name(path.name + "." + os.urandom(5).hex() + ".part")
        # Do not pass local auth headers, do not store any signed redirect URLs.
        subprocess.run([
            "curl.exe", "--disable", "--proto", "=https", "--proto-redir", "=https",
            "--location", "--max-redirs", "4", "--fail", "--silent", "--show-error",
            "--retry", "2", "--max-time", "900", "--max-filesize", str(size or 32000),
            "-o", part, REGISTRY + suffix,
        ], check=True, creationflags=FLAGS)
        if digest(part) != checksum:
            raise RuntimeError("SHA-256 mismatch on " + path.name)
        os.replace(part, path)
    if size and path.stat().st_size != size:
        raise RuntimeError("size mismatch on " + path.name)
    return {"file": path.name, "sha256": checksum, "bytes": path.stat().st_size}


def cache(offline=True):
    files = [fetch(INDEX, "manifests/0.5b", MANIFEST, None, offline)]
    manifest = json.loads(INDEX.read_text(encoding="utf-8"))
    for item in [manifest["config"], *manifest["layers"]]:
        checksum = item["digest"].split(":")[1]
        path = ROOT / "blobs" / ("sha256-" + checksum)
        files.append(fetch(path, "blobs/" + item["digest"], checksum, item["size"], offline))
    return {"model": MODEL, "source": REGISTRY, "files": files}


if __name__ == "__main__":
    result = cache(offline=False)
    data = json.dumps(result, indent=2)
    (ROOT / "verified.json").write_text(data, encoding="utf-8")
    print(data)
