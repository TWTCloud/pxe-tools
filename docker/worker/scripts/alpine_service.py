#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Select the Alpine client media in service and check it before PXE starts."""
import hashlib
import json
import os
from pathlib import Path
import re
import sys
from urllib.parse import urlsplit

MANIFEST = Path(__file__).with_name('alpine-release.json')
ARCHES = ('amd64', 'arm64')
FILES = ('linux', 'initrd.gz', 'modloop', 'service.apkovl.tar.gz')
MARKER = '.alpine-ready'
DOWNLOAD = 'Téléchargez-la dans Images PXE ; l’activation reprendra ensuite.'


def digest(path):
    with path.open('rb') as content:
        return hashlib.file_digest(content, 'sha256').hexdigest()


def marker(directory, version):
    """Published last: the version, then what was verified in sha256sum format."""
    rows = (f'{digest(directory / name)}  {name}\n' for name in FILES)
    return (version + '\n' + ''.join(rows)).encode()


def complete(directory):
    return all(item.is_file() and not item.is_symlink() and item.stat().st_size > 0
               for item in (directory / name for name in (MARKER, *FILES)))


def recorded(directory):
    """Digests of the verified files, or None for an image prepared before they were kept."""
    rows = re.findall(r'^([0-9a-f]{64})  (\S+)$', (directory / MARKER).read_text(), re.MULTILINE)
    digests = {name: value for value, name in rows}
    return digests if digests.keys() == set(FILES) else None


def altered(directory):
    """Name of the first file that differs from its recorded digest."""
    digests = recorded(directory) or {}
    return next((name for name, value in digests.items() if digest(directory / name) != value), None)


def outdated(root, directory):
    """True when the kernel lacks this server's current Secure Boot signature.

    server/src/alpine.rs applies the same rule before calling the image ready.
    """
    certificate = Path(root) / 'MOK.der'
    if not certificate.is_file():
        return False
    return certificate.read_bytes() not in (directory / 'linux').read_bytes()


def in_service(root, arch):
    """Keep the previous version until the new one is complete for both architectures.

    server/src/alpine.rs applies the same rule to the generated GRUB menus.
    """
    versions = Path(root) / 'netboot/alpine-service'
    release = json.loads(MANIFEST.read_text())['version']

    def usable(version):
        return all(complete(versions / version / item) for item in ARCHES)

    if usable(release):
        return release
    names = [item.name for item in versions.iterdir()] if versions.is_dir() else []
    previous = [name for name in names if re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', name) and usable(name)]
    if previous:
        return max(previous, key=lambda name: tuple(map(int, name.split('.'))))
    return release if complete(versions / release / arch) else None


def problem(root, *, running=False):
    """Why the boot network must stay off, or None when the served files are verified."""
    for arch in ARCHES:
        version = in_service(root, arch)
        if version is None:
            return f'image Alpine de découverte absente ({arch}). {DOWNLOAD}'
        directory = Path(root) / 'netboot/alpine-service' / version / arch
        if recorded(directory) is None:
            # Upgrading must not stop a working server while the image is prepared again.
            if running:
                continue
            return f'image Alpine {version} sans empreintes enregistrées ({arch}). {DOWNLOAD}'
        name = altered(directory)
        if name is not None:
            return f'image Alpine {version} modifiée ou tronquée ({arch}/{name}). {DOWNLOAD}'
    return None


def media(root, arch):
    if arch not in ARCHES or not MANIFEST.is_file():
        return '', ''
    version = in_service(root, arch)
    if version is None:
        return '', ''
    path = f'alpine-service/{version}/{arch}'
    mirror = os.environ.get('PXE_ALPINE_REPOSITORY', '')
    if re.fullmatch(r'[A-Za-z0-9:/._-]+', mirror):
        parsed = urlsplit(mirror)
        if parsed.scheme in ('http', 'https') and parsed.hostname:
            return path, mirror
    branch = 'v' + version.rpartition('.')[0]
    return path, f'https://dl-cdn.alpinelinux.org/alpine/{branch}/main'


if __name__ == '__main__':
    if sys.argv[1] == '--required':
        reason = problem(sys.argv[2], running=sys.argv[3:] == ['running'])
        if reason:
            print(reason)
            sys.exit(1)
    else:
        path, repository = media(*sys.argv[1:])
        if path:
            print(path, repository)
