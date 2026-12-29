#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Verify the source and immutable package set of a main-branch APT build."""

import argparse
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
import hashlib
import io
import json
import os
from pathlib import Path
import re
import runpy
import stat
import subprocess
import tarfile
import tempfile
import time
import zipfile


REPOSITORY = 'TWTCloud/twt-deploy'
LEGACY_REPOSITORY = 'TWTCloud/pxe-tools'
APPLICATION = 'application-ci.yml'
BUILD = 'apt-channel-build.yml'
ARTIFACT = 'pxe-apt-channel-build'
VERSION_FILE = 'packaging/ci/release-version.txt'
EXCHANGE_VERSION = (Path(__file__).resolve().parent / 'apt-exchange-version.txt').read_text().strip()
PACKAGE_NAMES = {'amd64': 'pxe-tools', 'arm64': 'pxe-tools', 'all': 'pxe-tools-ansible'}
EXCHANGE_NAMES = {'amd64': 'twt-deploy', 'arm64': 'twt-deploy', 'all': 'twt-deploy-ansible',
                  **{'transition-' + key: name for key, name in PACKAGE_NAMES.items()}}
PROOF = runpy.run_path(str(Path(__file__).with_name('apt-proof.py')))
channel_keys = PROOF['channel_keys']
require_distinct_keys = PROOF['require_distinct_keys']
KEYRING_PACKAGE = 'twt-deploy-archive-keyring'
KEYRING_NAMES = {**EXCHANGE_NAMES, 'keyring-all': KEYRING_PACKAGE}
ORDINARY_BUILD_SCHEMA = 4
PACKAGE_SETS = {1: PACKAGE_NAMES, 2: EXCHANGE_NAMES, 3: KEYRING_NAMES, ORDINARY_BUILD_SCHEMA: KEYRING_NAMES}
ORIGIN = 'https://packages.pxetools.com/apt/'
DEB_LIMIT = 25 * 1024 * 1024
METADATA_LIMIT = 1024 * 1024
COMMIT = r'[0-9a-f]{40}'
DIGEST = r'[0-9a-f]{64}'
PLAN_FIELDS = {
    'schema', 'repository', 'source_commit', 'sequence', 'application_run_id',
    'build_run_id', 'version', 'stable_version', 'numbered',
}


def command(*args, timeout=300):
    return subprocess.check_output(args, timeout=timeout)


def git(*args):
    return command('git', *args).decode().strip()


def api(path):
    return json.loads(command('gh', 'api', f'repos/{REPOSITORY}/{path}'))


def integer(value):
    return type(value) is int and 0 < value < 10**20


def matches(pattern, value):
    return isinstance(value, str) and re.fullmatch(pattern, value) is not None


def validate_version(version):
    if not matches(r'[0-9][A-Za-z0-9.+~\-]{0,40}', version):
        raise ValueError('unsupported APT channel version')
    subprocess.run(['dpkg', '--validate-version', version], check=True)
    if not compare(version, 'ge', '0.1.0~beta1') or not compare(version, 'lt', '0.2~'):
        raise ValueError('APT channel version is outside the module compatibility range')
    return version


def compare(left, relation, right):
    result = subprocess.run(['dpkg', '--compare-versions', left, relation, right], check=False)
    if result.returncode not in (0, 1):
        raise ValueError('Debian version comparison failed')
    return result.returncode == 0


def test_version(base_version, sequence, source):
    return validate_version(f'{base_version}+git.{sequence}.{source[:12]}')


def asset_name(version, key, schema=1):
    names = PACKAGE_SETS[schema]
    return f"{names[key]}_{version.replace('~', '-')}_{key.split('-')[-1]}.deb"


def pool_path(suite, checksum):
    prefix = 'test/' if suite == 'test' else ''
    return f'{prefix}pool/main/p/pxe-tools/pxe-tools-{checksum}.deb'


def file_hash(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def check_package(path, version, arch, metadata, schema=1):
    names = PACKAGE_SETS[schema]
    if (path.is_symlink() or not path.is_file() or path.stat().st_size != metadata['size']
            or file_hash(path) != metadata['sha256']):
        raise ValueError(f'{arch} package bytes differ from the build manifest')
    for field, expected in (('Package', names[arch]), ('Version', version), ('Architecture', arch.split('-')[-1])):
        if command('dpkg-deb', '--field', str(path), field).decode().strip() != expected:
            raise ValueError(f'{arch} package {field} differs from the build manifest')

    if 'keyring-all' in names and arch in ('amd64', 'arm64'):
        depends = command('dpkg-deb', '--field', str(path), 'Depends').decode().split(',')
        if f'{KEYRING_PACKAGE} (>= {version})' not in {item.strip() for item in depends}:
            raise ValueError(f'{arch} package lacks the matching archive keyring dependency')


def check_keyring_sources(path, source):
    data = command('dpkg-deb', '--fsys-tarfile', path)
    with tarfile.open(fileobj=io.BytesIO(data), mode='r:') as archive:
        members = [member for member in archive if not member.isdir()]
        expected = {f'usr/share/keyrings/twt-deploy-{suite}-archive-keyring.gpg': suite
                    for suite in ('stable', 'test')}
        if len(members) != len(expected) or {member.name.removeprefix('./') for member in members} != set(expected):
            raise ValueError('archive keyring package has an unexpected file inventory')
        for member in members:
            suite = expected[member.name.removeprefix('./')]
            if (not member.isfile() or member.size > METADATA_LIMIT
                    or archive.extractfile(member).read() != command(
                        'git', 'show', f'{source}:packaging/ci/keys/{suite}/archive.gpg')):
                raise ValueError(f'{suite} keyring package bytes differ from the build source')


def validate_plan(plan):
    # Signed Test and Stable snapshots retain the repository name of their build.
    if (not isinstance(plan, dict) or set(plan) != PLAN_FIELDS
            or type(plan['schema']) is not int or plan['schema'] not in PACKAGE_SETS
            or plan['repository'] not in (REPOSITORY, LEGACY_REPOSITORY)
            or not matches(COMMIT, plan['source_commit'])
            or not all(integer(plan[key]) for key in ('sequence', 'application_run_id', 'build_run_id'))
            or type(plan['numbered']) is not bool):
        raise ValueError('unexpected APT channel build manifest fields')
    version = validate_version(plan['version'])
    stable = validate_version(plan['stable_version'])
    if not compare(version, 'gt', stable):
        raise ValueError('Test version must be newer than the approved Stable version at build time')
    if plan['numbered']:
        if plan['schema'] == ORDINARY_BUILD_SCHEMA:
            raise ValueError('schema 4 is reserved for ordinary Test builds')
        if '+git.' in version:
            raise ValueError('numbered release cannot use the Test build suffix')
    else:
        # Schema 4 may use the version tracked in the source commit. The
        # publisher rechecks that version against Git in verify_source.
        base_version = stable
        if plan['schema'] == ORDINARY_BUILD_SCHEMA:
            base_version = validate_version(version.partition('+git.')[0])
        if not compare(base_version, 'ge', stable) or version != test_version(
                base_version, plan['sequence'], plan['source_commit']):
            raise ValueError('ordinary Test version does not match the main commit')


def validate_manifest(manifest, packages=None):
    if not isinstance(manifest, dict) or set(manifest) != PLAN_FIELDS | {'packages'}:
        raise ValueError('unexpected APT channel build manifest fields')
    validate_plan({key: manifest[key] for key in PLAN_FIELDS})
    members = manifest['packages']
    schema = manifest['schema']
    names = PACKAGE_SETS[schema]
    if not isinstance(members, dict) or set(members) != set(names):
        raise ValueError('build manifest must describe the complete package set')
    for arch, metadata in members.items():
        if (not isinstance(metadata, dict) or set(metadata) != {'asset', 'sha256', 'size'}
                or metadata['asset'] != asset_name(manifest['version'], arch, schema)
                or not matches(DIGEST, metadata['sha256'])
                or not integer(metadata['size']) or metadata['size'] > DEB_LIMIT):
            raise ValueError(f'invalid {arch} package manifest')
        if packages is not None:
            check_package(packages / metadata['asset'], manifest['version'], arch, metadata, schema)


def write_manifest(plan, packages):
    validate_plan(plan)
    schema = plan['schema']
    names = PACKAGE_SETS[schema]
    if {path.name for path in packages.iterdir()} != {asset_name(plan['version'], arch, schema) for arch in names}:
        raise ValueError('unexpected build output file set')
    members = {}
    for arch in names:
        name = asset_name(plan['version'], arch, schema)
        path = packages / name
        if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= DEB_LIMIT:
            raise ValueError(f'invalid {arch} build output')
        members[arch] = {'asset': name, 'sha256': file_hash(path), 'size': path.stat().st_size}
    manifest = dict(plan, packages=members)
    validate_manifest(manifest, packages)
    if 'keyring-all' in members:
        check_keyring_sources(packages / members['keyring-all']['asset'], plan['source_commit'])
    (packages / 'manifest.json').write_text(json.dumps(manifest, sort_keys=True) + '\n')
    return manifest


def check_run(record, run_id, workflow, source, *, completed=True):
    repositories = (record.get('repository') or {}, record.get('head_repository') or {})
    repository_id = os.environ.get('GITHUB_REPOSITORY_ID')
    if (not integer(run_id) or not matches(COMMIT, source)
            or record.get('id') != run_id or record.get('path') != f'.github/workflows/{workflow}'
            or any(repo.get('full_name') != REPOSITORY
                   and (repo.get('full_name') != LEGACY_REPOSITORY or str(repo.get('id')) != repository_id)
                   for repo in repositories)
            or record.get('event') != 'push' or record.get('head_branch') != 'main'
            or record.get('head_sha') != source or record.get('run_attempt') != 1
            or (completed and (record.get('status') != 'completed'
                               or record.get('conclusion') != 'success'))):
        raise ValueError(f'{workflow} did not succeed in its first attempt on the exact main push')


def application_run(source):
    # Both workflows are triggered by the same push. Waiting for the actual
    # conclusion preserves the push SHA even if main advances in the meantime.
    deadline = time.monotonic() + 26 * 60
    while time.monotonic() < deadline:
        records = api(f'actions/workflows/{APPLICATION}/runs?branch=main&event=push&head_sha={source}')
        runs = records['workflow_runs']
        if len(runs) > 1:
            raise ValueError('ambiguous Application behavior run on the main push')
        if runs:
            record = runs[0]
            check_run(record, record['id'], APPLICATION, source, completed=False)
            if record.get('status') == 'completed':
                check_run(record, record['id'], APPLICATION, source)
                return record['id']
        time.sleep(10)
    raise ValueError('Application behavior did not finish in time on the main push')


def fetch(relative, limit, destination=None, *, origin=ORIGIN, timeout=None):
    if not matches(r'[A-Za-z0-9.+~/_-]+', relative) or '..' in relative.split('/'):
        raise ValueError('unsafe origin path')
    with tempfile.TemporaryDirectory(prefix='pxe-apt-public-') as temporary:
        output = Path(temporary) / 'asset'
        result = command('curl', '--proto', '=https', '--silent', '--show-error',
                         '--max-time', '60' if timeout is None else str(timeout), '--max-filesize', str(limit),
                         '--user-agent', 'curl/8.14.1', '--header', 'Cache-Control: no-cache',
                         '--output', str(output),
                         '--write-out', '%{http_code}', origin + relative,
                         **({} if timeout is None else {'timeout': timeout}))
        if result == b'404':
            return None
        if result != b'200' or output.stat().st_size > limit:
            raise ValueError(f'unexpected public response for {relative}')
        if destination is None:
            return output.read_bytes()
        with destination.open('xb') as stream, output.open('rb') as source:
            while block := source.read(1024 * 1024):
                stream.write(block)
        return destination


def public_release(suite, *, allow_expired=False, signed=None, previous=True):
    if suite not in ('stable', 'test'):
        raise ValueError('unsupported APT suite')
    if signed is None:
        signed = fetch(f'dists/{suite}/InRelease', METADATA_LIMIT)
    if signed is None:
        raise ValueError(f'public {suite} index is missing')
    with tempfile.TemporaryDirectory(prefix='pxe-channel-proof-') as temporary:
        signature, clear = (Path(temporary) / name for name in ('InRelease', 'Release'))
        signature.write_bytes(signed)
        keyring, primary, signing = channel_keys(suite)
        PROOF['verify_signature'](keyring, signature, None if previous else signing, primary,
                                  output=clear, previous=previous)
        text = clear.read_text()
    if field(text, 'Suite') != suite or field(text, 'Codename') != suite:
        raise ValueError('public APT suite differs from signed metadata')
    expires = parsedate_to_datetime(field(text, 'Valid-Until'))
    if expires.tzinfo is None or (not allow_expired and expires <= datetime.now(timezone.utc)):
        raise ValueError(f'public {suite} index has expired')
    return text


def field(text, name):
    values = [line.removeprefix(name + ': ') for line in text.splitlines()
              if line.startswith(name + ':')]
    if len(values) != 1 or values[0].startswith(name + ':'):
        raise ValueError(f'missing or ambiguous APT field {name}')
    return values[0]


def tracked_version(source):
    return validate_version(git('show', f'{source}:{VERSION_FILE}'))


def release_notes(source, version):
    validate_version(version)
    notes = {}
    names = EXCHANGE_NAMES if compare(version, 'ge', EXCHANGE_VERSION) else PACKAGE_NAMES
    for name in sorted(set(names.values())):
        filename = f'{name}_{version}_changelog'
        data = command('git', 'show', f'{source}:packaging/changelogs/{filename}')
        if len(data) > METADATA_LIMIT or not data.startswith(f'{name} ({version}) '.encode()):
            raise ValueError(f'changelog header does not match {filename}')
        notes[filename] = data
    return notes


def version_for_commit(source, stable, sequence, *, base=None, schema=ORDINARY_BUILD_SCHEMA):
    tracked = tracked_version(source)
    parent = tracked_version(base or f'{source}^1')
    if tracked != parent:
        if not compare(tracked, 'gt', parent):
            raise ValueError('the tracked release version must increase')
        release_notes(source, tracked)
        return tracked, True
    if schema == ORDINARY_BUILD_SCHEMA:
        base_version = tracked if compare(tracked, 'gt', stable) else stable
        return test_version(base_version, sequence, source), False

    # Keep verifying existing build artifacts with their original version rule.
    snapshot = test_version(stable, sequence, source)
    if compare(tracked, 'gt', stable) and not compare(snapshot, 'lt', tracked):
        raise ValueError('Test version must sort below the pending numbered release')
    return snapshot, False


def make_plan(source, pr_base=None):
    if not matches(COMMIT, source) or git('rev-parse', 'HEAD') != source:
        raise ValueError('plan checkout is not the exact source')
    sequence = int(git('rev-list', '--first-parent', '--count', source))
    if pr_base is not None:
        if not matches(COMMIT, pr_base):
            raise ValueError('invalid pull request base commit')
        pr_base = git('merge-base', source, pr_base)
        stable = tracked_version(pr_base)
    else:
        stable = validate_version(field(public_release('stable'), 'X-PXE-Package-Version'))
    version, numbered = version_for_commit(source, stable, sequence, base=pr_base)
    if numbered and pr_base is None:
        require_distinct_keys()
    plan = {
        'schema': 3 if numbered else ORDINARY_BUILD_SCHEMA,
        'repository': REPOSITORY, 'source_commit': source, 'sequence': sequence,
        'application_run_id': int(os.environ['GITHUB_RUN_ID']) if pr_base else application_run(source),
        'build_run_id': int(os.environ['GITHUB_RUN_ID']),
        'version': version, 'stable_version': stable, 'numbered': numbered,
    }
    validate_plan(plan)
    return plan


def verify_source(manifest, protected_tip):
    source = manifest['source_commit']
    if (not matches(COMMIT, protected_tip)
            or source not in git('rev-list', '--first-parent', protected_tip).splitlines()
            or int(git('rev-list', '--first-parent', '--count', source)) != manifest['sequence']):
        raise ValueError('build source is not the exact main commit in the manifest')
    expected = version_for_commit(source, manifest['stable_version'], manifest['sequence'], schema=manifest['schema'])
    if (manifest['version'], manifest['numbered']) != expected:
        raise ValueError('manifest version differs from the approved product source')


def extract_artifact(archive, directory):
    with zipfile.ZipFile(archive) as zipped:
        entries = zipped.infolist()
        names = [entry.filename for entry in entries]
        if (len(names) not in {len(package_set) + 1 for package_set in PACKAGE_SETS.values()}
                or len(set(names)) != len(names) or 'manifest.json' not in names
                or any(stat.S_ISLNK(entry.external_attr >> 16) for entry in entries)
                or zipped.getinfo('manifest.json').file_size > METADATA_LIMIT):
            raise ValueError('unexpected APT build artifact contents')
        data = zipped.read('manifest.json')
        manifest = json.loads(data)
        validate_manifest(manifest)
        if set(names) != {'manifest.json'} | {item['asset'] for item in manifest['packages'].values()}:
            raise ValueError('unexpected APT build artifact contents')
        directory.mkdir()
        for metadata in manifest['packages'].values():
            name = metadata['asset']
            if name not in names or zipped.getinfo(name).file_size != metadata['size']:
                raise ValueError('build artifact inventory differs from manifest')
            with zipped.open(name) as source, (directory / name).open('xb') as destination:
                while block := source.read(1024 * 1024):
                    destination.write(block)
        (directory / 'manifest.json').write_bytes(data)
    validate_manifest(manifest, directory)
    return manifest


def download_build(run_id, directory, protected_tip, *, expected_source=None):
    if not integer(run_id):
        raise ValueError('invalid build run ID')
    record = api(f'actions/runs/{run_id}')
    source = record.get('head_sha')
    check_run(record, run_id, BUILD, source)
    if expected_source is not None and source != expected_source:
        raise ValueError('build head differs from the triggering push or the signed Test manifest')
    artifacts = api(f'actions/runs/{run_id}/artifacts?name={ARTIFACT}')
    if artifacts['total_count'] != 1:
        raise ValueError('expected one immutable APT build artifact')
    artifact = artifacts['artifacts'][0]
    if (artifact.get('name') != ARTIFACT or artifact.get('expired') is not False
            or not integer(artifact.get('id'))
            or not matches('sha256:' + DIGEST, artifact.get('digest'))
            or artifact.get('workflow_run', {}).get('id') != run_id
            or artifact['workflow_run'].get('head_sha') != source):
        raise ValueError('APT build artifact is expired or has different provenance')
    with tempfile.TemporaryDirectory(prefix='pxe-channel-artifact-') as temporary:
        archive = Path(temporary) / 'build.zip'
        with archive.open('xb') as output:
            subprocess.run(['gh', 'api', f'repos/{REPOSITORY}/actions/artifacts/{artifact["id"]}/zip'],
                           stdout=output, check=True, timeout=300)
        if (archive.stat().st_size > len(KEYRING_NAMES) * DEB_LIMIT + METADATA_LIMIT
                or f'sha256:{file_hash(archive)}' != artifact['digest']):
            raise ValueError('downloaded build artifact differs from GitHub digest')
        manifest = extract_artifact(archive, directory)
    if manifest['build_run_id'] != run_id or manifest['source_commit'] != source:
        raise ValueError('build manifest belongs to a different run or commit')
    check_run(api(f'actions/runs/{manifest["application_run_id"]}'), manifest['application_run_id'],
              APPLICATION, source)
    verify_source(manifest, protected_tip)
    has_keyring = 'keyring-all' in manifest['packages']
    if not has_keyring and compare(manifest['version'], 'ge', EXCHANGE_VERSION):
        raise ValueError('TWT Deploy publication requires the approved archive keyring package')
    if has_keyring:
        check_keyring_sources(directory / manifest['packages']['keyring-all']['asset'], source)
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='operation', required=True)
    plan = commands.add_parser('plan')
    plan.add_argument('source')
    plan.add_argument('output', type=Path)
    plan.add_argument('--pr-base', help='use the PR merge base instead of the public Stable index')
    manifest = commands.add_parser('manifest')
    manifest.add_argument('plan', type=Path)
    manifest.add_argument('packages', type=Path)
    args = parser.parse_args()
    if args.operation == 'plan':
        args.output.write_text(json.dumps(make_plan(args.source, args.pr_base), sort_keys=True) + '\n')
    else:
        write_manifest(json.loads(args.plan.read_text()), args.packages)


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error))
