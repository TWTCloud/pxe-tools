#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Windows network boot by Microsoft's own loader: DHCP rules, WinPE image and TFTP files."""
import importlib.util
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[2] / 'docker/worker/scripts'
sys.path.insert(0, str(SCRIPTS))
SPEC = importlib.util.spec_from_file_location('boot_network_files', SCRIPTS / 'boot-network-files.py')
NETWORK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(NETWORK)
NETBOOT = NETWORK.windows

ADDRESS = '192.0.2.1'
MAC = '02:00:00:00:00:07'
MEDIA = '6' * 64
SHIM = 'windows-x64/ipxe-shim.efi'
STORE = b'regf' + b'\0' * 8 + ''.join(NETBOOT.BCD_PATHS).replace('sources', 'Sources').encode('utf-16-le')
ADDED = {'winpeshl.ini': '[LaunchApps]\r\n', 'pxe-start.cmd': '@echo off\r\n'}


def plain_directory(path, *, create=False):
    # The real check refuses /tmp, which every user can write to.
    if create:
        Path(path).mkdir(exist_ok=True)
    return Path(path)


class LoaderRulesTest(unittest.TestCase):
    @staticmethod
    def matching(lines, option, tags):
        found = []
        for line in lines:
            name, value = line.split('=', 1)
            wanted = re.findall(r'tag:(!?)([^,]+)', value)
            if name == option and all((tag in tags) != bool(negated) for negated, tag in wanted):
                found.append(value)
        return found

    def test_each_selection_receives_a_single_loader(self):
        for interface in (None, 'eth0'):
            lines = NETWORK.windows_proxy(ADDRESS, 'grubnetx64.efi', interface)
            for selection, loader in ((None, 'grubnetx64.efi'), ('pxe-windows', SHIM),
                                      ('pxe-wds', 'windows-x64/bootmgfw.efi')):
                tags = {'eth0', 'efi-x86', selection}
                with self.subTest(interface=interface, selection=selection):
                    boot = self.matching(lines, 'dhcp-boot', tags)
                    self.assertEqual([line.split(',')[-3] for line in boot], [loader])
                    services = [line for line in self.matching(lines, 'pxe-service', tags) if ',x86-64_EFI,' in line]
                    self.assertEqual([line.split(',')[-2] for line in services], [loader])
                    self.assertEqual(self.matching(lines, 'dhcp-ignore', tags), [])

    def test_an_installed_machine_is_offered_no_loader(self):
        tags = {'eth0', 'pxe-client', 'efi-x86', 'pxe-disk'}
        proxy = NETWORK.windows_proxy(ADDRESS, 'grubnetx64.efi', 'eth0')
        self.assertEqual(len(self.matching(proxy, 'dhcp-ignore', tags)), 1)
        # A DHCP server still has to give the installed system its address.
        server = NETWORK.windows_proxy(ADDRESS, 'grubnetx64.efi', 'pxe-client', pxe_service=False)
        self.assertEqual(self.matching(server, 'dhcp-ignore', tags), [])
        self.assertEqual(self.matching(server, 'dhcp-boot', tags), [])

    def test_the_reservation_keeps_the_selection(self):
        reservation = [{'mac': MAC, 'address': '192.0.2.50'}]
        for tag in NETWORK.WINDOWS_TAGS:
            hosts = NETWORK.reservation_hosts(reservation, f'{MAC},set:{tag}\n'.encode())
            self.assertEqual(hosts, f'{MAC},set:{tag},id:*,192.0.2.50\n'.encode())
        with self.assertRaises(ValueError):
            NETWORK.reservation_hosts(reservation, f'{MAC},set:autre\n'.encode())


class PublicationTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.tftp, self.http = self.root / 'tftp', self.root / 'http'
        for path in (self.tftp, self.http / 'static-bin', self.http / 'media/windows' / MEDIA):
            path.mkdir(parents=True)
        (self.http / 'static-bin/pxe-winpe.exe').write_bytes(b'MZ helper')
        self.hosts = []
        self.failure = None
        for patch in (
            mock.patch.dict(os.environ, TFTP_ROOT=str(self.tftp), HTTP_ROOT=str(self.http)),
            mock.patch.object(NETWORK, 'trusted_path', plain_directory),
            mock.patch.object(NETWORK, 'publish', lambda path, data, mode: Path(path).write_bytes(data)),
            mock.patch.object(NETWORK, 'set_windows_hosts', lambda desired, _: self.hosts.append(desired)),
            mock.patch.object(NETBOOT, 'microsoft_boot', self.build),
        ):
            patch.start()
            self.addCleanup(patch.stop)

    def build(self, source, files, stage, error):
        if self.failure:
            raise error(self.failure)
        self.assertEqual(source, self.http / 'media/windows' / MEDIA / 'boot.wim')
        self.assertEqual(files, {**{name: text.encode() for name, text in ADDED.items()}, 'pxe-winpe.exe': b'MZ helper'})
        for name in ('bootmgfw.efi', 'BCD', 'boot.sdi', 'boot.wim'):
            (stage / name).write_bytes(name.encode())

    def refresh(self, media, mac=MAC):
        self.hosts.clear()
        NETWORK.windows_refresh([{'address': ADDRESS, 'multi': False}], mac, native={
            'address': ADDRESS, 'media': media, 'files': ADDED if media else {},
        })
        return self.hosts

    def published(self):
        return {name for name in NETBOOT.MICROSOFT_TREE if (self.tftp / name).is_file()}

    def test_files_are_ready_before_the_machine_is_directed_to_them(self):
        self.assertEqual(self.refresh(MEDIA), [b'', f'{MAC},set:pxe-wds\n'.encode()])
        for name, file in NETBOOT.MICROSOFT_TREE.items():
            self.assertEqual((self.tftp / name).read_bytes(), file.encode())
        self.assertEqual(list(self.tftp.glob('.windows-boot-*')), [])

    def test_the_applied_image_withdraws_the_files_and_leaves_the_disk(self):
        self.refresh(MEDIA)
        # Between two selections the machine would be offered the discovery loader.
        self.assertEqual(self.refresh(''), [f'{MAC},set:pxe-disk\n'.encode()])
        self.assertEqual(self.published(), set())
        self.assertEqual(self.refresh('', mac='')[-1], b'')

    def test_a_refused_image_directs_no_machine(self):
        self.failure = 'BCD inattendu'
        with self.assertRaisesRegex(ValueError, 'BCD inattendu'):
            self.refresh(MEDIA)
        self.assertEqual(self.hosts, [b''])
        self.assertEqual(self.published(), set())
        with self.assertRaisesRegex(ValueError, 'invalide'):
            self.refresh('../' + MEDIA)


@unittest.skipUnless(shutil.which('7z') and shutil.which('wimlib-imagex'), '7z and wimlib are required')
class WinpeImageTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)

    def tool(self, *args):
        return subprocess.run(args, check=True, capture_output=True, encoding='utf-8').stdout

    def image(self, missing=None, **contents):
        """A boot.wim like Microsoft's: two images, the second one boots."""
        files = {'Windows/Boot/EFI/bootmgfw.efi': b'MZ loader', 'Windows/Boot/DVD/EFI/BCD': STORE,
                 'Windows/Boot/DVD/EFI/boot.sdi': b'$SDI0001', 'Windows/System32/cmd.exe': b'MZ' + b'cmd' * 40000,
                 'Windows/System32/config/SYSTEM': b'hive', 'setup.exe': b'MZ setup'}
        for name, content in contents.items():
            files[next(path for path in files if Path(path).stem == name)] = content
        image = self.root / 'source.wim'
        for number, action in ((1, 'capture'), (2, 'append')):
            tree = self.root / f'tree-{number}'
            for path, content in files.items():
                if path != missing:
                    (tree / path).parent.mkdir(parents=True, exist_ok=True)
                    (tree / path).write_bytes(content)
            (tree / 'number').write_text(str(number))
            options = ['--compress=LZX'] if number == 1 else ['--boot']
            self.tool('wimlib-imagex', action, str(tree), str(image), f'Image {number}', *options)
        return image

    def build(self, image):
        stage = Path(tempfile.mkdtemp(dir=self.root))
        NETBOOT.microsoft_boot(image, {name: text.encode() for name, text in ADDED.items()}, stage, ValueError)
        return stage

    def test_files_are_added_to_the_booted_image_only(self):
        source = self.image()
        before = source.read_bytes()
        stage = self.build(source)
        self.assertEqual(source.read_bytes(), before)
        self.assertEqual((stage / 'bootmgfw.efi').read_bytes(), b'MZ loader')
        self.assertEqual((stage / 'BCD').read_bytes(), STORE)
        self.assertEqual((stage / 'boot.sdi').read_bytes(), b'$SDI0001')

        image = stage / 'boot.wim'
        self.assertEqual(NETBOOT.boot_image(image, ValueError), (2, 2))
        self.tool('wimlib-imagex', 'verify', str(image))
        for number in (1, 2):
            target = self.root / f'extracted-{number}'
            self.tool('wimlib-imagex', 'extract', str(image), str(number), f'--dest-dir={target}')
            found = {str(path.relative_to(target)): path.read_bytes() for path in target.rglob('*') if path.is_file()}
            tree = self.root / f'tree-{number}'
            expected = {str(path.relative_to(tree)): path.read_bytes() for path in tree.rglob('*') if path.is_file()}
            if number == 2:
                expected |= {f'Windows/System32/{name}': text.encode() for name, text in ADDED.items()}
            self.assertEqual(found, expected)

    def test_added_files_carry_plain_windows_attributes(self):
        image = self.build(self.image()) / 'boot.wim'
        for name in ADDED:
            details = self.tool('wimlib-imagex', 'dir', str(image), '2', f'--path=/Windows/System32/{name}', '--detailed')
            self.assertRegex(details, r'Attributes\s*=\s*0x0*20\b')

    def test_an_unexpected_winpe_is_refused(self):
        for changes, message in (
            ({'BCD': b'regf' + '\\autre\\boot.wim'.encode('utf-16-le')}, 'BCD'),
            ({'bootmgfw': b'not a program'}, 'bootmgfw.efi'),
            ({'missing': 'Windows/Boot/DVD/EFI/boot.sdi'}, 'boot.sdi'),
        ):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                self.build(self.image(**changes))
            for path in self.root.iterdir():
                shutil.rmtree(path) if path.is_dir() else path.unlink()
        source = self.root / 'source.wim'
        source.write_bytes(b'MSWIM\0\0\0' + b'\0' * 200)
        with self.assertRaisesRegex(ValueError, 'démarrage'):
            self.build(source)


if __name__ == '__main__':
    unittest.main()
