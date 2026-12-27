# SPDX-License-Identifier: LGPL-3.0-only
"""The worker publishes first-boot files inside their own directory only."""
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'app'))
import worker

TOKEN = 'a' * 64
worker_directory = worker._postboot_directory


class FirstBootFiles(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='pxe-first-boot-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.output = self.root / 'postboot'
        for change in (patch.object(worker, 'POSTBOOT_OUTPUT_DIR', str(self.output)),
                       patch.dict(os.environ, {'PXE_RUST_GUIDED': '1'}),
                       # Stands for the server binary, which renders the two templates.
                       patch.object(worker.subprocess, 'run', return_value=subprocess.CompletedProcess(
                           [], 0, json.dumps({'script': TOKEN, 'service': '[Unit]'}), ''))):
            change.start()
            self.addCleanup(change.stop)
        self.other = self.root / 'other'
        self.other.mkdir(mode=0o755)
        self.kept = self.other / 'postboot.sh'
        self.kept.write_text('kept')
        self.kept.chmod(0o600)
        self.before = self.identities()

    def identities(self):
        return [(path.stat().st_uid, path.stat().st_gid, path.stat().st_mode) for path in (self.other, self.kept)]

    def render(self):
        return worker.render_postboot_for_action(7, TOKEN, '02:00:00:00:00:01', '192.0.2.9')

    def unchanged(self):
        self.assertEqual([path.name for path in self.other.iterdir()], ['postboot.sh'])
        self.assertEqual(self.kept.read_text(), 'kept')
        self.assertEqual(self.identities(), self.before)

    def test_complete_private_files_are_published_and_replaced(self):
        for _ in range(2):
            self.assertEqual(self.render(), str(self.output / '7'))
            files = sorted((self.output / '7').iterdir())
            self.assertEqual([path.name for path in files], ['postboot.sh', 'pxe-postboot.service'])
            self.assertIn(TOKEN, files[0].read_text())
            self.assertEqual([stat.S_IMODE(path.stat().st_mode) for path in files], [0o640, 0o640])
            self.assertEqual(stat.S_IMODE((self.output / '7').stat().st_mode), 0o750)

    def test_directory_is_ignored_unless_it_is_the_new_one(self):
        self.output.mkdir(mode=0o750)
        create = os.mkdir

        def exchange(name, mode, *, dir_fd=None):
            create(name, mode, dir_fd=dir_fd)
            os.rmdir(name, dir_fd=dir_fd)
            self.other.rename(self.output / '7')

        with patch.object(worker.os, 'mkdir', exchange), \
                patch.object(worker, 'POSTBOOT_OUTPUT_DIR', str(self.output)):
            self.output.chmod(0o750)
            with patch.object(worker, '_postboot_directory', wraps=worker._postboot_directory) as opened:
                opened.side_effect = lambda name, parent, gid: (
                    os.open(name, os.O_RDONLY) if parent is None else worker_directory(name, parent, gid))
                self.assertIsNone(self.render())
        (self.output / '7').rename(self.other)
        self.unchanged()

    def test_directory_open_to_others_is_refused(self):
        self.output.mkdir(mode=0o750)
        self.output.chmod(0o770)
        self.assertIsNone(self.render())
        self.assertEqual(list(self.output.iterdir()), [])

    def test_failed_publication_leaves_nothing(self):
        with patch.object(worker.os, 'rename', side_effect=OSError('fixture')):
            self.assertIsNone(self.render())
        self.assertEqual(list((self.output / '7').iterdir()), [])

    def test_trailing_separator_does_not_follow_a_link(self):
        self.output.symlink_to(self.other)
        with patch.object(worker, 'POSTBOOT_OUTPUT_DIR', f'{self.output}/'):
            self.assertIsNone(self.render())
        self.unchanged()

    def test_linked_directories_are_refused(self):
        self.output.symlink_to(self.other)
        self.assertIsNone(self.render())
        self.unchanged()
        self.output.unlink()
        self.output.mkdir(mode=0o750)
        (self.output / '7').symlink_to(self.other)
        self.assertIsNone(self.render())
        self.unchanged()

    def test_linked_file_is_replaced_not_followed(self):
        (self.output / '7').mkdir(parents=True)
        self.output.chmod(0o750)
        (self.output / '7').chmod(0o750)
        (self.output / '7/postboot.sh').symlink_to(self.kept)
        self.assertEqual(self.render(), str(self.output / '7'))
        self.unchanged()
        self.assertFalse((self.output / '7/postboot.sh').is_symlink())
        self.assertIn(TOKEN, (self.output / '7/postboot.sh').read_text())


if __name__ == '__main__':
    unittest.main()
