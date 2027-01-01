#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Signature and provenance checks shared by APT publication tools."""
import re
import subprocess
import tempfile
from pathlib import Path

KEY_DIRECTORY = Path(__file__).resolve().with_name('keys')


def channel_keys(suite: str, directory: Path = KEY_DIRECTORY, *, previous: bool = False) -> tuple[Path, str, str]:
    if suite not in ('stable', 'test'):
        raise ValueError('unsupported signing channel')
    root = directory.resolve() / suite
    if previous:
        root /= 'previous'
    primary, signing = ((root / name).read_text().strip() for name in ('primary.txt', 'signing.txt'))
    if (primary == signing or not all(re.fullmatch(r'(?:[0-9A-F]{40}|[0-9A-F]{64})', value)
                                      for value in (primary, signing))):
        raise ValueError(f'invalid {suite} primary or signing fingerprint')
    return root / 'archive.gpg', primary, signing


def require_distinct_keys(directory: Path = KEY_DIRECTORY) -> None:
    if channel_keys('stable', directory)[2] == channel_keys('test', directory)[2]:
        raise ValueError('Stable et Test utilisent encore la même sous-clé de signature. '
                         'Séparez les clés avant de préparer la version.')


def verify_signature(keyring: Path, infile: Path, signing: str | None, primary: str,
                     *more: Path, output: Path | None = None,
                     previous: bool = False) -> tuple[Path, str, str | None]:
    trusted = [(keyring, primary, signing)]
    if previous and (keyring.parent / 'previous').is_dir():
        trusted.append(channel_keys(keyring.parent.name, keyring.parent.parent, previous=True))
    args = ['gpgv', '--status-fd', '2']
    for ring, _, _ in trusted:
        args += ['--keyring', str(ring)]
    if output is not None:
        args += ['--output', '-']
    result = subprocess.run([*args, str(infile), *map(str, more)], capture_output=True)
    if result.returncode:
        raise ValueError('APT signature verification failed')
    statuses = [line.split() for line in result.stderr.decode('utf-8', errors='replace').splitlines()
                if line.startswith('[GNUPG:] ')]
    rows = [fields for fields in statuses if fields[1] == 'VALIDSIG']
    if len(rows) == 1 and not any(fields[1] in ('REVKEYSIG', 'EXPKEYSIG', 'EXPSIG') for fields in statuses):
        signer, issuer = rows[0][2].upper(), rows[0][-1].upper()
        for ring, primary, signing in trusted:
            if issuer == primary and signer != primary and signing in (None, signer):
                if output is not None:
                    output.write_bytes(result.stdout)
                return ring, primary, signing
    raise ValueError('Unexpected APT signing subkey or primary')


def validate_keyring(keyring: Path, primary: str, signing: str | None, *, cert_only: bool = False) -> set[str]:
    if keyring.is_symlink() or not keyring.is_file() or not 0 < keyring.stat().st_size <= 1024 * 1024:
        raise ValueError('Public keyring must be a small regular file')
    with keyring.open('rb') as stream:
        if stream.read(18).startswith(b'-----BEGIN PGP'):
            raise ValueError('A binary public keyring is required')
    with tempfile.TemporaryDirectory(prefix='pxe-public-key-') as home:
        common = ['gpg', '--homedir', home, '--batch']
        shown = subprocess.run([*common, '--with-colons', '--with-fingerprint', '--with-subkey-fingerprint',
                                '--show-keys', str(keyring)], capture_output=True)
        packets = subprocess.run([*common, '--list-packets', str(keyring)], capture_output=True)
    if shown.returncode or packets.returncode:
        raise ValueError('Cannot inspect public keyring')
    rows = [line.split(':') for line in shown.stdout.decode('utf-8').splitlines()]
    fingerprints = [row[9].upper() for row in rows if row[0] == 'fpr']
    primaries = [row for row in rows if row[0] == 'pub']
    if (len(primaries) != 1 or (cert_only and 's' in primaries[0][11])
            or fingerprints[:1] != [primary] or len(fingerprints) < 2
            or (signing is not None and signing not in fingerprints[1:])
            or any(row[0] in ('sec', 'ssb') for row in rows)
            or re.search(rb':secret (?:sub )?key packet:', packets.stdout)):
        raise ValueError('Keyring must contain the expected public primary and signing subkey')
    return set(fingerprints[1:])


def package_stanzas(index: bytes):
    for stanza in re.split(r'\n[ \t]*\n', index.decode('utf-8').strip()):
        fields = {}
        for line in stanza.splitlines():
            if line and not line[0].isspace():
                key, colon, value = line.partition(':')
                if not colon or key in fields:
                    raise ValueError('Malformed or duplicate package field')
                fields[key] = value.strip()
        yield fields


def package_identity(snapshot: dict[str, bytes], module: tuple[str, str] | None = None,
                     architecture: str = 'amd64') -> tuple[str, str]:
    if architecture not in ('amd64', 'arm64'):
        raise ValueError('Unsupported APT architecture')
    path = f'dists/stable/main/binary-{architecture}/Packages'
    expected = {'pxe-tools': architecture}
    if module is not None:
        expected['pxe-tools-ansible'] = 'all'
    packages = {}
    for fields in package_stanzas(snapshot[path]):
        name = fields.get('Package', '')
        if name not in expected or name in packages or fields.get('Architecture') != expected[name]:
            raise ValueError('Unexpected or duplicate package identity')
        packages[name] = fields
    if set(packages) != set(expected):
        raise ValueError('The approved package set is incomplete')
    fields = packages['pxe-tools']
    version, sha = fields.get('Version', ''), fields.get('SHA256', '')
    if (not re.fullmatch(r'[0-9][A-Za-z0-9.+~_-]{0,100}', version)
            or not re.fullmatch(r'[a-f0-9]{64}', sha)):
        raise ValueError('Unexpected package identity')
    if module is not None and (packages['pxe-tools-ansible'].get('Version'),
                               packages['pxe-tools-ansible'].get('SHA256')) != module:
        raise ValueError('The approved module differs from the signed index')
    return version, sha


def verify_provenance(release: bytes, version: str, sha: str, source: str, build_run: str,
                      module: tuple[str, str] | None = None, arm64_sha: str | None = None) -> None:
    if (not re.fullmatch(r'[a-f0-9]{40}', source) or not re.fullmatch(r'[1-9][0-9]{0,19}', build_run)
            or not re.fullmatch(r'[a-f0-9]{64}', sha)
            or (arm64_sha is not None and not re.fullmatch(r'[a-f0-9]{64}', arm64_sha))):
        raise ValueError('Invalid approved build provenance')
    text = release.decode('utf-8').splitlines()
    for field, value in (('X-PXE-Source-Commit', source), ('X-PXE-Build-Run', build_run),
                         ('X-PXE-Package-SHA256', sha), ('X-PXE-Package-Version', version)):
        matches = [line for line in text if line.startswith(field+':')]
        if matches != [field+': '+value]:
            raise ValueError('Signed APT provenance does not match the approved build')
    for field, value in (('X-PXE-Ansible-Version', module[0] if module else None),
                         ('X-PXE-Ansible-SHA256', module[1] if module else None),
                         ('X-PXE-Arm64-SHA256', arm64_sha)):
        matches = [line for line in text if line.startswith(field+':')]
        if matches != ([field+': '+value] if value is not None else []):
            item = 'arm64' if field == 'X-PXE-Arm64-SHA256' else 'module'
            raise ValueError(f'Signed {item} provenance does not match the approved build')
