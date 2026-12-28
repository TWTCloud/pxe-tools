#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""DNF channels: signed index, recovery, retention and promotion with fictitious packages."""
import gzip
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'packaging/ci'))
import apt_channel as channel
import rpm_channel as rpm


def sha256(data):
    return hashlib.sha256(data).hexdigest()


class DnfChannels(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.shared = tempfile.TemporaryDirectory(prefix='pxe-rpm-keys-')
        cls.addClassCleanup(cls.shared.cleanup)
        cls.home = Path(cls.shared.name)
        cls.keys, cls.other_keys = (cls.create_key(name) for name in ('expected', 'other'))

    @classmethod
    def gpg(cls, *args):
        return subprocess.run(['gpg', '--homedir', str(cls.home), '--batch', '--pinentry-mode', 'loopback',
                               '--passphrase', '', *args], check=True, capture_output=True).stdout

    @classmethod
    def create_key(cls, name):
        cls.gpg('--quick-generate-key', f'{name} <{name}@example.invalid>', 'ed25519', 'cert', '1d')

        def fingerprints():
            rows = cls.gpg('--with-colons', '--list-keys', f'{name}@example.invalid').decode().splitlines()
            return [row.split(':')[9] for row in rows if row.startswith('fpr:')]

        cls.gpg('--quick-add-key', fingerprints()[0], 'ed25519', 'sign', '1d')
        primary, signing = fingerprints()
        keyring = cls.home / f'{name}.gpg'
        keyring.write_bytes(cls.gpg('--export', primary))
        return keyring, primary, signing

    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='pxe-rpm-channel-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def repository(self, name, versions, channel_name='test'):
        """Write what createrepo_c and the signer produce, reduced to the fields that are read."""
        root = self.root / name
        for architecture in rpm.ARCHITECTURES:
            base = root / architecture
            (base / 'Packages').mkdir(parents=True)
            (base / 'repodata').mkdir()
            entries = ''
            for built, version in enumerate(versions, 1):
                data = f'{version} {architecture}'.encode()
                (base / f'Packages/twt-deploy-{sha256(data)}.rpm').write_bytes(data)
                entries += (f'<package><name>twt-deploy</name><arch>{architecture}</arch>'
                            f'<version epoch="0" ver="{version}" rel="1.el10"/>'
                            f'<checksum type="sha256" pkgid="YES">{sha256(data)}</checksum><time build="{built}"/>'
                            f'<location href="Packages/twt-deploy-{sha256(data)}.rpm"/></package>')
            primary = gzip.compress(
                f'<metadata xmlns="http://linux.duke.edu/metadata/common">{entries}</metadata>'.encode())
            (base / f'repodata/{sha256(primary)}-primary.xml.gz').write_bytes(primary)
            index = base / 'repodata/repomd.xml'
            index.write_text(
                '<repomd xmlns="http://linux.duke.edu/metadata/repo">'
                f'<tags><repo>{channel_name}</repo></tags><data type="primary">'
                f'<checksum type="sha256">{sha256(primary)}</checksum>'
                f'<location href="repodata/{sha256(primary)}-primary.xml.gz"/></data></repomd>')
            self.gpg('--local-user', self.keys[2] + '!', '--armor', '--detach-sign', str(index))
        return root

    def serve(self, channels):
        """Answer public requests from local trees, and 404 for everything else."""
        def fetch(relative, limit, destination=None, *, origin):
            self.assertEqual(origin, rpm.ORIGIN)
            system, name, path = relative.split('/', 2)
            self.assertEqual(system, 'el10')
            source = channels.get(name, self.root / 'absent') / path
            if not source.is_file():
                return None
            if destination is None:
                return source.read_bytes()
            shutil.copyfile(source, destination)
            return destination
        return patch.object(channel, 'fetch', side_effect=fetch)

    def test_only_the_files_named_by_the_expected_signature_are_accepted(self):
        good = self.repository('good', ['1', '2'])
        self.assertEqual(len(rpm.verify(good, 'test', self.keys)), 4)
        with self.assertRaisesRegex(ValueError, 'signature'):
            rpm.verify(good, 'test', self.other_keys)
        with self.assertRaisesRegex(ValueError, 'does not describe stable'):
            rpm.verify(good, 'stable', self.keys)

        def alter_package(root):
            next(root.glob('aarch64/Packages/*.rpm')).write_bytes(b'altered')

        def alter_primary(root):
            next(root.glob('x86_64/repodata/*-primary.xml.gz')).write_bytes(gzip.compress(b'<metadata/>'))

        def alter_index(root):
            with (root / 'x86_64/repodata/repomd.xml').open('a') as index:
                index.write('\n')

        def add_file(root):
            (root / 'x86_64/Packages/other.rpm').write_bytes(b'unsigned')

        def remove_package(root):
            next(root.glob('x86_64/Packages/*.rpm')).unlink()

        for alter, message in ((alter_package, 'differs'), (alter_primary, 'differs'), (alter_index, 'signature'),
                               (add_file, 'does not name'), (remove_package, 'differs')):
            with self.subTest(alter.__name__):
                altered = self.root / alter.__name__
                shutil.copytree(good, altered)
                alter(altered)
                with self.assertRaisesRegex(ValueError, message):
                    rpm.verify(altered, 'test', self.keys)

    def test_recovery_is_exact_and_absence_needs_an_explicit_404(self):
        good = self.repository('good', ['1'])
        with self.serve({'test': good}):
            self.assertIsNone(rpm.recover('stable', self.root / 'none', self.keys))
            copy = rpm.recover('test', self.root / 'copy', self.keys)
        self.assertEqual({path.relative_to(copy) for path in copy.rglob('*')},
                         {path.relative_to(good) for path in good.rglob('*')})
        for missing in ('aarch64/repodata/repomd.xml.asc', 'x86_64/repodata/repomd.xml',
                        next(good.glob('x86_64/Packages/*')).relative_to(good)):
            with self.subTest(missing=missing):
                partial = self.root / 'partial'
                shutil.copytree(good, partial)
                (partial / missing).unlink()
                with self.serve({'test': partial}), self.assertRaises(ValueError):
                    rpm.recover('test', self.root / 'refused', self.keys)
                shutil.rmtree(partial)
                shutil.rmtree(self.root / 'refused')

    def kept(self, work):
        return sorted(path.read_text() for path in (self.root / work / 'keep').iterdir())

    def test_test_keeps_the_most_recent_versions(self):
        with self.serve({}):
            rpm.prepare(self.root / 'first', 'test', '1', self.keys)
        self.assertEqual(self.kept('first'), [])
        served = self.repository('served', [str(number) for number in range(1, 9)])
        with self.serve({'test': served}):
            rpm.prepare(self.root / 'next', 'test', '9', self.keys)
            with self.assertRaisesRegex(ValueError, 'already published'):
                rpm.prepare(self.root / 'again', 'test', '8', self.keys)
        self.assertEqual(self.kept('next'), sorted(
            f'{number} {architecture}' for number in range(2, 9) for architecture in rpm.ARCHITECTURES))

    def test_promotion_takes_the_exact_test_files(self):
        snapshot = '2+git.7.abcdef'
        channels = {'test': self.repository('test-tree', ['1', '2', snapshot, '3']),
                    'stable': self.repository('stable-tree', ['1'], 'stable')}
        with self.serve(channels):
            rpm.prepare(self.root / 'promoted', 'stable', '2', self.keys)
            for refused in (snapshot, '4', '1'):
                with self.subTest(refused), self.assertRaises(ValueError):
                    rpm.prepare(self.root / f'refused-{refused}', 'stable', refused, self.keys)
        self.assertEqual(self.kept('promoted'), sorted(f'1 {arch}' for arch in rpm.ARCHITECTURES))
        promoted = {path.name: path.read_bytes() for path in (self.root / 'promoted/new').iterdir()}
        self.assertEqual(promoted, {path.name: path.read_bytes() for path in channels['test'].rglob('*.rpm')
                                    if path.read_text().startswith('2 ')})

    def test_each_deployment_keeps_the_channels_it_does_not_replace(self):
        empty = self.root / 'empty'
        empty.mkdir()
        with self.serve({}):
            rpm.stage(empty, {}, self.keys)
        self.assertEqual(list(empty.iterdir()), [])

        assets = self.root / 'assets'
        assets.mkdir()
        channels = {'test': self.repository('old-test', ['1', '2']), 'stable': self.repository('stable', ['1'], 'stable')}
        candidate = self.repository('new-test', ['1', '2', '3'])
        with self.serve(channels):
            rpm.stage(assets, {'test': candidate}, self.keys)
        self.assertEqual(len(rpm.verify(assets / 'rpm/el10/test', 'test', self.keys)), 6)
        self.assertEqual(len(rpm.verify(assets / 'rpm/el10/stable', 'stable', self.keys)), 2)
        self.assertTrue((assets / 'rpm/RPM-GPG-KEY-twt-deploy-test').read_text()
                        .startswith('-----BEGIN PGP PUBLIC KEY BLOCK-----'))
        self.assertTrue((assets / 'rpm/RPM-GPG-KEY-twt-deploy-stable').is_file())
        settings = (assets / 'rpm/el10/pxe-tools-test.repo').read_text().splitlines()
        for line in ('[pxe-tools-test]', 'baseurl=https://packages.pxetools.com/rpm/el10/test/$basearch/',
                     'gpgcheck=1', 'repo_gpgcheck=1', 'gpgkey=https://packages.pxetools.com/rpm/RPM-GPG-KEY-twt-deploy-test'):
            self.assertIn(line, settings)

    def test_source_comes_from_the_signed_apt_test_provenance(self):
        proof = json.dumps([{'version': '2', 'source_commit': 'ab' * 20}]).encode()
        for signed, version, accepted in ((sha256(proof), '2', True), (sha256(proof), '3', False), ('0' * 64, '2', False)):
            with self.subTest(signed=signed, version=version), patch.object(channel, 'fetch', return_value=proof), \
                    patch.object(channel, 'public_release', return_value=f'X-PXE-Test-Provenance-SHA256: {signed}\n'):
                if accepted:
                    self.assertEqual(rpm.source_of(version), 'ab' * 20)
                else:
                    with self.assertRaises(ValueError):
                        rpm.source_of(version)


if __name__ == '__main__':
    unittest.main()
