#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only

import hashlib
import importlib.util
from io import BytesIO
import json
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import Mock, patch
from urllib.parse import urlsplit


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
EVALUATION_LINKS = (
    'https://go.microsoft.com/fwlink/?linkid=2345733&clcid=0x40c&culture=fr-fr&country=fr',
    'https://go.microsoft.com/fwlink/p/?LinkID=2195280&clcid=0x409&culture=en-us&country=US',
    'https://software-static.download.prss.microsoft.com/dbazure/998969d5-f34g-4e03-ac9d-1f9786c66749/'
    '26100.32230.260111-0550.lt_release_svc_refresh_SERVER_EVAL_x64FRE_fr-fr.iso',
    'https://software-static.download.prss.microsoft.com/sg/download/888969d5-f34g-4e03-ac9d-1f9786c66749/'
    'SERVER_EVAL_x64FRE_en-us.iso',
)
WINDOWS11_LINK = 'https://software.download.prss.microsoft.com/dbazure/Win11_25H2_French_x64.iso?t=fixture'
WIM = b'MSWIM\0\0\0fixture'
LOADER = b'Pinned wimboot fixture'
UDF_LISTING = (
    'Path = sources/install.wim\nFolder = -\n'
    f'Size = {len(WIM)}\n\nPath = sources/boot.wim\nFolder = -\nSize = {len(WIM)}\n\n'
)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def wim_image(xml, flags=0, size=None):
    header = bytearray(208)
    header[:8] = b'MSWIM\0\0\0'
    header[72:79] = (len(xml) if size is None else size).to_bytes(7, 'little')
    header[79] = flags
    header[80:88] = len(header).to_bytes(8, 'little')
    return bytes(header) + xml


class WimMetadataTest(unittest.TestCase):
    def setUp(self):
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)

    def editions(self, contents):
        image = self.root / 'install.wim'
        image.write_bytes(contents)
        with patch.object(NETBOOT.shutil, 'which', return_value=None), \
                patch.object(NETBOOT.subprocess, 'run', side_effect=AssertionError('no external tool')):
            return NETBOOT.editions(image, self.root, ValueError)

    def test_editions_are_read_from_the_image_without_wimlib(self):
        # Windows images store this block as UTF-16 with a byte order mark.
        found = self.editions(wim_image(WIM_XML.decode().encode('utf-16')))
        self.assertEqual([(entry['index'], entry['id']) for entry in found], [(1, 'Core'), (6, 'Professional')])

    def test_damaged_metadata_is_refused(self):
        xml = WIM_XML.decode().encode('utf-16')
        for contents in (b'', b'not a WIM' * 30, wim_image(xml)[:90], wim_image(xml, flags=0x04),
                         wim_image(xml, size=len(xml) + 1), wim_image(xml, size=NETBOOT.WIM_INFO_MAX + 1)):
            with self.subTest(contents=contents[:12]), self.assertRaisesRegex(ValueError, 'illisibles'):
                self.editions(contents)

    @unittest.skipUnless(shutil.which('wimlib-imagex'), 'wimlib is not installed')
    def test_same_metadata_as_wimlib_for_wim_and_solid_esd(self):
        source = self.root / 'source'
        source.mkdir()
        (source / 'file.txt').write_text('fixture')
        for name, options in (('install.wim', []), ('install.esd', ['--solid'])):
            image = self.root / name
            subprocess.run(['wimlib-imagex', 'capture', source, image, 'Fixture', *options],
                           check=True, capture_output=True)
            expected = self.root / (name + '.xml')
            subprocess.run(['wimlib-imagex', 'info', image, f'--extract-xml={expected}'],
                           check=True, capture_output=True)
            self.assertEqual(NETBOOT.wim_xml(image), expected.read_bytes(), name)


class WindowsNetbootTest(unittest.TestCase):
    def setUp(self):
        which = patch.object(NETBOOT.shutil, 'which', return_value='/usr/bin/wimlib-imagex')
        which.start()
        self.addCleanup(which.stop)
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

    def test_official_microsoft_links_are_checked_host_by_host(self):
        for url in (WINDOWS11_LINK, 'https://aka.ms/WinServ2025iso-frfr') + EVALUATION_LINKS:
            self.assertTrue(NETBOOT.microsoft_iso_url(urlsplit(url)), url)
        for url in (
            'https://software.download.prss.microsoft.com/dbazure/dir/sub/Windows.iso',
            'https://software.download.prss.microsoft.com/dbazure/Win%20dows.iso',
            'https://software.download.prss.microsoft.com/dbazure/Windows.iso.exe',
            'https://software-static.download.prss.microsoft.com/fwlink/?linkid=2345733',
            'https://go.microsoft.com/fwlink/?linkid=2345733&next=https://example.invalid/',
            'https://go.microsoft.com/fwlink/?linkid=2345733&linkid=1',
            'https://go.microsoft.com/fwlink/?clcid=0x40c',
            'https://go.microsoft.com/dbazure/Windows.iso',
            'https://aka.ms/WinServ2025iso-frfr?next=1',
            'https://aka.ms/a/b',
        ):
            self.assertFalse(NETBOOT.microsoft_iso_url(urlsplit(url)), url)

    def test_only_evaluation_center_links_may_skip_the_published_digest(self):
        for url in EVALUATION_LINKS:
            self.assertTrue(NETBOOT.evaluation_center_link(url), url)
        for url in (WINDOWS11_LINK, 'https://aka.ms/WinServ2025iso-frfr', 'https://example.invalid/fwlink/?linkid=1'):
            self.assertFalse(NETBOOT.evaluation_center_link(url), url)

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


class EvaluationImportTest(unittest.TestCase):
    def test_failed_response_names_the_host(self):
        response = Mock(status=200)
        response.getheader.return_value = None
        response.read.side_effect = TimeoutError('https://downloads.example/path/image?token=fixture')
        connection = Mock()
        connection.getresponse.return_value = response
        with patch.object(MEDIA, 'PublicHttpsConnection', return_value=connection):
            url = 'https://downloads.example/path/image'
            target = self.root / 'download'
            with self.assertRaisesRegex(MEDIA.MediaError, r'^Le téléchargement depuis downloads\.example a été interrompu\.$'):
                MEDIA.download(url, target, {'downloads.example'})
            response.status = 404
            with self.assertRaisesRegex(MEDIA.MediaError, r'^Le serveur downloads\.example ne fournit pas le média demandé\.$'):
                MEDIA.download(url, target, {'downloads.example'})

    def test_unreachable_download_names_only_the_host(self):
        source = 'https://downloads.example/path/image?token=fixture'
        with tempfile.TemporaryDirectory() as temporary:
            target = Path(temporary) / 'download'
            with patch.object(MEDIA.socket, 'getaddrinfo', side_effect=OSError(source)):
                with self.assertRaises(MEDIA.MediaError) as error:
                    MEDIA.download(source, target, {'downloads.example'})
            self.assertEqual(str(error.exception), 'Le serveur de téléchargement downloads.example ne répond pas.')
            self.assertFalse(target.exists())

    ISO = b'Evaluation ISO fixture'

    def setUp(self):
        workspace = tempfile.TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)
        self.digest = hashlib.sha256(self.ISO).hexdigest()

    @staticmethod
    def directory(root, relative):
        path = root / relative
        path.mkdir(parents=True, exist_ok=True)
        return path

    def run_import(self, source, digest='', ready=False, bootable=True):
        published = []
        verified = []

        def download(url, target, hosts, progress=None, *, validate_url=None, final_hosts=None, transfer=None):
            self.assertEqual(final_hosts, NETBOOT.MICROSOFT_FILE_HOSTS)
            self.assertEqual(url, source)
            self.assertTrue(validate_url(urlsplit(url)))
            self.assertIn('aka.ms', hosts)
            target.write_bytes(self.ISO)
            return target

        def publish(iso, listing, data, stage, location, *_):
            if not bootable:
                return None
            published.append(location)
            return 'Média Windows x64 prêt · WinPE partagé et éditions détectées.'

        request = {'kind': 'windows-iso', 'sha256': digest, 'profile': '', 'source': source, 'remote': True}
        with (patch.object(MEDIA, 'directory', side_effect=self.directory),
              patch.object(MEDIA, 'download', side_effect=download),
              patch.object(MEDIA.windows, 'iso_listing', return_value=('-tUdf', UDF_LISTING)),
              patch.object(MEDIA.windows, 'extract', return_value={
                  'install_image': 'install.wim', 'install_sha256': self.digest,
              }),
              patch.object(MEDIA.windows_netboot, 'prepare', side_effect=publish),
              patch.object(MEDIA.windows_netboot, 'prepare_ipxe'),
              patch.object(MEDIA.windows_netboot, 'ready', return_value=ready)):
            message = MEDIA.prepare(request, self.root, lambda percent: None, record_windows_iso=verified.append)
        return message, published, verified

    def test_evaluation_iso_is_filed_under_the_digest_computed_after_download(self):
        message, published, verified = self.run_import(EVALUATION_LINKS[0])
        self.assertEqual(published, [self.root / 'media/windows' / self.digest])
        self.assertEqual(verified, [self.digest])
        self.assertIn(f'SHA-256 calculée par TWT Deploy, non publiée par Microsoft : {self.digest}', message)

    def test_evaluation_iso_already_prepared_is_not_published_twice(self):
        message, published, verified = self.run_import(EVALUATION_LINKS[1], ready=True)
        self.assertEqual(published, [])
        self.assertEqual(verified, [self.digest])
        self.assertIn('déjà prêt', message)
        self.assertIn(self.digest, message)

    def test_evaluation_iso_without_winpe_is_not_reported_ready(self):
        for expected in ('Aucun WinPE', 'déjà en cache'):
            message, published, verified = self.run_import(EVALUATION_LINKS[0], bootable=False)
            self.assertEqual(published, [])
            self.assertEqual(verified, [])
            self.assertIn(expected, message)

    def download_through(self, answers):
        class Response(BytesIO):
            def __init__(self, status, location=None):
                super().__init__(b'' if location else self_iso)
                self.status, self.location = status, location

            def getheader(self, name):
                return self.location if name == 'Location' else None

        class Connection:
            def __init__(self, host, timeout):
                self.host = host

            def request(self, method, resource):
                self.response = Response(*answers[self.host])

            def getresponse(self):
                return self.response

            def close(self):
                pass

        self_iso = self.ISO
        with patch.object(MEDIA, 'PublicHttpsConnection', side_effect=Connection):
            return MEDIA.download(
                EVALUATION_LINKS[0], self.root / 'download', NETBOOT.MICROSOFT_ISO_HOSTS,
                validate_url=NETBOOT.microsoft_iso_url, final_hosts=NETBOOT.MICROSOFT_FILE_HOSTS,
            )

    def test_redirect_to_a_foreign_host_is_refused(self):
        for location in ('https://example.invalid/SERVER_EVAL_x64FRE_fr-fr.iso',
                         'https://learn.microsoft.com/microsoft-365/commerce/no-billing-acount-found'):
            with self.subTest(location=location), self.assertRaisesRegex(MEDIA.MediaError, 'refusé'):
                self.download_through({'go.microsoft.com': (302, location)})
        self.assertFalse((self.root / 'download').exists())

    def test_only_a_microsoft_file_host_may_serve_the_iso(self):
        with self.assertRaisesRegex(MEDIA.MediaError, 'refusé'):
            self.download_through({'go.microsoft.com': (302, 'https://aka.ms/WinServ2025iso-frfr'), 'aka.ms': (200,)})
        source = self.download_through({
            'go.microsoft.com': (302, 'https://aka.ms/WinServ2025iso-frfr'),
            'aka.ms': (302, EVALUATION_LINKS[2]),
            'software-static.download.prss.microsoft.com': (200,),
        })
        self.assertEqual(source.read_bytes(), self.ISO)

    def test_other_microsoft_links_still_need_the_published_digest(self):
        with self.assertRaisesRegex(MEDIA.MediaError, 'empreinte'):
            self.run_import(WINDOWS11_LINK)
        message, published, verified = self.run_import(WINDOWS11_LINK, self.digest)
        self.assertEqual(published, [self.root / 'media/windows' / self.digest])
        self.assertEqual(verified, [self.digest])
        self.assertNotIn('calculée', message)


if __name__ == '__main__':
    unittest.main()
