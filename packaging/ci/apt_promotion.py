#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Verify the numbered Test packages and complete their Stable promotion."""

import filecmp
import hashlib
import json
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
import time

import apt_channel as channel


def release_tag(version):
    channel.validate_version(version)
    if '+git.' in version:
        raise ValueError('ordinary Test builds cannot be promoted')
    tag = 'v' + version.replace('~', '-')
    subprocess.run(['git', 'check-ref-format', f'refs/tags/{tag}'], check=True)
    return tag


def test_manifest(release, version):
    """Select the version from the provenance file authenticated by InRelease."""
    data = channel.fetch('test/provenance.json', channel.METADATA_LIMIT)
    digest = channel.field(release, 'X-PXE-Test-Provenance-SHA256')
    if data is None or hashlib.sha256(data).hexdigest() != digest:
        raise ValueError('public Test provenance differs from the signed index')
    history = json.loads(data)
    if not isinstance(history, list):
        raise ValueError('malformed public Test provenance')
    for manifest in history:
        channel.validate_manifest(manifest)
    entries = [manifest for manifest in history if manifest['version'] == version]
    if len(entries) != 1 or not entries[0]['numbered']:
        raise ValueError('expected one numbered release still indexed in Test')
    return entries[0]


def checksum_entry(release, algorithm, path):
    section = re.findall(rf'(?m)^{algorithm}:\n((?: [^\n]+\n)+)', release)
    if len(section) != 1:
        raise ValueError(f'expected one {algorithm} section in signed Release')
    entries = [line.split() for line in section[0].splitlines()]
    values = [entry[:2] for entry in entries if len(entry) == 3 and entry[2] == path]
    if len(values) != 1:
        raise ValueError(f'expected one signed {algorithm} checksum for {path}')
    digest, size = values[0]
    length = 64 if algorithm == 'SHA256' else 128
    if not re.fullmatch(rf'[0-9a-f]{{{length}}}', digest) or not re.fullmatch(r'[1-9][0-9]{0,7}', size):
        raise ValueError('invalid signed index digest or size')
    if int(size) > channel.METADATA_LIMIT:
        raise ValueError('public Packages index exceeds its size budget')
    return digest, int(size)


def fetch_after_publication(relative, limit, destination=None, *, deadline):
    missing = False
    for delay in (0, 10, 25, 50):
        if deadline - time.monotonic() <= delay:
            break
        if delay:
            time.sleep(delay)
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        data = channel.fetch(relative, limit, destination, timeout=min(60, remaining))
        if data is not None:
            return data
        missing = True
    if missing:
        raise ValueError(f'Le fichier public {relative} reste indisponible après publication (HTTP 404).')
    raise ValueError(f'Le délai de deux minutes pour vérifier le fichier public {relative} est dépassé.')


def public_index(release, suite, arch, *, fetch=None):
    relative = f'main/binary-{arch}'
    sha256, size256 = checksum_entry(release, 'SHA256', f'{relative}/Packages')
    sha512, size512 = checksum_entry(release, 'SHA512', f'{relative}/Packages')
    data = (fetch or channel.fetch)(f'dists/{suite}/{relative}/by-hash/SHA512/{sha512}', size512)
    if (data is None or len(data) != size512 or len(data) != size256
            or hashlib.sha512(data).hexdigest() != sha512 or hashlib.sha256(data).hexdigest() != sha256):
        raise ValueError(f'public {suite} {arch} index differs from signed Release')
    return data


def check_index(index, suite, arch, manifest):
    expected = {}
    names = channel.PACKAGE_SETS[manifest['schema']]
    for key, metadata in manifest['packages'].items():
        architecture = key.split('-')[-1]
        if architecture in (arch, 'all'):
            expected[names[key], architecture] = (channel.pool_path(suite, metadata['sha256']),
                                                   metadata['sha256'], str(metadata['size']))
    found = {}
    proof = runpy.run_path(str(Path(__file__).with_name('apt-proof.py')))
    for fields in proof['package_stanzas'](index):
        if fields.get('Version') != manifest['version']:
            continue
        key = fields.get('Package'), fields.get('Architecture')
        if key in found:
            raise ValueError('duplicate package for the selected version')
        found[key] = tuple(fields.get(field) for field in ('Filename', 'SHA256', 'Size'))
    if found != expected:
        raise ValueError(f'public {suite} {arch} index differs from the approved version')


def check_indexes(release, suite, manifest, *, fetch=None):
    if channel.field(release, 'Architectures').split() != ['amd64', 'arm64']:
        raise ValueError('promotion requires both supported APT architectures')
    if channel.field(release, 'Acquire-By-Hash') != 'yes':
        raise ValueError('promotion requires immutable Packages paths')
    for arch in ('amd64', 'arm64'):
        check_index(public_index(release, suite, arch, fetch=fetch), suite, arch, manifest)


def copy_public_packages(suite, manifest, packages, approved=None, *, fetch=None):
    packages.mkdir()
    for arch, metadata in manifest['packages'].items():
        path = packages / metadata['asset']
        relative = channel.pool_path(suite, metadata['sha256'])
        if (fetch or channel.fetch)(relative, metadata['size'], path) is None:
            raise ValueError(f'public {suite} {arch} package is missing')
        channel.check_package(path, manifest['version'], arch, metadata, manifest['schema'])
        if approved is not None and not filecmp.cmp(path, approved / path.name, shallow=False):
            raise ValueError(f'public {suite} {arch} bytes differ from the approved build')


def test_packages(release, manifest, build, packages):
    """Use only the bytes currently served by Test, verified against the build."""
    channel.validate_manifest(manifest, build)
    check_indexes(release, 'test', manifest)
    copy_public_packages('test', manifest, packages, approved=build)


def check_stable_release(release, manifest):
    packages = manifest['packages']
    identity = {
        'X-PXE-Package-Version': manifest['version'],
        'X-PXE-Source-Commit': manifest['source_commit'],
        'X-PXE-Build-Run': str(manifest['build_run_id']),
        'X-PXE-Package-SHA256': packages['amd64']['sha256'],
        'X-PXE-Arm64-SHA256': packages['arm64']['sha256'],
        'X-PXE-Ansible-Version': manifest['version'],
        'X-PXE-Ansible-SHA256': packages['all']['sha256'],
    }
    if 'keyring-all' in packages:
        identity['X-PXE-Keyring-SHA256'] = packages['keyring-all']['sha256']
    if any(channel.field(release, field) != value for field, value in identity.items()):
        raise ValueError('public Stable proof differs from the approved Test build')


def prepare(version, work: Path, stable_tree: Path, protected_tip: str):
    """Prepare files for Stable without modifying GitHub or the repository."""
    release_tag(version)
    channel.require_distinct_keys()
    stable = channel.public_release('stable')
    current = channel.validate_version(channel.field(stable, 'X-PXE-Package-Version'))
    already_public = version == current
    packages = work / 'packages'
    if already_public:
        # Recovery validated this snapshot's signature and complete inventory.
        if (stable_tree / 'dists/stable/Release').read_text() != stable:
            raise ValueError('recovered Stable snapshot differs from public signed metadata')
        receipt = stable_tree / 'stable-provenance.json'
        if receipt.is_symlink() or not receipt.is_file() or receipt.stat().st_size > channel.METADATA_LIMIT:
            raise ValueError('the current Stable version has no signed Test promotion proof')
        manifest = json.loads(receipt.read_bytes())
        channel.validate_manifest(manifest)
        if not manifest['numbered'] or manifest['version'] != version:
            raise ValueError('signed Stable snapshot does not match the requested promotion')
        channel.verify_source(manifest, protected_tip)
        check_stable_release(stable, manifest)
        check_indexes(stable, 'stable', manifest)
        copy_public_packages('stable', manifest, packages)
    else:
        if not channel.compare(version, 'gt', current):
            raise ValueError('promotion requires a newer version than public Stable')
        test = channel.public_release('test')
        manifest = test_manifest(test, version)
        build = work / 'build'
        approved = channel.download_build(manifest['build_run_id'], build, protected_tip,
                                          expected_source=manifest['source_commit'])
        if approved != manifest:
            raise ValueError('public Test provenance differs from its immutable build')
        test_packages(test, manifest, build, packages)
    notes = work / 'changelogs'
    notes.mkdir()
    for name, data in channel.release_notes(manifest['source_commit'], version).items():
        (notes / name).write_bytes(data)
    preflight(manifest, packages, notes)
    (work / 'manifest.json').write_text(json.dumps(manifest, sort_keys=True) + '\n')
    return manifest, packages, notes, already_public


def git_tag_commit(tag):
    ref = f'refs/tags/{tag}'
    found = [record['object'] for record in channel.api(f'git/matching-refs/tags/{tag}')
             if record.get('ref') == ref]
    if not found:
        return None
    if len(found) != 1:
        raise ValueError('ambiguous promotion tag reference')
    target = found[0]
    for _ in range(5):
        if not channel.matches(channel.COMMIT, target.get('sha')):
            break
        if target.get('type') == 'commit':
            return target['sha']
        if target.get('type') != 'tag':
            break
        target = channel.api(f'git/tags/{target["sha"]}')['object']
    raise ValueError('promotion tag does not resolve to a commit')


def existing_release(tag):
    records = json.loads(channel.command('gh', 'api', '--paginate', '--slurp',
                                         f'repos/{channel.REPOSITORY}/releases?per_page=100'))
    releases = [release for page in records for release in page if release.get('tag_name') == tag]
    if len(releases) > 1:
        raise ValueError('more than one GitHub release claims the selected tag')
    return releases[0] if releases else None


def core_notes(notes, manifest):
    package = channel.PACKAGE_SETS[manifest['schema']]['amd64']
    return (notes / f'{package}_{manifest["version"]}_changelog').read_text(encoding='utf-8')


def empty_starter(asset):
    return (asset.get('state') == 'starter' and type(asset.get('size')) is int and asset['size'] == 0
            and asset.get('digest') in (None, '', f'sha256:{hashlib.sha256(b"").hexdigest()}'))


def check_release_assets(release, manifest, packages):
    expected = {metadata['asset']: metadata for metadata in manifest['packages'].values()}
    present, names, ids = set(), set(), set()
    for asset in release['assets']:
        name, asset_id = asset.get('name'), asset.get('id')
        metadata = expected.get(name)
        if metadata is None or name in names or not channel.integer(asset_id) or asset_id in ids:
            raise ValueError('existing GitHub release has an unexpected or inconsistent asset')
        names.add(name)
        ids.add(asset_id)
        # A failed GitHub upload can leave an empty starter in the draft. It
        # remains missing until finish has verified public Stable and retries.
        if release['draft'] and empty_starter(asset):
            continue
        if (asset.get('state') != 'uploaded' or asset.get('size') != metadata['size']
                or asset.get('digest') != f'sha256:{metadata["sha256"]}'):
            raise ValueError('existing GitHub release has an unexpected or inconsistent asset')
        data = channel.command('gh', 'api', '-H', 'Accept: application/octet-stream',
                               f'repos/{channel.REPOSITORY}/releases/assets/{asset_id}')
        if data != (packages / name).read_bytes():
            raise ValueError('existing GitHub release asset bytes differ from the approved build')
        present.add(name)
    if not release['draft'] and present != set(expected):
        raise ValueError('published GitHub release lacks the complete approved package set')
    return set(expected) - present


def preflight(manifest, packages, notes):
    channel.validate_manifest(manifest, packages)
    if not manifest['numbered']:
        raise ValueError('promotion requires a numbered Test build')
    tag = release_tag(manifest['version'])
    tagged = git_tag_commit(tag)
    if tagged is not None and tagged != manifest['source_commit']:
        raise ValueError('promotion tag already points to a different commit')
    release = existing_release(tag)
    missing = {package['asset'] for package in manifest['packages'].values()}
    if release is not None:
        if (tagged is None or not channel.integer(release.get('id'))
                or type(release.get('draft')) is not bool or release.get('prerelease') is not False
                or release.get('name') != tag or release.get('body') != core_notes(notes, manifest)):
            raise ValueError('existing GitHub release differs from the approved tag or changelog')
        missing = check_release_assets(release, manifest, packages)
    return tag, tagged, release, missing


def write_api(method, path, values):
    result = subprocess.run(['gh', 'api', '--method', method, f'repos/{channel.REPOSITORY}/{path}',
                             '--input', '-'], input=json.dumps(values).encode(),
                            capture_output=True, check=True, timeout=300)
    return json.loads(result.stdout)


def finish(manifest, packages: Path, notes: Path):
    """Create or complete the release once the approved bytes are public in Stable."""
    tag, tagged, release, missing = preflight(manifest, packages, notes)
    deadline = time.monotonic() + 120

    def fetch(relative, limit, destination=None):
        return fetch_after_publication(relative, limit, destination, deadline=deadline)

    stable = channel.public_release('stable', signed=fetch('dists/stable/InRelease', channel.METADATA_LIMIT))
    check_stable_release(stable, manifest)
    check_indexes(stable, 'stable', manifest, fetch=fetch)
    with tempfile.TemporaryDirectory(prefix='pxe-promoted-apt-') as temporary:
        copy_public_packages('stable', manifest, Path(temporary) / 'public', approved=packages, fetch=fetch)

    if tagged is None:
        write_api('POST', 'git/refs', {'ref': f'refs/tags/{tag}', 'sha': manifest['source_commit']})
        if git_tag_commit(tag) != manifest['source_commit']:
            raise ValueError('GitHub did not create the expected promotion tag')
    if release is None:
        release = write_api('POST', 'releases', {
            'tag_name': tag, 'name': tag, 'body': core_notes(notes, manifest),
            'draft': True, 'prerelease': False, 'make_latest': 'false',
        })
    elif any(asset.get('state') == 'starter' for asset in release['assets']):
        _, _, refreshed, missing = preflight(manifest, packages, notes)
        if refreshed is None or refreshed['id'] != release['id']:
            raise ValueError('GitHub draft changed while verifying public Stable')
        for asset in refreshed['assets']:
            if asset['name'] in missing and asset.get('state') == 'starter':
                path = f'releases/assets/{asset["id"]}'
                current = channel.api(path)
                if (current.get('id') != asset['id'] or current.get('name') != asset['name']
                        or not empty_starter(current)):
                    raise ValueError('GitHub starter asset changed before retry')
                channel.command('gh', 'api', '--method', 'DELETE', f'repos/{channel.REPOSITORY}/{path}')
    if missing:
        channel.command('gh', 'release', 'upload', tag, '--repo', channel.REPOSITORY,
                        *(str(packages / name) for name in sorted(missing)))
    _, _, approved, missing = preflight(manifest, packages, notes)
    if approved is None or release['id'] != approved['id'] or missing:
        raise ValueError('GitHub release changed or did not receive all approved packages')
    if approved['draft']:
        write_api('PATCH', f'releases/{approved["id"]}', {'draft': False, 'make_latest': 'true'})
    elif channel.api('releases/latest').get('id') != approved['id']:
        write_api('PATCH', f'releases/{approved["id"]}', {'make_latest': 'true'})
    latest = channel.api('releases/latest')
    if (latest.get('id') != approved['id'] or latest.get('tag_name') != tag
            or latest.get('draft') is not False or latest.get('prerelease') is not False):
        raise ValueError('GitHub did not present the approved release as latest')
