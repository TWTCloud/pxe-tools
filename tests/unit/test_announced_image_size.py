#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""The size a mirror announces only drives the progress bar: anything but a plain number counts as unknown."""
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / 'docker/worker/scripts/bootstrap-download-image.sh'


class AnnouncedImageSize(unittest.TestCase):
    def probe(self, head, ranged=''):
        function = re.search(r'^probe_size\(\) \{\n.*?^\}\n', SCRIPT.read_text(encoding='utf-8'), re.M | re.S)
        with tempfile.TemporaryDirectory(prefix='pxe-announced-size-') as temporary:
            curl = Path(temporary) / 'curl'
            curl.write_text('#!/bin/sh\ncase "$*" in *Range:*) printf "%s\\r\\n" "$RANGED" ;;'
                            ' *) printf "%s\\r\\n" "$HEAD" ;; esac\n', encoding='ascii')
            curl.chmod(0o755)
            result = subprocess.run(
                ['bash', '-c', 'set -eo pipefail\ncurl_protocols=()\n' + function.group(0)
                 + 'probe_size https://mirror.example/linux'],
                env=dict(os.environ, PATH=f'{temporary}:{os.environ["PATH"]}', HEAD=head, RANGED=ranged),
                capture_output=True, text=True, check=True)
        return result.stdout.strip()

    def test_a_plain_number_is_kept(self):
        self.assertEqual(self.probe('Content-Length: 12345678'), '12345678')
        self.assertEqual(self.probe('Content-Length: 0', 'Content-Range: bytes 0-0/87654321'), '87654321')

    def test_anything_else_is_an_unknown_size(self):
        for value in ('unknown', '12abc', '1+1', '-5', '0x10', '010', '9' * 30):
            with self.subTest(value=value):
                self.assertEqual(self.probe(f'Content-Length: {value}'), '0')
                self.assertEqual(self.probe('', f'Content-Range: bytes 0-0/{value}'), '0')
        self.assertEqual(self.probe('', 'Content-Range: bytes 0-0/*'), '0')


if __name__ == '__main__':
    unittest.main()
