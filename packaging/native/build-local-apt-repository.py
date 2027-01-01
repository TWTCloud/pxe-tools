#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Build an experimental local-only APT repository for the native test packages.

This command does not create a signing key, publish files, or establish trust in
its signer. It expects an experimental pxe-tools-local-test .deb and an existing GnuPG home.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
import gzip
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import stat
import subprocess
import tempfile


CHANGELOG_URI = 'https://packages.pxetools.com/apt/changelogs/@CHANGEPATH@_changelog'
CHANGELOG_SOURCE = Path(__file__).resolve().parents[1] / 'changelogs'
PACKAGE_POOL = 'pool/main/p/pxe-tools'
CHANNEL_METADATA_LIMIT = 1024 * 1024


def stage_changelogs(stage: Path, package_versions: dict[Path, tuple[str, str]], *,
                     channel_changelogs: Path | None = None, channel_version: str | None = None) -> None:
    # Include the tracked history so clients with cached indexes can still
    # look up versions after the next snapshot replaces Packages.
    published = {}
    for source in sorted(CHANGELOG_SOURCE.glob('*_changelog')):
        match = re.fullmatch(r'((?:pxe-tools|twt-deploy)(?:-ansible)?)_([0-9][A-Za-z0-9.+~\-]{0,100})_changelog', source.name)
        if match is None or source.is_symlink() or not source.is_file():
            raise ValueError(f'invalid APT changelog file: {source.name}')
        name, version = match.groups()
        if channel_changelogs is not None and version == channel_version:
            continue
        data = source.read_text(encoding='utf-8')
        if not data.startswith(f'{name} ({version}) '):
            raise ValueError(f'APT changelog header does not match {source.name}')
        target = stage / 'changelogs/main' / name[0] / name / source.name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(data, encoding='utf-8')
        published[name, version] = target
    if channel_changelogs is not None:
        for name in sorted({identity[0] for identity in package_versions.values() if identity[1] == channel_version
                            and identity[0] != 'twt-deploy-archive-keyring'}):
            source = channel_changelogs / f'{name}_{channel_version}_changelog'
            if source.is_symlink() or not source.is_file():
                raise ValueError(f'missing verified Test changelog: {source.name}')
            with source.open('rb') as stream:
                data = stream.read(CHANNEL_METADATA_LIMIT + 1)
            if (len(data) > CHANNEL_METADATA_LIMIT
                    or not data.decode('utf-8').startswith(f'{name} ({channel_version}) ')):
                raise ValueError(f'invalid verified Test changelog: {source.name}')
            target = stage / 'changelogs/main' / name[0] / name / source.name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            published[name, channel_version] = target
    # Ubuntu Update Manager derives a third-party changelog URL from the .deb URL.
    for package, identity in package_versions.items():
        if identity in published:
            shutil.copyfile(published[identity], package.with_suffix('.changelog'))


def command(*args: str, cwd: Path | None = None, pass_fds: tuple[int, ...] = ()) -> bytes:
    return subprocess.run(args, cwd=cwd, check=True, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, pass_fds=pass_fds).stdout


def write_index(index: Path, packages: bytes) -> None:
    index.mkdir(parents=True, exist_ok=True)
    files = {'Packages': packages, 'Packages.gz': gzip.compress(packages, mtime=0)}
    for name, data in files.items():
        (index / name).write_bytes(data)
    # APT chooses the strongest advertised digest (typically SHA512).
    for algorithm in ('sha256', 'sha512'):
        by_hash = index / 'by-hash' / algorithm.upper()
        by_hash.mkdir(parents=True, exist_ok=True)
        for data in files.values():
            (by_hash / hashlib.new(algorithm, data).hexdigest()).write_bytes(data)


def sign_release(release_dir: Path, gnupg_home: Path, fingerprint: str, passphrase_file: Path | None) -> None:
    common = ['gpg', '--homedir', str(gnupg_home), '--batch', '--no-tty',
              '--local-user', fingerprint.upper() + '!', '--digest-algo', 'SHA256']

    def sign(*options: str) -> None:
        if passphrase_file is None:
            command(*common, *options)
            return
        fd = os.open(passphrase_file, os.O_RDONLY | os.O_NOFOLLOW)
        try:
            info = os.fstat(fd)
            if not stat.S_ISREG(info.st_mode) or stat.S_IMODE(info.st_mode) & 0o077:
                raise ValueError('passphrase file must be regular and inaccessible to group and others')
            command(*common, '--pinentry-mode', 'loopback', '--passphrase-fd', str(fd),
                    *options, pass_fds=(fd,))
        finally:
            os.close(fd)

    sign('--output', str(release_dir / 'InRelease'), '--clearsign', str(release_dir / 'Release'))
    sign('--armor', '--output', str(release_dir / 'Release.gpg'), '--detach-sign',
         str(release_dir / 'Release'))
    command('gpg', '--homedir', str(gnupg_home), '--batch', '--verify', str(release_dir / 'InRelease'))
    command('gpg', '--homedir', str(gnupg_home), '--batch', '--verify', str(release_dir / 'Release.gpg'),
            str(release_dir / 'Release'))


def stage_channel_manifest(stage: Path, manifest: Path, version: str, source: str,
                           run_id: str, checksums: dict[str, str]) -> None:
    if not manifest.is_file() or manifest.is_symlink() or manifest.stat().st_size > 64 * 1024:
        raise ValueError('invalid Stable channel manifest file')
    raw = manifest.read_bytes()
    data = json.loads(raw)
    if (not isinstance(data, dict) or data.get('numbered') is not True
            or data.get('version') != version or data.get('source_commit') != source
            or str(data.get('build_run_id')) != run_id or not isinstance(data.get('packages'), dict)):
        raise ValueError('Stable channel manifest does not describe the selected candidate')
    packages = data['packages']
    if set(packages) != set(checksums) or any(
            not isinstance(packages[arch], dict) or packages[arch].get('sha256') != checksum
            for arch, checksum in checksums.items()):
        raise ValueError('Stable channel manifest package checksums differ')
    (stage / 'stable-provenance.json').write_bytes(raw)


def verify_previous_snapshot(previous: Path) -> str:
    spec = importlib.util.spec_from_file_location('apt_static', Path(__file__).with_name('prepare-static-apt.py'))
    if spec is None or spec.loader is None:
        raise RuntimeError('APT static snapshot verification unavailable')
    static = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(static)
    files = static.inventory(previous, 'stable')
    static.validate_release(previous, files, 'stable', allow_expired=True)
    return (previous / 'dists/stable/Release').read_text(encoding='utf-8')


def build(package: Path, destination: Path, gnupg_home: Path | None, fingerprint: str | None,
          valid_days: int = 7, ansible_package: Path | None = None, *,
          arm64_package: Path | None = None,
          release_candidate: bool = False, passphrase_file: Path | None = None,
          previous: Path | None = None, source_commit: str | None = None,
          build_run_id: str | None = None, approved_package_sha256: str | None = None,
          approved_arm64_sha256: str | None = None,
          approved_ansible_sha256: str | None = None, previous_keyring: Path | None = None,
          previous_primary_fingerprint: str | None = None,
          previous_signing_fingerprint: str | None = None,
          channel_manifest: Path | None = None, channel_changelogs: Path | None = None,
          unsigned: bool = False, transition_packages=(), keyring_package=None) -> None:
    if release_candidate and ((ansible_package is None) != (approved_ansible_sha256 is None)):
        raise ValueError('the production module and its approved SHA256 must be supplied together')
    if approved_ansible_sha256 is not None and (not release_candidate or not re.fullmatch(r'[a-f0-9]{64}', approved_ansible_sha256)):
        raise ValueError('invalid approved module SHA256')
    if keyring_package is not None and (channel_manifest is None
            or not re.fullmatch(r'[a-f0-9]{64}', keyring_package[1])):
        raise ValueError('the archive keyring requires an approved channel manifest and SHA256')
    keyring_name = 'twt-deploy-archive-keyring'
    renamed = bool(transition_packages)
    if renamed and (not release_candidate or not arm64_package or not ansible_package or channel_manifest is None
                    or len(transition_packages) != 3):
        raise ValueError('the exchange requires both architectures and the three approved transition packages')
    provenance = (source_commit, build_run_id, approved_package_sha256)
    if channel_manifest is not None and not (
            release_candidate and arm64_package and ansible_package and all(provenance)):
        raise ValueError('Stable channel manifest requires provenance for the production package set')
    if channel_changelogs is not None and (channel_manifest is None or channel_changelogs.is_symlink()
                                           or not channel_changelogs.is_dir()):
        raise ValueError('Stable channel changelogs require a manifest and a regular directory')
    if release_candidate and (arm64_package is None) != (approved_arm64_sha256 is None):
        raise ValueError('the arm64 package and its approved SHA256 must be supplied together')
    if approved_arm64_sha256 is not None and (not release_candidate or not all(provenance)
                                             or not re.fullmatch(r'[a-f0-9]{64}', approved_arm64_sha256)):
        raise ValueError('the arm64 package requires complete approved build provenance')
    if release_candidate and ansible_package is not None and not all(provenance):
        raise ValueError('the production module requires complete build provenance')
    if any(value is not None for value in provenance):
        if (not release_candidate or not all(value is not None for value in provenance)
                or not re.fullmatch(r'[a-f0-9]{40}', source_commit or '')
                or not re.fullmatch(r'[1-9][0-9]{0,19}', build_run_id or '')
                or not re.fullmatch(r'[a-f0-9]{64}', approved_package_sha256 or '')):
            raise ValueError('complete approved build provenance is required')
    if arm64_package is not None and previous is not None and not release_candidate:
        raise ValueError('the additional arm64 test package requires a new local repository')
    for candidate in (package, ansible_package, arm64_package,
                      keyring_package[0] if keyring_package else None, *(path for path, _ in transition_packages)):
        if candidate is not None and (not candidate.is_absolute() or candidate.is_symlink() or not candidate.is_file()):
            raise ValueError('each package must be an absolute regular file')
    if not destination.is_absolute() or not destination.parent.is_dir() or destination.parent.is_symlink():
        raise ValueError('destination must be an absolute path in an existing directory')
    if destination.exists() or destination.is_symlink():
        raise FileExistsError('destination already exists')
    if unsigned:
        if not release_candidate or any(value is not None for value in (gnupg_home, fingerprint, passphrase_file,
                previous_keyring, previous_primary_fingerprint, previous_signing_fingerprint)):
            raise ValueError('unsigned release fixtures cannot take signing options')
    else:
        if (gnupg_home is None or not gnupg_home.is_absolute()
                or gnupg_home.is_symlink() or not gnupg_home.is_dir()):
            raise ValueError('an explicit GnuPG home is required')
        if not re.fullmatch(r'(?:[0-9A-Fa-f]{40}|[0-9A-Fa-f]{64})', fingerprint or ''):
            raise ValueError('a complete signing-key fingerprint is required')
    if passphrase_file is not None and (not passphrase_file.is_absolute() or passphrase_file.is_symlink()
                                        or not passphrase_file.is_file()):
        raise ValueError('passphrase file must be an absolute regular file')
    if previous is not None and (not previous.is_absolute() or previous.is_symlink() or not previous.is_dir()):
        raise ValueError('previous repository must be an absolute directory')
    previous_identity = (previous_primary_fingerprint, previous_signing_fingerprint)
    previous_fingerprints = (value for value in previous_identity if value is not None)
    if previous_keyring is not None or any(value is not None for value in previous_identity):
        if (not release_candidate or previous is None or previous_keyring is None
                or not previous_keyring.is_absolute() or previous_keyring.is_symlink()
                or not previous_keyring.is_file()
                or previous_primary_fingerprint is None
                or not all(re.fullmatch(r'(?:[0-9A-Fa-f]{40}|[0-9A-Fa-f]{64})', value)
                           for value in previous_fingerprints)):
            raise ValueError('previous snapshot verification requires a public keyring and full fingerprints')
    if not 1 <= valid_days <= 31:
        raise ValueError('validity must be between 1 and 31 days')
    required_tools = ['apt-ftparchive', 'dpkg-deb', 'dpkg']
    if not unsigned:
        required_tools.append('gpg')
    if previous_keyring is not None:
        required_tools.append('gpgv')
    for binary in required_tools:
        if not shutil.which(binary):
            raise RuntimeError(f'{binary} is required')

    with tempfile.TemporaryDirectory(prefix='.pxe-apt-', dir=destination.parent) as temporary:
        stage = Path(temporary) / 'repository'
        pool = stage / PACKAGE_POOL
        pool.mkdir(parents=True)
        # A content-addressed filename keeps old package URLs immutable when
        # a later repository revision contains a different package.
        versions = {}
        package_versions = {}
        current_digests = {}
        identities = {}
        base_name = 'twt-deploy' if renamed else 'pxe-tools' if release_candidate else 'pxe-tools-local-test'
        module_name = base_name + '-ansible' if release_candidate else 'pxe-tools-ansible-local-test'
        transition_entries = {architecture: (path, checksum) for architecture, (path, checksum)
                              in zip(('amd64', 'arm64', 'all'), transition_packages)}
        if any(not re.fullmatch(r'[a-f0-9]{64}', checksum) for _, checksum in transition_entries.values()):
            raise ValueError('invalid approved transition checksum')
        base_architectures = ('all', 'amd64') if release_candidate or previous is not None else ('all', 'amd64', 'arm64')
        if arm64_package is not None:
            base_architectures = ('amd64',)
        index_architectures = set()
        for candidate, expected, architectures in (
                (package, base_name, base_architectures),
                (arm64_package, base_name, ('arm64',)),
                (ansible_package, module_name, ('all',)),
                (keyring_package[0] if keyring_package else None, keyring_name, ('all',)),
                *((path, 'pxe-tools-ansible' if arch == 'all' else 'pxe-tools', (arch,))
                  for arch, (path, _) in transition_entries.items())):
            if candidate is None:
                continue
            partial = pool / '.package-copy'
            digest = hashlib.sha256()
            descriptor = os.open(candidate, os.O_RDONLY | os.O_NOFOLLOW)
            with os.fdopen(descriptor, 'rb') as source, partial.open('xb') as target:
                if not stat.S_ISREG(os.fstat(source.fileno()).st_mode):
                    raise ValueError('package must be a regular file')
                while block := source.read(1024 * 1024):
                    digest.update(block)
                    target.write(block)
            copied = pool / f'pxe-tools-{digest.hexdigest()}.deb'
            if copied.exists():
                raise ValueError('the same package was supplied twice')
            os.rename(partial, copied)

            # Validate the exact copied bytes that will enter the signed index.
            def field(name: str) -> str:
                return command('dpkg-deb', '--field', str(copied), name).decode('utf-8').strip()

            architecture = field('Architecture')
            if field('Package') != expected or architecture not in architectures:
                raise ValueError(f'expected {expected} for {" or ".join(architectures)}')
            if release_candidate:
                if expected == keyring_name:
                    approved_digest = keyring_package[1]
                elif renamed and expected in ('pxe-tools', 'pxe-tools-ansible'):
                    approved_digest = transition_entries[architecture][1]
                else:
                    approved_digest = (approved_ansible_sha256 if expected == module_name
                                       else approved_arm64_sha256 if architecture == 'arm64' else approved_package_sha256)
                if approved_digest is not None and digest.hexdigest() != approved_digest:
                    raise ValueError('package differs from approved build provenance')
                current_digests[expected, architecture] = digest.hexdigest()
            version = field('Version')
            if not re.fullmatch(r'[0-9][A-Za-z0-9.+:~\-]{0,100}', version):
                raise ValueError('unsupported package version')
            subprocess.run(['dpkg', '--validate-version', version], check=True, capture_output=True)
            if expected == base_name:
                if expected in versions and versions[expected] != version:
                    raise ValueError('both architectures must use the same base version')
                index_architectures.add('amd64' if architecture == 'all' else architecture)
            if renamed and version != versions.get(base_name, version):
                raise ValueError('the exchange packages must use the same Debian version')
            versions[expected] = version
            identities[copied] = expected, architecture, version
            if release_candidate:
                package_versions[copied] = expected, version
            if expected == 'pxe-tools-ansible-local-test':
                depends = [item.strip() for item in field('Depends').split(',')]
                if 'pxe-tools-local-test (>= 0.0.1~local2)' not in depends or 'ansible-core' not in depends:
                    raise ValueError('the optional package must depend on the compatible base and Ansible Core')
            if renamed and expected in ('pxe-tools', 'pxe-tools-ansible'):
                replacement = base_name if expected == 'pxe-tools' else module_name
                if field('Section') != 'oldlibs' or field('Pre-Depends') != f'{replacement} (>= {version})':
                    raise ValueError('the transition package must pre-depend on its replacement')
            if renamed and expected in (base_name, module_name):
                previous_name = expected.replace('twt-deploy', 'pxe-tools')
                cutoff = (Path(__file__).resolve().parents[1] / 'ci/apt-exchange-version.txt').read_text().strip()
                replacement = f'{previous_name} (<< {cutoff})'
                if field('Breaks') != replacement or field('Replaces') != replacement or field('Provides'):
                    raise ValueError('the renamed package must break and replace older packages')
            if expected == module_name and release_candidate:
                depends = [item.strip() for item in field('Depends').split(',')]
                minimum = version if renamed else '0.1.0~beta1'
                if ('ansible-core' not in depends or f'{base_name} (>= {minimum})' not in depends
                        or f'{base_name} (<< 0.2~)' not in depends
                        or subprocess.run(['dpkg', '--compare-versions', versions[base_name], 'ge', minimum]).returncode
                        or subprocess.run(['dpkg', '--compare-versions', versions[base_name], 'lt', '0.2~']).returncode):
                    raise ValueError('the optional module must depend on the approved base and Ansible Core')
        if ansible_package is not None and not release_candidate and subprocess.run(
                ['dpkg', '--compare-versions', versions['pxe-tools-local-test'], 'ge', '0.0.1~local2'],
                check=False).returncode:
            raise ValueError('the optional module requires base version 0.0.1~local2 or later')
        current_paths = set(identities)
        previous_indexed = set()
        cleartext = ''
        extra_release = b''
        if previous is not None:
            def previous_path(relative: str) -> Path:
                result = previous
                for part in Path(relative).parts:
                    result = result / part
                    if result.is_symlink():
                        raise ValueError('previous snapshot contains a symlink')
                return result

            old_release = previous_path('dists/stable/Release' if unsigned else 'dists/stable/InRelease')
            if old_release.is_symlink() or not old_release.is_file():
                raise ValueError('previous signed release is missing')
            if unsigned:
                cleartext = verify_previous_snapshot(previous)
            elif previous_keyring is not None:
                verified = Path(temporary) / 'previous-release'
                proof = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'ci/apt-proof.py'))
                proof['verify_signature'](previous_keyring, old_release,
                                          previous_signing_fingerprint.upper() if previous_signing_fingerprint else None,
                                          previous_primary_fingerprint.upper(), output=verified)
                cleartext = verified.read_text(encoding='utf-8')
            else:
                status = command('gpg', '--homedir', str(gnupg_home), '--batch', '--status-fd', '1',
                                 '--verify', str(old_release)).decode('utf-8')
                signatures = [line.split() for line in status.splitlines() if line.startswith('[GNUPG:] VALIDSIG ')]
                if len(signatures) != 1 or signatures[0][2].upper() != fingerprint.upper():
                    raise ValueError('previous snapshot was not signed by the selected key')
                cleartext = command('gpg', '--homedir', str(gnupg_home), '--batch', '--decrypt',
                                    str(old_release)).decode('utf-8')
            if channel_manifest is not None:
                # Historical pool entries can enter the new index. Authenticate the
                # entire predecessor inventory before admitting any of them.
                if not unsigned and cleartext != verify_previous_snapshot(previous):
                    raise ValueError('previous Release differs from the signed InRelease')
                predecessor = previous_path('dists/stable/InRelease')
                if predecessor.exists() or not unsigned:
                    if not predecessor.is_file():
                        raise ValueError('previous InRelease is not a regular file')
                    with predecessor.open('rb') as stream:
                        signed_bytes = stream.read(CHANNEL_METADATA_LIMIT + 1)
                    if not 1 <= len(signed_bytes) <= CHANNEL_METADATA_LIMIT:
                        raise ValueError('previous InRelease size is invalid')
                    checksum = hashlib.sha256(signed_bytes).hexdigest()
                    extra_release = f'X-PXE-Previous-InRelease-SHA256: {checksum}\n'.encode('ascii')
            if '\nAcquire-By-Hash: yes\n' not in '\n' + cleartext:
                raise ValueError('previous release does not support by-hash')
            sha_section = re.search(r'(?ms)^SHA256:\s*\n((?: [^\n]+\n)+)', cleartext)
            if not sha_section:
                raise ValueError('previous release lacks SHA256 checksums')
            checksums = {}
            for line in sha_section.group(1).splitlines():
                digest, size, name = line.split()
                checksums[name] = (digest, int(size))
            previous_architectures = re.findall(r'(?m)^Architectures: (.+)$', cleartext)
            if previous_architectures not in (['amd64'], ['amd64 arm64']):
                raise ValueError('unsupported previous release architectures')
            old_architectures = previous_architectures[0].split()
            if not set(old_architectures).issubset(index_architectures):
                raise ValueError('cannot remove an architecture from the published repository')
            for architecture in old_architectures:
                old_index_dir = f'dists/stable/main/binary-{architecture}'
                for name in ('Packages', 'Packages.gz'):
                    rel = f'main/binary-{architecture}/{name}'
                    if rel not in checksums:
                        raise ValueError('previous release does not describe its package indexes')
                    digest, size = checksums[rel]
                    if not re.fullmatch(r'[0-9a-f]{64}', digest):
                        raise ValueError('invalid previous index checksum')
                    canonical = previous_path(f'{old_index_dir}/{name}')
                    immutable = previous_path(f'{old_index_dir}/by-hash/SHA256/{digest}')
                    if not canonical.is_file() or not immutable.is_file():
                        raise ValueError('previous signed index or its immutable copy is missing')
                    data = canonical.read_bytes()
                    if len(data) != size or hashlib.sha256(data).hexdigest() != digest or immutable.read_bytes() != data:
                        raise ValueError('previous signed index is inconsistent')
                old_packages = previous_path(f'{old_index_dir}/Packages').read_text(encoding='utf-8')
                for paragraph in old_packages.strip().split('\n\n'):
                    fields = dict(line.split(': ', 1) for line in paragraph.splitlines() if ': ' in line)
                    filename, digest = fields.get('Filename', ''), fields.get('SHA256', '')
                    if not re.fullmatch(rf'{PACKAGE_POOL}/pxe-tools-[0-9a-f]{{64}}\.deb', filename):
                        raise ValueError('previous index refers to an unexpected package path')
                    previous_indexed.add(filename)
                    old_package = previous_path(filename)
                    if not old_package.is_file() or not re.fullmatch(r'[0-9a-f]{64}', digest):
                        raise ValueError('previous package is missing or has no checksum')
                    with old_package.open('rb') as old:
                        if hashlib.file_digest(old, 'sha256').hexdigest() != digest:
                            raise ValueError('previous package does not match its signed index')
            # Only immutable, content-addressed objects are carried forward. Old
            # mutable Release and Packages paths must never overwrite the new ones.
            immutable_roots = [(PACKAGE_POOL, r'pxe-tools-([0-9a-f]{64})\.deb', 'sha256', False)]
            for architecture in old_architectures:
                prefix = f'dists/stable/main/binary-{architecture}/by-hash'
                immutable_roots += [
                    (f'{prefix}/SHA256', r'([0-9a-f]{64})', 'sha256', False),
                    (f'{prefix}/SHA512', r'([0-9a-f]{128})', 'sha512', True),
                ]
            for relative, pattern, algorithm, optional in immutable_roots:
                source = previous_path(relative)
                # Older approved snapshots contain SHA256 only.
                if optional and not source.exists() and not source.is_symlink():
                    continue
                if source.is_symlink() or not source.is_dir():
                    raise ValueError('previous snapshot lacks immutable objects')
                target = stage / relative
                target.mkdir(parents=True, exist_ok=True)
                for item in source.iterdir():
                    if (release_candidate and relative == PACKAGE_POOL
                            and re.fullmatch(r'pxe-tools-[0-9a-f]{64}\.changelog', item.name)
                            and not item.is_symlink() and item.is_file()
                            and item.with_suffix('.deb').is_file()):
                        # Regenerate the notes from the tracked changelog.
                        continue
                    match = re.fullmatch(pattern, item.name)
                    if not match or item.is_symlink() or not item.is_file():
                        raise ValueError('invalid previous immutable object')
                    with item.open('rb') as old:
                        digest = hashlib.file_digest(old, algorithm).hexdigest()
                    if digest != match.group(1):
                        raise ValueError('previous immutable object has an invalid digest')
                    dest = target / item.name
                    if relative == PACKAGE_POOL and release_candidate:
                        old_name = command('dpkg-deb', '--field', str(item), 'Package').decode().strip()
                        old_version = command('dpkg-deb', '--field', str(item), 'Version').decode().strip()
                        if old_name not in ('pxe-tools', 'pxe-tools-ansible', 'twt-deploy', 'twt-deploy-ansible', keyring_name):
                            raise ValueError('unexpected package in previous release pool')
                        old_arch = command('dpkg-deb', '--field', str(item), 'Architecture').decode().strip()
                        current_digest = current_digests.get((old_name, old_arch))
                        if current_digest is not None and old_version == versions[old_name] and digest != current_digest:
                            raise ValueError('Debian version already has different package bytes')
                        package_versions[dest] = old_name, old_version
                        identities[dest] = old_name, old_arch, old_version
                    if dest.exists():
                        if dest.read_bytes() != item.read_bytes():
                            raise ValueError('immutable object collision')
                    else:
                        shutil.copyfile(item, dest)
        now = datetime.now(timezone.utc)
        if channel_manifest is not None:
            retention = runpy.run_path(str(Path(__file__).with_name('apt_stable_retention.py')))
            retained, retention_fields = retention['apply_retention'](
                stage, previous, cleartext, identities, current_paths, previous_indexed, now)
            extra_release += retention_fields
            package_versions = {path: identity for path, identity in package_versions.items() if path.exists()}
        packages = command('apt-ftparchive', 'packages', 'pool', cwd=stage)
        if previous is not None:
            indexed = retained if channel_manifest is not None else current_paths
            filenames = {f'Filename: {path.relative_to(stage).as_posix()}'.encode('ascii') for path in indexed}
            stanzas = packages.rstrip(b'\n').split(b'\n\n')
            packages = b'\n\n'.join(stanza for stanza in stanzas
                                    if filenames.intersection(stanza.splitlines())) + b'\n\n'
        if not packages.strip():
            raise RuntimeError('APT package index is empty')
        for architecture in sorted(index_architectures):
            selected = packages
            if arm64_package is not None:
                architecture_fields = {b'Architecture: all', b'Architecture: ' + architecture.encode('ascii')}
                stanzas = packages.rstrip(b'\n').split(b'\n\n')
                selected = b'\n\n'.join(stanza for stanza in stanzas
                                         if architecture_fields.intersection(stanza.splitlines())) + b'\n\n'
            write_index(stage / 'dists/stable/main' / f'binary-{architecture}', selected)
        settings = {
            'Origin': 'PXE Tools' if release_candidate else 'PXE Tools local test',
            'Label': 'PXE Tools' if release_candidate else 'PXE Tools local test',
            'Suite': 'stable',
            'Codename': 'stable',
            'Architectures': ' '.join(sorted(index_architectures)),
            'Components': 'main',
            'Acquire-By-Hash': 'yes',
            'Description': 'PXE Tools release candidate repository' if release_candidate else 'PXE Tools experimental local test repository',
        }
        options = [item for name, value in settings.items()
                   for item in ('-o', f'APT::FTPArchive::Release::{name}={value}')]
        release_dir = stage / 'dists/stable'
        release = command('apt-ftparchive', *options, 'release', str(release_dir), cwd=stage)
        if b'\nValid-Until:' in b'\n' + release or b'\nSHA256:' not in b'\n' + release:
            raise RuntimeError('unexpected APT Release metadata')
        if release_candidate:
            release = f'Changelogs: {CHANGELOG_URI}\n'.encode('ascii') + release
        # apt-ftparchive does not emit Valid-Until from its Release options.
        expires = format_datetime(now + timedelta(days=valid_days), usegmt=True)
        provenance_fields = ''
        if source_commit is not None:
            provenance_fields = (f'X-PXE-Source-Commit: {source_commit}\n'
                                 f'X-PXE-Build-Run: {build_run_id}\n'
                                 f'X-PXE-Package-SHA256: {approved_package_sha256}\n'
                                 f'X-PXE-Package-Version: {versions[base_name]}\n')
            if arm64_package is not None:
                provenance_fields += f'X-PXE-Arm64-SHA256: {approved_arm64_sha256}\n'
            if keyring_package is not None:
                provenance_fields += f'X-PXE-Keyring-SHA256: {keyring_package[1]}\n'
            if ansible_package is not None:
                provenance_fields += (f'X-PXE-Ansible-SHA256: {approved_ansible_sha256}\n'
                                      f'X-PXE-Ansible-Version: {versions[module_name]}\n')
        release = (f'Valid-Until: {expires}\n' + provenance_fields).encode('ascii') + release
        release = extra_release + release
        (release_dir / 'Release').write_bytes(release)
        # Cover retained objects as well as the current APT index. The manifest
        # is embedded in signed Release and calculated from canonical paths.
        if release_candidate:
            if channel_manifest is not None:
                if versions[base_name] != versions[module_name]:
                    raise ValueError('all promoted packages must use the same Debian version')
                stage_channel_manifest(stage, channel_manifest, versions[base_name],
                                       source_commit, build_run_id, {
                                           'amd64': approved_package_sha256,
                                           'arm64': approved_arm64_sha256,
                                           'all': approved_ansible_sha256,
                                           **({'keyring-all': keyring_package[1]} if keyring_package else {}),
                                           **{'transition-' + arch: checksum
                                              for arch, (_, checksum) in transition_entries.items()},
                                       })
            stage_changelogs(stage, package_versions, channel_changelogs=channel_changelogs,
                             channel_version=versions[base_name] if channel_changelogs else None)
            rows = []
            for path in sorted(stage.rglob('*'), key=Path.as_posix):
                if path.is_file() and path.parent != release_dir:
                    with path.open('rb') as stream:
                        checksum = hashlib.file_digest(stream, 'sha256').hexdigest()
                    rows.append(f'{checksum} {path.stat().st_size} {path.relative_to(stage).as_posix()}\n')
            manifest_hash = hashlib.sha256(''.join(rows).encode('utf-8')).hexdigest()
            release = f'X-PXE-Snapshot-SHA256: {manifest_hash}\n'.encode('ascii') + release
            (release_dir / 'Release').write_bytes(release)
        if not unsigned:
            sign_release(release_dir, gnupg_home, fingerprint, passphrase_file)
        # Reserve the output name exclusively; do not replace an existing tree.
        destination.mkdir(mode=0o700)
        try:
            for item in stage.iterdir():
                os.rename(item, destination / item.name)
            destination.chmod(0o755)
        except BaseException:
            shutil.rmtree(destination)
            raise


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('package', type=Path, help='absolute path to an experimental pxe-tools-local-test .deb')
    parser.add_argument('destination', type=Path, help='new absolute repository directory')
    parser.add_argument('--gnupg-home', type=Path, required=True, help='explicit GnuPG home for signing')
    parser.add_argument('--fingerprint', required=True, help='full fingerprint of the selected signing key')
    parser.add_argument('--passphrase-file', type=Path, help='private file containing the signing passphrase')
    parser.add_argument('--ansible-package', type=Path, help='optional absolute path to the native Ansible test package')
    parser.add_argument('--arm64-package', type=Path, help='additional arm64 test package when the primary package is amd64')
    parser.add_argument('--valid-days', type=int, default=7, help='release validity in days (1–31; default 7)')
    args = parser.parse_args()
    build(args.package, args.destination, args.gnupg_home, args.fingerprint, args.valid_days, args.ansible_package,
          passphrase_file=args.passphrase_file, arm64_package=args.arm64_package)
    print('Built local signed repository:', args.destination)


if __name__ == '__main__':
    main()
