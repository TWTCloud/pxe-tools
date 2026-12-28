#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""An image comes from a web address, within the size and the time planned for it."""
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[2] / 'docker/worker/scripts'
TRANSFER = '#!/bin/bash\n[[ "$*" == *" -o "* || "$*" == *" -O "* ]] || exit 0\nulimit -f > "$RECORD/size"\nexit 1\n'
# Each script with the lines that transfer a file, and what they expect to be set.
DIRECT = ('bootstrap-download-image.sh', r'^download_with_progress\(\) \{\n', r'^\}\n',
          'curl_protocols=()\ndeclare -A TOTALS FILE_LABELS\nTOTAL_BYTES=0\nrpm_repository=\n'
          "trap 'download_with_progress https://mirror.example/linux linux kernel 0 1 2' EXIT")
ISO = ('bootstrap-download-image-iso.sh', r'^publish "\$label · téléchargement…" 2\n', r'^done\n',
       'label=image\niso_path=image.iso\niso_size=0\niso_url=https://mirror.example/image.iso')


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

    def transfer(self, script, start, end, prelude):
        text = (SCRIPTS / script).read_text(encoding='utf-8')
        block = re.search(start + r'.*?' + end, text, re.M | re.S).group(0)
        return self.bash(f'source "{SCRIPTS}/lib-image-verify.sh"\npublish() {{ :; }}\npublish_error() {{ :; }}\n'
                         f'human_size() {{ :; }}\nIMAGE_ID=1\nPXE_DB_PATH=fixture\n{prelude}\n{block}')

    def limits(self, *transfer):
        self.tool('timeout', '#!/bin/bash\necho "$1" > "$RECORD/delay"\nshift\nexec "$@"\n')
        for name in ('wget', 'curl'):
            self.tool(name, TRANSFER)
        self.tool('sqlite3', '#!/bin/sh\necho 1\n')
        for name in ('size', 'delay'):
            (self.root / name).unlink(missing_ok=True)
        result = self.transfer(*transfer)
        self.assertTrue((self.root / 'size').exists(), result.stderr)
        self.assertTrue((self.root / 'delay').exists(), 'no time limit')
        return int((self.root / 'size').read_text()), int((self.root / 'delay').read_text())

    def test_both_scripts_use_them(self):
        for repository in ('', 'https://mirror.example/os'):
            size, delay = self.limits(*DIRECT[:3], DIRECT[3] + f'\nrpm_repository={repository}')
            self.assertLessEqual(size, 4 * 1024**2)
            self.assertLessEqual(delay, 4 * 3600)
        size, delay = self.limits(*ISO)
        self.assertLessEqual(size, 32 * 1024**2)
        self.assertLessEqual(delay, 24 * 3600)

    def test_a_removed_image_stops_its_transfer(self):
        self.tool('wget', '#!/bin/bash\necho $$ > "$RECORD/pid"\nexec sleep 30\n')
        self.tool('sqlite3', '#!/bin/bash\nuntil [ -s "$RECORD/pid" ]; do sleep 0.05; done\necho 0\n')
        for transfer in (DIRECT, ISO):
            with self.subTest(script=transfer[0]):
                (self.root / 'pid').unlink(missing_ok=True)
                self.assertEqual(self.transfer(*transfer).returncode, 0)
                with self.assertRaises(ProcessLookupError):
                    os.kill(int((self.root / 'pid').read_text()), 0)

    def test_firmware_of_an_iso_is_bounded_too(self):
        text = (SCRIPTS / 'bootstrap-download-image-iso.sh').read_text(encoding='utf-8')
        self.assertEqual(len(re.findall(r'^\s*(?:if \( )?.*\bwget -', text, re.M)),
                         len(re.findall(r'bounded_download \d+ \d+ \\?\n?\s*wget -', text)))

    def test_a_checksum_list_is_bounded(self):
        size, delay = self.limits('lib-image-verify.sh', r'^_iv_fetch\(\) ', r'\n(?=\n)',
                                  'trap \'_iv_fetch https://mirror.example/SHA256SUMS "$RECORD/list"\' EXIT')
        self.assertLessEqual(size, 64 * 1024)
        self.assertLessEqual(delay, 3600)

    def test_only_a_web_address_is_requested(self):
        for name in ('wget', 'curl'):
            self.tool(name, '#!/bin/sh\necho "$*" >> "$RECORD/requests"\nexit 1\n')
        (self.root / 'database_selection.py').write_text('import os\nprint(os.environ["PXE_DB_PATH"])\n')
        web = 'https://mirror.example/file'
        for script in ('bootstrap-download-image.sh', 'bootstrap-download-image-iso.sh'):
            for column in ('kernel_url', 'initrd_url', 'firmware_url', 'iso_url'):
                if (column == 'iso_url') != script.endswith('-iso.sh') and column != 'firmware_url':
                    continue
                for address, requested in ((web, True), ('--version', False), ('file:///etc/hostname', False),
                                           ('https://mirror.example/a b', False)):
                    with self.subTest(script=script, column=column, address=address):
                        (self.root / 'requests').unlink(missing_ok=True)
                        base = self.root / 'images.sqlite'
                        base.unlink(missing_ok=True)
                        urls = dict.fromkeys(('kernel_url', 'initrd_url', 'firmware_url', 'iso_url'), web)
                        urls[column] = address
                        with sqlite3.connect(base) as db:
                            db.execute('CREATE TABLE os_images(id INTEGER PRIMARY KEY, distro, version, version_full, arch,'
                                       ' kernel_url, initrd_url, firmware_url, iso_url, codename, extract_method,'
                                       ' status, message, progress_percent, updated_at, error_msg)')
                            db.execute("INSERT INTO os_images VALUES(1,'debian','13','13.1.0','amd64',?,?,?,?,'trixie',"
                                       "'direct','downloading',NULL,0,NULL,NULL)", tuple(urls.values()))
                        db.close()
                        result = self.bash(f'exec bash "{SCRIPTS / script}"', IMAGE_ID='1', PXE_DB_PATH=str(base),
                                           PXE_APP_DIR=str(self.root),
                                           HTTP_ROOT=str(self.root / 'http'), PXE_SERVICE_MANAGER='')
                        self.assertNotEqual(result.returncode, 0)
                        db = sqlite3.connect(base)
                        outcome = db.execute('SELECT status, error_msg FROM os_images').fetchone()
                        db.close()
                        refused = ('failed', 'Adresse de téléchargement invalide')
                        if requested:
                            self.assertNotEqual(outcome, refused)
                        else:
                            self.assertEqual(outcome, refused, result.stderr)
                            self.assertFalse((self.root / 'requests').exists())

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
