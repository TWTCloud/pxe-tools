# SPDX-License-Identifier: LGPL-3.0-only
"""Publish a retained installer ISO on an authorized volume."""

from contextlib import suppress
import errno
import importlib.util
import os
from pathlib import Path
import re
import secrets
import shutil
import stat
import sys

from atomic_publish import _open_parent, publish

RECORD = '.pxe-retained-iso-v1'


def volume_path(volume, identity, directory):
    distro, version, arch = identity
    if (distro not in ('ubuntu', 'proxmox') or arch not in ('amd64', 'arm64')
            or not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._+-]{0,99}', version) or '..' in version):
        raise ValueError('unsupported retained ISO identity')
    # The Rust worker has checked the volume authorization. Check the child
    # directories here too before publishing anything outside the HTTP tree.
    return directory(volume, f'pxe-netboot-iso/{distro}/{version}/{arch}') / 'source.iso'


def copy_new_file(source, parent, name):
    """Copy to a file that this call creates, so that nothing planted there is ever written."""
    temporary = f'.pxe-iso-{secrets.token_hex(16)}'
    output = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=parent)
    try:
        with os.fdopen(output, 'wb') as copy:
            shutil.copyfileobj(source, copy, 1024 * 1024)
            copy.flush()
            os.fchmod(copy.fileno(), 0o644)
            os.fsync(copy.fileno())
        os.replace(temporary, name, src_dir_fd=parent, dst_dir_fd=parent)
    finally:
        with suppress(FileNotFoundError):
            os.unlink(temporary, dir_fd=parent)


def retain(source, volume, identity, record, directory):
    target = volume_path(volume, identity, directory)
    # The volume may be a share whose owner plants links: hold its directory open, reached
    # without following any, and only create new files in it.
    parent, name = _open_parent(target)
    try:
        with os.fdopen(os.open(source, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), 'rb') as iso:
            info = os.fstat(iso.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_uid != 0 or info.st_nlink != 1 or not info.st_size:
                raise ValueError('invalid staged ISO')
            os.fchmod(iso.fileno(), 0o644)
            os.fsync(iso.fileno())
            try:
                # An ISO verified on the volume itself only needs its name.
                os.replace(source, name, dst_dir_fd=parent)
            except OSError as error:
                if error.errno != errno.EXDEV:
                    raise
                copy_new_file(iso, parent, name)
                os.unlink(source)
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
