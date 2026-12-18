#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only

import hashlib
import importlib.util
from io import BytesIO
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("windows_netboot", ROOT / "docker/worker/scripts/windows-netboot.py")
NETBOOT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(NETBOOT)
CACHE_SPEC = importlib.util.spec_from_file_location(
    "windows_media", ROOT / "docker/worker/scripts/cache-windows-image.py",
)
CACHE = importlib.util.module_from_spec(CACHE_SPEC)
CACHE_SPEC.loader.exec_module(CACHE)
MEDIA_SPEC = importlib.util.spec_from_file_location(
    "prepare_pxe_media", ROOT / "docker/worker/scripts/prepare-pxe-media.py",
)
MEDIA = importlib.util.module_from_spec(MEDIA_SPEC)
MEDIA_SPEC.loader.exec_module(MEDIA)

WIM_XML = b"""<WIM>
<IMAGE INDEX="1"><NAME>Windows 11 Famille</NAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Core</EDITIONID></WINDOWS></IMAGE>
<IMAGE INDEX="6"><DISPLAYNAME>Windows 11 Pro</DISPLAYNAME><WINDOWS><ARCH>9</ARCH><EDITIONID>Professional</EDITIONID></WINDOWS></IMAGE>
<IMAGE INDEX="7"><NAME>Windows on ARM</NAME><WINDOWS><ARCH>12</ARCH><EDITIONID>Core</EDITIONID></WINDOWS></IMAGE>
</WIM>"""
SERVER_XML = b"""<WIM>
<IMAGE INDEX="1"><DISPLAYNAME>Windows Server 2025 Standard Evaluation</DISPLAYNAME><WINDOWS><ARCH>9</ARCH><EDITIONID>ServerStandardEval</EDITIONID><INSTALLATIONTYPE>Server Core</INSTALLATIONTYPE></WINDOWS></IMAGE>
<IMAGE INDEX="2"><DISPLAYNAME>Windows Server 2025 Standard Evaluation (Desktop Experience)</DISPLAYNAME><WINDOWS><ARCH>9</ARCH><EDITIONID>ServerStandardEval</EDITIONID><INSTALLATIONTYPE>Server</INSTALLATIONTYPE></WINDOWS></IMAGE>
</WIM>"""
WIM = b'MSWIM\0\0\0fixture'
LOADER = b'Pinned wimboot fixture'
UDF_LISTING = (
    'Path = sources/install.wim\nFolder = -\n'
    f'Size = {len(WIM)}\n\nPath = sources/boot.wim\nFolder = -\nSize = {len(WIM)}\n\n'
)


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
        self.iso = root / 'download'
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

    def prepare(self, loader=None, listing=('-tUdf', UDF_LISTING)):
        def verify_before_publication():
            self.assertFalse(self.location.exists())

        return NETBOOT.prepare(
            self.iso, listing, self.install, self.stage, self.location, self.download, sha, ValueError,
            loader or verify_before_publication,
        )

    def test_multiple_editions_share_one_image(self):
        with (patch.object(NETBOOT.subprocess, 'run', side_effect=self.tool),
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
        with patch.object(NETBOOT.subprocess, 'run', side_effect=self.tool):
            with self.assertRaisesRegex(ValueError, 'chargeur iPXE'):
                self.prepare()
        self.assertFalse(self.location.exists())

    def test_loader_failure_keeps_the_iso_out_of_the_library(self):
        def unavailable_loader():
            raise ValueError('Chargeur réseau indisponible')

        with (patch.object(NETBOOT.subprocess, 'run', side_effect=self.tool),
              patch.object(NETBOOT, 'WIMBOOT_SHA256', hashlib.sha256(LOADER).hexdigest())):
            with self.assertRaisesRegex(ValueError, 'Chargeur réseau indisponible'):
                self.prepare(unavailable_loader)
        self.assertFalse(self.location.exists())

    def test_official_microsoft_paths_reject_non_iso_resources(self):
        self.assertTrue(NETBOOT.microsoft_iso_path('/dbazure/Windows11_Client_x64_fr-fr.iso'))
        self.assertFalse(NETBOOT.microsoft_iso_path('/dbazure/dir/Windows.iso'))
        self.assertFalse(NETBOOT.microsoft_iso_path('/dbazure/Win%20dows.iso'))
        self.assertFalse(NETBOOT.microsoft_iso_path('/dbazure/Windows.iso.exe'))

    def test_server_core_images_say_so_in_their_label(self):
        def tool(args, **_):
            Path(args[-1].split('=', 1)[1]).write_bytes(SERVER_XML)

        with patch.object(NETBOOT.subprocess, 'run', side_effect=tool):
            found = NETBOOT.editions(Path('install.wim'), self.stage, ValueError)
        self.assertEqual([entry['label'] for entry in found], [
            'Windows Server 2025 Standard Evaluation · Server Core',
            'Windows Server 2025 Standard Evaluation (Desktop Experience)',
        ])

    def test_signed_ipxe_pair_is_verified_before_publication(self):
        archive = self.stage.parent / 'release.tar.gz'
        firmware = {'shimx64.efi': b'Signed shim', 'ipxe.efi': b'Signed iPXE'}
        with tarfile.open(archive, 'w:gz') as bundle:
            for name, data in firmware.items():
                member = tarfile.TarInfo(f'ipxeboot/x86_64-sb/{name}')
                member.size = len(data)
                bundle.addfile(member, BytesIO(data))
        expected = {name: (member, hashlib.sha256(firmware[member]).hexdigest())
                    for name, (member, _) in NETBOOT.IPXE_FILES.items()}
        target = self.stage.parent / 'windows-loader'
        target.mkdir()

        def download(url, path, hosts, *, limit):
            self.assertEqual(url, NETBOOT.IPXE_URL)
            self.assertIn('release-assets.githubusercontent.com', hosts)
            self.assertLess(archive.stat().st_size, limit)
            path.write_bytes(archive.read_bytes())
            return path

        with (patch.object(NETBOOT, 'IPXE_SHA256', sha(archive)),
              patch.object(NETBOOT, 'IPXE_FILES', expected)):
            NETBOOT.prepare_ipxe(target, self.stage, download, sha, ValueError)
            cached = NETBOOT.prepare_ipxe(target, self.stage, self.fail, sha, ValueError)
            self.assertIsNone(cached)
        self.assertEqual((target / 'ipxe-shim.efi').read_bytes(), firmware['shimx64.efi'])
        self.assertEqual((target / 'ipxe.efi').read_bytes(), firmware['ipxe.efi'])

    def test_iso_without_winpe_is_left_to_the_legacy_image_import(self):
        self.assertIsNone(self.prepare(listing=('-tIso', 'Path = sources/install.wim\n')))
        self.assertFalse(self.location.exists())

    def test_extensionless_microsoft_iso_uses_udf_for_installation_and_winpe(self):
        def list_archive(command, **_):
            return UDF_LISTING if '-tUdf' in command else 'Path = README.TXT\n'

        with (patch.object(CACHE.subprocess, 'check_output', side_effect=list_archive) as list_call,
              patch.object(CACHE.subprocess, 'run', side_effect=self.tool) as extract_call,
              patch.object(NETBOOT, 'WIMBOOT_SHA256', hashlib.sha256(LOADER).hexdigest())):
            listing = CACHE.iso_listing(self.iso)
            self.install = CACHE.extract(self.iso, sha(self.iso), self.stage / 'cache', listing=listing)
            self.location = self.location.with_name(self.install['iso_sha256'])
            self.assertIn('WinPE partagé', self.prepare(listing=listing))
        list_call.assert_called_once()
        extracted = [call.args[0] for call in extract_call.call_args_list if call.args[0][0] == '7z']
        self.assertEqual([command[-1] for command in extracted], ['sources/install.wim', 'sources/boot.wim'])
        self.assertTrue(all('-tUdf' in command for command in extracted))
        self.assertTrue(NETBOOT.ready(self.location, self.location.name))

    def test_legacy_iso9660_is_used_when_no_udf_view_can_be_opened(self):
        def list_archive(command, **_):
            if '-tUdf' in command:
                raise subprocess.CalledProcessError(2, command)
            self.assertIn('-tIso', command)
            return UDF_LISTING.replace('install.wim', 'install.esd')

        with (patch.object(CACHE.subprocess, 'check_output', side_effect=list_archive) as list_call,
              patch.object(CACHE.subprocess, 'run', side_effect=self.tool) as extract_call):
            result = CACHE.extract(self.iso, sha(self.iso), self.stage / 'cache')
        self.assertEqual(list_call.call_count, 2)
        self.assertIn('-tIso', extract_call.call_args.args[0])
        self.assertEqual(result['install_image'], 'install.esd')

    def test_windows_download_reports_bytes_with_or_without_a_total(self):
        class Response(BytesIO):
            status = 200

            def __init__(self, total):
                super().__init__(b"fake ISO")
                self.total = total

            def getheader(self, name):
                return self.total if name == "Content-Length" else None

        class Connection:
            def __init__(self, response):
                self.response = response

            def request(self, method, path):
                self.request_line = (method, path)

            def getresponse(self):
                return self.response

            def close(self):
                self.response.close()

        for announced in (None, "8"):
            with self.subTest(announced=announced):
                samples = []
                source = self.stage / f"download-{announced}"
                with (patch.object(MEDIA, "PublicHttpsConnection", return_value=Connection(Response(announced))),
                      patch.object(MEDIA, "CHUNK", 4),
                      patch.object(MEDIA, "monotonic", side_effect=[0, 1.2, 1.3])):
                    MEDIA.download(
                        "https://software.download.prss.microsoft.com/dbazure/fake.iso", source,
                        {"software.download.prss.microsoft.com"},
                        transfer=lambda count, total: samples.append((count, total)),
                    )
                total = int(announced) if announced else None
                self.assertEqual(samples, [(0, total), (4, total), (8, total)])
                self.assertEqual(source.read_bytes(), b"fake ISO")


if __name__ == '__main__':
    unittest.main()
