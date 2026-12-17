"""All deletions in these tests are confined to temporary stand-ins."""
import msvcrt
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import build_cache as cache


class BuildCache(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(cache, 'ROOT', root))
        self.target = root / 'native/target'
        self.profile = self.target / 'release'
        self.builds = self.profile / 'build/zhi-browser'
        self.builds.mkdir(parents=True)
        (self.target / 'CACHEDIR.TAG').write_bytes(cache.TAG)
        for name in ('.cargo-lock', '.cargo-build-lock', '.cargo-artifact-lock'):
            (self.profile / name).touch()
        self.outputs = []
        for i in range(5):
            folder = self.builds / f'{i:016x}'
            (folder / 'fingerprint').mkdir(parents=True)
            (folder / 'fingerprint/lib-zhi_ui.json').write_text('{}')
            (folder / 'out').mkdir()
            dll = folder / 'out/zhi_ui.dll'
            dll.write_bytes(b'fixture')
            for path in (folder / 'fingerprint/lib-zhi_ui.json', dll):
                os.utime(path, (1700000000 + i, 1700000000 + i))
            self.outputs.append(dll)

    def test_only_stale_eligible_outputs(self):
        (self.profile / 'zhi_ui.dll').hardlink_to(self.outputs[0])
        unknown = self.builds / 'user-files'
        unknown.mkdir()
        self.assertEqual(cache.trim(self.target, ''), 9)
        self.assertEqual([p.exists() for p in self.outputs], [True, False, True, True, True])
        self.assertTrue(unknown.is_dir())
        self.assertEqual(cache.trim(self.target, ''), 0)

    def test_refuses_unrecognized_or_replaced_paths(self):
        with self.assertRaises(ValueError):
            cache.trim(self.target.parent, '')
        with self.assertRaises(ValueError):
            cache.trim(self.target, '..')
        (self.target / 'CACHEDIR.TAG').unlink()
        self.assertEqual(cache.trim(self.target, ''), 0)
        self.assertTrue(all(p.exists() for p in self.outputs))

    def test_busy_cache(self):
        with (self.profile / '.cargo-build-lock').open('r+b') as busy:
            msvcrt.locking(busy.fileno(), msvcrt.LK_NBLCK, 1)
            self.assertEqual(cache.trim(self.target, ''), 0)
        self.assertTrue(all(p.exists() for p in self.outputs))

    def test_foreign_files_inside_a_hash_directory_exclude_the_whole_build(self):
        note = self.outputs[0].with_name('keep.txt')
        note.write_text('keep')
        os.utime(note, (1600000000, 1600000000))
        self.assertEqual(cache.trim(self.target, ''), 9)
        self.assertEqual(note.read_text(), 'keep')
        self.assertTrue(self.outputs[0].is_file())


if __name__ == '__main__':
    unittest.main()
