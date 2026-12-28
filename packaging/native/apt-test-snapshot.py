#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Stage an unsigned Test APT snapshot from an approved build and retained history."""
from __future__ import annotations

import argparse
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
import gzip
import importlib.util
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import tempfile


def load_neighbor(name: str):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + '.py'))
    if spec is None or spec.loader is None:
        raise RuntimeError(f'{name} unavailable')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


builder = load_neighbor('build-local-apt-repository')
static = load_neighbor('prepare-static-apt')
KEEP_VERSIONS = 8
KEEP_HASHES = 16  # Per architecture and algorithm, including the two current indexes.
MAX_SNAPSHOT = 1024 * 1024 * 1024
MANIFEST = Path('test/provenance.json')
POOL = Path('test/pool/main/p/pxe-tools')
CHANGELOGS = Path('test/changelogs/main')
DIST = Path('dists/test')
channel = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'ci/apt_channel.py'))
PACKAGES = channel['PACKAGE_NAMES']
EXCHANGE_NAMES = channel['EXCHANGE_NAMES']
VERSION = r'[0-9][A-Za-z0-9.+~\-]{0,40}'


def read_json(path: Path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 64 * 1024:
        raise ValueError('invalid Test manifest file')
    return json.loads(path.read_bytes())


def validate_manifest(manifest: dict) -> None:
    if (not isinstance(manifest, dict) or type(manifest.get('schema')) is not int or manifest['schema'] not in (1, 2)
            or not isinstance(manifest.get('version'), str) or not re.fullmatch(VERSION, manifest['version'])
            or type(manifest.get('sequence')) is not int or manifest['sequence'] < 1
            or type(manifest.get('numbered')) is not bool
            or not isinstance(manifest.get('packages'), dict) or set(manifest['packages']) != set(EXCHANGE_NAMES if manifest['schema'] == 2 else PACKAGES)):
        raise ValueError('invalid Test package manifest')
    for architecture, package in manifest['packages'].items():
        if (not isinstance(package, dict)
                or not isinstance(package.get('asset'), str)
                or not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9.+_~-]*\.deb', package['asset'])
                or not isinstance(package.get('sha256'), str)
                or not re.fullmatch(static.HEX, package['sha256'])
                or type(package.get('size')) is not int or not 1 <= package['size'] <= static.LIMIT):
            raise ValueError(f'invalid Test artifact for {architecture}')


def choose_versions(previous: list, incoming: dict | None) -> list:
    if not isinstance(previous, list) or len(previous) > KEEP_VERSIONS:
        raise ValueError('invalid number of retained Test versions')
    by_version = {}
    sequences = set()
    for manifest in previous:
        validate_manifest(manifest)
        version, sequence = manifest['version'], manifest['sequence']
        if version in by_version or sequence in sequences:
            raise ValueError('duplicate version or commit sequence in Test history')
        by_version[version] = manifest
        sequences.add(sequence)
    if incoming is not None:
        validate_manifest(incoming)
        version, sequence = incoming['version'], incoming['sequence']
        if version in by_version:
            if by_version[version] != incoming:
                raise ValueError('Test version already has different provenance')
        elif sequence in sequences:
            raise ValueError('Test commit sequence already has a version')
        by_version[version] = incoming
    return sorted(by_version.values(), key=lambda manifest: manifest['sequence'], reverse=True)[:KEEP_VERSIONS]


def paragraphs(data: bytes):
    for stanza in data.strip().split(b'\n\n'):
        values = dict(line.split(': ', 1) for line in stanza.decode('utf-8').splitlines() if ': ' in line)
        yield stanza, values


def copy_package(stage: Path, previous: Path | None, source: Path | None, manifest: dict,
                 architecture: str) -> tuple:
    asset = manifest['packages'][architecture]
    checksum = asset['sha256']
    relative = POOL / f'pxe-tools-{checksum}.deb'
    if source is not None:
        origin = source / asset['asset']
    else:
        origin = previous / relative
    if origin.is_symlink() or not origin.is_file() or origin.stat().st_size != asset['size']:
        raise ValueError('Test package missing or size differs from manifest')
    target = stage / relative
    if target.exists():
        raise ValueError('more than one Test artifact uses the same package path')
    shutil.copyfile(origin, target)
    if target.stat().st_size != asset['size'] or static.digest(target) != checksum:
        raise ValueError('Test package differs from manifest')
    names = EXCHANGE_NAMES if manifest['schema'] == 2 else PACKAGES
    return (names[architecture], manifest['version'], architecture.removeprefix('transition-'),
            str(relative), checksum, str(asset['size']))


def copy_changelog(stage: Path, previous: Path | None, source: Path | None,
                   identity: tuple) -> None:
    package, version, _, filename, _, _ = identity
    basename = f'{package}_{version}_changelog'
    relative = CHANGELOGS / package[0] / package / basename
    note = source / basename if source is not None else previous / relative
    if note.is_symlink() or not note.is_file() or not 1 <= note.stat().st_size <= static.LIMIT:
        raise ValueError('numbered Test version is missing a changelog')
    contents = note.read_bytes()
    if not contents.startswith(f'{package} ({version}) '.encode('ascii')):
        raise ValueError('Test changelog header differs from the version')
    target = stage / relative
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(contents)
    (stage / filename).with_suffix('.changelog').write_bytes(contents)


def retain_indexes(stage: Path, previous: Path, directory: Path, paths: set[str]) -> None:
    for algorithm in ('SHA256', 'SHA512'):
        source = previous / directory / 'by-hash' / algorithm
        target = stage / directory / 'by-hash' / algorithm
        # Retain the immediate predecessor first when its packages remain available.
        index_files = (previous / directory / 'Packages', previous / directory / 'Packages.gz')
        preferred = [static.digest(path, algorithm.lower()) for path in index_files]
        ordered = sorted(source.iterdir(), key=lambda path: (path.name not in preferred, path.name))
        count = len(list(target.iterdir()))
        for path in ordered:
            if count >= KEEP_HASHES:
                break
            if (target / path.name).exists():
                continue
            data = path.read_bytes()
            if data.startswith(b'\x1f\x8b'):
                with gzip.open(path, 'rb') as compressed:
                    data = compressed.read(static.LIMIT + 1)
            if len(data) > static.LIMIT or not all(
                    fields.get('Filename') in paths for _, fields in paragraphs(data)):
                continue
            shutil.copyfile(path, target / path.name)
            count += 1


def stage_indexes(stage: Path, previous: Path | None, expected: set[tuple]) -> None:
    index = list(paragraphs(builder.command('apt-ftparchive', 'packages', str(POOL), cwd=stage)))
    identity_fields = ('Package', 'Version', 'Architecture', 'Filename', 'SHA256', 'Size')
    identities = [tuple(fields.get(name) for name in identity_fields) for _, fields in index]
    if len(identities) != len(expected) or set(identities) != expected:
        raise ValueError('indexed Test package metadata differs from approved artifacts')
    for architecture in ('amd64', 'arm64'):
        directory = DIST / 'main' / f'binary-{architecture}'
        selected = [stanza for stanza, fields in index if fields['Architecture'] in (architecture, 'all')]
        builder.write_index(stage / directory, b'\n\n'.join(selected) + b'\n\n')
        if previous is not None:
            retain_indexes(stage, previous, directory, {entry[3] for entry in expected})


def stage_release(stage: Path) -> None:
    settings = {'Origin': 'PXE Tools', 'Label': 'PXE Tools', 'Suite': 'test', 'Codename': 'test',
                'Architectures': 'amd64 arm64', 'Components': 'main', 'Acquire-By-Hash': 'yes',
                'Description': 'PXE Tools Test repository'}
    options = [item for name, value in settings.items()
               for item in ('-o', f'APT::FTPArchive::Release::{name}={value}')]
    release = builder.command('apt-ftparchive', *options, 'release', str(DIST), cwd=stage)
    files = static.inventory(stage, 'test')
    if sum((stage / relative).stat().st_size for relative in files) > MAX_SNAPSHOT:
        raise ValueError('Test snapshot exceeds the archive size budget')
    expires = format_datetime(datetime.now(timezone.utc) + timedelta(days=7), usegmt=True)
    metadata = (
        f'X-PXE-Snapshot-SHA256: {static.snapshot_digest(stage, files, "test")}\n'
        f'X-PXE-Test-Provenance-SHA256: {static.digest(stage / MANIFEST)}\n'
        'Changelogs: https://packages.pxetools.com/apt/test/changelogs/@CHANGEPATH@_changelog\n'
        f'Valid-Until: {expires}\n'
    )
    (stage / DIST / 'Release').write_bytes(metadata.encode('ascii') + release)
    static.validate_release(stage, files | {str(DIST / 'Release')}, 'test')


def stage_snapshot(output: Path, previous: Path | None = None, manifest: Path | None = None,
                   packages: Path | None = None, changelogs: Path | None = None) -> None:
    if (output.exists() or output.is_symlink() or not output.parent.is_dir() or output.parent.is_symlink()
            or (previous is not None and output.resolve().is_relative_to(previous.resolve()))):
        raise ValueError('Test snapshot output must be a new directory')
    if ((manifest is None) != (packages is None) or (manifest is None and changelogs is not None)
            or (manifest is None and previous is None)):
        raise ValueError('supply a prior snapshot or both an approved manifest and its packages')
    if any(path is not None and (path.is_symlink() or not path.is_dir()) for path in (packages, changelogs)):
        raise ValueError('package and changelog inputs must be regular directories')
    incoming = read_json(manifest) if manifest is not None else None
    if manifest is not None:
        validate_manifest(incoming)
        if incoming['numbered'] and changelogs is None:
            raise ValueError('numbered Test versions require the approved changelogs')
    history = []
    if previous is not None:
        # Recovery authenticates the preceding snapshot before invoking this builder.
        # Check its exact file inventory again, also permitting unsigned PR fixtures.
        static.validate_release(previous, static.inventory(previous, 'test'), 'test', allow_expired=True)
        history = read_json(previous / MANIFEST)
    versions = choose_versions(history, incoming)
    if not versions:
        raise ValueError('Test snapshot requires at least one approved version')
    with tempfile.TemporaryDirectory(prefix='.pxe-test-', dir=output.parent) as temp:
        stage = Path(temp) / 'snapshot'
        (stage / POOL).mkdir(parents=True)
        expected = set()
        for proof in versions:
            selected = proof is incoming
            for architecture in proof['packages']:
                identity = copy_package(stage, previous, packages if selected else None, proof, architecture)
                expected.add(identity)
                if proof['numbered']:
                    copy_changelog(stage, previous, changelogs if selected else None, identity)
        (stage / MANIFEST).write_text(json.dumps(versions, sort_keys=True, indent=2) + '\n', encoding='utf-8')
        stage_indexes(stage, previous, expected)
        stage_release(stage)
        os.rename(stage, output)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('--previous', type=Path)
    parser.add_argument('--manifest', type=Path)
    parser.add_argument('--packages', type=Path)
    parser.add_argument('--changelogs', type=Path)
    args = parser.parse_args()
    stage_snapshot(args.output, args.previous, args.manifest, args.packages, args.changelogs)


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, RuntimeError) as exc:
        raise SystemExit(str(exc))
