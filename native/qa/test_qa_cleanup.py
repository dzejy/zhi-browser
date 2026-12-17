"""Headless scratch lifetime tests. No browser, window, or input events."""
import _winapi
import io
import os
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

import qa_cleanup as cleanup
import suite
from window import Session


class ScratchLifetime(unittest.TestCase):
    def setUp(self):
        self.enterContext(patch.dict(os.environ, {'ZHI_QA_KEEP_TEMP': '', cleanup._OWNER: ''}))
        self.enterContext(patch.object(cleanup, '_pending', {}))
        self.enterContext(patch.object(cleanup, '_processes', []))
        cleanup.TMP.mkdir(parents=True, exist_ok=True)
        self.batch = Path(self.enterContext(tempfile.TemporaryDirectory(dir=cleanup.TMP)))
        self.case = self.batch / 'case'
        self.case.mkdir()

    def test_profile_survives_restart_then_only_its_owner_discards_it(self):
        with patch('subprocess.Popen', side_effect=AssertionError('unexpected launch')):
            app = Session(folder=self.case)
            app.root.mkdir()
            (app.root / 'native-errors.log').write_bytes(b'panic')
            (self.case / 'failure.png').touch()
            self.assertTrue(Session(folder=self.case).root.exists())
            old = self.batch / 'prior' / 'profile'
            old.mkdir(parents=True)
            Session(folder=old.parent)
            cleanup._finish()
        self.assertTrue(old.exists())
        self.assertFalse(app.profile.exists())
        self.assertTrue((self.case / 'failure.png').exists())
        self.assertEqual(next(self.case.glob('*-native-errors.log')).read_bytes(), b'panic')

    def test_keep_for_reproduction(self):
        with patch.dict(os.environ, {'ZHI_QA_KEEP_TEMP': '1'}):
            path = cleanup.make_scratch(self.case / 'profile')
            cleanup._finish()
            self.assertTrue(path.exists())

    def test_low_space_blocks_before_use_even_when_retaining_proof(self):
        prior = self.case / 'prior'
        prior.mkdir()
        (prior / 'report').touch()
        requested = self.case / 'new'
        empty = Path(tempfile.mkdtemp(dir=self.case))
        with patch.dict(os.environ, {'ZHI_QA_KEEP_TEMP': '1'}), \
                patch('shutil.disk_usage', return_value=Mock(free=cleanup.MIN_FREE - 1)):
            with self.assertRaisesRegex(RuntimeError, 'at least 2 GiB'):
                cleanup.make_scratch(requested)
            self.assertRaises(RuntimeError, cleanup.track_scratch, empty)
            self.assertRaises(ValueError, cleanup.track_scratch, prior)
        self.assertFalse(requested.exists() or empty.exists())
        self.assertTrue((prior / 'report').exists())
        with patch('shutil.disk_usage', return_value=Mock(free=cleanup.MIN_FREE)):
            self.assertTrue(cleanup.make_scratch(requested).is_dir())

    def test_reject_unowned_paths(self):
        for path in (cleanup.TMP, self.batch, self.case / '..' / 'other', Path('profile')):
            self.assertRaises(ValueError, cleanup.make_scratch, path)
        self.assertRaises(FileExistsError, cleanup.make_scratch, self.case)
        (self.case / 'original').touch()
        self.assertRaises(ValueError, cleanup.track_scratch, self.case)

    def test_keep_replaced_and_busy_directories(self):
        path = cleanup.make_scratch(self.case / 'profile')
        path.rename(self.case / 'prior')
        path.mkdir()
        busy = cleanup.make_scratch(self.case / 'second')
        cleanup.watch_process(busy, Mock(poll=lambda: None))
        with patch('sys.stderr', new_callable=io.StringIO) as stderr:
            cleanup._finish()
        self.assertIn('replaced', stderr.getvalue())
        self.assertIn('still running', stderr.getvalue())
        self.assertTrue(path.exists() and busy.exists())

    def test_abort_before_touching_a_junction_or_its_target(self):
        path = cleanup.make_scratch(self.case / 'profile')
        outside = self.batch / 'unrelated'
        outside.mkdir()
        (outside / 'original').touch()
        (path / 'first').touch()
        _winapi.CreateJunction(str(outside), str(path / 'linked'))
        self.assertRaises(ValueError, cleanup.make_scratch, path / 'linked' / 'new')
        with patch('sys.stderr', new_callable=io.StringIO) as stderr:
            cleanup._finish()
        self.assertIn('Unexpected link', stderr.getvalue())
        self.assertTrue((outside / 'original').exists() and (path / 'first').exists())

    def test_drained_jobs_only_match_this_case(self):
        env = cleanup.worker_env({})
        with patch.dict(os.environ, env):
            target = cleanup.make_scratch(self.case / 'profile')
        self.assertEqual(list(target.iterdir()), [])
        cache = target / 'cache'
        cache.touch()
        cache.chmod(stat.S_IREAD)
        other = cleanup.make_scratch(self.case / 'standalone')
        result = {'active_after_cleanup': 0}
        self.assertRaises(RuntimeError, cleanup.finish_job, self.case, env, {})
        self.assertEqual(cleanup.finish_job(self.case, cleanup.worker_env({}), result), 0)
        self.assertTrue(target.exists())
        self.assertEqual(cleanup.finish_job(self.case, env, result), 1)
        self.assertFalse(target.exists())
        self.assertTrue(other.exists())

    def test_nested_worker_skips_replaced_directory_and_cleans_the_rest(self):
        env = cleanup.worker_env({})
        with patch.dict(os.environ, cleanup.worker_env(env, nested=True)):
            clean = cleanup.make_scratch(self.case / 'cache')
            stale = cleanup.make_scratch(self.case / 'profile')
        stale.rename(self.case / 'moved')
        stale.mkdir()
        with self.assertRaisesRegex(RuntimeError, 'replaced'):
            cleanup.finish_job(self.batch, env, {'active_after_cleanup': 0})
        self.assertFalse(clean.exists())
        self.assertTrue(stale.is_dir())

    def test_suite_preserves_evidence_on_success_failure_and_timeout(self):
        # Use the real Job Object with a local filesystem-only fixture.
        fixture = self.batch / 'fixture.py'
        fixture.write_text("""
from pathlib import Path
import sys, time
from qa_cleanup import make_scratch
case = Path(sys.argv[2])
profile = make_scratch(case / 'profile')
(profile / 'cache').touch()
(case / 'evidence.png').touch()
for step in ('start', 'sample', 'exit'):
    print('{"name":"' + step + '"}', flush=True)
if case.name == 'failure':
    (profile / 'startup-error.txt').write_text('error')
    sys.exit(1)
if case.name == 'timeout':
    time.sleep(60)
""", encoding='utf8')
        env = {**os.environ, 'PYTHONPATH': str(suite.QA)}
        with patch.object(suite, 'QA', self.batch):
            for name in ('success', 'failure', 'timeout'):
                with self.subTest(name=name):
                    spec = ('fixture', 3 if name == 'timeout' else 15, 'fixture', '')
                    item = suite.run_case(name, spec, self.batch, self.batch, env)
                    self.assertEqual(item['passed'], name == 'success', item)
                    self.assertEqual(item.get('timeout'), name == 'timeout', item)
                    self.assertEqual(item.get('scratch_removed'), 1, item)
                    self.assertFalse((self.batch / name / 'profile').exists())
                    self.assertEqual(item['screenshots'], ['evidence.png'])
                    if name == 'failure':
                        self.assertEqual(item['panics'], ['startup-error.txt'])
                        self.assertTrue(next((self.batch / name).glob('*-startup-error.txt')).exists())


if __name__ == '__main__':
    unittest.main()
