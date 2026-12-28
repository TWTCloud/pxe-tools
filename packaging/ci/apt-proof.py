#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Signature and provenance checks shared by APT publication tools."""
import re
import subprocess
from pathlib import Path

def verify_signature(keyring: Path, infile: Path, signing: str, primary: str,
                     *more: Path, output: Path | None = None) -> None:
    args = ['gpgv', '--status-fd', '1', '--keyring', str(keyring)]
    if output is not None:
        args += ['--output', str(output)]
    result = subprocess.run([*args, str(infile), *map(str, more)], capture_output=True)
    if result.returncode:
        raise ValueError('APT signature verification failed')
    rows = [line.split() for line in result.stdout.decode('utf-8').splitlines()
            if line.startswith('[GNUPG:] VALIDSIG ')]
    if len(rows) != 1 or rows[0][2].upper() != signing or rows[0][-1].upper() != primary:
        raise ValueError('Unexpected APT signing subkey or primary')


def validate_keyring(keyring: Path, primary: str, signing: str) -> None:
    if keyring.is_symlink() or not keyring.is_file() or keyring.stat().st_size > 131072:
        raise ValueError('Public keyring must be a small regular file')
    shown = subprocess.run(['gpg', '--batch', '--with-colons', '--show-keys', str(keyring)], capture_output=True)
    packets = subprocess.run(['gpg', '--batch', '--list-packets', str(keyring)], capture_output=True)
    if shown.returncode or packets.returncode:
        raise ValueError('Cannot inspect public keyring')
    rows = [line.split(':') for line in shown.stdout.decode('utf-8').splitlines()]
    fingerprints = [row[9].upper() for row in rows if row[0] == 'fpr']
    if (len([row for row in rows if row[0] == 'pub']) != 1
            or len([row for row in rows if row[0] == 'sub']) != 1
            or fingerprints != [primary, signing]
            or any(row[0] in ('sec', 'ssb') for row in rows)
            or re.search(rb':secret (?:sub )?key packet:', packets.stdout)):
        raise ValueError('Keyring must contain only the expected public primary and signing subkey')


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
