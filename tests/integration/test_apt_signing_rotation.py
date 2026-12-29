#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Characterize signing-subkey rotation using temporary keys and no APT state."""
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
import hashlib
import os
import pwd
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SIGNER = ROOT / 'packaging/native/ci-sign-apt-candidate.py'
sys.path.insert(0, str(ROOT / 'packaging/ci'))
import apt_channel as channel
import rpm_channel as rpm


class SigningRotationFixture(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temporary = tempfile.TemporaryDirectory(prefix='pxe-rotation-fixture-')
        cls.addClassCleanup(cls.temporary.cleanup)
        cls.root = Path(cls.temporary.name)
        cls.home = cls.root / 'gnupg'
        cls.home.mkdir(mode=0o700)
        cls.addClassCleanup(subprocess.run,
                            ['gpgconf', '--homedir', str(cls.home), '--kill', 'gpg-agent'],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
        cls.passphrase = 'temporary-fixture-passphrase'
        cls.gpg = ['gpg', '--homedir', str(cls.home), '--batch', '--no-tty',
                   '--pinentry-mode', 'loopback', '--passphrase', cls.passphrase]
        cls.run_checked(*cls.gpg, '--quick-generate-key', 'Rotation fixture <rotation@example.invalid>',
                        'ed25519', 'cert', '1d')
        cls.primary = cls.fingerprints()[0]
        cls.run_checked(*cls.gpg, '--quick-add-key', cls.primary, 'ed25519', 'sign', '1d')
        cls.old_signer = cls.fingerprints()[1]
        cls.old_key = cls.root / 'old-public.gpg'
        cls.old_key.write_bytes(cls.run_checked(*cls.gpg, '--export', cls.primary))
        cls.run_checked(*cls.gpg, '--quick-add-key', cls.primary, 'ed25519', 'sign', '1d')
        cls.new_signer = cls.fingerprints()[2]
        cls.new_key = cls.root / 'updated-public.gpg'
        cls.new_key.write_bytes(cls.run_checked(*cls.gpg, '--export', cls.primary))
        cls.message = cls.root / 'Release'
        cls.message.write_text('Fixture APT release only\n')
        cls.old_signature = cls.sign(cls.old_signer, 'old.InRelease')
        cls.new_signature = cls.sign(cls.new_signer, 'new.InRelease')

    @staticmethod
    def run_checked(*args):
        return subprocess.run(args, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout

    @classmethod
    def fingerprints(cls, *user):
        rows = cls.run_checked(*cls.gpg, '--with-colons', '--with-fingerprint',
                               '--with-subkey-fingerprint', '--list-secret-keys', *user).decode().splitlines()
        return [line.split(':')[9] for line in rows if line.startswith('fpr:')]

    @classmethod
    def sign(cls, fingerprint, filename):
        output = cls.root / filename
        cls.run_checked(*cls.gpg, '--local-user', fingerprint + '!', '--output', str(output),
                        '--clearsign', str(cls.message))
        return output

    def verify(self, keyring, signed):
        return subprocess.run(['gpgv', '--keyring', str(keyring), '--status-fd', '1', str(signed)],
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def assert_signer(self, result, signer):
        self.assertEqual(result.returncode, 0, result.stderr)
        signatures = [line.split() for line in result.stdout.splitlines()
                      if line.startswith('[GNUPG:] VALIDSIG ')]
        self.assertEqual(len(signatures), 1)
        self.assertEqual(signatures[0][2], signer)
        self.assertEqual(signatures[0][-1], self.primary)

    def test_old_client_refuses_new_subkey_until_public_certificate_is_updated(self):
        self.assert_signer(self.verify(self.old_key, self.old_signature), self.old_signer)
        self.assertNotEqual(self.verify(self.old_key, self.new_signature).returncode, 0)
        self.assert_signer(self.verify(self.new_key, self.new_signature), self.new_signer)
        self.assert_signer(self.verify(self.new_key, self.old_signature), self.old_signer)

    def test_each_channel_rejects_the_key_of_the_other(self):
        self.run_checked(*self.gpg, '--quick-generate-key', 'Test channel <test@example.invalid>',
                         'ed25519', 'cert', '1d')
        test_primary = self.fingerprints('test@example.invalid')[0]
        self.run_checked(*self.gpg, '--quick-add-key', test_primary, 'ed25519', 'sign', '1d')
        test_signer = self.fingerprints('test@example.invalid')[1]
        rings = {'stable': (self.old_key, self.primary, self.old_signer),
                 'test': (self.root / 'test-public.gpg', test_primary, test_signer)}
        rings['test'][0].write_bytes(self.run_checked(*self.gpg, '--export', test_primary))
        if shutil.which('dpkg-deb'):
            keys = self.root / 'keys'
            for suite, (ring, primary, signing) in rings.items():
                directory = keys / suite
                directory.mkdir(parents=True)
                shutil.copyfile(ring, directory / 'archive.gpg')
                (directory / 'primary.txt').write_text(primary)
                (directory / 'signing.txt').write_text(signing)
            package = self.root / 'keyring.deb'
            unpacked = self.root / 'keyring-package'
            self.run_checked(sys.executable, SIGNER.with_name('build-archive-keyring.py'), package,
                             '--keys', keys, '--version', '1', '--maintainer', 'Fixture <fixture@example.invalid>')
            self.run_checked('dpkg-deb', '-x', package, unpacked)
            for suite, (ring, primary, signing) in list(rings.items()):
                installed = unpacked / f'usr/share/keyrings/twt-deploy-{suite}-archive-keyring.gpg'
                self.assertEqual(installed.read_bytes(), ring.read_bytes())
                rings[suite] = installed, primary, signing
        repository = self.root / 'channel-repository'
        now = datetime.now(timezone.utc)
        has_apt = shutil.which('apt-get') is not None
        for suite, other in (('stable', 'test'), ('test', 'stable')):
            dist = repository / 'dists' / suite
            packages = dist / 'main/binary-amd64/Packages'
            packages.parent.mkdir(parents=True)
            data = b'Package: synthetic\nVersion: 1\nArchitecture: amd64\nDescription: Synthetic APT data\n'
            packages.write_bytes(data)
            release = dist / 'Release'
            release.write_text(
                f'Suite: {suite}\nCodename: {suite}\nDate: {format_datetime(now)}\n'
                f'Valid-Until: {format_datetime(now + timedelta(days=1))}\n'
                'Architectures: amd64\nComponents: main\nSHA256:\n'
                f' {hashlib.sha256(data).hexdigest()} {len(data)} main/binary-amd64/Packages\n')

            rpm_dir = self.root / f'rpm-{suite}' / 'repodata'
            rpm_dir.mkdir(parents=True)
            rpm_index = rpm_dir / 'repomd.xml'
            rpm_index.write_text(f'<repomd xmlns="http://linux.duke.edu/metadata/repo"><repo>{suite}</repo></repomd>')
            signed = dist / 'InRelease'
            signature = rpm_index.with_name('repomd.xml.asc')
            for issuer in (suite, other):
                with self.subTest(suite=suite, issuer=issuer):
                    signer = rings[issuer][2] + '!'
                    self.run_checked(*self.gpg, '--yes', '--local-user', signer, '--output', signed,
                                     '--clearsign', release)
                    self.run_checked(*self.gpg, '--yes', '--local-user', signer, '--output', signature,
                                     '--armor', '--detach-sign', rpm_index)
                    with patch.object(channel, 'channel_keys', side_effect=rings.__getitem__):
                        if issuer == suite:
                            channel.public_release(suite, signed=signed.read_bytes())
                            self.assertEqual(rpm.metadata(rpm_dir.parent, suite, None), {})
                        else:
                            with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                                channel.public_release(suite, signed=signed.read_bytes())
                            with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                                rpm.metadata(rpm_dir.parent, suite, None)
                    if has_apt:
                        work = self.root / f'apt-{suite}-{issuer}'
                        lists = work / 'lists'
                        (lists / 'partial').mkdir(parents=True)
                        source, status = work / 'archive.list', work / 'status'
                        source.write_text(f'deb [arch=amd64 signed-by={rings[suite][0]}] file:{repository} {suite} main\n')
                        status.touch()
                        opts = [value for option in (
                            f'APT::Sandbox::User={pwd.getpwuid(os.getuid()).pw_name}', 'APT::Architecture=amd64',
                            'APT::Update::Error-Mode=any',
                            f'Dir::Etc::sourcelist={source}', 'Dir::Etc::sourceparts=-',
                            f'Dir::State::lists={lists}', f'Dir::State::status={status}',
                            'Dir::Cache::pkgcache=', 'Dir::Cache::srcpkgcache=') for value in ('-o', option)]
                        result = subprocess.run(['apt-get', *opts, 'update'], capture_output=True, text=True)
                        self.assertEqual(result.returncode == 0, issuer == suite, result.stderr)
                    else:
                        result = self.verify(rings[suite][0], signed)
                        self.assertEqual(result.returncode == 0, issuer == suite, result.stderr)

    def test_current_ci_signer_refuses_a_bundle_with_two_signing_subkeys(self):
        secret = self.run_checked(*self.gpg, '--armor', '--export-secret-subkeys', self.primary).decode()
        env = dict(os.environ, APT_SIGNING_KEY=secret, APT_SIGNING_PASSPHRASE=self.passphrase)
        result = subprocess.run([sys.executable, str(SIGNER), str(self.root / 'unused.deb'),
                                 str(self.root / 'unused-repository'),
                                 '--primary-fingerprint', self.primary,
                                 '--signing-fingerprint', self.new_signer],
                                env=env, capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('CI keyring must contain only the selected signing subkey', result.stderr)
        self.assertFalse((self.root / 'unused-repository').exists())


if __name__ == '__main__':
    unittest.main()
