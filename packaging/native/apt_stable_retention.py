# SPDX-License-Identifier: AGPL-3.0-only
"""Retain the Stable APT versions and immutable objects needed by active indexes."""

from collections import defaultdict
from datetime import datetime
from email.utils import parsedate_to_datetime
from functools import cmp_to_key
import gzip
import hashlib
import json
from pathlib import Path
import re
import subprocess


KEEP = 5
GRACE_FILE = 'stable-package-grace.json'
GRACE_FIELD = 'X-PXE-Stable-Package-Grace-SHA256'
POOL = 'pool/main/p/pxe-tools'
LIMIT = 25 * 1024 * 1024
PACKAGE_PATH = rf'{POOL}/pxe-tools-[a-f0-9]{{64}}\.deb'


def debian_version_order(left, right):
    for relation, order in (('lt', -1), ('gt', 1)):
        status = subprocess.run(['dpkg', '--compare-versions', left, relation, right], check=False)
        if status.returncode == 0:
            return order
        if status.returncode != 1:
            status.check_returncode()
    return 0


def retained_versions(identities):
    groups = defaultdict(dict)
    for path, (name, architecture, version) in identities.items():
        group = groups[name, architecture]
        if version in group:
            raise ValueError(f'Stable has different bytes for {name} {architecture} {version}')
        group[version] = path

    selected = set()
    for versions in groups.values():
        ordered = sorted(versions, key=cmp_to_key(debian_version_order), reverse=True)
        for left, right in zip(ordered, ordered[1:]):
            if debian_version_order(left, right) == 0:
                raise ValueError('Stable versions compare equal under Debian version ordering')
        selected.update(versions[version] for version in ordered[:KEEP])
    return selected


def index_packages(data):
    paths = {path.decode('ascii') for path in re.findall(rb'^Filename: (.+)$', data, re.M)}
    if not paths or any(not re.fullmatch(PACKAGE_PATH, path) for path in paths):
        raise ValueError('invalid filename in a Stable by-hash index')
    return paths


def package_grace(previous, release, pool, indexed, now):
    if previous is None:
        return {}
    expires, = re.findall(r'^Valid-Until: (.+)$', release, re.M)
    until = int(parsedate_to_datetime(expires).timestamp())
    ledger = previous / GRACE_FILE
    hashes = re.findall(rf'^{GRACE_FIELD}: (.+)$', release, re.M)
    if not hashes and not ledger.exists():
        # Legacy snapshots carry every historical by-hash index without its expiry.
        # Allow their clients the entire validity window of the last legacy Release.
        saved = {}
        indexed = {path for path in pool if (previous / path).is_file()}
    else:
        if ledger.is_symlink() or not ledger.is_file() or ledger.stat().st_size > LIMIT:
            raise ValueError('invalid Stable package grace file')
        data = ledger.read_bytes()
        if hashes != [hashlib.sha256(data).hexdigest()]:
            raise ValueError('Stable package grace file differs from its signed checksum')
        saved = json.loads(data)
        if not isinstance(saved, dict) or any(
                path not in pool or type(expiry) is not int or expiry <= 0
                for path, expiry in saved.items()):
            raise ValueError('invalid Stable package grace entry')
    for path in indexed:
        saved[path] = max(until, saved.get(path, 0))
    return {path: expiry for path, expiry in saved.items() if expiry > int(now.timestamp())}


def apply_retention(stage: Path, previous: Path | None, previous_release: str, identities: dict,
                    current: set, previous_indexed: set[str], now: datetime) -> tuple[set, bytes]:
    selected = retained_versions(identities)
    if not current.issubset(selected):
        raise ValueError('Stable package retention would exclude an approved candidate')
    pool = {path.relative_to(stage).as_posix() for path in identities}
    grace = package_grace(previous, previous_release, pool, previous_indexed, now)
    retained = set(grace) | {path.relative_to(stage).as_posix() for path in selected}
    for path in identities.keys() - selected:
        if path.relative_to(stage).as_posix() not in retained:
            path.unlink()

    for index in (stage / 'dists/stable/main').glob('binary-*/by-hash/*/*'):
        with index.open('rb') as stream:
            compressed = stream.read(2) == b'\x1f\x8b'
        if compressed:
            with gzip.open(index, 'rb') as stream:
                data = stream.read(LIMIT + 1)
        else:
            data = index.read_bytes()
        if len(data) > LIMIT:
            raise ValueError('oversized Stable by-hash index')
        if not index_packages(data).issubset(retained):
            index.unlink()

    # Preserve the predecessor leases even if its expiry exceeds this release's.
    data = (json.dumps(grace, sort_keys=True) + '\n').encode()
    (stage / GRACE_FILE).write_bytes(data)
    return selected, f'{GRACE_FIELD}: {hashlib.sha256(data).hexdigest()}\n'.encode('ascii')
