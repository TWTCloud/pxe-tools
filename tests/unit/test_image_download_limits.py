#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""An image download ends by itself once it exceeds the size or the time planned for it."""
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[2] / 'docker/worker/scripts'
TRANSFER = '#!/bin/bash\n[[ "$*" == *" -o "* || "$*" == *" -O "* ]] || exit 0\nulimit -f > "$RECORD/size"\nexit 1\n'


class ImageDownloadLimits(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='pxe-download-limits-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()

    def tool(self, name, body):
        (self.root / name).write_text(body, encoding='ascii')
        (self.root / name).chmod(0o755)

    def bash(self, script, **environment):
        return subprocess.run(['bash', '-c', script], cwd=self.root, capture_output=True, text=True, timeout=60,
                              env=dict(os.environ, PATH=f'{self.root}:{os.environ["PATH"]}', RECORD=str(self.root),
                                       **environment))

    def bounded(self, size, delay, command):
        return self.bash(f'source "{SCRIPTS}/lib-image-verify.sh"\n( bounded_download {size} {delay} {command} ) &\n'
                         'wait "$!"').returncode

    def test_each_limit_stops_the_transfer(self):
        self.assertEqual(self.bounded(64, 20, 'dd if=/dev/zero of=small bs=1024 count=8'), 0)
        self.assertNotEqual(self.bounded(64, 20, 'dd if=/dev/zero of=large bs=1024 count=512'), 0)
        self.assertLessEqual((self.root / 'large').stat().st_size, 64 * 1024)
        self.assertNotEqual(self.bounded(64, 1, 'sleep 30'), 0)

    def limits(self, script, start, end, prelude):
        self.tool('timeout', '#!/bin/bash\necho "$1" > "$RECORD/delay"\nshift\nexec "$@"\n')
        for name in ('wget', 'curl'):
            self.tool(name, TRANSFER)
        self.tool('sqlite3', '#!/bin/sh\necho 1\n')
        for name in ('size', 'delay'):
            (self.root / name).unlink(missing_ok=True)
        text = (SCRIPTS / script).read_text(encoding='utf-8')
        block = re.search(start + r'.*?' + end, text, re.M | re.S).group(0)
        result = self.bash(f'source "{SCRIPTS}/lib-image-verify.sh"\npublish() {{ :; }}\npublish_error() {{ :; }}\n'
                           f'human_size() {{ :; }}\nIMAGE_ID=1\nPXE_DB_PATH=fixture\n{prelude}\n{block}')
        self.assertTrue((self.root / 'size').exists(), result.stderr)
        self.assertTrue((self.root / 'delay').exists(), 'no time limit')
        return int((self.root / 'size').read_text()), int((self.root / 'delay').read_text())

    def test_both_scripts_use_them(self):
        for repository in ('', 'https://mirror.example/os'):
            size, delay = self.limits(
                'bootstrap-download-image.sh', r'^download_with_progress\(\) \{\n', r'^\}\n',
                f'curl_protocols=()\ndeclare -A TOTALS FILE_LABELS\nTOTAL_BYTES=0\nrpm_repository={repository}\n'
                'trap \'download_with_progress https://mirror.example/linux linux kernel 0 1 2\' EXIT')
            self.assertLessEqual(size, 4 * 1024**2)
            self.assertLessEqual(delay, 4 * 3600)
        size, delay = self.limits(
            'bootstrap-download-image-iso.sh', r'^publish "\$label · téléchargement…" 2\n', r'^done\n',
            'label=image\niso_path=image.iso\niso_size=0\niso_url=https://mirror.example/image.iso')
        self.assertLessEqual(size, 32 * 1024**2)
        self.assertLessEqual(delay, 24 * 3600)

    def test_announced_iso_size_is_a_plain_number(self):
        text = (SCRIPTS / 'bootstrap-download-image-iso.sh').read_text(encoding='utf-8')
        block = re.search(r'^iso_size=\$\(curl.*?(?=^echo )', text, re.M | re.S).group(0)
        self.tool('curl', '#!/bin/sh\nprintf "Content-Length: %s\\r\\n" "$ANNOUNCED"\n')
        for announced, expected in (('12345678', '12345678'), ('12abc', '0'), ('1+1', '0'), ('-5', '0'), ('9' * 30, '0')):
            with self.subTest(announced=announced):
                result = self.bash(f'iso_url=https://mirror.example/image.iso\n{block}\necho "$iso_size"',
                                   ANNOUNCED=announced)
                self.assertEqual(result.stdout.strip(), expected)


if __name__ == '__main__':
    unittest.main()
