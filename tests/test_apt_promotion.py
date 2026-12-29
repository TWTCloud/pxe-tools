#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import call, patch


sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'packaging/ci'))
import apt_channel as channel
import apt_promotion as promotion
import apt_stable_channel as stable_channel


class PublicCacheTest(unittest.TestCase):
    relative = 'dists/stable/InRelease'

    def test_only_a_missing_public_file_is_retried(self):
        with (patch.object(promotion.time, 'monotonic', return_value=0),
              patch.object(promotion.time, 'sleep') as sleep,
              patch.object(channel, 'fetch', side_effect=[None, None, b'signed']) as fetch):
            self.assertEqual(promotion.fetch_after_publication(self.relative, 12, deadline=120), b'signed')
            self.assertEqual(sleep.call_args_list, [call(10), call(25)])
            self.assertEqual(fetch.call_args_list, [call(self.relative, 12, None, timeout=60)] * 3)
            sleep.reset_mock()
            fetch.reset_mock(side_effect=True)
            fetch.side_effect = ValueError('unexpected public response')
            with self.assertRaisesRegex(ValueError, 'unexpected public response'):
                promotion.fetch_after_publication(self.relative, 12, deadline=120)
            fetch.assert_called_once()
            sleep.assert_not_called()

    def test_a_persistent_404_names_the_file_and_respects_the_deadline(self):
        with (patch.object(promotion.time, 'monotonic', side_effect=[0, 0, 46, 56, 83, 108, 110]),
              patch.object(promotion.time, 'sleep') as sleep,
              patch.object(channel, 'fetch', return_value=None) as fetch):
            with self.assertRaisesRegex(ValueError, f'{self.relative} .*HTTP 404'):
                promotion.fetch_after_publication(self.relative, 12, deadline=120)
            self.assertEqual(sleep.call_args_list, [call(10), call(25)])
            self.assertEqual([attempt.kwargs['timeout'] for attempt in fetch.call_args_list], [60, 60, 12])

    def test_finish_verifies_the_signed_release_after_a_cache_miss(self):
        manifest = {}
        with (patch.object(promotion, 'preflight', return_value=(None, None, None, set())),
              patch.object(promotion, 'check_stable_release', side_effect=ValueError('bad signed release')),
              patch.object(channel, 'public_release', return_value='Release') as release,
              patch.object(channel, 'fetch', side_effect=[None, b'signed']),
              patch.object(promotion.time, 'sleep') as sleep,
              patch.object(promotion, 'write_api') as write):
            with self.assertRaisesRegex(ValueError, 'bad signed release'):
                promotion.finish(manifest, Path('packages'), Path('notes'))
        release.assert_called_once_with('stable', signed=b'signed')
        sleep.assert_called_once_with(10)
        write.assert_not_called()


class PromotionTest(unittest.TestCase):
    source = '1' * 40
    tip = '2' * 40
    previous = '0.1.0~beta71'
    version = '0.1.0~beta72'
    tag = 'v0.1.0-beta72'

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.build = self.root / 'build'
        self.build.mkdir()
        self.notes = {
            f'{name}_{self.version}_changelog': f'{name} ({self.version}) stable; urgency=medium\n\n  * Fixture.\n'.encode()
            for name in set(channel.PACKAGE_NAMES.values())
        }
        for arch, name in channel.PACKAGE_NAMES.items():
            fixture = self.root / arch
            (fixture / 'DEBIAN').mkdir(parents=True)
            control = (
                f'Package: {name}\nVersion: {self.version}\nArchitecture: {arch}\n'
                'Maintainer: Fixture <fixture@example.invalid>\nDescription: Synthetic promotion fixture\n'
            )
            if arch == 'all':
                control += 'Depends: pxe-tools (>= 0.1.0~beta1), pxe-tools (<< 0.2~), ansible-core\n'
            (fixture / 'DEBIAN/control').write_text(control)
            subprocess.run(['dpkg-deb', '--build', '--root-owner-group', fixture,
                            self.build / channel.asset_name(self.version, arch)],
                           check=True, stdout=subprocess.DEVNULL)
        self.manifest = channel.write_manifest({
            'schema': 1, 'repository': channel.REPOSITORY, 'source_commit': self.source, 'sequence': 300,
            'application_run_id': 123, 'build_run_id': 124, 'stable_version': self.previous,
            'version': self.version, 'numbered': True,
        }, self.build)
        self.public = {'dists/stable/InRelease': b'signed Stable fixture'}
        self.test = self.release('test')
        self.stable = self.release('stable')
        self.prior_stable = f'X-PXE-Package-Version: {self.previous}\n'
        self.changelogs = self.root / 'notes'
        self.changelogs.mkdir()
        for name, data in self.notes.items():
            (self.changelogs / name).write_bytes(data)

    def release(self, suite):
        packages = self.manifest['packages']
        sections = {'sha256': [], 'sha512': []}
        for arch in ('amd64', 'arm64'):
            prefix = f'main/binary-{arch}'
            stanzas = []
            for architecture in (arch, 'all'):
                metadata = packages[architecture]
                relative = channel.pool_path(suite, metadata['sha256'])
                self.public[relative] = (self.build / metadata['asset']).read_bytes()
                stanzas.append(
                    f'Package: {channel.PACKAGE_NAMES[architecture]}\nVersion: {self.version}\n'
                    f'Architecture: {architecture}\nFilename: {relative}\n'
                    f'Size: {metadata["size"]}\nSHA256: {metadata["sha256"]}\n'
                )
            data = '\n'.join(stanzas).encode()
            sha512 = hashlib.sha512(data).hexdigest()
            self.public[f'dists/{suite}/{prefix}/by-hash/SHA512/{sha512}'] = data
            for algorithm in sections:
                digest = hashlib.new(algorithm, data).hexdigest()
                sections[algorithm].append(f' {digest} {len(data)} {prefix}/Packages\n')
        metadata = (
            'Architectures: amd64 arm64\nAcquire-By-Hash: yes\n'
            f'X-PXE-Package-Version: {self.version}\nX-PXE-Source-Commit: {self.source}\n'
            'X-PXE-Build-Run: 124\n'
            f'X-PXE-Package-SHA256: {packages["amd64"]["sha256"]}\n'
            f'X-PXE-Arm64-SHA256: {packages["arm64"]["sha256"]}\n'
            f'X-PXE-Ansible-Version: {self.version}\nX-PXE-Ansible-SHA256: {packages["all"]["sha256"]}\n'
        )
        if suite == 'test':
            provenance = json.dumps([self.manifest]).encode()
            self.public['test/provenance.json'] = provenance
            metadata += f'X-PXE-Test-Provenance-SHA256: {hashlib.sha256(provenance).hexdigest()}\n'
        return metadata + ''.join(algorithm.upper() + ':\n' + ''.join(rows) for algorithm, rows in sections.items())

    def fetch(self, relative, limit, destination=None, *, timeout=None):
        data = self.public.get(relative)
        if data is None:
            return None
        self.assertLessEqual(len(data), limit)
        if destination is None:
            return data
        destination.write_bytes(data)
        return destination

    def copy_build(self, _run_id, directory, _tip, *, expected_source):
        self.assertEqual(expected_source, self.source)
        shutil.copytree(self.build, directory)
        return self.manifest

    def prepare(self, stable, stable_tree=None):
        work = self.root / 'work'
        work.mkdir()
        with (patch.object(channel, 'require_distinct_keys'),
              patch.object(channel, 'public_release', side_effect={'stable': stable, 'test': self.test}.__getitem__),
              patch.object(channel, 'fetch', side_effect=self.fetch),
              patch.object(channel, 'release_notes', return_value=self.notes),
              patch.object(channel, 'download_build', side_effect=self.copy_build) as download,
              patch.object(channel, 'verify_source') as verify,
              patch.object(promotion, 'preflight') as preflight):
            manifest, packages, notes, already_public = promotion.prepare(
                self.version, work, stable_tree or self.root, self.tip
            )
        self.assertEqual(manifest, self.manifest)
        for package in self.manifest['packages'].values():
            filename = package['asset']
            self.assertEqual((packages / filename).read_bytes(), (self.build / filename).read_bytes())
        self.assertEqual({path.name: path.read_bytes() for path in notes.iterdir()}, self.notes)
        self.assertEqual(json.loads((work / 'manifest.json').read_text()), self.manifest)
        preflight.assert_called_once_with(manifest, packages, notes)
        return already_public, download, verify

    def test_prepare_uses_exact_public_test_bytes(self):
        already_public, download, _ = self.prepare(self.prior_stable)
        self.assertFalse(already_public)
        download.assert_called_once_with(124, self.root / 'work/build', self.tip, expected_source=self.source)

    def test_retry_uses_the_authenticated_stable_receipt(self):
        tree = self.root / 'previous'
        (tree / 'dists/stable').mkdir(parents=True)
        (tree / 'dists/stable/Release').write_text(self.stable)
        (tree / 'stable-provenance.json').write_text(json.dumps(self.manifest))
        already_public, download, verify = self.prepare(self.stable, tree)
        self.assertTrue(already_public)
        download.assert_not_called()
        verify.assert_called_once_with(self.manifest, self.tip)

    def test_rejects_provenance_index_and_package_mismatches(self):
        with patch.object(channel, 'fetch', side_effect=self.fetch):
            original = self.public['test/provenance.json']
            self.public['test/provenance.json'] = b'[]'
            with self.assertRaisesRegex(ValueError, 'provenance differs'):
                promotion.test_manifest(self.test, self.version)
            self.public['test/provenance.json'] = original

            index = next(path for path in self.public if path.startswith('dists/test/main/binary-amd64'))
            original = self.public[index]
            self.public[index] = b'!' + original[1:]
            with self.assertRaisesRegex(ValueError, 'index differs'):
                promotion.test_packages(self.test, self.manifest, self.build, self.root / 'packages')
            self.public[index] = original
            with self.assertRaisesRegex(ValueError, 'duplicate package'):
                promotion.check_index(original + b'\n' + original, 'test', 'amd64', self.manifest)

            deb = channel.pool_path('test', self.manifest['packages']['arm64']['sha256'])
            self.public[deb] = b'?' + self.public[deb][1:]
            with self.assertRaisesRegex(ValueError, 'package bytes differ'):
                promotion.test_packages(self.test, self.manifest, self.build, self.root / 'packages')

    def github_release(self, draft=True):
        return {'id': 42, 'tag_name': self.tag, 'name': self.tag,
                'body': self.notes[f'pxe-tools_{self.version}_changelog'].decode(),
                'draft': draft, 'prerelease': False, 'assets': []}

    def test_preflight_refuses_existing_mismatched_release(self):
        release = self.github_release()
        with (patch.object(promotion, 'git_tag_commit', return_value='3' * 40),
              patch.object(promotion, 'existing_release', return_value=release)):
            with self.assertRaisesRegex(ValueError, 'different commit'):
                promotion.preflight(self.manifest, self.build, self.changelogs)
        core = self.manifest['packages']['amd64']
        release['assets'] = [{'id': 43, 'state': 'uploaded', 'name': core['asset'],
                              'digest': f'sha256:{core["sha256"]}', 'size': core['size']}]
        with (patch.object(promotion, 'git_tag_commit', return_value=self.source),
              patch.object(promotion, 'existing_release', return_value=release),
              patch.object(channel, 'check_package'),
              patch.object(channel, 'command', return_value=b'different bytes')):
            with self.assertRaisesRegex(ValueError, 'asset bytes differ'):
                promotion.preflight(self.manifest, self.build, self.changelogs)

    def test_finish_resumes_existing_draft_without_overwriting_assets(self):
        release = self.github_release()
        metadata = list(self.manifest['packages'].values())
        assets = [dict(id=60 + idx, state='uploaded', name=package['asset'],
                       digest=f'sha256:{package["sha256"]}', size=package['size'])
                  for idx, package in enumerate(metadata)]
        release['assets'].append(assets[0])

        def fake_command(*args):
            if args[:3] == ('gh', 'release', 'upload'):
                self.assertEqual(set(args[6:]), {str(self.build / asset['name']) for asset in assets[1:]})
                release['assets'].extend(assets[1:])
                return b''
            asset_id = int(args[-1].split('/')[-1])
            return (self.build / assets[asset_id - 60]['name']).read_bytes()

        def publish(method, path, body):
            self.assertEqual((method, path, body), ('PATCH', 'releases/42', {'draft': False, 'make_latest': 'true'}))
            release['draft'] = False
            return release

        with (patch.object(promotion, 'git_tag_commit', return_value=self.source),
              patch.object(promotion, 'existing_release', return_value=release),
              patch.object(promotion, 'write_api', side_effect=publish),
              patch.object(channel, 'api', return_value=release),
              patch.object(channel, 'command', side_effect=fake_command) as command,
              patch.object(channel, 'check_package'),
              patch.object(channel, 'public_release', return_value=self.stable),
              patch.object(channel, 'fetch', side_effect=self.fetch)):
            promotion.finish(self.manifest, self.build, self.changelogs)
            promotion.finish(self.manifest, self.build, self.changelogs)
        uploads = [call for call in command.call_args_list if call.args[:3] == ('gh', 'release', 'upload')]
        self.assertEqual(len(uploads), 1)

    def test_finish_requires_public_stable_before_creating_tag_or_release(self):
        wrong_commit = self.stable.replace(self.source, 'f' * 40)
        with (patch.object(promotion, 'git_tag_commit', return_value=None),
              patch.object(promotion, 'existing_release', return_value=None),
              patch.object(promotion, 'write_api') as write,
              patch.object(channel, 'fetch', side_effect=self.fetch),
              patch.object(channel, 'public_release', return_value=wrong_commit)):
            with self.assertRaisesRegex(ValueError, 'public Stable proof differs'):
                promotion.finish(self.manifest, self.build, self.changelogs)
        write.assert_not_called()

    def test_finish_creates_tag_and_draft_before_publishing_assets(self):
        release = self.github_release()
        metadata = self.manifest['packages']
        present = [{'id': idx, 'state': 'uploaded', 'name': package['asset'],
                    'digest': f'sha256:{package["sha256"]}', 'size': package['size']}
                   for idx, package in enumerate(metadata.values(), 1)]
        steps = []

        def fake_api(method, path, body):
            steps.append((method, path))
            if path == 'git/refs':
                self.assertEqual(body, {'ref': f'refs/tags/{self.tag}', 'sha': self.source})
                return {}
            if method == 'POST':
                self.assertEqual(body['draft'], True)
                self.assertEqual(body['tag_name'], self.tag)
                return release
            self.assertEqual(release['assets'], present)
            release['draft'] = False
            return release

        def fake_command(*args):
            if args[:3] == ('gh', 'release', 'upload'):
                self.assertEqual(set(args[6:]), {str(self.build / asset['name']) for asset in present})
                steps.append(('UPLOAD', self.tag))
                release['assets'].extend(present)
                return b''
            asset_id = int(args[-1].split('/')[-1])
            return (self.build / present[asset_id - 1]['name']).read_bytes()

        with (patch.object(promotion, 'git_tag_commit', side_effect=[None, self.source, self.source]),
              patch.object(promotion, 'existing_release', side_effect=[None, release]),
              patch.object(promotion, 'write_api', side_effect=fake_api),
              patch.object(channel, 'api', return_value=release),
              patch.object(channel, 'command', side_effect=fake_command),
              patch.object(channel, 'check_package'),
              patch.object(channel, 'public_release', return_value=self.stable),
              patch.object(channel, 'fetch', side_effect=self.fetch)):
            promotion.finish(self.manifest, self.build, self.changelogs)
        self.assertEqual(steps, [('POST', 'git/refs'), ('POST', 'releases'),
                                 ('UPLOAD', self.tag), ('PATCH', 'releases/42')])

    def test_unsigned_stable_promotion_and_renewal_use_same_bytes_and_notes(self):
        approval = self.root / 'approval'
        approval.mkdir()
        with patch.object(channel, 'fetch', side_effect=self.fetch):
            proof = promotion.test_manifest(self.test, self.version)
            (approval / 'manifest.json').write_text(json.dumps(proof))
            promotion.test_packages(self.test, proof, self.build, approval / 'packages')
        shutil.copytree(self.changelogs, approval / 'changelogs')
        candidate = self.root / 'candidate'
        stable_channel.sign(approval, None, candidate, unsigned=True)
        renewal = self.root / 'renewal'
        renewal.mkdir()
        with (patch.object(channel, 'verify_source'),
              patch.object(channel, 'release_notes', return_value=self.notes)):
            stable_channel.renew_inputs(candidate, renewal, self.tip)
        second = self.root / 'renewed'
        stable_channel.sign(renewal, candidate, second, unsigned=True)
        for repository in (candidate, second):
            self.assertFalse((repository / 'dists/stable/InRelease').exists())
            self.assertEqual(json.loads((repository / 'stable-provenance.json').read_text()), self.manifest)
            for package in self.manifest['packages'].values():
                published = repository / channel.pool_path('stable', package['sha256'])
                self.assertEqual(published.read_bytes(), (self.build / package['asset']).read_bytes())
            for name, data in self.notes.items():
                relative = Path('changelogs/main/p') / name.split('_')[0] / name
                self.assertEqual((repository / relative).read_bytes(), data)

    def test_pending_candidate_must_match_latest_signed_predecessor_and_version(self):
        archive = {'name': 'snapshot-150-1.tar.gz'}
        old_archive = {'name': 'snapshot-149-1.tar.gz'}
        served = b'public stable signed metadata'
        candidate = self.root / 'pending'
        dist = candidate / 'dists/stable'
        dist.mkdir(parents=True)
        (dist / 'InRelease').write_bytes(b'different signed metadata')
        predecessor = hashlib.sha256(served).hexdigest()
        (dist / 'Release').write_text(
            self.stable + f'X-PXE-Previous-InRelease-SHA256: {predecessor}\n'
        )
        publication = stable_channel.publication
        inputs = (self.manifest, self.build, self.changelogs)
        with (patch.object(publication, 'archive_assets', return_value=[old_archive, archive]),
              patch.object(publication, 'live', return_value=served),
              patch.object(publication, 'download_snapshot', return_value=candidate) as download,
              patch.object(publication, 'validate_tree') as validate,
              patch.object(channel, 'public_release', return_value=self.prior_stable),
              patch.object(stable_channel, 'renew_inputs', return_value=inputs),
              patch.object(promotion, 'preflight') as preflight):
            tree, pending = stable_channel.recover_stable(self.root, self.version, self.tip)
            self.assertEqual((tree, pending), (candidate, True))
            download.assert_called_once_with(archive, self.root / 'stable')
            validate.assert_called_once_with(candidate, 'stable', allow_expired=False, previous=False)
            preflight.assert_called_once_with(*inputs)
            with self.assertRaisesRegex(ValueError, 'does not describe this pending promotion'):
                stable_channel.recover_stable(self.root, '0.1.0~beta74', self.tip)
            (dist / 'Release').write_text(self.stable + ('X-PXE-Previous-InRelease-SHA256: ' + '0' * 64 + '\n'))
            with self.assertRaisesRegex(ValueError, 'does not match the live Stable predecessor'):
                stable_channel.recover_stable(self.root, self.version, self.tip)

    def test_scheduled_renewal_restores_active_or_resumes_matching_signed_candidate(self):
        publication = stable_channel.publication
        snapshot = self.root / 'archive/snapshot'
        dist = snapshot / 'dists/stable'
        dist.mkdir(parents=True)
        served = b'signed live metadata'
        prior = dist / 'InRelease'
        prior.write_bytes(served)
        predecessor = hashlib.sha256(served).hexdigest()
        (dist / 'Release').write_text(self.stable + f'X-PXE-Previous-InRelease-SHA256: {predecessor}\n')
        (snapshot / 'stable-provenance.json').write_text(json.dumps(self.manifest))
        for arch in ('amd64', 'arm64'):
            directory = dist / f'main/binary-{arch}'
            directory.mkdir(parents=True)
            sha512, _ = promotion.checksum_entry(self.stable, 'SHA512', f'main/binary-{arch}/Packages')
            (directory / 'Packages').write_bytes(self.public[f'dists/stable/main/binary-{arch}/by-hash/SHA512/{sha512}'])
        archive = {'name': 'snapshot-150-2.tar.gz'}

        def download(asset, destination):
            self.assertEqual(asset, archive)
            return shutil.copytree(snapshot, destination / 'snapshot')

        with (patch.dict(stable_channel.os.environ, GITHUB_RUN_ID='151'),
              patch.object(publication, 'archive_assets', return_value=[{'name': 'snapshot-150-1.tar.gz'}, archive]),
              patch.object(publication, 'live', return_value=served),
              patch.object(publication, 'download_snapshot', side_effect=download),
              patch.object(publication, 'validate_tree') as validate,
              patch.object(channel, 'verify_source'),
              patch.object(channel, 'public_release', return_value=self.stable) as public_release,
              patch.object(channel, 'fetch', side_effect=self.fetch)):
            previous, candidate = self.root / 'previous', self.root / 'candidate'
            self.assertFalse(stable_channel.recover_renewal(previous, candidate, self.tip))
            self.assertEqual((previous / 'snapshot/dists/stable/InRelease').read_bytes(), served)
            self.assertFalse(candidate.exists())
            self.assertTrue(validate.call_args.kwargs['allow_expired'])
            public_release.assert_not_called()

            prior.write_bytes(b'new signed release')
            self.assertTrue(stable_channel.recover_renewal(previous, candidate, self.tip))
            self.assertEqual((candidate / 'snapshot/dists/stable/InRelease').read_bytes(), prior.read_bytes())
            self.assertFalse(validate.call_args.kwargs['allow_expired'])
            public_release.assert_called_once_with('stable', allow_expired=True, signed=served)

            # A prepared promotion must not turn a scheduled renewal into a
            # different release, even if its predecessor digest matches.
            public_release.return_value = self.prior_stable
            with self.assertRaisesRegex(ValueError, 'public Stable proof differs'):
                stable_channel.recover_renewal(previous, self.root / 'different-version', self.tip)
            self.assertFalse((self.root / 'different-version').exists())

    def test_starter_recovery_requires_empty_exact_name_in_a_matching_draft(self):
        metadata = self.manifest['packages']['amd64']
        starter = {'id': 59, 'state': 'starter', 'name': metadata['asset'], 'size': 0, 'digest': None}
        release = self.github_release()
        missing = {record['asset'] for record in self.manifest['packages'].values()}
        release['assets'] = [starter]
        self.assertEqual(promotion.check_release_assets(release, self.manifest, self.build), missing)
        for draft, asset in (
                (False, starter),
                (True, dict(starter, name='fixture.deb')),
                (True, dict(starter, size=1)),
                (True, dict(starter, digest=f'sha256:{metadata["sha256"]}'))):
            with self.subTest(draft=draft, asset=asset):
                with self.assertRaisesRegex(ValueError, 'unexpected or inconsistent asset'):
                    promotion.check_release_assets(dict(release, draft=draft, assets=[asset]), self.manifest, self.build)

    def test_finish_deletes_starter_only_after_public_stable_matches(self):
        release = self.github_release()
        expected = list(self.manifest['packages'].values())
        starter = {'id': 59, 'state': 'starter', 'name': expected[0]['asset'], 'size': 0, 'digest': None}
        assets = [dict(id=60 + idx, state='uploaded', name=metadata['asset'],
                       digest=f'sha256:{metadata["sha256"]}', size=metadata['size'])
                  for idx, metadata in enumerate(expected)]
        release['assets'].append(starter)
        steps = []

        def fake_api(path):
            if path == 'releases/assets/59':
                return starter
            self.assertEqual(path, 'releases/latest')
            return release

        def fake_command(*args):
            if args[:4] == ('gh', 'api', '--method', 'DELETE'):
                self.assertEqual(args[4], f'repos/{channel.REPOSITORY}/releases/assets/59')
                self.assertEqual(steps, ['verified'])
                steps.append('deleted')
                release['assets'].remove(starter)
                return b''
            if args[:3] == ('gh', 'release', 'upload'):
                self.assertEqual(steps[-1], 'deleted')
                self.assertEqual(set(args[6:]), {str(self.build / asset['name']) for asset in assets})
                release['assets'].extend(assets)
                return b''
            asset_id = int(args[-1].split('/')[-1])
            return (self.build / assets[asset_id - 60]['name']).read_bytes()

        def publish(_method, _path, _body):
            release['draft'] = False
            return release

        copy_original = promotion.copy_public_packages

        def copy_and_mark(*args, **kwargs):
            copy_original(*args, **kwargs)
            steps.append('verified')

        with (patch.object(promotion, 'git_tag_commit', return_value=self.source),
              patch.object(promotion, 'existing_release', return_value=release),
              patch.object(promotion, 'write_api', side_effect=publish),
              patch.object(promotion, 'copy_public_packages', side_effect=copy_and_mark),
              patch.object(channel, 'public_release', return_value=self.prior_stable) as public,
              patch.object(channel, 'api', side_effect=fake_api),
              patch.object(channel, 'command', side_effect=fake_command),
              patch.object(channel, 'check_package'),
              patch.object(channel, 'fetch', side_effect=self.fetch)):
            with self.assertRaisesRegex(ValueError, 'public Stable proof differs'):
                promotion.finish(self.manifest, self.build, self.changelogs)
            self.assertEqual(release['assets'], [starter])
            self.assertFalse(steps)
            public.return_value = self.stable
            promotion.finish(self.manifest, self.build, self.changelogs)
            self.assertEqual(steps, ['verified', 'deleted'])


if __name__ == '__main__':
    unittest.main()
