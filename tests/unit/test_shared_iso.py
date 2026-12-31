#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""The NFS import publishes only an ISO with the supplied digest, never the download in progress."""
from contextlib import redirect_stdout
import hashlib
import importlib.util
import io
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[2] / 'docker/worker/scripts'
import sys
sys.path.insert(0, str(SCRIPTS))
spec = importlib.util.spec_from_file_location('shared_iso', SCRIPTS / 'shared-iso.py')
shared = importlib.util.module_from_spec(spec)
spec.loader.exec_module(shared)

CONTENT = b'iso fixture\n'
REQUEST = {'name': 'demo.iso', 'url': 'https://mirror.example/image.iso',
           'sha256': hashlib.sha256(CONTENT).hexdigest()}


class SharedIso(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.directory = Path(folder.name)
        self.final = self.directory / 'image.iso'
        self.partial = self.directory / shared.PARTIAL

    def test_only_a_verified_iso_gets_a_servable_filename(self):
        def transfer(_url, target):
            self.assertFalse(self.final.exists())
            target.write_bytes(CONTENT)

        with patch.object(shared.share, 'trusted_directory', side_effect=lambda path: os.open(path, os.O_RDONLY)):
            with redirect_stdout(io.StringIO()):
                shared.install(self.directory, REQUEST, download=transfer)
                shared.install(self.directory, {**REQUEST, 'url': None}, download=transfer)
        self.assertEqual(self.final.read_bytes(), CONTENT)
        self.assertEqual(self.final.stat().st_mode & 0o777, 0o644)
        self.assertFalse(self.partial.exists())

    def test_bad_digest_and_truncated_download_leave_no_published_file(self):
        def wrong_digest(_url, target):
            target.write_bytes(b'wrong')

        def interrupted(_url, target):
            target.write_bytes(b'partial')
            raise shared.media.MediaError('Download interrupted')

        for transfer, error in ((wrong_digest, 'SHA-256'), (interrupted, 'interrupted')):
            with self.subTest(error=error), self.assertRaisesRegex(shared.media.MediaError, error):
                with redirect_stdout(io.StringIO()):
                    shared.install(self.directory, REQUEST, download=transfer)
            self.assertFalse(self.final.exists())
            self.assertFalse(self.partial.exists())

    def test_announced_length_is_required_before_creating_the_file(self):
        def no_length(_url, target, _hosts, **kwargs):
            kwargs['transfer'](0, None)
            target.touch()

        with patch.object(shared.media, 'download', side_effect=no_length):
            with self.assertRaisesRegex(shared.media.MediaError, 'annoncer la taille'):
                shared.fetch(REQUEST['url'], self.partial)
        self.assertFalse(self.partial.exists())


if __name__ == '__main__':
    unittest.main()
