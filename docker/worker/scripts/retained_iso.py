# SPDX-License-Identifier: LGPL-3.0-only
"""Publish a retained installer ISO on an authorized volume."""

import importlib.util
import os
from pathlib import Path
import re
import shutil
import stat
import sys
from tempfile import TemporaryDirectory

from atomic_publish import publish

RECORD = '.pxe-retained-iso-v1'


def volume_path(volume, identity, directory):
    distro, version, arch = identity
    if (distro not in ('ubuntu', 'proxmox') or arch not in ('amd64', 'arm64')
            or not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._+-]{0,99}', version) or '..' in version):
        raise ValueError('unsupported retained ISO identity')
    # The Rust worker has checked the volume authorization. Check the child
    # directories here too before publishing anything outside the HTTP tree.
    return directory(volume, f'pxe-netboot-iso/{distro}/{version}/{arch}') / 'source.iso'


def retain(source, volume, identity, record, directory):
    target = volume_path(volume, identity, directory)
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    with TemporaryDirectory(prefix='.pxe-iso-', dir=target.parent) as staging:
        # An ISO verified on a local disk is copied beside its destination, then renamed into place.
        staged = Path(shutil.move(source, Path(staging) / target.name))
        with os.fdopen(os.open(staged, flags), 'rb') as iso:
            info = os.fstat(iso.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_uid != 0 or info.st_nlink != 1 or not info.st_size:
                raise ValueError('invalid staged ISO')
            os.fchmod(iso.fileno(), 0o644)
            os.fsync(iso.fileno())
        os.replace(staged, target)
    parent = os.open(target.parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(parent)
    finally:
        os.close(parent)
    publish(record, os.fsencode(volume) + b'\n', mode=0o644)


if __name__ == '__main__':
    source, http, distro, version, arch = sys.argv[1:]
    volume = Path(os.environ['PXE_ISO_STORAGE_PATH'])
    spec = importlib.util.spec_from_file_location('runtime', Path(__file__).with_name('validate-native-runtime.py'))
    native = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(native)

    def directory(root, relative):
        native.ensure_http_tree(root, relative)
        return root / relative

    image = directory(Path(http), f'netboot/{distro}/{version}/{arch}')
    retain(Path(source), volume, (distro, version, arch), image / RECORD, directory)
    (image / 'source.iso').unlink(missing_ok=True)
