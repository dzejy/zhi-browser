"""File-only QA lifecycle tests. No installer, browser, or model is started."""
import json
import os
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import acceptance
import exercise
import owned
import qa_cleanup

sys.path.insert(0, str(acceptance.ROOT / "native/intelligence/qa"))
import verify_once


class Scratch(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch.dict(os.environ, {
            "ZHI_QA_KEEP_TEMP": "", "ZHI_DATA_RUN_TAG": "", "ZHI_QA_SCRATCH_OWNER": "",
        }))
        qa_cleanup.TMP.mkdir(parents=True, exist_ok=True)
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory(dir=qa_cleanup.TMP)))
        self.enterContext(patch.object(qa_cleanup, "_pending", {}))
        self.enterContext(patch.object(qa_cleanup, "_processes", []))
        self.addCleanup(qa_cleanup._finish)

    def test_data_batch_reserves_only_fresh_paths(self):
        env = acceptance.environment(self.root, {})
        self.assertEqual(env["CARGO_INCREMENTAL"], "0")
        with patch.dict(os.environ, {"ZHI_DATA_RUN_TAG": "12345678"}):
            dest = owned.evidence(self.root, "ui-test-")
            self.assertEqual(dest, self.root / "ui-test-12345678")
            self.assertRaises(FileExistsError, owned.evidence, self.root, "ui-test-")
        with patch.dict(os.environ, {"ZHI_DATA_RUN_TAG": "../bad"}):
            self.assertRaises(ValueError, owned.evidence, self.root, "ui-test-")

    def test_install_receipt_survives_disposal_and_keep_installed(self):
        self.enterContext(patch.object(exercise, "DATA", self.root))
        self.enterContext(patch.object(exercise, "runtime", return_value=SimpleNamespace(edition="Default")))
        self.enterContext(patch.object(exercise, "proof", return_value={"sha256": "fixture"}))
        self.enterContext(patch.object(exercise, "system_witness", return_value="synthetic"))
        self.enterContext(patch("subprocess.Popen", side_effect=AssertionError("unexpected launch")))
        for keep in (False, True):
            env = qa_cleanup.worker_env({})
            args = SimpleNamespace(runtime=None, setup=None, previous_runtime=None, keep_installed=keep)
            with patch.dict(os.environ, env):
                trial = exercise.Drive(args)
                trial.event("synthetic")
            qa_cleanup.finish_job(trial.evidence, env, {"active_after_cleanup": 0})
            self.assertEqual(trial.profile.exists(), keep)
            self.assertEqual(trial.root == trial.evidence, keep)
            receipt = trial.evidence / "events.ndjson"
            self.assertEqual(json.loads(receipt.read_text("utf8"))["check"], "synthetic")

    def test_shipping_refuses_before_creating_a_client_home_or_launching(self):
        import shipping
        from desktop_guard import DesktopBlocked
        with patch.object(shipping, "require_desktop", side_effect=DesktopBlocked("blocked")), \
                patch("subprocess.Popen", side_effect=AssertionError("unexpected launch")):
            app = shipping.PublicUI.__new__(shipping.PublicUI)
            self.assertRaises(DesktopBlocked, app.start)

    def test_intelligence_worker_reclaims_private_model_even_after_timeout(self):
        # Use the real, pipe-gated Windows job, but only create synthetic files.
        fixture = self.root / "probe.py"
        fixture.write_text(f"""
from pathlib import Path
import json, sys, time
sys.path.insert(0, {str(verify_once.QA)!r})
from codex_probe import EVIDENCE, isolated
from qa_cleanup import make_scratch
env = isolated(EVIDENCE)
Path(env['HOME'], 'fixture').touch()
make_scratch(EVIDENCE/'empty-models').joinpath('model.bin').touch()
(EVIDENCE/'evidence.ndjson').touch()
print(json.dumps(dict(name='completed',flow=EVIDENCE.name,style='Lumen')))
print(json.dumps(dict(name='exit',code=0)))
if EVIDENCE.name=='timeout': time.sleep(60)
if EVIDENCE.name=='failed': raise SystemExit(1)
""", encoding="utf8")
        args = SimpleNamespace(style="Lumen", allow_native_foreground=False)
        for outcome in ("passed", "failed", "timeout"):
            with self.subTest(outcome=outcome):
                result = verify_once.verify(args, self.root, outcome, [fixture], 3 if outcome == "timeout" else 15)
                self.assertEqual(result["result"], outcome, result)
                folder = self.root / outcome
                self.assertTrue((folder / "evidence.ndjson").is_file())
                self.assertTrue((folder / "run.log").is_file())
                self.assertFalse((folder / "empty-models").exists())
                self.assertFalse((folder / "environment").exists())
                qa_cleanup._finish()
                self.assertFalse((folder / "temp").exists())


if __name__ == "__main__":
    unittest.main()
