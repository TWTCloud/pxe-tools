#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Build a local public-keyring package; does not create keys or publish."""
from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import shutil
import runpy
import subprocess
import tempfile


def run(*args: str) -> bytes:
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path, help='new absolute .deb file path')
    parser.add_argument('--keys', type=Path, default=Path(__file__).resolve().parents[1] / 'ci/keys',
                        help='public channel key directory')
    parser.add_argument('--version', required=True, help='Debian package version')
    parser.add_argument('--maintainer', required=True, help='Debian maintainer identity')
    args = parser.parse_args()
    destination = args.destination
    if not destination.is_absolute() or not destination.parent.is_dir() or destination.parent.is_symlink():
        raise ValueError('destination must be in an existing absolute directory')
    if destination.exists() or destination.is_symlink():
        raise FileExistsError('destination already exists')
    if not re.fullmatch(r'[^\x00-\x1f\x7f]{1,200}', args.maintainer):
        raise ValueError('invalid maintainer')
    subprocess.run(['dpkg', '--validate-version', args.version], check=True, capture_output=True)
    for binary in ('gpg', 'dpkg-deb'):
        if not shutil.which(binary):
            raise RuntimeError(f'{binary} is required')
    os.umask(0o022)
    with tempfile.TemporaryDirectory(prefix='.pxe-keyring-', dir=destination.parent) as tmp:
        root = Path(tmp)
        package = root / 'package'
        (package / 'DEBIAN').mkdir(parents=True)
        keydir = package / 'usr/share/keyrings'
        keydir.mkdir(parents=True)
        proof = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'ci/apt-proof.py'))
        keys = {suite: proof['channel_keys'](suite, args.keys) for suite in ('stable', 'test')}
        distinct = keys['stable'][2] != keys['test'][2]
        subkeys = {}
        for suite, (keyring, primary, signing) in keys.items():
            subkeys[suite] = proof['validate_keyring'](keyring, primary, signing, cert_only=distinct)
            (keydir / f'twt-deploy-{suite}-archive-keyring.gpg').write_bytes(keyring.read_bytes())
        if distinct and keys['stable'][1] != keys['test'][1]:
            raise ValueError('the Stable and Test subkeys must share the same certification key')
        if distinct and subkeys['stable'] & subkeys['test']:
            raise ValueError('the Stable and Test keyrings must not share subkeys')
        (package / 'DEBIAN/control').write_text(
            f'Package: twt-deploy-archive-keyring\nVersion: {args.version}\nSection: misc\n'
            f'Priority: optional\nArchitecture: all\nMaintainer: {args.maintainer}\n'
            'Description: Public signing keys for the TWT Deploy APT repository\n'
            ' Public OpenPGP keyrings for authentication of TWT Deploy APT metadata.\n', encoding='utf-8')
        candidate = root / 'keyring.deb'
        run('dpkg-deb', '-Zxz', '--build', '--root-owner-group', str(package), str(candidate))
        os.link(candidate, destination, follow_symlinks=False)
    print('Built local public keyring candidate:', destination)


if __name__ == '__main__':
    main()
