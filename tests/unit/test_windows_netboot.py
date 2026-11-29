#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only

import hashlib
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("windows_netboot", ROOT / "docker/worker/scripts/windows-netboot.py")
NETBOOT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(NETBOOT)

WIM_XML = b"""<WIM>
<IMAGE INDEX="1"><NAME>Windows 11 Famille</NAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Core</EDITIONID></WINDOWS></IMAGE>
<IMAGE INDEX="6"><DISPLAYNAME>Windows 11 Pro</DISPLAYNAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Professional</EDITIONID></WINDOWS></IMAGE>
<IMAGE INDEX="7"><NAME>Windows on ARM</NAME><WINDOWS><ARCH>12</ARCH><EDITIONID>Core</EDITIONID></WINDOWS></IMAGE>
</WIM>"""
WIM = b'MSWIM\0\0\0fixture'
LOADER = b'Pinned wimboot fixture'


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class WindowsNetbootTest(unittest.TestCase):
    def setUp(self):
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        root = Path(workspace.name)
        self.stage = root / 'stage'
        self.stage.mkdir()
        self.location = root / 'library' / ('1' * 64)
        self.location.parent.mkdir()
        self.iso = root / 'windows.iso'
        self.iso.write_bytes(b'fixture')
        image = root / 'install.wim'
        image.write_bytes(WIM)
        self.install = {'path': str(image), 'iso_sha256': self.location.name, 'size': len(WIM),
                        'install_sha256': sha(image)}

    def tool(self, args, **kwargs):
        if args[0] == 'wimlib-imagex':
            Path(args[-1].split('=', 1)[1]).write_bytes(WIM_XML)
        else:
            kwargs['stdout'].write(WIM)

    def download(self, url, path, hosts, *, limit):
        self.assertEqual(url, NETBOOT.WIMBOOT_URL)
        self.assertIn('release-assets.githubusercontent.com', hosts)
        self.assertLessEqual(limit, 2 * 1024**2)
        path.write_bytes(LOADER)
        return path

    def prepare(self):
        return NETBOOT.prepare(self.iso, self.install, self.stage, self.location, self.download, sha, ValueError)

    def test_multiple_editions_share_one_image(self):
        listing = f'Path = sources/boot.wim\nSize = {len(WIM)}\n\n'
        with (patch.object(NETBOOT.subprocess, 'check_output', return_value=listing),
              patch.object(NETBOOT.subprocess, 'run', side_effect=self.tool),
              patch.object(NETBOOT, 'WIMBOOT_SHA256', hashlib.sha256(LOADER).hexdigest())):
            self.assertIn('WinPE partagé', self.prepare())
            self.assertIn('déjà prêt', self.prepare())
        self.assertTrue(NETBOOT.ready(self.location, self.location.name))
        manifest = json.loads((self.location / 'media.json').read_text())
        self.assertEqual([(entry['index'], entry['id']) for entry in manifest['editions']],
                         [(1, 'Core'), (6, 'Professional')])
        self.assertTrue((self.location / 'install.wim').samefile(self.install['path']))
        self.assertEqual(sha(self.location / 'boot.wim'), manifest['boot_sha256'])

    def test_incomplete_and_unverified_media_are_not_published(self):
        listing = f'Path = sources/boot.wim\nSize = {len(WIM)}\n\n'
        with (patch.object(NETBOOT.subprocess, 'check_output', return_value=listing),
              patch.object(NETBOOT.subprocess, 'run', side_effect=self.tool)):
            with self.assertRaisesRegex(ValueError, 'chargeur iPXE'):
                self.prepare()
        self.assertFalse(self.location.exists())

    def test_official_microsoft_paths_reject_non_iso_resources(self):
        self.assertTrue(NETBOOT.microsoft_iso_path('/dbazure/Windows11_Client_x64_fr-fr.iso'))
        self.assertFalse(NETBOOT.microsoft_iso_path('/dbazure/dir/Windows.iso'))
        self.assertFalse(NETBOOT.microsoft_iso_path('/dbazure/Win%20dows.iso'))
        self.assertFalse(NETBOOT.microsoft_iso_path('/dbazure/Windows.iso.exe'))

    def test_iso_without_winpe_is_left_to_the_legacy_image_import(self):
        with patch.object(NETBOOT.subprocess, 'check_output', return_value='Path = sources/install.wim\n'):
            self.assertIsNone(self.prepare())
        self.assertFalse(self.location.exists())


if __name__ == '__main__':
    unittest.main()
