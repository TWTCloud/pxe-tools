#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Build the optional TWT Deploy applications package."""
import argparse
from hashlib import sha256
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from source_inventory import checked_file, tracked_files

ROOT = Path(__file__).resolve().parents[2]
MODULE = ROOT / 'modules/applications'
PACKAGE = 'pxe-tools-applications'
PAYLOAD = 'usr/share/pxe-tools/applications'


def sources():
    """The package and the server must agree on every file the worker may execute."""
    tracked = tracked_files(ROOT)
    entries = {}
    for line in (MODULE / 'files.sha256').read_text().splitlines():
        digest, name = line.split('  ', 1)
        path = MODULE / name
        if not path.is_relative_to(MODULE) or '..' in path.parts or name in entries:
            raise ValueError(f'Invalid application package input: {name}')
        contents = checked_file(ROOT, path, tracked).read_bytes()
        if sha256(contents).hexdigest() != digest:
            raise ValueError(f'Application package input changed: {name}')
        entries[name] = contents
    expected = {path.removeprefix('modules/applications/') for path in tracked
                if path.startswith('modules/applications/') and path != 'modules/applications/files.sha256'}
    if entries.keys() != expected or 'applications.yml' not in entries:
        raise ValueError('Application package inputs differ from the tracked file list')
    return entries


def build(destination, version):
    if not destination.is_absolute() or not destination.parent.is_dir():
        raise ValueError('Use a new absolute path in an existing directory')
    if destination.exists() or destination.is_symlink():
        raise FileExistsError('Refusing to overwrite an existing package')
    if not re.fullmatch(r'[0-9][A-Za-z0-9.+~\-]{0,40}', version):
        raise ValueError('Invalid package version')
    files = sources()
    with tempfile.TemporaryDirectory(prefix='pxe-applications-package-') as temporary:
        root = Path(temporary) / 'root'
        control = root / 'DEBIAN'
        control.mkdir(parents=True)
        for name, contents in files.items():
            path = root / PAYLOAD / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(contents)
        doc = root / 'usr/share/doc' / PACKAGE
        doc.mkdir(parents=True)
        (doc / 'copyright').write_text(
            'Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n'
            'Upstream-Name: TWT Deploy\nSource: https://github.com/TWTCloud/twt-deploy\n\n'
            'Files: *\nCopyright: 2026 TWT Cloud\nLicense: AGPL-3.0-only\n'
            ' See LICENSE and LICENSE_ADDITIONAL_TERMS in /usr/share/doc/twt-deploy.\n')
        (control / 'control').write_text(
            f'Package: {PACKAGE}\nVersion: {version}\nArchitecture: all\n'
            'Maintainer: TWT Deploy <security@pxetools.com>\n'
            f'Depends: pxe-tools-ansible, twt-deploy (>= {version})\n'
            'Section: admin\nPriority: optional\n'
            'Description: applications fournies par TWT Deploy\n'
            ' Installe le catalogue et les playbooks Nextcloud, Dolibarr et DocuSeal.\n')
        for path in (root, *root.rglob('*')):
            path.chmod(0o755 if path.is_dir() else 0o644)
        archive = Path(temporary) / 'package.deb'
        subprocess.run(['dpkg-deb', '--build', '--root-owner-group', root, archive], check=True)
        with destination.open('xb') as output, archive.open('rb') as source:
            shutil.copyfileobj(source, output)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    parser.add_argument('--version', required=True)
    args = parser.parse_args()
    build(args.destination, args.version)
