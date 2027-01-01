#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Recover the exact deployed snapshot from persistent GitHub release assets."""
from __future__ import annotations
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import tarfile
import tempfile
import urllib.error
import urllib.request

from apt_channel_publish import MAX_FILES, STABLE_ARCHIVE_LIMIT

spec_http = importlib.util.spec_from_file_location('pxe_public_http', Path(__file__).with_name('public-http.py'))
if spec_http is None or spec_http.loader is None:
    raise RuntimeError('Public HTTPS helper unavailable')
public_http = importlib.util.module_from_spec(spec_http)
spec_http.loader.exec_module(public_http)

TAG = Path('packaging/ci/snapshot-release-tag.txt').read_text().strip()
if not re.fullmatch(r'apt-snapshots(?:-[a-z0-9]+)*', TAG):
    raise ValueError('invalid persistent snapshot release tag')
RELEASE_URL = 'https://packages.pxetools.com/apt/dists/stable/InRelease'


def gh(*args: str, stdout=subprocess.PIPE) -> bytes | None:
    return subprocess.run(['gh', *args], check=True, stdout=stdout, timeout=300).stdout


def live_release() -> bytes | None:
    status, content = public_http.fetch()
    if status == 404:
        return None
    if status != 200:
        raise ValueError(f'Public domain returned HTTP {status}')
    return content



def validate_recovered(root: Path) -> None:
    spec = importlib.util.spec_from_file_location('static_apt', 'packaging/native/prepare-static-apt.py')
    if spec is None or spec.loader is None:
        raise ValueError('snapshot verifier unavailable')
    verifier = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(verifier)
    proof = runpy.run_path(str(Path(__file__).with_name('apt-proof.py')))
    keyring, primary, _ = proof['channel_keys']('stable')
    verifier.validate(root, keyring, primary, None, allow_expired=True, previous=True)


def recover(destination: Path, bootstrap: bool, *, read_only: bool = False) -> None:
    repository = os.environ['GITHUB_REPOSITORY']
    release = subprocess.run(['gh', 'api', f'repos/{repository}/releases/tags/{TAG}'],
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if release.returncode:
        # Fail closed on API errors. A missing snapshot release is created explicitly,
        # outside this script, before enabling the publication workflow.
        raise ValueError('persistent snapshot release is unavailable')
    metadata = json.loads(release.stdout)
    if metadata.get('draft') or metadata.get('tag_name') != TAG:
        raise ValueError('snapshot release must be published under the fixed tag')
    if not isinstance(metadata.get('id'), int):
        raise ValueError('snapshot release ID missing')
    pages = json.loads(gh('api', '--paginate', '--slurp',
                          f'repos/{repository}/releases/{metadata["id"]}/assets?per_page=100'))
    if not isinstance(pages, list) or any(not isinstance(page, list) for page in pages):
        raise ValueError('invalid snapshot asset pagination')
    all_assets = [asset for page in pages for asset in page]
    if len(all_assets) >= 950:
        raise ValueError('snapshot release is near its asset limit; rotate before publication')
    assets = [a for a in all_assets
              if re.fullmatch(r'snapshot-[0-9]+-[0-9]+\.tar\.gz', a.get('name', ''))
              and not (a.get('state') == 'starter' and a.get('size') == 0)]
    # A DNS, TLS or network failure is never evidence that no repository
    # exists: bootstrap requires an explicit HTTP 404 from the HTTPS origin.
    live = live_release()
    if live is None:
        if bootstrap and not assets:
            return
        raise ValueError('live InRelease is missing while prior snapshots exist')
    # Never fall back to an older matching public response: an edge cache or
    # propagation delay could otherwise silently discard a later deployment.
    # A failed deploy after snapshot upload requires operator investigation.
    assets.sort(key=lambda item: tuple(map(int, re.fullmatch(
        r'snapshot-([0-9]+)-([0-9]+)\.tar\.gz', item['name']).groups())), reverse=True)
    current_run = os.environ.get('GITHUB_RUN_ID')
    if current_run and assets and not read_only:
        latest_run = int(re.fullmatch(r'snapshot-([0-9]+)-([0-9]+)\.tar\.gz', assets[0]['name']).group(1))
        if not current_run.isdecimal() or latest_run >= int(current_run):
            raise ValueError('publication run is older than the latest stored snapshot')
    for asset in assets[:1]:
        size = asset.get('size', 0)
        if not isinstance(size, int) or size <= 0 or size > STABLE_ARCHIVE_LIMIT:
            raise ValueError('snapshot asset size is invalid')
        with tempfile.TemporaryFile() as data:
            gh('api', '-H', 'Accept: application/octet-stream',
               f'repos/{repository}/releases/assets/{asset["id"]}', stdout=data)
            if data.seek(0, os.SEEK_END) != size:
                raise ValueError('snapshot download size mismatch')
            data.seek(0)
            if asset.get('digest') != 'sha256:' + hashlib.file_digest(data, 'sha256').hexdigest():
                raise ValueError('snapshot release digest mismatch')
            data.seek(0)
            with tarfile.open(fileobj=data, mode='r:gz') as archive:
                members, total = [], 0
                for member in archive:
                    members.append(member)
                    total += member.size
                    if len(members) > MAX_FILES or total > STABLE_ARCHIVE_LIMIT:
                        raise ValueError('snapshot archive is too large')
                    path = Path(member.name)
                    if (path.is_absolute() or '..' in path.parts or not path.parts
                            or path.parts[0] != 'snapshot' or not (member.isfile() or member.isdir())):
                        raise ValueError('unsafe snapshot archive')
                try:
                    signed = archive.extractfile('snapshot/dists/stable/InRelease')
                except KeyError:
                    continue
                if signed is None or signed.read(1024 * 1024 + 1) != live:
                    continue
                if destination.exists():
                    raise ValueError('snapshot destination already exists')
                destination.mkdir(parents=True)
                archive.extractall(destination, members=members, filter='data')
                validate_recovered(destination / 'snapshot')
                print('Recovered the snapshot matching the live signed metadata.')
                return
    raise ValueError('no persistent snapshot matches the live InRelease')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    parser.add_argument('--bootstrap', action='store_true')
    args = parser.parse_args()
    recover(args.destination, args.bootstrap)
