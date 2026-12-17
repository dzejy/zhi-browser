"""Exercise Build-5.0.ps1 on tiny stand-ins. No compiler, browser or installer runs."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


@unittest.skipUnless(os.name == "nt" and shutil.which("pwsh"), "Windows PowerShell 7")
class BuildStage(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory(prefix="zhi stage ")))
        self.work = self.root / "tmp/v5"
        self.build = self.root / "Build-5.0.ps1"
        shutil.copyfile(Path(__file__).resolve().parents[2] / self.build.name, self.build)

        def fixture(name, content):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf8")

        source = Path(__file__).resolve().parents[1] / "build_cache.py"
        fixture("native/build_cache.py", source.read_text(encoding="utf8"))
        fixture("native/Cargo.toml", 'version = "5.0.0-beta.1"')
        fixture("native/env.ps1", """
function rustc.exe { 'rustc 1.100.1 test' }
function cargo.exe {
    if ($Batch -eq 'busy' -and !$script:lockFile) {
        $script:lockFile = [IO.File]::Open((Join-Path $qa 'lock'), 'CreateNew', 'ReadWrite', 'None')
    }
    $global:LASTEXITCODE = 0
}
""")
        fixture("native/engine/build.ps1", """
param($OutDir, $Version, $Jobs)
$ErrorActionPreference='Stop'
$null=[IO.Directory]::CreateDirectory((Join-Path $OutDir 'locales'))
[IO.File]::WriteAllText((Join-Path $OutDir 'libcef.dll'), 'fixture')
if ((Split-Path -Leaf $OutDir) -eq 'linked') {
    $null=New-Item -ItemType Junction -Path (Join-Path $OutDir 'link') -Target (Join-Path $PWD 'resources')
}
""")
        fixture("native/qa/suite.py", """
import sys
from pathlib import Path
src = Path(sys.argv[sys.argv.index('--src') + 1])
assert (src / 'libcef.dll').read_text() == 'fixture'
report = src.parent / sys.argv[sys.argv.index('--id') + 1]
report.mkdir()
(report / 'report.json').write_text('{}')
sys.exit(7 if 'fail' in sys.argv else 0)
""")
        fixture("native/pack/notices.py", "import sys, pathlib; pathlib.Path(sys.argv[1]).mkdir()")
        fixture("native/pack/assemble.py", "def source_digest(): return 'a' * 64")
        fixture("native/shipping.ps1", "function Invoke-ZhiCargoBuild { throw 'fixture failure' }")
        for name in ("native/target/release/zhi_ui.dll",
                     "native/intelligence/target/release/zhi-bridge.exe", "resources/mihomo.exe"):
            fixture(name, "fixture")

    def build_batch(self, batch, *args, task="Qa", failed=False, keep=False):
        result = subprocess.run(
            ["pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-File", self.build,
             "-Task", task, "-Batch", batch, *args], cwd=self.root,
            env={**os.environ, "ZHI_QA_KEEP_TEMP": "1" if keep else "0"},
            capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW, timeout=30)
        self.assertEqual(result.returncode != 0, failed, result.stdout + result.stderr)
        return result

    def test_cleanup_on_success_and_failure_preserves_evidence(self):
        for batch in ("pass", "fail"):
            self.build_batch(batch, "-Cases", batch, failed=batch == "fail")
            self.assertFalse((self.work / batch).exists())
            self.assertTrue((self.work / f"{batch}-qa/report.json").is_file())

    def test_explicit_artifacts_and_debug_override(self):
        self.build_batch("dev")
        self.build_batch("debug", "-Cases", "fail", keep=True, failed=True)
        self.build_batch("assets", task="Assets")
        for name in ("dev", "debug", "shipping/assets/cef"):
            self.assertTrue((self.work / name / "libcef.dll").is_file())
        self.assertEqual(list(self.work.rglob(".zhi-stage-*")), [])

    def test_release_is_not_staging(self):
        result = self.build_batch("trial", task="Package", failed=True)
        self.assertIn(b"fixture failure", result.stderr)
        self.assertFalse((self.work / "shipping/trial").exists())
        self.assertTrue((self.root / "dist/trial").is_dir())

    def test_refuse_busy_or_linked_tree(self):
        for name in ("busy", "linked"):
            result = self.build_batch(name, "-Cases", "pass")
            self.assertIn(b"Could not remove temporary", result.stdout)
            self.assertTrue((self.work / name / "libcef.dll").is_file())
        self.assertEqual((self.root / "resources/mihomo.exe").read_text(), "fixture")

    def test_refuse_existing_or_reserved_batch(self):
        prior = self.work / "existing"
        prior.mkdir(parents=True)
        (prior / "keep").touch()
        self.build_batch("existing", "-Cases", "pass", failed=True)
        self.assertTrue((prior / "keep").is_file())
        self.build_batch("cef", "-Cases", "pass", failed=True)
        self.assertFalse((self.work / "cef").exists())
        self.build_batch("target", task="Assets", failed=True)
        self.assertFalse((self.work / "shipping/target").exists())


if __name__ == "__main__":
    unittest.main()
