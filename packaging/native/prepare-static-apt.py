#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Validate and stage a signed APT snapshot for a static Worker; never deploy it."""
from __future__ import annotations

import argparse
from datetime import datetime, timedelta, timezone
from email.utils import parsedate_to_datetime
import gzip
import hashlib
import os
from pathlib import Path
import re
import runpy
import shutil
import tempfile

LIMIT = 25 * 1024 * 1024
MAX_FILES = 20_000
HEX = r'[0-9a-f]{64}'
HEX512 = r'[0-9a-f]{128}'
RELEASE_FILES = {'InRelease', 'Release', 'Release.gpg'}
PROOF = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'ci/apt-proof.py'))


def digest(path: Path, algorithm: str = 'sha256') -> str:
    with path.open('rb') as source:
        return hashlib.file_digest(source, algorithm).hexdigest()


def allowed(relative: str, suite: str = 'stable') -> bool:
    if suite not in ('stable', 'test'):
        raise ValueError('unsupported APT suite')
    prefix = 'test/' if suite == 'test' else ''
    fixed = {f'dists/{suite}/{name}' for name in RELEASE_FILES}
    if suite == 'test':
        fixed.add('test/provenance.json')
    else:
        fixed.update(('stable-provenance.json', 'stable-package-grace.json'))
    index = rf'dists/{suite}/main/binary-(?:amd64|arm64)'
    return (relative in fixed
            or re.fullmatch(rf'{index}/Packages(?:\.gz)?', relative) is not None
            or re.fullmatch(rf'{index}/by-hash/SHA256/{HEX}', relative) is not None
            or re.fullmatch(rf'{index}/by-hash/SHA512/{HEX512}', relative) is not None
            or re.fullmatch(rf'{prefix}changelogs/main/(?:p/(pxe-tools(?:-ansible)?)/\1|t/(twt-deploy(?:-ansible)?)/\2)_[0-9][A-Za-z0-9.+~\-]{{0,100}}_changelog', relative) is not None
            or re.fullmatch(rf'{prefix}pool/main/p/pxe-tools/pxe-tools-{HEX}\.(?:deb|changelog)', relative) is not None)


def inventory(root: Path, suite: str) -> set[str]:
    if root.is_symlink() or not root.is_dir():
        raise ValueError('snapshot must be a regular directory')
    files = set()
    for directory, dirs, names in os.walk(root, followlinks=False):
        for name in dirs + names:
            path = Path(directory) / name
            if path.is_symlink():
                raise ValueError('snapshot must not contain symlinks')
        for name in names:
            path = Path(directory) / name
            relative = path.relative_to(root).as_posix()
            if not path.is_file() or not allowed(relative, suite) or path.stat().st_size > LIMIT:
                raise ValueError(f'unexpected or oversized asset: {relative}')
            files.add(relative)
            match = re.search(rf'({HEX})(?:\.deb)?$', relative) if '/SHA512/' not in relative else re.search(rf'({HEX512})$', relative)
            algorithm = 'sha512' if '/SHA512/' in relative else 'sha256'
            if match and digest(path, algorithm) != match.group(1):
                raise ValueError(f'content-addressed object is corrupt: {relative}')
    if len(files) > MAX_FILES:
        raise ValueError('snapshot contains too many static assets')
    for relative in files:
        if relative.endswith('.changelog') and relative.removesuffix('.changelog') + '.deb' not in files:
            raise ValueError(f'changelog has no corresponding package: {relative}')

    return files


def validate(root: Path, keyring: Path, primary: str, signing: str | None, *, allow_expired: bool = False,
             suite: str = 'stable', previous: bool = False) -> None:
    if keyring.is_symlink() or not keyring.is_file():
        raise ValueError('trusted public keyring must be a regular file')
    if not all(re.fullmatch(r'(?:[0-9A-F]{40}|[0-9A-F]{64})', value) for value in (primary, signing) if value is not None):
        raise ValueError('full uppercase primary and signing fingerprints are required')
    files = inventory(root, suite)
    release_dir = root / 'dists' / suite
    release = release_dir / 'Release'
    signed = release_dir / 'InRelease'
    detached = release_dir / 'Release.gpg'
    if not all(path.is_file() for path in (release, signed, detached)):
        raise ValueError('signed release metadata is incomplete')

    with tempfile.TemporaryDirectory(prefix='pxe-release-verify-') as temporary:
        clear = Path(temporary) / 'release'
        keyring, primary, signing = PROOF['verify_signature'](
            keyring, signed, signing, primary, output=clear, previous=previous)
        PROOF['verify_signature'](keyring, detached, signing, primary, release)
        if clear.read_bytes() != release.read_bytes():
            raise ValueError('InRelease and Release differ')

    validate_release(root, files, suite, allow_expired=allow_expired)


def validate_release(root: Path, files: set[str], suite: str, *, allow_expired: bool = False) -> None:
    release_dir = f'dists/{suite}'
    prefix = 'test/' if suite == 'test' else ''
    text = (root / release_dir / 'Release').read_text(encoding='utf-8')
    architectures = re.findall(r'(?m)^Architectures: (.+)$', text)
    expected = (['amd64 arm64'],) if suite == 'test' else (['amd64'], ['amd64 arm64'])
    if architectures not in expected:
        raise ValueError('unsupported release architectures')
    architectures = architectures[0].split()
    for relative in files:
        match = re.match(rf'{release_dir}/main/binary-([^/]+)/', relative)
        if match and match[1] not in architectures:
            raise ValueError('snapshot contains an unadvertised architecture')
    for line in (f'Suite: {suite}', f'Codename: {suite}', 'Acquire-By-Hash: yes'):
        if line not in text.splitlines():
            raise ValueError('release metadata is not suitable for static publication')
    expires = re.findall(r'(?m)^Valid-Until: (.+)$', text)
    if len(expires) != 1 or (not allow_expired and parsedate_to_datetime(expires[0]) <= datetime.now(timezone.utc) + timedelta(hours=1)):
        raise ValueError('release metadata expires too soon')
    snapshot_hashes = re.findall(r'(?m)^X-PXE-Snapshot-SHA256: ([0-9a-f]{64})$', text)
    if snapshot_hashes != [snapshot_digest(root, files, suite)]:
        raise ValueError('signed snapshot object manifest does not match')
    if suite == 'test':
        proof = 'test/provenance.json'
        checksums = re.findall(r'(?m)^X-PXE-Test-Provenance-SHA256: ([0-9a-f]{64})$', text)
        if proof not in files or checksums != [digest(root / proof)]:
            raise ValueError('Test manifest does not match its signed checksum')
    section = re.search(r'(?ms)^SHA256:\s*\n((?: [^\n]+\n)+)', text)
    if not section:
        raise ValueError('release metadata lacks SHA256 checksums')
    entries = {}
    for line in section.group(1).splitlines():
        checksum, size, name = line.split()
        if name in entries or not re.fullmatch(HEX, checksum):
            raise ValueError('invalid release checksums')
        entries[name] = checksum, int(size)
    sha512_section = re.search(r'(?ms)^SHA512:\s*\n((?: [^\n]+\n)+)', text)
    if not sha512_section:
        raise ValueError('release metadata lacks SHA512 checksums')
    sha512_entries = {}
    for line in sha512_section.group(1).splitlines():
        checksum, size, name = line.split()
        if name in sha512_entries or not re.fullmatch(HEX512, checksum):
            raise ValueError('invalid SHA512 release checksums')
        sha512_entries[name] = checksum, int(size)
    for architecture in architectures:
        index_dir = root / release_dir / f'main/binary-{architecture}'
        for name in ('Packages', 'Packages.gz'):
            index = index_dir / name
            for algorithm, checksums in (('sha256', entries), ('sha512', sha512_entries)):
                checksum, size = checksums.get(f'main/binary-{architecture}/{name}', ('', -1))
                by_hash = index_dir / 'by-hash' / algorithm.upper() / checksum
                if (not index.is_file() or not by_hash.is_file() or index.stat().st_size != size
                        or digest(index, algorithm) != checksum or digest(by_hash, algorithm) != checksum):
                    raise ValueError(f'signed {algorithm} index or by-hash object is missing or corrupt')
        with gzip.open(index_dir / 'Packages.gz', 'rb') as compressed:
            if compressed.read(LIMIT + 1) != (index_dir / 'Packages').read_bytes():
                raise ValueError('compressed index differs from its uncompressed form')
        paragraphs = (index_dir / 'Packages').read_text(encoding='utf-8').strip().split('\n\n')
        if not paragraphs or not paragraphs[0]:
            raise ValueError('the signed package index is empty')
        for paragraph in paragraphs:
            fields = dict(line.split(': ', 1) for line in paragraph.splitlines() if ': ' in line)
            name, checksum = fields.get('Filename', ''), fields.get('SHA256', '')
            if (not re.fullmatch(rf'{prefix}pool/main/p/pxe-tools/pxe-tools-{HEX}\.deb', name)
                    or not re.fullmatch(HEX, checksum) or fields.get('Architecture') not in (architecture, 'all')):
                raise ValueError('package index has an unexpected path, checksum or architecture')
            package = root / name
            if name not in files or digest(package) != checksum or package.stat().st_size != int(fields.get('Size', '-1')):
                raise ValueError('package is absent or differs from its signed index')


def snapshot_digest(root: Path, files: set[str], suite: str) -> str:
    metadata = {f'dists/{suite}/{name}' for name in RELEASE_FILES}
    rows = []
    for relative in sorted(files - metadata):
        path = root / relative
        rows.append(f'{digest(path)} {path.stat().st_size} {relative}\n')
    return hashlib.sha256(''.join(rows).encode('utf-8')).hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('snapshot', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--keys', type=Path, default=PROOF['KEY_DIRECTORY'])
    parser.add_argument('--keyring', type=Path)
    parser.add_argument('--primary-fingerprint')
    parser.add_argument('--signing-fingerprint')
    parser.add_argument('--test-snapshot', type=Path)
    parser.add_argument('--replaced', choices=('stable', 'test'))
    parser.add_argument('--unsigned', action='store_true', help='stage unsigned fixtures for a local dry run')
    args = parser.parse_args()
    if args.replaced == 'test' and args.test_snapshot is None:
        parser.error('the replaced Test suite is missing')
    snapshot, output = args.snapshot.absolute(), args.output.absolute()
    override = (args.keyring, args.primary_fingerprint, args.signing_fingerprint)
    if any(override) and not all(override):
        parser.error('the Stable override requires a keyring and both fingerprints')
    keys = {suite: PROOF['channel_keys'](suite, args.keys) for suite in ('stable', 'test')}
    if args.keyring is not None:
        keys['stable'] = (args.keyring.absolute(), args.primary_fingerprint.upper(), args.signing_fingerprint.upper())
    if (output.exists() or output.is_symlink() or not output.parent.is_dir() or output.parent.is_symlink()
            or output.resolve().is_relative_to(snapshot.resolve())
            or (args.test_snapshot and output.resolve().is_relative_to(args.test_snapshot.resolve()))):
        raise ValueError('output must be a new path in an existing directory')
    def validate_stage(root: Path, suite: str, *, allow_expired: bool = False) -> None:
        if args.unsigned:
            files = inventory(root, suite)
            if files & {f'dists/{suite}/InRelease', f'dists/{suite}/Release.gpg'}:
                raise ValueError('unsigned staging requires unsigned fixture inputs')
            validate_release(root, files, suite, allow_expired=allow_expired)
        else:
            keyring, primary, signing = keys[suite]
            strict = suite == args.replaced or (suite == 'stable' and args.keyring is not None)
            validate(root, keyring, primary, signing if strict else None,
                     suite=suite, allow_expired=allow_expired, previous=not strict)

    validate_stage(snapshot, 'stable')
    with tempfile.TemporaryDirectory(prefix='.pxe-static-', dir=output.parent) as temporary:
        candidate = Path(temporary) / 'assets'
        candidate.mkdir()
        shutil.copytree(snapshot, candidate / 'apt', symlinks=True)
        validate_stage(candidate / 'apt', 'stable')
        test_headers = ''
        if args.test_snapshot is not None:
            test = args.test_snapshot.absolute()
            validate_stage(test, 'test', allow_expired=True)
            staged_test = shutil.copytree(test, Path(temporary) / 'test-snapshot', symlinks=True)
            validate_stage(staged_test, 'test', allow_expired=True)
            os.rename(staged_test / 'dists/test', candidate / 'apt/dists/test')
            os.rename(staged_test / 'test', candidate / 'apt/test')
            test_headers = (
                '/apt/test/changelogs/*\n  Cache-Control: no-cache, max-age=0, must-revalidate\n'
                '/apt/test/provenance.json\n  Cache-Control: no-cache, max-age=0, must-revalidate\n'
                '/apt/test/pool/main/p/pxe-tools/*.deb\n  Cache-Control: public, max-age=31536000, immutable\n'
                '/apt/test/pool/main/p/pxe-tools/*.changelog\n'
                '  Cache-Control: no-cache, max-age=0, must-revalidate\n'
                '  Content-Type: text/plain; charset=utf-8\n')
        (candidate / '_headers').write_text(
            '/apt/dists/*\n  Cache-Control: no-cache, max-age=0, must-revalidate\n'
            '/apt/changelogs/*\n  Cache-Control: no-cache, max-age=0, must-revalidate\n'
            '/apt/pool/main/p/pxe-tools/*.deb\n  Cache-Control: public, max-age=31536000, immutable\n'
            '/apt/pool/main/p/pxe-tools/*.changelog\n'
            '  Cache-Control: no-cache, max-age=0, must-revalidate\n'
            '  Content-Type: text/plain; charset=utf-8\n' + test_headers, encoding='utf-8')
        for suite, (keyring, primary, signing) in keys.items():
            PROOF['validate_keyring'](keyring, primary, signing)
            shutil.copyfile(keyring, candidate / f'twt-deploy-{suite}-archive-keyring.gpg')
        if sum(path.is_file() for path in candidate.rglob('*')) > MAX_FILES:
            raise ValueError('combined Worker assets exceed the static file limit')
        os.rename(candidate, output)
    print('Validated static APT assets staged locally; no deployment performed.')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, UnicodeError, EOFError) as exc:
        raise SystemExit(str(exc))
