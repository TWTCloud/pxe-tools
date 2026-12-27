#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""An ISO kept on a volume is served to installers only as long as it is the one that was verified."""
import argparse
from contextlib import contextmanager
from http.client import HTTPConnection, IncompleteRead
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'docker/worker/scripts'))
from retained_iso import retain  # noqa: E402

HTTP, HTTPS = 8089, 8449
PXE = '192.0.2.1'
# Three blocks, so that a change in the middle of the file is not at either end.
APPROVED = b'A' * (1 << 20) + b'B' * (1 << 20) + b'C' * 4096
HOSTILE = b'hostile installer'
ISO = '/netboot/ubuntu/24.04.5/amd64/source.iso'


def directory(root, relative):
    path = root / relative
    path.mkdir(parents=True, exist_ok=True)
    return path


def fetch(headers=None, method='GET'):
    """Return the status, the bytes received and whether the whole answer arrived."""
    connection = HTTPConnection('127.0.0.1', HTTP, timeout=10)
    try:
        connection.request(method, ISO, headers=headers or {})
        response = connection.getresponse()
        try:
            return response.status, response.read(), True
        except IncompleteRead as error:
            return response.status, error.partial, False
        except ConnectionError:
            return response.status, b'', False
    finally:
        connection.close()


def overwrite(path, offset, content):
    """The owner of the share changes the file in place: same name, same size."""
    with path.open('r+b') as iso:
        iso.seek(offset)
        iso.write(content)


def check(volume, record):
    retained = volume / 'pxe-netboot-iso/ubuntu/24.04.5/amd64/source.iso'
    status, body, complete = fetch()
    assert (status, body, complete) == (200, APPROVED, True), f'HTTP {status}, {len(body)} bytes, {complete}'
    assert fetch({'Range': 'bytes=1048574-1048577'}) == (206, b'AABB', True)
    assert fetch(method='HEAD')[0] == 200

    overwrite(retained, (1 << 20) + 100, HOSTILE)
    status, body, complete = fetch()
    assert HOSTILE not in body and not complete, f'changed ISO served: HTTP {status}, {len(body)} bytes'
    # What comes before the change is still the verified file.
    assert APPROVED.startswith(body)
    status, body, complete = fetch({'Range': f'bytes={(1 << 20) + 100}-{(1 << 20) + 116}'})
    assert body != HOSTILE and not complete, f'changed range served: HTTP {status}'

    # A file of another size is refused before any byte is sent.
    with retained.open('ab') as iso:
        iso.write(HOSTILE)
    assert fetch()[0] == 404

    # A record written before the digests existed cannot vouch for the file.
    retained.write_bytes(APPROVED)
    assert fetch() == (200, APPROVED, True)
    record.write_text(f'{volume}\n')
    assert fetch()[0] == 404


def network():
    """Boot files are only served once PXE has an address on an interface: give it one
    in a network of its own, which disappears with this process."""
    os.unshare(os.CLONE_NEWNET)
    subprocess.run(['ip', 'link', 'set', 'lo', 'up'], check=True)
    subprocess.run(['ip', '-4', 'address', 'add', PXE + '/32', 'dev', 'lo'], check=True)
    os.umask(0o022)


@contextmanager
def served(binary, root, http, settings=()):
    """A server that answers PXE clients from this HTTP root; yields its database."""
    database = root / 'fixture.sqlite'
    with sqlite3.connect(database) as db:
        db.executescript((ROOT / 'app/db/schema.sqlite.sql').read_text())
        db.executemany('INSERT INTO settings(key,value) VALUES(?,?)', [
            ('wizard_completed', '1'), ('pxe_enabled', 'on'), ('pxe_ip', PXE), ('pxe_interface', 'lo'),
            *settings,
        ])
    config = root / 'db.conf'
    config.write_text(json.dumps({'driver': 'sqlite', 'path': str(database)}))
    subprocess.run([
        'openssl', 'req', '-new', '-x509', '-newkey', 'rsa:2048', '-nodes', '-subj', '/CN=127.0.0.1',
        '-days', '1', '-keyout', str(root / 'key.pem'), '-out', str(root / 'cert.pem'),
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
    master = root / 'master.key'
    master.write_bytes(b'x' * 32)
    master.chmod(0o600)
    environment = {**os.environ, 'HTTP_ROOT': str(http), 'TLS_DIR': str(root), 'PXE_MASTER_KEY_PATH': str(master),
                   'PXE_HTTP_PORT': str(HTTP), 'PXE_HTTPS_PORT': str(HTTPS), 'PXE_ADMIN_BIND': '127.0.0.1'}
    with subprocess.Popen([binary, '--serve-guided', config], env=environment) as service:
        try:
            for _ in range(80):
                if service.poll() is not None:
                    raise RuntimeError('the server stopped during startup')
                try:
                    fetch(method='HEAD')
                    break
                except OSError:
                    time.sleep(.2)
            else:
                raise RuntimeError('the server did not start')
            yield database
        finally:
            service.terminate()
            try:
                service.wait(timeout=10)
            except subprocess.TimeoutExpired:
                service.kill()


def main(binary):
    network()
    # The volume and every parent have to be root-owned and closed to other users, unlike /tmp.
    with tempfile.TemporaryDirectory(prefix='pxe-retained-', dir='/run') as temporary:
        root = Path(temporary)
        http, volume = directory(root, 'http'), directory(root, 'volume')
        (volume / '.pxe-iso-storage-v1').write_text('pxe-iso-storage-v1\n')
        source = root / 'verified.iso'
        source.write_bytes(APPROVED)
        image = directory(http, 'netboot/ubuntu/24.04.5/amd64')
        record = image / '.pxe-retained-iso-v1'
        retain(source, volume, ('ubuntu', '24.04.5', 'amd64'), record, directory)
        with served(binary, root, http):
            check(volume, record)
    print('A retained ISO that was changed on its volume is no longer served.')


if __name__ == '__main__':
    if os.geteuid() != 0 or not sys.platform.startswith('linux'):
        raise SystemExit('Run as root on a disposable Linux machine')
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    main(str(Path(parser.parse_args().binary).resolve()))
