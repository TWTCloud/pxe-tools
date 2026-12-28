#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Verify, recover and stage the DNF channels served next to the APT suites.

The public repository is the only copy of a published channel: each publication
starts from it, after checking its signature and every file that it names.
"""
import argparse
from collections import namedtuple
import gzip
import hashlib
import json
from pathlib import Path
import re
import runpy
import shutil
import subprocess
import tempfile
import time
from xml.etree import ElementTree

import apt_channel as channel


ORIGIN = 'https://packages.pxetools.com/rpm/'
SYSTEM = 'el10'
CHANNELS = {'stable': ('pxe-tools', 'PXE Tools'), 'test': ('pxe-tools-test', 'PXE Tools Test')}
ARCHITECTURES = ('x86_64', 'aarch64')
KEEP_VERSIONS = 8
SIGNED_INDEX = ('repomd.xml.asc', 'repomd.xml')
PUBLIC_KEY = 'RPM-GPG-KEY-twt-deploy-{}'
REPO = '{http://linux.duke.edu/metadata/repo}'
COMMON = '{http://linux.duke.edu/metadata/common}'
Package = namedtuple('Package', 'path version architecture built')


def described(element, namespace, location):
    """Return the location, SHA-256 and size of a file named by the index."""
    href = element.find(namespace + 'location').get('href')
    checksum = element.find(namespace + 'checksum')
    if checksum.get('type') != 'sha256' or not re.fullmatch(location.format(checksum.text), href):
        raise ValueError('unexpected file in the DNF index')
    return href, checksum.text


def check_file(path, checksum):
    if path.is_symlink() or not path.is_file() or channel.file_hash(path) != checksum:
        raise ValueError(f'file differs from the signed DNF index: {path.name}')


def metadata(root, name, keys):
    """List the metadata files of one architecture, once its signature and channel are verified."""
    keyring, primary, signing = keys if keys is not None else (*channel.channel_keys(name)[:2], None)
    index = root / 'repodata/repomd.xml'
    proof = runpy.run_path(str(Path(__file__).with_name('apt-proof.py')))
    proof['verify_signature'](keyring, index.with_name('repomd.xml.asc'), signing, primary, index,
                              previous=keys is None)
    document = ElementTree.parse(index)
    if [tag.text for tag in document.iter(REPO + 'repo')] != [name]:
        raise ValueError(f'the signed DNF index does not describe {name}')
    return {data.get('type'): described(data, REPO, r'repodata/{}-[a-z]+\.xml\.gz')
            for data in document.iter(REPO + 'data')}


def packages(root, files):
    href, checksum = files['primary']
    check_file(root / href, checksum)
    with gzip.open(root / href) as stream:
        for package in ElementTree.parse(stream).iter(COMMON + 'package'):
            href, checksum = described(package, COMMON, r'Packages/twt-deploy-{}\.rpm')
            yield checksum, Package(root / href, package.find(COMMON + 'version').get('ver'),
                                    package.findtext(COMMON + 'arch'), int(package.find(COMMON + 'time').get('build')))


def verify(root, name, keys=None):
    """Refuse a channel unless its signed indexes name exactly its files."""
    found, expected = [], set()
    for architecture in ARCHITECTURES:
        base = root / architecture
        files = metadata(base, name, keys)
        for href, checksum in files.values():
            check_file(base / href, checksum)
            expected.add(base / href)
        for checksum, package in packages(base, files):
            check_file(package.path, checksum)
            if package.architecture != architecture or package.path.stat().st_size > channel.DEB_LIMIT:
                raise ValueError('unexpected architecture or size in the DNF index')
            expected.add(package.path)
            found.append(package)
        expected.update(base / 'repodata' / name for name in SIGNED_INDEX)
    if {path for path in root.rglob('*') if path.is_symlink() or not path.is_dir()} != expected:
        raise ValueError('the DNF channel contains a file that its index does not name')
    return found


def recover(name, destination, keys=None):
    """Download a public channel; None only on an explicit 404 for its first file."""
    def fetch(architecture, href):
        target = destination / architecture / href
        target.parent.mkdir(parents=True, exist_ok=True)
        return channel.fetch(f'{SYSTEM}/{name}/{architecture}/{href}', channel.DEB_LIMIT, target, origin=ORIGIN)

    for architecture in ARCHITECTURES:
        for index in SIGNED_INDEX:
            if fetch(architecture, f'repodata/{index}') is None:
                if (architecture, index) == (ARCHITECTURES[0], SIGNED_INDEX[0]):
                    return None
                raise ValueError(f'the public DNF channel {name} is incomplete')
        base = destination / architecture
        files = metadata(base, name, keys)
        for href, _ in files.values():
            fetch(architecture, href)
        for _, package in packages(base, files):
            fetch(architecture, package.path.relative_to(base).as_posix())
    verify(destination, name, keys)
    return destination


def prepare(work, name, version, keys=None):
    """Collect retained packages and verified Test inputs for Stable signing."""
    work.mkdir()
    served = {}
    for source in {name, 'test'}:
        snapshot = recover(source, work / source, keys)
        served[source] = [] if snapshot is None else verify(snapshot, source, keys)
    if any(package.version == version for package in served[name]):
        raise ValueError(f'{version} is already published in {name}')
    promoted = []
    if name == 'stable':
        promoted = [package for package in served['test'] if package.version == version]
        if '+git.' in version or {package.architecture for package in promoted} != set(ARCHITECTURES):
            raise ValueError('Stable only takes a numbered version that Test serves')
    built = {package.version: package.built for package in served[name]}
    recent = sorted(built, key=built.get, reverse=True)[:KEEP_VERSIONS - 1]
    keep = work / 'keep'
    keep.mkdir()
    incoming = work / 'new'
    incoming.mkdir()
    for package in promoted:
        shutil.copy(package.path, incoming)
    for package in served[name]:
        if package.version in recent:
            shutil.copy(package.path, keep)


def repository_file(name):
    identifier, title = CHANNELS[name]
    return (f'[{identifier}]\nname={title} (Enterprise Linux 10)\nbaseurl={ORIGIN}{SYSTEM}/{name}/$basearch/\n'
            f'enabled=1\ngpgcheck=1\nrepo_gpgcheck=1\ngpgkey={ORIGIN}{PUBLIC_KEY.format(name)}\n')


def add(assets, name, source, keys=None):
    """Copy a verified channel into the Worker assets, with its .repo file and the public key."""
    root = assets / 'rpm'
    shutil.copytree(source, root / SYSTEM / name, symlinks=True)
    verify(root / SYSTEM / name, name, keys)
    (root / SYSTEM / f'{CHANNELS[name][0]}.repo').write_text(repository_file(name))
    keyring, primary, _ = keys if keys is not None else channel.channel_keys(name)
    with tempfile.TemporaryDirectory(prefix='pxe-rpm-key-') as home:
        # rpm only imports an armored key.
        (root / PUBLIC_KEY.format(name)).write_bytes(channel.command(
            'gpg', '--homedir', home, '--batch', '--no-default-keyring', '--keyring', str(keyring),
            '--armor', '--export', primary))


def stage(assets, candidates, keys=None):
    """Add the candidates and the channels already public.

    A deployment replaces every file of the Worker: an APT publication would
    otherwise erase the DNF repository.
    """
    with tempfile.TemporaryDirectory(prefix='pxe-rpm-public-') as temporary:
        for name in CHANNELS:
            source = candidates.get(name)
            if source is not None:
                add(assets, name, source, keys if keys is not None else channel.channel_keys(name))
                continue
            source = recover(name, Path(temporary) / name, keys)
            if source is not None:
                add(assets, name, source, keys)


def source_of(version):
    """Return the main commit of a version, from the signed APT Test index."""
    proof = channel.fetch('test/provenance.json', channel.METADATA_LIMIT)
    expected = channel.field(channel.public_release('test'), 'X-PXE-Test-Provenance-SHA256')
    if proof is None or hashlib.sha256(proof).hexdigest() != expected:
        raise ValueError('APT Test provenance differs from its signed checksum')
    for manifest in json.loads(proof):
        if manifest['version'] == version:
            return manifest['source_commit']
    raise ValueError(f'APT Test does not serve {version}')


def confirm(name, snapshot, *, attempts=12, delay=10):
    keys = channel.channel_keys(name)
    for architecture in ARCHITECTURES:
        metadata(snapshot / architecture, name, keys)
    indexes = [f'{architecture}/repodata/{index}' for architecture in ARCHITECTURES for index in SIGNED_INDEX]
    for attempt in range(attempts):
        if attempt:
            time.sleep(delay)
        try:
            if all(channel.fetch(f'{SYSTEM}/{name}/{index}', channel.METADATA_LIMIT, origin=ORIGIN)
                   == (snapshot / index).read_bytes() for index in indexes):
                return
        except (ValueError, subprocess.SubprocessError):
            pass
    raise ValueError(f'the DNF channel {name} was not public before the deadline')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='operation', required=True)
    commands.add_parser('source').add_argument('version')
    preparation = commands.add_parser('prepare')
    preparation.add_argument('work', type=Path)
    preparation.add_argument('channel', choices=CHANNELS)
    preparation.add_argument('version')
    confirmation = commands.add_parser('confirm')
    confirmation.add_argument('channel', choices=CHANNELS)
    confirmation.add_argument('snapshot', type=Path)
    args = parser.parse_args()
    if args.operation == 'source':
        print(source_of(args.version))
    elif args.operation == 'prepare':
        prepare(args.work, args.channel, args.version)
    else:
        confirm(args.channel, args.snapshot)


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error))
