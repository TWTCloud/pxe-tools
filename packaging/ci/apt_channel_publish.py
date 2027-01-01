#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Stage, archive and verify a Test publication without rebuilding packages."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tarfile
import tempfile
import time

import apt_channel as channel
import rpm_channel


TAG_FILE = Path('packaging/ci/snapshot-release-tag.txt')
TEST_ARCHIVE = re.compile(
    r'test-snapshot-(?P<run>[1-9][0-9]*)-(?P<attempt>[1-9][0-9]*)-'
    r'(?P<previous>[0-9a-f]{64}|initial)-(?P<signed>[0-9a-f]{64})-'
    r'(?P<operation>build-[1-9][0-9]*|renew)\.tar\.gz'
)
TEST_ARCHIVE_LIMIT = 1024**3
# Leave room below GitHub's 2 GiB per-asset ceiling. Stable retains its pool.
STABLE_ARCHIVE_LIMIT = 1900 * 1024**2
MAX_FILES = 20_000
NATIVE = Path('packaging/native')


def snapshot_tag():
    tag = TAG_FILE.read_text().strip()
    if not re.fullmatch(r'apt-snapshots(?:-[a-z0-9]+)*', tag):
        raise ValueError('invalid persistent snapshot release tag')
    return tag


def archive_assets():
    release = channel.api(f'releases/tags/{snapshot_tag()}')
    if (release.get('tag_name') != snapshot_tag() or release.get('draft') is not False
            or not channel.integer(release.get('id'))):
        raise ValueError('persistent APT snapshot release is unavailable')
    pages = json.loads(channel.command('gh', 'api', '--paginate', '--slurp',
                      f'repos/{channel.REPOSITORY}/releases/{release["id"]}/assets?per_page=100'))
    assets = [asset for page in pages for asset in page]
    return assets


def live(suite):
    if suite not in ('stable', 'test'):
        raise ValueError('invalid APT suite')
    return channel.fetch(f'dists/{suite}/InRelease', channel.METADATA_LIMIT)


def signature_path(root, suite):
    return root / f'dists/{suite}/InRelease'


def validate_tree(root, suite, *, allow_expired=False, previous=False):
    if suite not in ('stable', 'test'):
        raise ValueError('invalid APT suite')
    validator = runpy.run_path(str(NATIVE / 'prepare-static-apt.py'))['validate']
    keyring, primary, signing = channel.channel_keys(suite)
    validator(root, keyring, primary, None if previous else signing,
              suite=suite, allow_expired=allow_expired, previous=previous)


def unpack_snapshot(archive, destination, *, limit=STABLE_ARCHIVE_LIMIT):
    with tarfile.open(archive, 'r:gz') as bundle:
        members, names, size = [], set(), 0
        for member in bundle:
            path = Path(member.name)
            if (path.is_absolute() or '..' in path.parts or path.parts[:1] != ('snapshot',)
                    or not (member.isdir() or member.isfile()) or path in names
                    or member.size < 0):
                raise ValueError('unsafe APT snapshot archive')
            names.add(path)
            members.append(member)
            size += member.size
            if len(members) > MAX_FILES or size > limit:
                raise ValueError('APT snapshot archive exceeds the staging budget')
        destination.mkdir()
        bundle.extractall(destination, members=members, filter='data')
    return destination / 'snapshot'


def download_snapshot(asset, destination, *, limit=STABLE_ARCHIVE_LIMIT):
    if (not channel.integer(asset.get('id')) or asset.get('state') != 'uploaded'
            or not channel.integer(asset.get('size')) or asset['size'] > limit
            or not channel.matches('sha256:' + channel.DIGEST, asset.get('digest'))):
        raise ValueError('invalid GitHub snapshot archive metadata')
    with tempfile.TemporaryDirectory(prefix='pxe-test-archive-') as temporary:
        archive = Path(temporary) / 'snapshot.tar.gz'
        with archive.open('xb') as output:
            subprocess.run(['gh', 'api', '-H', 'Accept: application/octet-stream',
                            f'repos/{channel.REPOSITORY}/releases/assets/{asset["id"]}'],
                           stdout=output, check=True, timeout=300)
        if (archive.stat().st_size != asset['size']
                or f'sha256:{channel.file_hash(archive)}' != asset['digest']):
            raise ValueError('snapshot archive differs from its stored digest')
        return unpack_snapshot(archive, destination, limit=limit)


def test_archives():
    return sorted((entry for entry in archive_assets() if TEST_ARCHIVE.fullmatch(entry['name'])
                   and not (entry.get('state') == 'starter' and entry.get('size') == 0)),
                  key=lambda entry: entry['id'], reverse=True)


def recover_test(destination, operation=None):
    archives = test_archives()
    served = live('test')
    if not archives:
        if served is not None:
            raise ValueError('public Test exists without its persistent snapshot')
        return None, False
    latest = archives[0]
    snapshot = download_snapshot(latest, destination, limit=TEST_ARCHIVE_LIMIT)
    receipt = TEST_ARCHIVE.fullmatch(latest['name'])
    signed = signature_path(snapshot, 'test').read_bytes()
    if hashlib.sha256(signed).hexdigest() != receipt['signed']:
        raise ValueError('archived Test signature differs from its receipt')
    if signed == served:
        validate_tree(snapshot, 'test', allow_expired=True, previous=True)
        return snapshot, False
    previous = 'initial' if served is None else hashlib.sha256(served).hexdigest()
    if operation is not None and receipt['operation'] == operation and receipt['previous'] == previous:
        # Resume the same signed candidate. Never reconstruct from an older
        # archive or make a different publication over an uncertain deployment.
        validate_tree(snapshot, 'test')
        return snapshot, True
    raise ValueError('most recent Test snapshot does not match public InRelease')


def stable_snapshot(destination):
    recovery = runpy.run_path(str(Path(__file__).with_name('worker-snapshot.py')))
    recovery['recover'](destination, False, read_only=True)
    return destination / 'snapshot'


def check_renewal():
    release = channel.public_release('stable')
    if not channel.matches(channel.DIGEST, channel.field(release, 'X-PXE-Snapshot-SHA256')):
        raise ValueError('public Stable index lacks its signed snapshot digest')
    stable_assets = []
    for asset in archive_assets():
        match = re.fullmatch(r'snapshot-([1-9][0-9]*)-([1-9][0-9]*)\.tar\.gz', asset['name'])
        if match and not (asset.get('state') == 'starter' and asset.get('size') == 0):
            stable_assets.append((tuple(map(int, match.groups())), asset))
    if not stable_assets:
        raise ValueError('Stable renewal archive is missing')
    _, latest = max(stable_assets, key=lambda record: record[0])
    if (latest.get('state') != 'uploaded' or not channel.integer(latest.get('size'))
            or latest['size'] > STABLE_ARCHIVE_LIMIT
            or not channel.matches('sha256:' + channel.DIGEST, latest.get('digest'))):
        raise ValueError('Stable renewal archive is unavailable or exceeds its budget')
    print('Public Stable signature, validity and persistent renewal archive verified.')
    print('Supprimez les dossiers previous/ lorsque les deux index en ligne sont signés par leurs clés actives.')


def test_plan(work, protected_tip, run_id, source):
    operation = f'build-{run_id}' if run_id is not None else 'renew'
    stable = stable_snapshot(work / 'stable')
    previous, pending = recover_test(work / 'previous-test', operation)
    if pending:
        return 'resume', stable, previous
    if run_id is None and previous is None:
        return 'noop', stable, None
    snapshot = work / 'next-test'
    args = ['python3', str(NATIVE / 'apt-test-snapshot.py'), str(snapshot)]
    if previous is not None:
        args += ['--previous', str(previous)]
    if run_id is not None:
        packages = work / 'build'
        manifest = channel.download_build(run_id, packages, protected_tip, expected_source=source)
        if previous is not None:
            existing = json.loads((previous / 'test/provenance.json').read_text())
            for entry in existing:
                channel.validate_manifest(entry)
                if entry['version'] == manifest['version']:
                    if entry != manifest:
                        raise ValueError('Test version already has different provenance')
                    return 'noop', stable, previous
            if len(existing) == 8 and manifest['sequence'] < min(entry['sequence'] for entry in existing):
                return 'noop', stable, previous
        args += ['--manifest', str(packages / 'manifest.json'), '--packages', str(packages)]
        if manifest['numbered']:
            notes = work / 'changelogs'
            notes.mkdir()
            for name, data in channel.release_notes(source, manifest['version']).items():
                (notes / name).write_bytes(data)
            args += ['--changelogs', str(notes)]
    subprocess.run(args, check=True)
    return 'sign', stable, snapshot


def stage_assets(stable, test, output, rpm, *, replaced=None):
    args = ['python3', str(NATIVE / 'prepare-static-apt.py'), str(stable), str(output)]
    if test is not None:
        args += ['--test-snapshot', str(test)]
    if replaced is not None:
        args += ['--replaced', replaced]
    subprocess.run(args, check=True)
    rpm_channel.stage(output, rpm)


def archive_test(snapshot, previous, operation):
    if not re.fullmatch(r'build-[1-9][0-9]*|renew', operation):
        raise ValueError('invalid Test operation')
    served = live('test')
    if served != (signature_path(previous, 'test').read_bytes() if previous is not None else None):
        raise ValueError('Test changed between recovery and archive')
    predecessor = 'initial' if served is None else hashlib.sha256(served).hexdigest()
    run, attempt = (int(os.environ[name]) for name in ('GITHUB_RUN_ID', 'GITHUB_RUN_ATTEMPT'))
    signed = channel.file_hash(signature_path(snapshot, 'test'))
    name = f'test-snapshot-{run}-{attempt}-{predecessor}-{signed}-{operation}.tar.gz'
    if not TEST_ARCHIVE.fullmatch(name) or len(archive_assets()) >= 950:
        raise ValueError('invalid or exhausted snapshot archive destination')
    validate_tree(snapshot, 'test')
    with tempfile.TemporaryDirectory(prefix='pxe-test-persist-') as temporary:
        archive = Path(temporary) / name
        with tarfile.open(archive, 'w:gz') as bundle:
            bundle.add(snapshot, 'snapshot')
        if archive.stat().st_size > TEST_ARCHIVE_LIMIT:
            raise ValueError('compressed Test snapshot exceeds its budget')
        subprocess.run(['gh', 'release', 'upload', snapshot_tag(), str(archive),
                        '--repo', channel.REPOSITORY], check=True)


def served_publicly(expected, attempts, delay):
    """Whether every suite serves exactly these signed bytes before the bounded deadline.

    A new Worker version does not reach every edge at once: a read can still
    return the previous index just after another one returned the new one.
    """
    for attempt in range(attempts):
        try:
            if all(live(suite) == signed for suite, signed in expected.items()):
                return True
        except (OSError, ValueError, subprocess.SubprocessError):
            pass
        if attempt + 1 < attempts:
            time.sleep(delay)
    return False


def confirm_live(stable, test, *, replaced=None, attempts=12, delay=10):
    expected = {'stable': signature_path(stable, 'stable').read_bytes(),
                'test': None if test is None else signature_path(test, 'test').read_bytes()}
    if replaced is not None:
        if expected[replaced] is None:
            raise ValueError('the replaced APT suite is missing')
        channel.public_release(replaced, signed=expected[replaced], previous=False)
    if not served_publicly(expected, attempts, delay):
        raise ValueError('both expected public APT suites were not visible before the deadline')


def prune_test(snapshot, *, attempts=12, delay=10):
    if not served_publicly({'test': signature_path(snapshot, 'test').read_bytes()}, attempts, delay):
        raise ValueError('Test must be public before retiring older Test archives')
    archives = test_archives()
    signed = channel.file_hash(signature_path(snapshot, 'test'))
    if not archives or TEST_ARCHIVE.fullmatch(archives[0]['name'])['signed'] != signed:
        raise ValueError('the latest Test archive must be public before retiring older archives')
    for asset in archives[3:]:
        if not channel.integer(asset.get('id')):
            raise ValueError('invalid archived Test asset ID')
        endpoint = f'repos/{channel.REPOSITORY}/releases/assets/{asset["id"]}'
        try:
            subprocess.run(['gh', 'api', '--method', 'DELETE', endpoint],
                           check=True, stderr=subprocess.PIPE, text=True)
        except subprocess.CalledProcessError as error:
            if error.returncode == 1 and error.stderr.strip() == 'unexpected end of JSON input':
                # The DELETE may already have taken effect. Read back this same asset with gh.
                lookup = subprocess.run(['gh', 'api', '--method', 'GET', '--include', '--silent', endpoint],
                                        capture_output=True, text=True, timeout=30)
                status = lookup.stdout.partition('\n')[0]
                if lookup.returncode == 1 and re.fullmatch(r'HTTP/[0-9.]+ 404(?: .*)?', status):
                    continue
            sys.stderr.write(error.stderr)
            raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='operation', required=True)
    for operation in ('recover-stable', 'recover-test'):
        commands.add_parser(operation).add_argument('destination', type=Path)
    plan = commands.add_parser('plan-test')
    plan.add_argument('work', type=Path)
    plan.add_argument('protected_tip')
    plan.add_argument('--run-id', type=int)
    plan.add_argument('--source')
    stage = commands.add_parser('stage')
    stage.add_argument('stable', type=Path)
    stage.add_argument('output', type=Path)
    stage.add_argument('--test', type=Path)
    stage.add_argument('--replaced', choices=('stable', 'test'))
    stage.add_argument('--rpm-channel', choices=rpm_channel.CHANNELS)
    stage.add_argument('--rpm-snapshot', type=Path)
    archive = commands.add_parser('archive-test')
    archive.add_argument('test', type=Path)
    archive.add_argument('intent')
    archive.add_argument('--previous', type=Path)
    check = commands.add_parser('check-stable')
    check.add_argument('stable', type=Path)
    commands.add_parser('check-renewal')
    confirm = commands.add_parser('confirm')
    confirm.add_argument('stable', type=Path)
    confirm.add_argument('--test', type=Path)
    confirm.add_argument('--replaced', choices=('stable', 'test'))
    confirm.add_argument('--prune-test', action='store_true')
    args = parser.parse_args()
    if args.operation == 'recover-stable':
        stable_snapshot(args.destination)
    elif args.operation == 'recover-test':
        recover_test(args.destination)
    elif args.operation == 'plan-test':
        if (args.run_id is None) != (args.source is None):
            parser.error('the build run and its exact source are required together')
        status, stable, test = test_plan(args.work, args.protected_tip, args.run_id, args.source)
        with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
            output.write(f'status={status}\nstable={stable}\ntest={test or ""}\n')
    elif args.operation == 'stage':
        if (args.rpm_channel is None) != (args.rpm_snapshot is None):
            parser.error('a DNF candidate needs both its channel and its snapshot')
        candidates = {} if args.rpm_channel is None else {args.rpm_channel: args.rpm_snapshot}
        stage_assets(args.stable, args.test, args.output, candidates, replaced=args.replaced)
    elif args.operation == 'archive-test':
        archive_test(args.test, args.previous, args.intent)
    elif args.operation == 'check-stable':
        if live('stable') != signature_path(args.stable, 'stable').read_bytes():
            raise ValueError('Stable changed after recovery')
    elif args.operation == 'check-renewal':
        check_renewal()
    else:
        confirm_live(args.stable, args.test, replaced='test' if args.prune_test else args.replaced)
        if args.prune_test:
            prune_test(args.test)


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error))
