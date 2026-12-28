# SPDX-License-Identifier: LGPL-3.0-only
"""The two local accounts created in the appliance image."""
import re
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]


class ImageAccounts(unittest.TestCase):
    def test_image_creates_a_separate_system_account_without_home(self):
        recipe = (ROOT / 'docker/pxe-tools/Dockerfile').read_text()
        accounts = re.search(r'^RUN (groupadd -g .*?(?=\n\n))', recipe, re.M | re.S)[1]
        fixture = '''
ANSIBLE_UID=1001
ANSIBLE_GID=1001
groupadd() { printf 'group %s\n' "$*"; }
useradd() { printf 'user %s\n' "$*"; }
mkdir() { :; }
chown() { :; }
'''
        result = subprocess.run(['/bin/sh', '-eu', '-c', fixture + accounts],
                                check=True, capture_output=True, text=True)
        self.assertEqual(result.stdout.splitlines(), [
            'group -g 1001 ansible',
            'user -m -u 1001 -g ansible -s /bin/bash ansible',
            'user --system --user-group --no-create-home --home-dir /nonexistent '
            '--shell /usr/sbin/nologin --comment PXE Tools remote SSH pxe-tools-remote',
        ])
