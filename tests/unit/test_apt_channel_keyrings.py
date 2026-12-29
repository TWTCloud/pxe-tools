#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch


class ConsoleKeyrings(unittest.TestCase):
    def test_source_and_channel_selection_bind_the_keyring(self):
        root = Path(__file__).resolve().parents[2]
        console = runpy.run_path(str(root / 'packaging/native/apt-console-update.py'))
        configure = console['configured_apt']
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            source, one_line = work / 'official.sources', work / 'official.list'
            rings = {suite: work / f'{suite}.gpg' for suite in ('stable', 'test')}
            for keyring in rings.values():
                keyring.touch()
            with patch.dict(configure.__globals__, SOURCE=source, LIST_SOURCE=one_line, CHANNEL_KEYRINGS=rings,
                            trusted_file=Path.is_file):
                document = 'Types: deb\nURIs: https://packages.pxetools.com/apt\nSuites: stable\nComponents: main\n'
                source.write_text(document + f'Signed-By: {rings["stable"]}\n')
                self.assertEqual(console['source_channel'](), 'stable')
                configure('test', work)
                self.assertIn(f'Signed-By: {rings["test"]}\n', (work / 'pxe-tools.sources').read_text())
                source.write_text(document + f'Signed-By: {rings["test"]}\n')
                self.assertIsNone(configure('stable', work))
                source.unlink()
                one_line.write_text(f'deb [arch=arm64 signed-by={rings["test"]}] '
                                    'https://packages.pxetools.com/apt test main\n')
                self.assertEqual(console['source_channel'](), 'test')
                rings['stable'].unlink()
                self.assertIsNone(configure('stable', work))


if __name__ == '__main__':
    unittest.main()
