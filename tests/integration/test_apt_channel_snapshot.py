#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise APT snapshot retention and suite isolation with synthetic packages."""

import hashlib
import importlib.util
import json
import os
import runpy
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


NATIVE = Path(__file__).resolve().parents[2] / 'packaging/native'
SPEC = importlib.util.spec_from_file_location('apt_test_snapshot', NATIVE / 'apt-test-snapshot.py')
snapshot = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(snapshot)
SIGN_FIXTURE = os.getenv('PXE_APT_CHANNEL_SIGN_FIXTURE') == '1'
EXCHANGE_VERSION = (NATIVE.parent / 'ci/apt-exchange-version.txt').read_text().strip()
sys.path.insert(0, str(NATIVE.parent / 'ci'))
import apt_channel as channel
import apt_channel_publish as publication
import apt_stable_channel as stable_channel


def run(*arguments, **kwargs):
    result = subprocess.run(arguments, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **kwargs)
    if result.returncode:
        raise RuntimeError(result.stderr.decode(errors='replace'))
    return result.stdout


def build_packages(destination, version, sequence, *, exchange=False):
    destination.mkdir()
    assets = {}
    with tempfile.TemporaryDirectory() as temporary:
        names = snapshot.PACKAGE_SETS[3 if exchange else 1]
        for key, name in names.items():
            arch = key.split('-')[-1]
            directory = Path(temporary) / key
            (directory / 'DEBIAN').mkdir(parents=True)
            control = (f'Package: {name}\nVersion: {version}\nArchitecture: {arch}\n'
                       'Maintainer: Fixture <fixture@example.invalid>\nDescription: Synthetic APT data\n')
            if exchange and key.startswith('transition-'):
                control += f'Section: oldlibs\nPre-Depends: {name.replace("pxe-tools", "twt-deploy")} (>= {version})\n'
            elif exchange and key != 'keyring-all':
                replaced = name.replace('twt-deploy', 'pxe-tools')
                control += f'Breaks: {replaced} (<< {EXCHANGE_VERSION})\nReplaces: {replaced} (<< {EXCHANGE_VERSION})\n'
                if arch == 'all':
                    control += f'Depends: twt-deploy (>= {version}), twt-deploy (<< 0.2~), ansible-core\n'
            elif not exchange and arch == 'all':
                control += 'Depends: pxe-tools (>= 0.1.0~beta1), pxe-tools (<< 0.2~), ansible-core\n'
            (directory / 'DEBIAN/control').write_text(control)
            asset = destination / f'{name}_{version.replace("~", "-")}_{arch}.deb'
            run('dpkg-deb', '--build', '--root-owner-group', directory, asset)
            assets[key] = {'asset': asset.name, 'sha256': snapshot.static.digest(asset), 'size': asset.stat().st_size}
    return {'schema': 3 if exchange else 1, 'repository': channel.REPOSITORY, 'source_commit': f'{sequence:040x}',
            'sequence': sequence, 'application_run_id': sequence + 10, 'build_run_id': sequence + 20,
            'version': version, 'stable_version': '0.1.0~beta1', 'numbered': '+git.' not in version,
            'packages': assets}


def stable_arguments(manifest, test_root, manifest_path):
    assets = manifest['packages']
    packages = [test_root / snapshot.POOL / f'pxe-tools-{assets[arch]["sha256"]}.deb'
                for arch in ('amd64', 'arm64', 'all')]
    return packages[0], (
        '--arm64-package', packages[1], '--ansible-package', packages[2],
        '--source-commit', manifest['source_commit'], '--build-run-id', str(manifest['build_run_id']),
        '--approved-package-sha256', assets['amd64']['sha256'],
        '--approved-arm64-sha256', assets['arm64']['sha256'],
        '--approved-ansible-sha256', assets['all']['sha256'], '--channel-manifest', manifest_path,
    )


class StableArchiveCleanup(unittest.TestCase):
    def setUp(self):
        self.cleanup = runpy.run_path(str(NATIVE.parent / 'ci/prune-stable-archives.py'))
        self.assets = [self.asset(f'snapshot-{run}-1.tar.gz', run) for run in (12, 9, 8, 11, 7, 10)]
        self.assets += [
            self.asset(f'test-snapshot-13-1-initial-{"b" * 64}-build-13.tar.gz', 13),
            self.asset('aborted-snapshot-14-1.tar.gz', 14),
        ]

    @staticmethod
    def asset(name, identifier):
        return {'name': name, 'id': identifier, 'size': 100, 'state': 'uploaded',
                'created_at': '2027-01-01T00:00:00Z', 'digest': f'sha256:{"a" * 64}'}

    def test_only_old_stable_archives_can_be_retired(self):
        kept, retired = self.cleanup['plan'](self.assets)
        self.assertEqual([item['id'] for item in kept], [12, 11, 10, 9, 8])
        self.assertEqual([item['id'] for item in retired], [7])

    def test_refuses_ambiguous_inventory_and_changed_release(self):
        with self.assertRaisesRegex(ValueError, 'inconnu'):
            self.cleanup['plan']([*self.assets, self.asset('other.tar.gz', 15)])
        with self.assertRaisesRegex(ValueError, 'ambiguës'):
            self.cleanup['plan']([*self.assets, self.assets[0]])
        with (patch.object(publication, 'snapshot_tag', return_value='apt-snapshots'),
              patch.object(publication, 'archive_assets', return_value=self.assets[:-1]),
              patch.object(subprocess, 'run') as command):
            with self.assertRaisesRegex(ValueError, 'a changé'):
                self.cleanup['remove_assets']('apt-snapshots', self.assets, [self.assets[4]], b'served')
        command.assert_not_called()

    def test_delete_requires_interactive_confirmation(self):
        with (patch.object(sys, 'argv', ['prune-stable-archives.py', '--delete']),
              patch.object(sys.stdin, 'isatty', return_value=False),
              patch.object(publication, 'archive_assets') as inventory):
            with self.assertRaisesRegex(ValueError, 'terminal interactif'):
                self.cleanup['main']()
        inventory.assert_not_called()


class TestSnapshot(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='pxe-test-channel-fixture-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def candidate(self, sequence, version, previous=None, *, exchange=False):
        packages = self.root / f'packages-{sequence}'
        manifest = build_packages(packages, version, sequence, exchange=exchange)
        proof = self.root / f'{sequence}.json'
        proof.write_text(json.dumps(manifest))
        notes = None
        if manifest['numbered']:
            notes = self.root / 'notes'
            notes.mkdir(exist_ok=True)
            names = snapshot.PACKAGE_SETS[3 if exchange else 1]
            for name in set(names.values()) - {'twt-deploy-archive-keyring'}:
                (notes / f'{name}_{version}_changelog').write_text(
                    f'{name} ({version}) stable; urgency=medium\n\n  * Synthetic note.\n')
        output = self.root / f'snapshot-{sequence}'
        snapshot.stage_snapshot(output, previous, proof, packages, notes)
        return output, manifest, proof

    def test_promoted_exchange_keeps_all_seven_artifacts_and_prior_test_indexes(self):
        previous, _, _ = self.candidate(1, '0.1.0~beta72')
        version = EXCHANGE_VERSION
        test, manifest, proof = self.candidate(2, version, previous, exchange=True)
        stable = self.root / 'stable-exchange'
        package, arguments = stable_arguments(manifest, test, proof)
        transition = []
        for key in ('transition-amd64', 'transition-arm64', 'transition-all'):
            digest = manifest['packages'][key]['sha256']
            transition.extend(('--transition-package', test / snapshot.POOL / f'pxe-tools-{digest}.deb', digest))
        keyring = manifest['packages']['keyring-all']['sha256']
        with self.assertRaisesRegex(RuntimeError, 'manifest'):
            run('python3', NATIVE / 'build-apt-release-candidate.py', package, stable, '--unsigned',
                *arguments, *transition, '--channel-changelogs', self.root / 'notes')
        run('python3', NATIVE / 'build-apt-release-candidate.py', package, stable, '--unsigned',
            *arguments, *transition, '--keyring-package', test / snapshot.POOL / f'pxe-tools-{keyring}.deb',
            keyring, '--channel-changelogs', self.root / 'notes')
        files = snapshot.static.inventory(stable, 'stable')
        snapshot.static.validate_release(stable, files, 'stable')
        self.assertEqual(len([path for path in files if path.endswith('.deb')]), 7)
        for arch in ('amd64', 'arm64'):
            test_index = snapshot.DIST / 'main' / f'binary-{arch}' / 'Packages'
            previous_digest = snapshot.static.digest(previous / test_index, 'sha512')
            self.assertTrue((test / test_index.parent / 'by-hash/SHA512' / previous_digest).is_file())
            stable_index = stable / 'dists/stable/main' / f'binary-{arch}' / 'Packages'
            indexed = {fields['Package']: fields['Architecture']
                       for _, fields in snapshot.paragraphs(stable_index.read_bytes())}
            self.assertEqual(indexed, {'pxe-tools': arch, 'twt-deploy': arch,
                                       'pxe-tools-ansible': 'all', 'twt-deploy-ansible': 'all',
                                       'twt-deploy-archive-keyring': 'all'})

    def test_retention_uses_commit_order_and_keeps_referenced_previous_index(self):
        previous = None
        for number in [1, 2, 4, 3, 5, 6, 7, 8, 9]:
            output, _, _ = self.candidate(number, f'0.1.0~beta1+git.{number}.aca', previous)
            if number == 2:
                index = snapshot.DIST / 'main/binary-amd64/Packages.gz'
                checksum = snapshot.static.digest(previous / index, 'sha512')
                self.assertEqual((output / index.parent / 'by-hash/SHA512' / checksum).read_bytes(),
                                 (previous / index).read_bytes())
            previous = output
        proof = json.loads((output / snapshot.MANIFEST).read_bytes())
        self.assertEqual([entry['sequence'] for entry in proof], list(range(9, 1, -1)))
        self.assertEqual(len(list((output / snapshot.POOL).glob('*.deb'))), 24)
        for arch in ('amd64', 'arm64'):
            index = output / snapshot.DIST / 'main' / f'binary-{arch}'
            stanzas = list(snapshot.paragraphs((index / 'Packages').read_bytes()))
            self.assertEqual(len(stanzas), 16)
            self.assertEqual({fields['Architecture'] for _, fields in stanzas}, {arch, 'all'})
            for algorithm in ('SHA256', 'SHA512'):
                self.assertLessEqual(len(list((index / 'by-hash' / algorithm).iterdir())), snapshot.KEEP_HASHES)
        renewed = self.root / 'renewed'
        snapshot.stage_snapshot(renewed, previous=output)
        self.assertEqual((renewed / snapshot.MANIFEST).read_bytes(), (output / snapshot.MANIFEST).read_bytes())
        self.assertEqual({path.name for path in (renewed / snapshot.POOL).glob('*.deb')},
                         {path.name for path in (output / snapshot.POOL).glob('*.deb')})

    def test_version_cannot_change_provenance(self):
        version = '0.1.0~beta2'
        previous, _, _ = self.candidate(1, version)
        with self.assertRaisesRegex(ValueError, 'different provenance'):
            self.candidate(2, version, previous)
        (previous / snapshot.MANIFEST).write_text('[]')
        with self.assertRaisesRegex(ValueError, 'snapshot object manifest'):
            snapshot.stage_snapshot(self.root / 'bad-renewal', previous=previous)

    def test_unsigned_stable_promotion_and_renewal_use_same_packages(self):
        # A tracked version exercises replacement of just that changelog in the local history.
        test, manifest, proof = self.candidate(1, '0.1.0~beta71')
        amd64, stable = stable_arguments(manifest, test, proof)
        notes = self.root / 'notes'
        for previous, name in ((None, 'stable'), ('stable', 'renewed')):
            output = self.root / name
            args = ('--previous', self.root / previous) if previous else ()
            run('python3', NATIVE / 'build-apt-release-candidate.py', amd64, output,
                '--unsigned', *stable, '--channel-changelogs', notes, *args)
            files = snapshot.static.inventory(output, 'stable')
            snapshot.static.validate_release(output, files, 'stable')
            self.assertEqual((output / 'stable-provenance.json').read_bytes(), proof.read_bytes())
            self.assertNotIn('dists/stable/InRelease', files)
            self.assertNotIn(b'X-PXE-Previous-InRelease-SHA256:', (output / 'dists/stable/Release').read_bytes())
            for architecture, asset in manifest['packages'].items():
                filename = f'pxe-tools-{asset["sha256"]}.deb'
                stable_deb = output / 'pool/main/p/pxe-tools' / filename
                self.assertEqual(stable_deb.read_bytes(), (test / snapshot.POOL / filename).read_bytes())
                package = snapshot.PACKAGE_SETS[1][architecture]
                note = f'{package}_{manifest["version"]}_changelog'
                self.assertEqual((output / 'changelogs/main/p' / package / note).read_bytes(),
                                 (notes / note).read_bytes())
                self.assertEqual(stable_deb.with_suffix('.changelog').read_bytes(), (notes / note).read_bytes())
            other = 'pxe-tools_0.1.0~beta70_changelog'
            self.assertEqual((output / 'changelogs/main/p/pxe-tools' / other).read_bytes(),
                             (NATIVE.parent / 'changelogs' / other).read_bytes())

        rejected = self.root / 'rejected'
        (notes / 'pxe-tools_0.1.0~beta71_changelog').write_text('Wrong version')
        with self.assertRaisesRegex(RuntimeError, 'invalid verified Test changelog'):
            run('python3', NATIVE / 'build-apt-release-candidate.py', amd64, rejected,
                '--unsigned', *stable, '--channel-changelogs', notes)
        self.assertFalse(rejected.exists())

    def test_retirement_requires_identical_bytes_in_the_versioned_github_release(self):
        previous, candidate = self.root / 'before', self.root / 'after'
        data = b'fixture Stable package'
        package = previous / channel.pool_path('stable', hashlib.sha256(data).hexdigest())
        package.parent.mkdir(parents=True)
        package.write_bytes(data)
        candidate.mkdir()

        def metadata(*args):
            if args[0] == 'dpkg-deb':
                return b'pxe-tools 0.1.0~beta7 amd64'
            return subprocess.check_output(args)

        def download(args, **kwargs):
            if args[0] != 'curl':
                return original_run(args, **kwargs)
            self.assertTrue(args[-1].endswith('/v0.1.0-beta7/pxe-tools_0.1.0-beta7_amd64.deb'))
            Path(args[args.index('--output') + 1]).write_bytes(response)
            return subprocess.CompletedProcess(args, 0)

        original_run = subprocess.run
        with patch.object(channel, 'command', side_effect=metadata), patch.object(subprocess, 'run', side_effect=download):
            response = data
            stable_channel.verify_retired_packages(previous, candidate)
            response = bytes(len(data))
            with self.assertRaisesRegex(ValueError, 'missing or different GitHub packages'):
                stable_channel.verify_retired_packages(previous, candidate)

    def test_stable_retention_ranks_versions_and_drains_expired_by_hash_indexes(self):
        previous = None
        first = None
        for number in (7, 8, 9, 10, 11, 12):
            version = f'0.1.0~beta{number}'
            test, manifest, proof = self.candidate(number, version)
            amd64, stable = stable_arguments(manifest, test, proof)
            output = self.root / f'stable-{number}'
            args = ('--previous', previous) if previous else ()
            run('python3', NATIVE / 'build-apt-release-candidate.py', amd64, output,
                '--unsigned', *stable, '--channel-changelogs', self.root / 'notes', *args)
            # Expire the unsigned fixture before simulating the next publication.
            release = output / 'dists/stable/Release'
            lines = release.read_text().splitlines()
            release.write_text('\n'.join('Valid-Until: Sat, 01 Jan 2000 00:00:00 GMT'
                                         if line.startswith('Valid-Until: ') else line for line in lines) + '\n')
            if first is None:
                first = output
            previous = output

        index = Path('dists/stable/main/binary-amd64/Packages')
        oldest_hash = snapshot.static.digest(first / index, 'sha512')
        by_hash = index.parent / 'by-hash/SHA512' / oldest_hash
        for architecture in ('amd64', 'arm64'):
            data = (output / f'dists/stable/main/binary-{architecture}/Packages').read_bytes()
            stanzas = list(channel.PROOF['package_stanzas'](data))
            self.assertEqual(len(stanzas), 10)
            self.assertEqual({row['Version'] for row in stanzas}, {f'0.1.0~beta{i}' for i in range(8, 13)})
        self.assertEqual(len(list((output / 'pool').rglob('*.deb'))), 15)
        self.assertFalse((output / by_hash).exists())
        snapshot.static.validate_release(output, snapshot.static.inventory(output, 'stable'),
                                         'stable', allow_expired=True)

    def test_stable_retention_preserves_packages_and_by_hash_for_active_indexes(self):
        previous = None
        for number in range(7, 13):
            test, manifest, proof = self.candidate(number, f'0.1.0~beta{number}')
            amd64, stable = stable_arguments(manifest, test, proof)
            output = self.root / f'active-stable-{number}'
            args = ('--previous', previous) if previous else ()
            run('python3', NATIVE / 'build-apt-release-candidate.py', amd64, output,
                '--unsigned', *stable, '--channel-changelogs', self.root / 'notes', *args)
            if previous is None:
                oldest = manifest['packages']['amd64']['sha256']
            previous = output

        index = Path('dists/stable/main/binary-amd64/Packages')
        previous_index = self.root / 'active-stable-11' / index
        digest = snapshot.static.digest(previous_index, 'sha512')
        immutable = output / index.parent / 'by-hash/SHA512' / digest
        self.assertEqual(immutable.read_bytes(), previous_index.read_bytes())
        self.assertTrue((output / channel.pool_path('stable', oldest)).is_file())
        self.assertNotIn(b'Version: 0.1.0~beta7\n', (output / index).read_bytes())

    @unittest.skipUnless(os.getenv('PXE_APT_DRY_BUILD') and os.getenv('PXE_APT_DRY_ASSETS'),
                         'requires the PR build bundle and Worker output')
    def test_stage_the_exact_pr_build_as_unsigned_worker_assets(self):
        packages = Path(os.environ['PXE_APT_DRY_BUILD'])
        proof = packages / 'manifest.json'
        manifest = json.loads(proof.read_bytes())
        test = self.root / 'pr-test'
        notes = NATIVE.parent / 'changelogs' if manifest['numbered'] else None
        snapshot.stage_snapshot(test, manifest=proof, packages=packages, changelogs=notes)

        stable_test, stable_manifest, stable_proof = self.candidate(1, '0.1.0~beta2')
        amd64, stable = stable_arguments(stable_manifest, stable_test, stable_proof)
        stable_root = self.root / 'stable'
        run('python3', NATIVE / 'build-apt-release-candidate.py', amd64, stable_root, '--unsigned', *stable)
        output = Path(os.environ['PXE_APT_DRY_ASSETS'])
        run('python3', NATIVE / 'prepare-static-apt.py', stable_root, output, '--test-snapshot', test, '--unsigned')
        self.assertFalse(any(output.glob('apt/dists/*/InRelease')))
        for path in stable_root.rglob('*'):
            if path.is_file():
                self.assertEqual(path.read_bytes(), (output / 'apt' / path.relative_to(stable_root)).read_bytes())
        for asset in manifest['packages'].values():
            path = output / 'apt' / snapshot.POOL / f'pxe-tools-{asset["sha256"]}.deb'
            self.assertEqual(snapshot.static.digest(path), asset['sha256'])

    @unittest.skipUnless(SIGN_FIXTURE, 'enable the independent disposable signing fixture')
    def test_signed_test_assembly_preserves_all_stable_assets(self):
        test, manifest, proof = self.candidate(1, '0.1.0~beta2')
        home = self.root / 'gnupg'
        home.mkdir(mode=0o700)
        self.addCleanup(subprocess.run, ['gpgconf', '--homedir', home, '--kill', 'gpg-agent'],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        gpg = ('gpg', '--homedir', home, '--batch', '--pinentry-mode', 'loopback', '--passphrase', 'fixture')
        run(*gpg, '--quick-generate-key', 'Fixture <fixture@example.invalid>', 'ed25519', 'cert', '1d')

        def fingerprints():
            return [line.split(':')[9] for line in run(*gpg, '--with-colons', '--list-secret-keys').decode().splitlines()
                    if line.startswith('fpr:')]

        primary = fingerprints()[0]
        run(*gpg, '--quick-add-key', primary, 'ed25519', 'sign', '1d')
        sub = fingerprints()[1]
        secret = run(*gpg, '--armor', '--export-secret-subkeys', sub + '!').decode('ascii')
        keyring = self.root / 'public.gpg'
        keyring.write_bytes(run(*gpg, '--export', primary))
        signer = ('python3', NATIVE / 'ci-sign-apt-candidate.py',
                  '--primary-fingerprint', primary, '--signing-fingerprint', sub)
        env = dict(os.environ, APT_SIGNING_KEY=secret, APT_SIGNING_PASSPHRASE='fixture')
        test_env = {key: value for key, value in os.environ.items() if not key.startswith('APT_SIGNING_')}
        test_env.update(APT_TEST_SIGNING_KEY=secret, APT_TEST_SIGNING_PASSPHRASE='fixture')
        run(*signer, '--test-snapshot', test, env=test_env)
        amd64, stable = stable_arguments(manifest, test, proof)
        stable_root = self.root / 'stable'
        run(*signer, amd64, stable_root, *stable, '--channel-changelogs', self.root / 'notes', env=env)
        renewed = self.root / 'stable-renewed'
        run(*signer, amd64, renewed, *stable, '--channel-changelogs', self.root / 'notes',
            '--previous', stable_root, env=env)
        digest = snapshot.static.digest(stable_root / 'dists/stable/InRelease')
        cleartext = self.root / 'stable-renewed-cleartext'
        run('gpgv', '--keyring', keyring, '--output', cleartext, renewed / 'dists/stable/InRelease')
        self.assertIn(f'X-PXE-Previous-InRelease-SHA256: {digest}\n', cleartext.read_text())

        for suite in ('stable', 'test'):
            directory = self.root / 'keys' / suite
            directory.mkdir(parents=True)
            (directory / 'archive.gpg').write_bytes(keyring.read_bytes())
            (directory / 'primary.txt').write_text(primary)
            (directory / 'signing.txt').write_text(sub)
        prepare = ('python3', NATIVE / 'prepare-static-apt.py', stable_root, '--keys', self.root / 'keys')
        stable_only = self.root / 'stable-only'
        combined = self.root / 'combined'
        run(*prepare, stable_only)
        run(*prepare, combined, '--test-snapshot', test)
        for path in (stable_only / 'apt').rglob('*'):
            if path.is_file():
                self.assertEqual(path.read_bytes(), (combined / path.relative_to(stable_only)).read_bytes())
        self.assertEqual((stable_only / 'twt-deploy-stable-archive-keyring.gpg').read_bytes(),
                         (combined / 'twt-deploy-stable-archive-keyring.gpg').read_bytes())
        self.assertEqual((test / snapshot.DIST / 'InRelease').read_bytes(),
                         (combined / 'apt' / snapshot.DIST / 'InRelease').read_bytes())

        sources = self.root / 'apt.list'
        sources.write_text(f'deb [signed-by={keyring}] file:{combined}/apt test main\n')
        (self.root / 'lists/partial').mkdir(parents=True)
        status = self.root / 'status'
        status.touch()
        apt_settings = [argument for option in (
            'APT::Sandbox::User=root', f'Dir::Etc::sourcelist={sources}', 'Dir::Etc::sourceparts=-',
            f'Dir::State::lists={self.root}/lists', f'Dir::State::status={status}',
            'Dir::Cache::pkgcache=', 'Dir::Cache::srcpkgcache=') for argument in ('-o', option)]
        run('apt-get', *apt_settings, 'update')
        policy = run('apt-cache', *apt_settings, 'policy', 'pxe-tools')
        self.assertIn(f'Candidate: {manifest["version"]}'.encode('ascii'), policy)

    @unittest.skipUnless(SIGN_FIXTURE, 'enable the independent disposable signing fixture')
    def test_primary_rotation_reads_published_snapshots_and_signs_with_active_key(self):
        test, manifest, proof = self.candidate(2, '0.1.0~beta3')
        initial, initial_manifest, initial_proof = self.candidate(1, '0.1.0~beta2')
        home = self.root / 'gnupg'
        home.mkdir(mode=0o700)
        self.addCleanup(subprocess.run, ['gpgconf', '--homedir', home, '--kill', 'gpg-agent'],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        gpg = ('gpg', '--homedir', home, '--batch', '--pinentry-mode', 'loopback', '--passphrase', 'fixture')
        native = self.root / 'native'
        ci = self.root / 'ci'
        native.mkdir()
        ci.mkdir()
        for name in ('ci-sign-apt-candidate.py', 'build-apt-release-candidate.py', 'build-local-apt-repository.py',
                     'apt-test-snapshot.py', 'prepare-static-apt.py', 'build-archive-keyring.py', 'apt_stable_retention.py'):
            shutil.copyfile(NATIVE / name, native / name)
        for name in ('apt-proof.py', 'apt_channel.py', 'apt-exchange-version.txt'):
            shutil.copyfile(NATIVE.parent / 'ci' / name, ci / name)

        identities = {}
        for name in ('active', 'previous', 'foreign'):
            uid = f'{name}@example.invalid'
            run(*gpg, '--quick-generate-key', uid, 'ed25519', 'cert', '1d')
            primary = next(row.split(':')[9] for row in run(
                *gpg, '--with-colons', '--list-keys', uid).decode().splitlines() if row.startswith('fpr:'))
            run(*gpg, '--quick-add-key', primary, 'ed25519', 'sign', '1d')
            _, sub = [row.split(':')[9] for row in run(
                *gpg, '--with-colons', '--list-keys', uid).decode().splitlines() if row.startswith('fpr:')]
            identities[name] = primary, sub
            if name != 'foreign':
                for suite in ('stable', 'test'):
                    directory = ci / 'keys' / suite
                    if name == 'previous':
                        directory /= 'previous'
                    directory.mkdir(parents=True)
                    (directory / 'archive.gpg').write_bytes(run(*gpg, '--export', primary))
                    (directory / 'primary.txt').write_text(primary + '\n')
                    (directory / 'signing.txt').write_text(sub + '\n')

        def signer_env(name, suite):
            prefix = 'APT_TEST_SIGNING' if suite == 'test' else 'APT_SIGNING'
            sub = identities[name][1]
            return dict(os.environ, **{f'{prefix}_KEY': run(
                *gpg, '--armor', '--export-secret-subkeys', sub + '!').decode('ascii'),
                f'{prefix}_PASSPHRASE': 'fixture'})

        def keys(suite):
            return channel.PROOF['channel_keys'](suite, ci / 'keys')

        def files(root):
            return {path.relative_to(root): path.read_bytes() for path in root.rglob('*') if path.is_file()}

        signer = ('python3', native / 'ci-sign-apt-candidate.py')
        primary, sub = identities['previous']
        old_signer = (*signer, '--primary-fingerprint', primary, '--signing-fingerprint', sub)
        run(*old_signer, '--test-snapshot', test, env=signer_env('previous', 'test'))
        amd64, stable = stable_arguments(initial_manifest, initial, initial_proof)
        stable_root = self.root / 'stable'
        notes = self.root / 'notes'
        shutil.copytree(notes, self.root / 'changelogs')
        run(*old_signer, amd64, stable_root, *stable, '--channel-changelogs', notes,
            env=signer_env('previous', 'stable'))
        published = {'stable': stable_root, 'test': test}

        def fetch(relative, _limit, _destination=None, *, origin=channel.ORIGIN):
            if origin != channel.ORIGIN:
                return None
            suite = relative.split('/')[1]
            return (published[suite] / relative).read_bytes()

        def download(asset, destination, *, limit=publication.STABLE_ARCHIVE_LIMIT):
            expected = (publication.TEST_ARCHIVE_LIMIT if asset['suite'] == 'test'
                        else publication.STABLE_ARCHIVE_LIMIT)
            self.assertEqual(limit, expected)
            return shutil.copytree(published[asset['suite']], destination / 'snapshot')

        digest = channel.file_hash(test / snapshot.DIST / 'InRelease')
        archives = [{'name': 'snapshot-150-1.tar.gz', 'suite': 'stable', 'id': 150},
                    {'name': f'test-snapshot-151-1-initial-{digest}-renew.tar.gz', 'suite': 'test', 'id': 151}]
        work = self.root / 'test-plan'
        work.mkdir()
        combined = self.root / 'combined'
        tip = '1' * 40
        with (patch.object(channel, 'channel_keys', side_effect=keys),
              patch.object(channel, 'fetch', side_effect=fetch),
              patch.object(publication, 'NATIVE', native),
              patch.object(publication, 'archive_assets', return_value=archives),
              patch.object(publication, 'download_snapshot', side_effect=download),
              patch.object(publication, 'stable_snapshot',
                           side_effect=lambda destination: stable_channel.latest_stable(destination)[0]),
              patch.object(channel, 'verify_source'),
              patch.object(channel, 'release_notes', side_effect=lambda _, version: {
                  path.name: path.read_bytes() for path in notes.glob(f'*_{version}_changelog')}),
              patch.dict(os.environ, GITHUB_RUN_ID='152')):
            for suite, root in published.items():
                release = root / 'dists' / suite / 'Release'
                foreign = self.root / f'foreign-{suite}'
                run(*gpg, '--local-user', identities['foreign'][1] + '!',
                    '--output', foreign, '--clearsign', release)
                foreign_tree = shutil.copytree(root, self.root / f'foreign-tree-{suite}')
                shutil.copyfile(foreign, publication.signature_path(foreign_tree, suite))
                self.assertEqual(channel.public_release(suite).encode(), release.read_bytes())
                publication.validate_tree(root, suite, previous=True)
                with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                    channel.public_release(suite, signed=foreign.read_bytes())
                with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                    publication.validate_tree(foreign_tree, suite, previous=True)
                previous = ci / 'keys' / suite / 'previous'
                offline = previous.rename(previous.with_name('offline'))
                try:
                    for signed in (None, foreign.read_bytes()):
                        with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                            channel.public_release(suite, signed=signed)
                    for tree in (root, foreign_tree):
                        with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                            publication.validate_tree(tree, suite, previous=True)
                finally:
                    offline.rename(previous)

            status, preserved, candidate = publication.test_plan(work, tip, None, None)
            self.assertEqual(status, 'sign')
            run(*signer, '--test-snapshot', candidate, env=signer_env('active', 'test'))
            publication.stage_assets(preserved, candidate, combined, {}, replaced='test')
            with patch.object(sys, 'argv', ['apt_channel_publish.py', 'check-stable', str(preserved)]):
                publication.main()
            with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                publication.confirm_live(preserved, test, replaced='test', attempts=1)
            with self.assertRaisesRegex(ValueError, 'signature verification failed'):
                publication.confirm_live(preserved, test, replaced='stable', attempts=1)
            with patch.dict(published, test=candidate):
                publication.confirm_live(preserved, candidate, replaced='test', attempts=1)
            self.assertEqual({path: (combined / 'apt' / path).read_bytes() for path in files(stable_root)},
                             files(stable_root))

            promoted = self.root / 'promoted'
            amd64, stable = stable_arguments(manifest, test, proof)
            run(*signer, amd64, promoted, *stable, '--channel-changelogs', notes, '--previous', preserved,
                env=signer_env('active', 'stable'))
            promoted_assets = self.root / 'promoted-assets'
            publication.stage_assets(promoted, test, promoted_assets, {}, replaced='stable')
            with patch.dict(published, stable=promoted):
                publication.confirm_live(promoted, test, replaced='stable', attempts=1)
            self.assertEqual({path: (promoted_assets / 'apt' / path).read_bytes() for path in files(test)}, files(test))
            for path, data in files(stable_root).items():
                if 'pool' in path.parts or 'by-hash' in path.parts or 'changelogs' in path.parts:
                    self.assertEqual((promoted / path).read_bytes(), data)

            for current in (stable_root, promoted):
                with patch.dict(published, stable=current):
                    renewal = self.root / f'renewal-{current.name}'
                    renewal.mkdir()
                    previous, renewed = renewal / 'previous', renewal / 'candidate'
                    self.assertFalse(stable_channel.recover_renewal(previous, renewed, tip))
                    stable_channel.renew_inputs(previous / 'snapshot', renewal, tip)
                    with patch.dict(os.environ, signer_env('active', 'stable')):
                        stable_channel.sign(renewal, previous / 'snapshot', renewed)
                    with patch.dict(published, stable=renewed):
                        publication.confirm_live(renewed, test, replaced='stable', attempts=1)
                    self.assertIn(f'X-PXE-Previous-InRelease-SHA256: {channel.file_hash(current / "dists/stable/InRelease")}\n',
                                  (renewed / 'dists/stable/Release').read_text())
                    kept = {path: data for path, data in files(current).items()
                            if path.name not in snapshot.static.RELEASE_FILES | {'stable-package-grace.json'}}
                    self.assertEqual({path: (renewed / path).read_bytes() for path in kept}, kept)

        package = self.root / 'keyring.deb'
        payload = self.root / 'keyring-payload'
        run('python3', native / 'build-archive-keyring.py', package, '--version', '0.1.0~beta3',
            '--maintainer', 'Fixture')
        run('dpkg-deb', '--extract', package, payload)
        expected = {f'twt-deploy-{suite}-archive-keyring.gpg': keys(suite)[0].read_bytes()
                    for suite in ('stable', 'test')}
        self.assertEqual({path.name: data for path, data in files(payload).items()}, expected)
        self.assertEqual({path.name: path.read_bytes() for path in combined.rglob('*.gpg')
                          if path.name != 'Release.gpg'}, expected)


if __name__ == '__main__':
    unittest.main()
