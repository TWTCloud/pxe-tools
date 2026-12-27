#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""The Vault password is only taken from the file that the console wrote."""

import os
from pathlib import Path
import pwd
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "app"))
import ansible_vault


class VaultSource(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="pxe-vault-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.folder = self.root / "vault"
        self.folder.mkdir(mode=0o700)
        self.unlock = self.folder / "unlock"
        self.other = self.root / "other"
        self.other.write_bytes(b"other content")
        self.other.chmod(0o600)
        for name, value in (("UNLOCK_DIR", self.folder), ("UNLOCK_FILE", self.unlock)):
            patcher = patch.object(ansible_vault, name, str(value))
            patcher.start()
            self.addCleanup(patcher.stop)

    def write(self):
        self.unlock.write_bytes(b"typed password")
        self.unlock.chmod(0o600)

    def refused(self):
        with self.assertRaises(ansible_vault.VaultLocked):
            ansible_vault._claim_password()

    def test_password_is_used_once(self):
        self.write()
        self.assertEqual(ansible_vault._claim_password(), b"typed password")
        self.assertEqual(list(self.folder.iterdir()), [])
        self.refused()

    def test_only_a_plain_file_is_read(self):
        self.unlock.symlink_to(self.other)
        self.refused()
        self.unlock.unlink(missing_ok=True)
        os.link(self.other, self.unlock)
        self.refused()
        self.assertEqual(self.other.read_bytes(), b"other content")

    def test_only_a_length_the_console_accepts_is_read(self):
        for length, accepted in ((1024, True), (1025, False)):
            self.write()
            self.unlock.write_bytes(b"a" * length)
            if accepted:
                self.assertEqual(len(ansible_vault._claim_password()), length)
            else:
                self.refused()

    def test_special_file_is_refused_at_once(self):
        os.mkfifo(self.unlock, 0o600)
        self.refused()

    def test_root_accepts_what_the_console_wrote(self):
        self.write()
        me = pwd.getpwuid(os.getuid()).pw_name
        with patch.object(ansible_vault.os, "geteuid", return_value=0), patch.object(ansible_vault, "WEB_ACCOUNT", me):
            self.assertEqual(ansible_vault._claim_password(), b"typed password")

    def test_file_of_another_account_is_refused(self):
        self.write()
        with patch.object(ansible_vault, "_trusted_owners", side_effect=[{os.getuid()}, {os.getuid() + 4242}]):
            self.refused()

    def test_only_the_console_directory_is_read(self):
        self.write()
        with patch.object(ansible_vault.os, "geteuid", return_value=os.geteuid() + 4242), \
                patch.object(ansible_vault, "WEB_ACCOUNT", "no-such-account", create=True):
            self.refused()
        self.folder.chmod(0o777)
        self.refused()
        self.folder.chmod(0o700)
        real = self.root / "real"
        self.folder.rename(real)
        self.folder.symlink_to(real)
        self.refused()

    def test_startup_only_cleans_the_console_directory(self):
        self.write()
        ansible_vault.purge_unlock_dir()
        self.assertEqual(list(self.folder.iterdir()), [])
        self.folder.rmdir()
        elsewhere = self.root / "elsewhere"
        elsewhere.mkdir(mode=0o700)
        (elsewhere / "kept").write_text("kept")
        self.folder.symlink_to(elsewhere)
        ansible_vault.purge_unlock_dir()
        self.assertEqual((elsewhere / "kept").read_text(), "kept")


if __name__ == "__main__":
    unittest.main()
