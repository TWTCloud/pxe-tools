#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""APT versions, immutable artifacts and safe Test recovery with fictitious data."""

import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'packaging/ci'))
import apt_channel as channel
import apt_channel_publish as publication


SOURCE = '12' * 20
VERSION = '0.1.0~beta102'
STABLE = '0.1.0~beta101'


def plan():
    return {
        'schema': 1, 'repository': channel.REPOSITORY, 'source_commit': SOURCE,
        'sequence': 319, 'application_run_id': 123, 'build_run_id': 124,
        'version': VERSION, 'stable_version': STABLE, 'numbered': True,
    }


def run_record(workflow):
    return {
        'id': 124, 'path': f'.github/workflows/{workflow}',
        'repository': {'full_name': channel.REPOSITORY},
        'head_repository': {'full_name': channel.REPOSITORY},
        'event': 'push', 'head_branch': 'main', 'head_sha': SOURCE,
        'run_attempt': 1, 'status': 'completed', 'conclusion': 'success',
    }


def fixture_packages(work, build_plan):
    directory = work / 'files'
    directory.mkdir()
    for arch, name in channel.PACKAGE_NAMES.items():
        metadata = work / arch / 'DEBIAN'
        metadata.mkdir(parents=True)
        (metadata / 'control').write_text(
            f'Package: {name}\nVersion: {build_plan["version"]}\nArchitecture: {arch}\n'
            'Maintainer: Fixture <fixture@example.invalid>\nDescription: Fictitious APT package\n'
        )
        subprocess.run(['dpkg-deb', '--build', '--root-owner-group', str(metadata.parent),
                        str(directory / channel.asset_name(build_plan['version'], arch))],
                       check=True, stdout=subprocess.DEVNULL)
    return directory, channel.write_manifest(build_plan, directory)


class VersionAndBuild(unittest.TestCase):
    def test_debian_order_and_exact_numbered_release(self):
        test_9 = channel.test_version(STABLE, 9, SOURCE)
        test_10 = channel.test_version(STABLE, 10, SOURCE)
        for earlier, later in ((STABLE, test_9), (test_9, test_10), (test_10, VERSION)):
            self.assertTrue(channel.compare(earlier, 'lt', later))
        with patch.object(channel, 'tracked_version', side_effect=[VERSION, STABLE]), \
                patch.object(channel, 'release_notes') as notes:
            self.assertEqual(channel.version_for_commit(SOURCE, STABLE, 10), (VERSION, True))
            notes.assert_called_once_with(SOURCE, VERSION)
        with patch.object(channel, 'tracked_version', return_value=VERSION):
            self.assertEqual(channel.version_for_commit(SOURCE, STABLE, 10, schema=3), (test_10, False))
        with patch.object(channel, 'tracked_version', side_effect=[STABLE, VERSION]):
            with self.assertRaisesRegex(ValueError, 'increase'):
                channel.version_for_commit(SOURCE, STABLE, 10)

    def test_ordinary_build_follows_the_numbered_release_on_main(self):
        stable = '0.1.0~beta73'
        tracked = '0.1.0~beta75'
        candidate = f'{tracked}+git.319.{SOURCE[:12]}'
        with patch.object(channel, 'tracked_version', return_value=tracked):
            self.assertEqual(channel.version_for_commit(SOURCE, stable, 319), (candidate, False))
        self.assertTrue(channel.compare(candidate, 'ge', channel.EXCHANGE_VERSION))
        self.assertTrue(channel.compare(tracked, 'lt', candidate))
        self.assertTrue(channel.compare(candidate, 'lt', '0.1.0~beta76'))
        with patch.object(channel, 'tracked_version', return_value=stable):
            self.assertEqual(channel.version_for_commit(SOURCE, tracked, 319), (candidate, False))

        ordinary = dict(plan(), schema=4, numbered=False, version=candidate, stable_version=stable)
        legacy = dict(ordinary, schema=3, version=channel.test_version(stable, 319, SOURCE))
        for manifest in (ordinary, legacy):
            channel.validate_plan(manifest)
            with patch.object(channel, 'git', side_effect=[SOURCE, '319']), \
                    patch.object(channel, 'tracked_version', return_value=tracked):
                channel.verify_source(manifest, SOURCE)
        with self.assertRaisesRegex(ValueError, 'differs from the approved product source'), \
                patch.object(channel, 'git', side_effect=[SOURCE, '319']), \
                patch.object(channel, 'tracked_version', return_value=stable):
            channel.verify_source(ordinary, SOURCE)

    def test_run_must_be_first_attempt_success_on_exact_main_push(self):
        build = run_record(channel.BUILD)
        channel.check_run(build, 124, channel.BUILD, SOURCE)
        for altered in (
            {'run_attempt': 2}, {'head_sha': '45' * 20}, {'event': 'pull_request'},
            {'head_repository': {'full_name': 'fixture/fork'}}, {'head_branch': 'staging'},
            {'path': f'.github/workflows/{channel.APPLICATION}'}, {'conclusion': 'failure'},
        ):
            with self.subTest(altered=altered), self.assertRaises(ValueError):
                channel.check_run(dict(build, **altered), 124, channel.BUILD, SOURCE)
        legacy = {'full_name': 'TWTCloud/pxe-tools', 'id': 42}
        with patch.dict(os.environ, {'GITHUB_REPOSITORY_ID': '42'}):
            channel.check_run(dict(build, repository=legacy, head_repository=legacy),
                              124, channel.BUILD, SOURCE)
            with self.assertRaises(ValueError):
                channel.check_run(dict(build, head_repository=dict(legacy, id=43)),
                                  124, channel.BUILD, SOURCE)

    def test_manifest_repository_and_version_are_validated(self):
        channel.validate_plan(plan())
        channel.validate_plan(dict(plan(), repository='TWTCloud/pxe-tools'))
        with self.assertRaisesRegex(ValueError, 'unexpected APT channel build manifest fields'):
            channel.validate_plan(dict(plan(), repository='fixture/pxe-tools'))
        with self.assertRaisesRegex(ValueError, 'ordinary'):
            channel.validate_plan(dict(plan(), numbered=False))
        ordinary = dict(plan(), numbered=False, version=channel.test_version(STABLE, 319, SOURCE))
        channel.validate_plan(ordinary)
        with self.assertRaisesRegex(ValueError, 'suffix'):
            channel.validate_plan(dict(ordinary, numbered=True))
        with self.assertRaisesRegex(ValueError, 'reserved for ordinary Test builds'):
            channel.validate_plan(dict(plan(), schema=4))

    def test_twt_core_requires_the_keyring_at_its_build_version(self):
        with tempfile.TemporaryDirectory() as work:
            package = Path(work) / 'fixture.deb'
            package.touch()
            metadata = {'size': 0, 'sha256': channel.file_hash(package)}
            fields = (b'twt-deploy', VERSION.encode(), b'amd64')
            with patch.object(channel, 'command', side_effect=[*fields, b'ca-certificates']):
                with self.assertRaisesRegex(ValueError, 'lacks the matching archive keyring dependency'):
                    channel.check_package(package, VERSION, 'amd64', metadata, 3)
            depends = f'ca-certificates, twt-deploy-archive-keyring (>= {VERSION})'.encode()
            with patch.object(channel, 'command', side_effect=[*fields, depends]):
                channel.check_package(package, VERSION, 'amd64', metadata, 3)

    def test_keyring_package_binds_both_channel_files_to_the_git_source(self):
        def payload(test):
            output = io.BytesIO()
            with tarfile.open(fileobj=output, mode='w') as archive:
                for suite, data in (('stable', b'Stable public fixture'), ('test', test)):
                    path = tarfile.TarInfo(f'./usr/share/keyrings/twt-deploy-{suite}-archive-keyring.gpg')
                    path.size = len(data)
                    archive.addfile(path, io.BytesIO(data))
            return output.getvalue()

        for test_ring, valid in ((b'Test public fixture', True), (b'Other public fixture', False)):
            with patch.object(channel, 'command', side_effect=[
                    payload(test_ring), b'Stable public fixture', b'Test public fixture']) as command:
                if valid:
                    channel.check_keyring_sources(Path('fixture.deb'), SOURCE)
                    self.assertEqual(command.call_args.args,
                                     ('git', 'show', f'{SOURCE}:packaging/ci/keys/test/archive.gpg'))
                else:
                    with self.assertRaisesRegex(ValueError, 'test keyring package bytes differ'):
                        channel.check_keyring_sources(Path('fixture.deb'), SOURCE)

    def test_exact_members_and_bytes_of_immutable_archive(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            packages, manifest = fixture_packages(root, plan())
            archive = root / 'build.zip'
            with ZipFile(archive, 'w') as bundle:
                for path in packages.iterdir():
                    bundle.write(path, path.name)
            extracted = root / 'extracted'
            self.assertEqual(channel.extract_artifact(archive, extracted), manifest)
            path = extracted / manifest['packages']['arm64']['asset']
            path.write_bytes(b'changed')
            with self.assertRaisesRegex(ValueError, 'arm64 package bytes'):
                channel.validate_manifest(manifest, extracted)
            with ZipFile(archive, 'a') as bundle:
                bundle.writestr('../outside', 'unexpected')
            with self.assertRaisesRegex(ValueError, 'contents'):
                channel.extract_artifact(archive, root / 'bad')

    @unittest.skipUnless(os.environ.get('PXE_APT_DRY_BUILD'), 'requires the PR build bundle')
    def test_pr_build_bundle_contains_all_seven_checked_packages(self):
        directory = Path(os.environ['PXE_APT_DRY_BUILD'])
        manifest = json.loads((directory / 'manifest.json').read_text())
        channel.validate_manifest(manifest, directory)
        self.assertEqual(manifest["schema"], 3 if manifest['numbered'] else 4)
        self.assertEqual(len(manifest["packages"]), 7)
        keyring = directory / manifest['packages']['keyring-all']['asset']
        channel.check_keyring_sources(keyring, manifest['source_commit'])
        self.assertEqual({path.name for path in directory.iterdir()},
                         {'manifest.json'} | {item['asset'] for item in manifest['packages'].values()})


class PublicReadBack(unittest.TestCase):
    """Right after a deployment, one edge can still answer with the previous index."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.signed = {'stable': b'signed stable index', 'test': b'signed test index'}
        for suite, signed in self.signed.items():
            path = publication.signature_path(self.root, suite)
            path.parent.mkdir(parents=True)
            path.write_bytes(signed)
        digest = hashlib.sha256(self.signed['test']).hexdigest()
        self.archives = [{'id': number, 'name': f'test-snapshot-{number}-1-initial-{digest}-renew.tar.gz'}
                         for number in (5, 4, 3, 2, 1)]
        assets = f'repos/{channel.REPOSITORY}/releases/assets'
        self.delete_oldest = ['gh', 'api', '--method', 'DELETE', f'{assets}/1']
        self.delete_next = ['gh', 'api', '--method', 'DELETE', f'{assets}/2']
        self.read_next = ['gh', 'api', '--method', 'GET', '--include', '--silent', f'{assets}/2']
        self.empty_delete = subprocess.CalledProcessError(
            1, self.delete_next, stderr='unexpected end of JSON input\n')

    def publish(self, test_reads, *, run_effect=None):
        """Confirm and prune while public Test answers with the given successive indexes."""
        def live(suite):
            return self.signed['stable'] if suite == 'stable' else next(test_reads)

        with patch.object(publication, 'live', side_effect=live), \
                patch.object(publication, 'test_archives', return_value=self.archives), \
                patch.object(publication.time, 'sleep') as sleep, \
                patch.object(publication.subprocess, 'run', side_effect=run_effect) as run:
            try:
                publication.confirm_live(self.root, self.root)
                publication.prune_test(self.root)
            finally:
                self.sleeps = sleep.call_count
                self.requests = [call.args[0] for call in run.call_args_list]

    def test_previous_index_seen_again_after_confirmation_is_waited_out(self):
        new = self.signed['test']
        self.publish(iter([new, b'previous index', new]))
        self.assertEqual(self.requests, [self.delete_next, self.delete_oldest])

    def test_a_wrong_signature_is_still_refused_and_nothing_is_deleted(self):
        forged = self.signed['test'][:-1] + b'?'
        with self.assertRaisesRegex(ValueError, 'were not visible'):
            self.publish(iter([forged] * 12))
        self.assertEqual((self.sleeps, self.requests), (11, []))
        # Seen once, then never again: the second check gives up as well, after the same bound.
        with self.assertRaisesRegex(ValueError, 'must be public'):
            self.publish(iter([self.signed['test']] + [forged] * 12))
        self.assertEqual((self.sleeps, self.requests), (11, []))

    def test_ambiguous_delete_can_continue_after_authenticated_404(self):
        absent = subprocess.CompletedProcess(self.read_next, 1, stdout='HTTP/2.0 404 Not Found\n')
        success = subprocess.CompletedProcess(self.delete_oldest, 0)
        self.publish(iter([self.signed['test']] * 2), run_effect=[self.empty_delete, absent, success])
        self.assertEqual(self.requests, [self.delete_next, self.read_next, self.delete_oldest])

    def test_ambiguous_delete_still_fails_without_confirmed_absence(self):
        for returncode, output in (
            (0, 'HTTP/2.0 200 OK\n'),
            (1, 'HTTP/2.0 403 Forbidden\n'),
            (1, 'HTTP/2.0 500 Internal Server Error\n'),
            (1, ''),
        ):
            with self.subTest(returncode=returncode, output=output):
                reply = subprocess.CompletedProcess(self.read_next, returncode, stdout=output)
                with patch('sys.stderr', new_callable=io.StringIO) as stderr, \
                        self.assertRaises(subprocess.CalledProcessError) as failure:
                    self.publish(iter([self.signed['test']] * 2), run_effect=[self.empty_delete, reply])
                self.assertIs(failure.exception, self.empty_delete)
                self.assertEqual(stderr.getvalue(), self.empty_delete.stderr)
                self.assertEqual(self.requests, [self.delete_next, self.read_next])

    def test_other_delete_errors_remain_fatal_without_follow_up(self):
        refused = subprocess.CalledProcessError(1, self.delete_next, stderr='gh: Forbidden (HTTP 403)\n')
        with patch('sys.stderr', new_callable=io.StringIO) as stderr, \
                self.assertRaises(subprocess.CalledProcessError) as failure:
            self.publish(iter([self.signed['test']] * 2), run_effect=[refused])
        self.assertIs(failure.exception, refused)
        self.assertEqual(stderr.getvalue(), refused.stderr)
        self.assertEqual(self.requests, [self.delete_next])


class SnapshotRecovery(unittest.TestCase):
    def test_outgoing_signature_is_only_allowed_when_rereading_its_channel(self):
        primary, signing, outgoing, old_signing, foreign = (digit * 40 for digit in '12345')
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            active = root / 'stable/archive.gpg'
            previous = root / 'stable/previous'
            previous.mkdir(parents=True)
            (previous / 'primary.txt').write_text(outgoing)
            (previous / 'signing.txt').write_text(old_signing)
            verify = channel.PROOF['verify_signature']
            for issuer, signer, reread, accepted in (
                (primary, signing, False, True),
                (primary, signing, True, True),
                (outgoing, old_signing, True, True),
                (outgoing, old_signing, False, False),
                (outgoing, foreign, True, False),
                (foreign, old_signing, True, False),
            ):
                with self.subTest(issuer=issuer, signer=signer, reread=reread):
                    status = f'[GNUPG:] VALIDSIG {signer} 2026-01-01 1 0 4 0 22 8 01 {issuer}\n'
                    result = subprocess.CompletedProcess([], 0, stdout=b'', stderr=status.encode())
                    with patch.object(subprocess, 'run', return_value=result) as gpgv:
                        if accepted:
                            ring, _, _ = verify(active, root / 'InRelease', signing, primary, previous=reread)
                            self.assertEqual(ring, active if issuer == primary else previous / 'archive.gpg')
                        else:
                            with self.assertRaisesRegex(ValueError, 'Unexpected APT signing subkey or primary'):
                                verify(active, root / 'InRelease', signing, primary, previous=reread)
                        self.assertEqual(str(previous / 'archive.gpg') in gpgv.call_args.args[0], reread)

    def test_extracts_the_release_separately_from_signature_status(self):
        primary, signing = '1' * 40, '2' * 40
        plaintext = b'Suite: stable\n'
        status = f'[GNUPG:] VALIDSIG {signing} 2026-01-01 1 0 4 0 22 8 01 {primary}\n'
        result = subprocess.CompletedProcess([], 0, stdout=plaintext, stderr=status.encode())
        with tempfile.TemporaryDirectory() as temporary, patch.object(subprocess, 'run', return_value=result):
            root = Path(temporary)
            output = root / 'Release'
            channel.PROOF['verify_signature'](root / 'archive.gpg', root / 'InRelease', signing, primary,
                                              output=output)
            self.assertEqual(output.read_bytes(), plaintext)

    def test_stable_readiness_requires_a_signed_digest_and_bounded_latest_archive(self):
        digest = hashlib.sha256(b'fixture').hexdigest()
        release = f'X-PXE-Snapshot-SHA256: {digest}\n'
        oldest = {'name': 'snapshot-125-1.tar.gz', 'state': 'uploaded',
                  'size': 25, 'digest': f'sha256:{digest}'}
        latest = dict(oldest, name='snapshot-126-1.tar.gz')
        with patch.object(channel, 'public_release', return_value=release), \
                patch.object(publication, 'archive_assets', return_value=[latest, oldest]):
            publication.check_renewal()
            latest['size'] = 1024 ** 3 + 1
            publication.check_renewal()
            latest['size'] = 1900 * 1024 ** 2 + 1
            with self.assertRaisesRegex(ValueError, 'exceeds its budget'):
                publication.check_renewal()

    def test_only_empty_starter_assets_are_skipped(self):
        digest = hashlib.sha256(b'prepared index').hexdigest()
        names = [f'test-snapshot-{number}-1-initial-{digest}-build-124.tar.gz'
                 for number in (125, 126, 127)]
        assets = [
            {'name': names[0], 'id': 125, 'state': 'uploaded', 'size': 1},
            {'name': names[1], 'id': 126, 'state': 'starter', 'size': 0},
            {'name': names[2], 'id': 127, 'state': 'starter', 'size': 1},
        ]
        with patch.object(publication, 'archive_assets', return_value=assets):
            self.assertEqual(publication.test_archives(), [assets[2], assets[0]])

    def test_first_test_requires_public_absence_and_no_archive(self):
        with patch.object(publication, 'test_archives', return_value=[]), \
                patch.object(publication, 'live', return_value=None):
            self.assertEqual(publication.recover_test(Path('unused')), (None, False))
        with patch.object(publication, 'test_archives', return_value=[]), \
                patch.object(publication, 'live', return_value=b'unexpected public index'):
            with self.assertRaisesRegex(ValueError, 'without its persistent snapshot'):
                publication.recover_test(Path('unused'))

    def test_resume_only_the_latest_prepared_operation_with_matching_predecessor(self):
        previous = b'public older InRelease'
        predecessor = hashlib.sha256(previous).hexdigest()
        prepared = b'prepared newer InRelease'
        signed = hashlib.sha256(prepared).hexdigest()
        latest = {'name': f'test-snapshot-125-1-{predecessor}-{signed}-build-124.tar.gz', 'id': 125}
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            signature = publication.signature_path(root, 'test')
            signature.parent.mkdir(parents=True)
            signature.write_bytes(prepared)
            with patch.object(publication, 'test_archives', return_value=[latest]), \
                    patch.object(publication, 'download_snapshot', return_value=root), \
                    patch.object(publication, 'validate_tree'), \
                    patch.object(publication, 'live', return_value=previous) as live:
                self.assertEqual(publication.recover_test(root, 'build-124'), (root, True))
                with self.assertRaisesRegex(ValueError, 'does not match'):
                    publication.recover_test(root, 'build-125')
                live.return_value = b'different public InRelease'
                with self.assertRaisesRegex(ValueError, 'does not match'):
                    publication.recover_test(root, 'build-124')
                live.return_value = signature.read_bytes()
                self.assertEqual(publication.recover_test(root, 'build-124'), (root, False))


if __name__ == '__main__':
    unittest.main()
