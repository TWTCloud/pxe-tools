#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""A real NFS client reads an ISO through the share, on the loopback interface.

Needs root and a running kernel NFS server: meant for a disposable CI runner. The image and the
share sit on one file system, as on a default installation: the simulated tests cannot tell how
the NFS server treats a bind mount there. The firewalls of the host are left alone.
"""
import errno
import importlib.util
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / 'docker/worker/scripts'
sys.path.insert(0, str(SCRIPTS))
spec = importlib.util.spec_from_file_location('iso_share', SCRIPTS / 'iso-share.py')
iso_share = importlib.util.module_from_spec(spec)
spec.loader.exec_module(iso_share)

IMAGE = ('ubuntu', '24.04.3', 'amd64')
IMPORTED = ('iso', '7', 'alpine-virt')
CONTENT = b'iso fixture\n' * 100000


def main():
    # /var/lib and not /tmp: every parent of a shared image must belong to root.
    with tempfile.TemporaryDirectory(prefix='pxe-iso-share-nfs-', dir='/var/lib') as folder:
        work = Path(folder)
        work.chmod(0o755)
        directory = work.joinpath('http/netboot', *IMAGE)
        directory.mkdir(parents=True)
        (directory / 'source.iso').write_bytes(CONTENT)
        (directory / 'source.iso').chmod(0o644)
        imported = work.joinpath('http', iso_share.IMPORT_ROOT, IMPORTED[1])
        imported.mkdir(parents=True)
        (imported / iso_share.IMPORT_FILE).write_bytes(CONTENT)
        (imported / iso_share.IMPORT_FILE).chmod(0o644)
        client = work / 'client'
        client.mkdir()
        share = iso_share.Share(
            work / 'http', share=work / 'share', exports=Path('/etc/exports.d/pxe-tools-ci.exports'),
            which=lambda name: shutil.which(name) if name == 'exportfs' else None)
        share.exports.parent.mkdir(exist_ok=True)
        try:
            share.start(['127.0.0.1'], [IMAGE, IMPORTED])
            # Ask for the default writable mount. The server must enforce read-only access.
            subprocess.run(['mount', '-t', 'nfs', '-o', 'vers=4.2', f'127.0.0.1:{share.share}', str(client)],
                           check=True, timeout=60)
            try:
                for image in (IMAGE, IMPORTED):
                    name = '-'.join(image) + '.iso'
                    assert (client / 'template/iso' / name).read_bytes() == CONTENT
                for path in (client, client / 'sources' / '-'.join(IMPORTED)):
                    try:
                        (path / 'write-attempt').touch(exist_ok=False)
                    except PermissionError:
                        pass
                    except OSError as failure:
                        if failure.errno != errno.EROFS:
                            raise
                    else:
                        raise AssertionError(f'export is writable: {path}')
            finally:
                subprocess.run(['umount', str(client)], check=True, timeout=60)
        finally:
            share.stop()
    print('A real NFS client has read the shared ISO.')


if __name__ == '__main__':
    main()
