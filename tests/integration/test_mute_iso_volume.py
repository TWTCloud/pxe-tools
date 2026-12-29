#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""An ISO volume that stops answering holds neither the HTTP server nor the SQLite write lock."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import pwd
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import traceback

# Also puts the worker scripts, where retained_iso lives, on the import path.
from test_retained_iso_served import HTTP, ISO, ROOT, directory, network, served
from retained_iso import retain


KERNEL = '/netboot/ubuntu/24.04.5/amd64/linux'
MENU = '/pxe/linux/amd64/boot.ipxe'
ENTRY = b'Installer Ubuntu Server 24.04.5'
IMAGE = """INSERT INTO os_images(id,distro,version,version_full,major,arch,extract_method,enabled,status)
    VALUES(1,'ubuntu','noble','24.04.5',24,'amd64','iso_extract',1,'downloaded')"""


def wait_for(condition, seconds, failure):
    deadline = time.monotonic() + seconds
    while not condition():
        assert time.monotonic() < deadline, failure
        time.sleep(.05)


@contextmanager
def share(root):
    """The ISO volume: a directory seen through a daemon that can stop answering, as a NAS does."""
    source, volume = directory(root, 'share'), directory(root, 'volume')
    (source / '.pxe-iso-storage-v1').write_text('pxe-iso-storage-v1\n')
    # Without any cache in the kernel, every access asks the daemon.
    daemon = subprocess.Popen(['bindfs', '-f', '-o', 'attr_timeout=0,entry_timeout=0,negative_timeout=0',
                               str(source), str(volume)])
    try:
        wait_for(lambda: os.path.ismount(volume), 10, 'the share was not mounted')
        yield volume, daemon
    finally:
        daemon.send_signal(signal.SIGCONT)
        subprocess.run(['umount', '--lazy', str(volume)], check=False)
        daemon.wait(timeout=10)


def ubuntu_image(root, volume):
    """The boot files of an Ubuntu image whose ISO is retained on the volume."""
    http = directory(root, 'http')
    image = directory(http, 'netboot/ubuntu/24.04.5/amd64')
    (image / 'linux').write_bytes(b'kernel')
    (image / 'initrd.gz').write_bytes(b'initrd')
    source = root / 'verified.iso'
    source.write_bytes(b'verified installer')
    retain(source, volume, ('ubuntu', '24.04.5', 'amd64'), image / '.pxe-retained-iso-v1', directory)
    return http, image


def get(path, patience, method='GET'):
    connection = HTTPConnection('127.0.0.1', HTTP, timeout=patience)
    try:
        connection.request(method, path)
        response = connection.getresponse()
        return response.status, response.read()
    except TimeoutError:
        raise AssertionError(f'{method} {path} was not answered within {patience} s') from None
    finally:
        connection.close()


def serving(binary, root):
    """Requests for the ISO of a mute volume leave the rest of the server answering."""
    with share(root) as (volume, daemon):
        http, _ = ubuntu_image(root, volume)
        with served(binary, root, http, [('pxe_subnet', '127.0.0.0/8')]) as database:
            with closing(sqlite3.connect(database)) as db, db:
                db.execute(IMAGE)
            assert get(ISO, 10, 'HEAD')[0] == 200
            status, menu = get(MENU, 10)
            assert status == 200 and ENTRY in menu, (status, menu)
            with ThreadPoolExecutor(24) as installers:
                daemon.send_signal(signal.SIGSTOP)
                try:
                    # Twice as many requests for the ISO as the server has blocking threads.
                    waiting = [installers.submit(get, ISO, 90, 'HEAD') for _ in range(24)]
                    time.sleep(2)
                    assert get(KERNEL, 5) == (200, b'kernel')
                    status, menu = get(MENU, 40)
                    assert status == 200 and ENTRY not in menu, (status, menu)
                    # Once the volume is known to be mute, nothing waits for it any more.
                    assert get(MENU, 5)[0] == 200
                    assert {request.result()[0] for request in waiting} == {404}
                    assert get(ISO, 5, 'HEAD')[0] == 404
                finally:
                    daemon.send_signal(signal.SIGCONT)
            wait_for(lambda: get(ISO, 10, 'HEAD')[0] == 200, 30, 'the ISO was not served again')
    print('A mute ISO volume did not stop the server from answering.')


def deleting(binary, root):
    """A volume that stops answering during a deletion does not keep SQLite locked."""
    native = Path('/var/lib/pxe-tools-native')
    assert not native.exists(), 'TWT Deploy is installed here: use a disposable machine'
    with share(root) as (volume, daemon):
        http, image = ubuntu_image(root, volume)
        retained = volume / 'pxe-netboot-iso/ubuntu/24.04.5/amd64/source.iso'
        state, tftp = directory(root, 'state'), directory(root, 'tftp')
        for loader in ('grubx64.efi', 'lpxelinux.0'):
            (tftp / loader).write_bytes(b'present, so that nothing else is queued')
        database = state / 'database.sqlite'
        with closing(sqlite3.connect(database)) as db, db:
            db.executescript((ROOT / 'app/db/schema.sqlite.sql').read_text())
            db.execute(IMAGE)
            db.execute("INSERT INTO init_jobs(id,job_type,status,log) VALUES(1,'image:delete:1','pending',?)",
                       (json.dumps({'id': 1, 'distro': 'ubuntu', 'version': 'noble',
                                    'version_full': '24.04.5', 'arch': 'amd64'}),))
        # The reservation that holds the write lock runs as the web account.
        account = pwd.getpwnam('www-data')
        for path in (state, database):
            os.chown(path, account.pw_uid, account.pw_gid)
        config = root / 'db.conf'
        config.write_text(json.dumps({'driver': 'sqlite', 'path': str(database)}))
        server = root / 'pxe-tools-server'
        shutil.copy(binary, server)

        # Stop just before the reservation takes the lock, to mute the volume at that moment.
        setpriv, reserving, go = root / 'setpriv', root / 'reserving', root / 'go'
        shutil.copy2('/usr/bin/setpriv', setpriv)
        paused = root / 'setpriv-paused'
        paused.write_text(f'#!/bin/sh\n/usr/bin/touch {reserving}\n'
                          f'while [ ! -e {go} ]; do /bin/sleep .05; done\nexec {setpriv} "$@"\n')
        paused.chmod(0o755)
        subprocess.run(['mount', '--bind', str(paused), '/usr/bin/setpriv'], check=True)

        def rows(query):
            with closing(sqlite3.connect(database, timeout=5)) as db, db:
                return db.execute(query).fetchall()

        def write():
            rows("INSERT OR REPLACE INTO settings(key,value) VALUES('fixture_write','1')")

        environment = {**os.environ, 'HTTP_ROOT': str(http), 'TFTP_ROOT': str(tftp),
                       'PXE_SERVICE_MANAGER': 'systemd', 'WORKER_POLL_S': '1',
                       'PXE_VAULT_UNLOCK_DIR': str(root / 'vault'), 'ANSIBLE_WORKDIR': str(root / 'workspace')}
        native.mkdir(mode=0o755)
        try:
            (native / 'runtime.env').write_text(f'HTTP_ROOT={http}\n')
            worker = subprocess.Popen([server, '--work-guided', config, ROOT / 'app/worker.py'],
                                      env=environment, start_new_session=True)
            try:
                wait_for(reserving.exists, 30, 'the deletion never reserved the image')
                daemon.send_signal(signal.SIGSTOP)
                try:
                    go.touch()
                    try:
                        wait_for(lambda: not rows('SELECT id FROM os_images'), 10, 'the image was not deleted')
                    except AssertionError:
                        write()  # says whether the reservation still holds the lock
                        raise
                    write()
                finally:
                    daemon.send_signal(signal.SIGCONT)
                wait_for(lambda: rows('SELECT status FROM init_jobs WHERE id=1') == [('success',)], 30,
                         'the deletion did not finish once the volume answered again')
                assert not retained.exists() and not list(retained.parent.iterdir())
                assert not list(image.iterdir()), list(image.iterdir())
            finally:
                os.killpg(worker.pid, signal.SIGKILL)
                worker.wait(timeout=10)
        finally:
            subprocess.run(['umount', '/usr/bin/setpriv'], check=False)
            shutil.rmtree(native)
    print('A mute ISO volume did not keep SQLite locked during a deletion.')


def main(binary):
    network()
    # The mounts made here stay private to this process and disappear with it.
    os.unshare(os.CLONE_NEWNS)
    subprocess.run(['mount', '--make-rprivate', '/'], check=True)
    failures = 0
    for scenario in (serving, deleting):
        # Root-owned and closed to other users, like a real volume; /run would forbid execution.
        with tempfile.TemporaryDirectory(prefix='pxe-mute-', dir='/var/lib') as temporary:
            root = Path(temporary)
            root.chmod(0o755)
            try:
                scenario(binary, root)
            except Exception:
                traceback.print_exc()
                failures += 1
    if failures:
        raise SystemExit(f'{failures} scenario(s) failed')


if __name__ == '__main__':
    if os.geteuid() != 0 or not sys.platform.startswith('linux'):
        raise SystemExit('Run as root on a disposable Linux machine')
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', required=True)
    main(str(Path(parser.parse_args().binary).resolve()))
