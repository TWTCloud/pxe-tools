#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Prepare, sign and recover a Stable channel promotion."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile

import apt_channel as channel
import apt_channel_publish as publication
import apt_promotion as promotion


STABLE_ARCHIVE = re.compile(r'snapshot-([1-9][0-9]*)-([1-9][0-9]*)\.tar\.gz')
STABLE_DIST = Path('dists/stable')
PREDECESSOR_FIELD = 'X-PXE-Previous-InRelease-SHA256'


def stable_archives(assets):
    def order(asset):
        return tuple(map(int, STABLE_ARCHIVE.fullmatch(asset['name']).groups()))

    return sorted((entry for entry in assets if STABLE_ARCHIVE.fullmatch(entry['name'])),
                  key=order, reverse=True)


def snapshot_manifest(snapshot, protected_tip):
    """Verify provenance inside the already authenticated Stable snapshot."""
    receipt = snapshot / 'stable-provenance.json'
    if receipt.is_symlink() or not receipt.is_file() or receipt.stat().st_size > channel.METADATA_LIMIT:
        raise ValueError('missing or invalid Stable promotion proof')
    manifest = json.loads(receipt.read_bytes())
    channel.validate_manifest(manifest)
    if not manifest['numbered']:
        raise ValueError('Stable promotion proof must describe a numbered release')
    channel.verify_source(manifest, protected_tip)
    release = (snapshot / STABLE_DIST / 'Release').read_text(encoding='utf-8')
    promotion.check_stable_release(release, manifest)
    for arch in ('amd64', 'arm64'):
        index = (snapshot / STABLE_DIST / f'main/binary-{arch}/Packages').read_bytes()
        promotion.check_index(index, 'stable', arch, manifest)
    return manifest


def renew_inputs(snapshot, work, protected_tip):
    """Recover packages and notes from an already authenticated Stable snapshot."""
    manifest = snapshot_manifest(snapshot, protected_tip)
    packages = work / 'packages'
    packages.mkdir()
    for arch, asset in manifest['packages'].items():
        original = snapshot / channel.pool_path('stable', asset['sha256'])
        channel.check_package(original, manifest['version'], arch, asset, manifest['schema'])
        shutil.copyfile(original, packages / asset['asset'])
    notes = work / 'changelogs'
    notes.mkdir()
    for filename, data in channel.release_notes(manifest['source_commit'], manifest['version']).items():
        (notes / filename).write_bytes(data)
    shutil.copyfile(snapshot / 'stable-provenance.json', work / 'manifest.json')
    return manifest, packages, notes


def latest_stable(destination):
    inventory = publication.archive_assets()
    if len(inventory) >= 950:
        raise ValueError('snapshot release is near its asset limit; rotate before publication')
    assets = stable_archives(inventory)
    served = publication.live('stable')
    if not assets or served is None:
        raise ValueError('public Stable index and its persistent snapshot are required')
    snapshot = publication.download_snapshot(assets[0], destination)
    actual = publication.signature_path(snapshot, 'stable').read_bytes()
    publication.validate_tree(snapshot, 'stable', allow_expired=actual == served, previous=actual == served)
    latest_run = int(STABLE_ARCHIVE.fullmatch(assets[0]['name'])[1])
    return snapshot, served, actual != served, latest_run


def predecessor(snapshot, served):
    # Bind recovery to the exact predecessor of the pending signed candidate.
    release = (snapshot / STABLE_DIST / 'Release').read_text(encoding='utf-8')
    if channel.field(release, PREDECESSOR_FIELD) != hashlib.sha256(served).hexdigest():
        raise ValueError('latest Stable archive does not match the live Stable predecessor')
    return channel.public_release('stable', allow_expired=True, signed=served)


def check_renewal(preceding_release, manifest):
    promotion.check_stable_release(preceding_release, manifest)
    promotion.check_indexes(preceding_release, 'stable', manifest)


def recover_stable(work, version, protected_tip):
    snapshot, served, pending, _ = latest_stable(work / 'stable')
    if not pending:
        return snapshot, False
    before = predecessor(snapshot, served)
    if channel.field((snapshot / STABLE_DIST / 'Release').read_text(), 'X-PXE-Package-Version') != version:
        raise ValueError('latest Stable archive does not describe this pending promotion')
    current = channel.validate_version(channel.field(before, 'X-PXE-Package-Version'))
    manifest, packages, notes = renew_inputs(snapshot, work, protected_tip)
    if current == version:
        check_renewal(before, manifest)
    elif not channel.compare(version, 'gt', current):
        raise ValueError('pending Stable promotion would downgrade the live version')
    if publication.live('stable') != served:
        raise ValueError('public Stable changed while checking the pending promotion')
    promotion.preflight(manifest, packages, notes)
    return snapshot, True


def recover_renewal(previous, candidate, protected_tip):
    """Recover Stable without promoting a new version or rolling back its archive."""
    with tempfile.TemporaryDirectory(prefix='pxe-stable-recover-', dir=previous.parent) as temp:
        snapshot, served, pending, latest_run = latest_stable(Path(temp) / 'stable')
        run = int(os.environ['GITHUB_RUN_ID'])
        if run < latest_run or (run == latest_run and not pending):
            raise ValueError('renewal run predates the latest stored Stable snapshot')
        if pending:
            before = predecessor(snapshot, served)
            manifest = snapshot_manifest(snapshot, protected_tip)
            check_renewal(before, manifest)
            if publication.live('stable') != served:
                raise ValueError('public Stable changed while checking the pending renewal')
        target = candidate if pending else previous
        target.mkdir(exist_ok=True)
        destination = target / 'snapshot'
        if target.is_symlink() or destination.exists() or destination.is_symlink():
            raise ValueError('Stable recovery destination already exists')
        shutil.move(snapshot, destination)
    return pending


def plan(work, version, protected_tip):
    promotion.release_tag(version)
    if not channel.matches(channel.COMMIT, protected_tip) or channel.git('rev-parse', 'HEAD') != protected_tip:
        raise ValueError('promotion requires the exact protected main checkout')
    stable, pending = recover_stable(work, version, protected_tip)
    test, _ = publication.recover_test(work / 'test')
    if test is None:
        raise ValueError('promotion requires a persistent public Test snapshot')
    if pending:
        return 'resume', stable, test, None
    _, _, _, already_public = promotion.prepare(version, work, stable, protected_tip)
    if already_public:
        return 'already', stable, test, None
    return 'sign', work / 'candidate', test, stable


def stable_args(work, destination):
    manifest_path = work / 'manifest.json'
    manifest = json.loads(manifest_path.read_bytes())
    packages = work / 'packages'
    channel.validate_manifest(manifest, packages)
    if not manifest['numbered']:
        raise ValueError('Stable channel signer requires the approved numbered candidate')
    assets = manifest['packages']
    return [
        packages / assets['amd64']['asset'], destination,
        '--arm64-package', packages / assets['arm64']['asset'],
        '--ansible-package', packages / assets['all']['asset'],
        '--source-commit', manifest['source_commit'],
        '--build-run-id', str(manifest['build_run_id']),
        '--approved-package-sha256', assets['amd64']['sha256'],
        '--approved-arm64-sha256', assets['arm64']['sha256'],
        '--approved-ansible-sha256', assets['all']['sha256'],
        '--channel-manifest', manifest_path, '--channel-changelogs', work / 'changelogs',
        *(('--keyring-package', packages / assets['keyring-all']['asset'],
           assets['keyring-all']['sha256']) if 'keyring-all' in assets else ()),
        *(argument for key in ('transition-amd64', 'transition-arm64', 'transition-all') if key in assets
          for argument in ('--transition-package', packages / assets[key]['asset'], assets[key]['sha256'])),
    ]


def verify_retired_packages(previous, candidate):
    pool = Path(channel.pool_path('stable', '0' * 64)).parent
    kept = {path.name for path in (candidate / pool).glob('*.deb')}
    retired = sorted(path for path in (previous / pool).glob('*.deb') if path.name not in kept)

    def verify(path):
        values = channel.command('dpkg-deb', '--show', '--showformat=${Package} ${Version} ${Architecture}', path)
        name, version, architecture = values.decode('ascii').split()
        tag = promotion.release_tag(version)
        if name not in channel.KEYRING_NAMES.values() or architecture not in ('amd64', 'arm64', 'all'):
            raise ValueError(f'Stable package retirement has an unexpected identity: {name} {architecture}')
        asset = f'{name}_{tag[1:]}_{architecture}.deb'
        size = path.stat().st_size
        with tempfile.TemporaryDirectory(prefix='twt-release-package-') as temporary:
            copy = Path(temporary) / asset
            result = subprocess.run(['curl', '--disable', '--proto', '=https', '--proto-redir', '=https',
                                     '--fail', '--silent', '--location', '--retry', '2', '--max-time', '90',
                                     '--max-filesize', str(size), '--output', copy,
                                     f'https://github.com/{channel.REPOSITORY}/releases/download/{tag}/{asset}'],
                                    check=False)
            if (result.returncode or copy.stat().st_size != size
                    or channel.file_hash(copy) != path.stem.removeprefix('pxe-tools-')):
                return asset
        return None

    with ThreadPoolExecutor(max_workers=8) as downloads:
        missing = [asset for asset in downloads.map(verify, retired) if asset is not None]
    if missing:
        raise ValueError(f'Stable retirement blocked by missing or different GitHub packages: {", ".join(missing)}')


def sign(work, previous, destination, *, unsigned=False):
    args = stable_args(work, destination)
    if previous is not None:
        args += ['--previous', previous]
    if unsigned:
        runner = ['python3', publication.NATIVE / 'build-apt-release-candidate.py', '--unsigned']
    else:
        runner = ['python3', publication.NATIVE / 'ci-sign-apt-candidate.py']
    subprocess.run([*runner, *args], check=True)
    if previous is not None and not unsigned:
        verify_retired_packages(previous, destination)


def archive(snapshot, previous):
    publication.validate_tree(snapshot, 'stable')
    served = publication.live('stable')
    release = (snapshot / STABLE_DIST / 'Release').read_text(encoding='utf-8')
    if (served is None or served != publication.signature_path(previous, 'stable').read_bytes()
            or channel.field(release, PREDECESSOR_FIELD) != hashlib.sha256(served).hexdigest()):
        raise ValueError('Stable changed between approval and archive')
    assets = publication.archive_assets()
    latest = stable_archives(assets)
    run, attempt = (int(os.environ[name]) for name in ('GITHUB_RUN_ID', 'GITHUB_RUN_ATTEMPT'))
    name = f'snapshot-{run}-{attempt}.tar.gz'
    if not STABLE_ARCHIVE.fullmatch(name) or not latest or len(assets) >= 950:
        raise ValueError('invalid or exhausted Stable snapshot archive destination')
    if run <= int(STABLE_ARCHIVE.fullmatch(latest[0]['name'])[1]):
        raise ValueError('promotion run predates the latest stored Stable snapshot')
    with tempfile.TemporaryDirectory(prefix='pxe-stable-persist-') as temporary:
        bundle = Path(temporary) / name
        pack_snapshot(snapshot, bundle)
        subprocess.run(['gh', 'release', 'upload', publication.snapshot_tag(), str(bundle),
                        '--repo', channel.REPOSITORY], check=True)


def pack_snapshot(snapshot, bundle):
    paths = list(snapshot.rglob('*'))
    if (len(paths) + 1 > publication.MAX_FILES
            or sum(path.stat().st_size for path in paths if path.is_file()) > publication.STABLE_ARCHIVE_LIMIT):
        raise ValueError('Stable snapshot exceeds its uncompressed archive budget')
    with tarfile.open(bundle, 'x:gz') as output:
        output.add(snapshot, 'snapshot')
    if bundle.stat().st_size > publication.STABLE_ARCHIVE_LIMIT:
        raise ValueError('Stable snapshot exceeds its compressed archive budget')


def check_before_publish(stable, test):
    if publication.live('test') != publication.signature_path(test, 'test').read_bytes():
        raise ValueError('Test changed after approval')
    served = publication.live('stable')
    signed = publication.signature_path(stable, 'stable').read_bytes()
    if served == signed:
        return
    release = (stable / STABLE_DIST / 'Release').read_text(encoding='utf-8')
    if served is None or channel.field(release, PREDECESSOR_FIELD) != hashlib.sha256(served).hexdigest():
        raise ValueError('Stable changed after approval')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='operation', required=True)
    plan_parser = commands.add_parser('plan')
    plan_parser.add_argument('work', type=Path)
    plan_parser.add_argument('version')
    plan_parser.add_argument('protected_tip')
    sign_parser = commands.add_parser('sign')
    sign_parser.add_argument('work', type=Path)
    sign_parser.add_argument('previous', type=Path)
    sign_parser.add_argument('destination', type=Path)
    sign_parser.add_argument('--unsigned', action='store_true')
    archive_parser = commands.add_parser('archive')
    archive_parser.add_argument('snapshot', type=Path)
    archive_parser.add_argument('previous', type=Path)
    pack_parser = commands.add_parser('pack')
    pack_parser.add_argument('snapshot', type=Path)
    pack_parser.add_argument('bundle', type=Path)
    check_parser = commands.add_parser('check-before-publish')
    check_parser.add_argument('stable', type=Path)
    check_parser.add_argument('test', type=Path)
    finish_parser = commands.add_parser('finish')
    finish_parser.add_argument('work', type=Path)
    renew_parser = commands.add_parser('renew-inputs')
    renew_parser.add_argument('snapshot', type=Path)
    renew_parser.add_argument('work', type=Path)
    recover_parser = commands.add_parser('recover-renewal')
    recover_parser.add_argument('previous', type=Path)
    recover_parser.add_argument('candidate', type=Path)
    recover_parser.add_argument('protected_tip')
    args = parser.parse_args()
    if args.operation == 'plan':
        status, stable, test, previous = plan(args.work, args.version, args.protected_tip)
        with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
            output.write(f'status={status}\nstable={stable}\ntest={test}\nprevious={previous or ""}\n')
    elif args.operation == 'sign':
        sign(args.work, args.previous, args.destination, unsigned=args.unsigned)
    elif args.operation == 'archive':
        archive(args.snapshot, args.previous)
    elif args.operation == 'pack':
        pack_snapshot(args.snapshot, args.bundle)
    elif args.operation == 'check-before-publish':
        check_before_publish(args.stable, args.test)
    elif args.operation == 'renew-inputs':
        args.work.mkdir()
        renew_inputs(args.snapshot, args.work, os.environ['GITHUB_SHA'])
    elif args.operation == 'recover-renewal':
        prepared = recover_renewal(args.previous, args.candidate, args.protected_tip)
        with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
            output.write(f'prepared={str(prepared).lower()}\n')
    else:
        work = args.work
        manifest = json.loads((work / 'manifest.json').read_bytes())
        promotion.finish(manifest, work / 'packages', work / 'changelogs')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error))
