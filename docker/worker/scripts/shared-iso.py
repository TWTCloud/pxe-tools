#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Install or remove a verified ISO that is used only by the NFS share."""

from contextlib import closing
import errno
import importlib.util
import json
import os
from pathlib import Path
import re
import signal
import sqlite3
import sys


def load(filename):
    spec = importlib.util.spec_from_file_location(filename, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


media = load('prepare-pxe-media.py')
share = load('iso-share.py')
REMOVE_JOB = 'system:remove_shared_iso'
REMOVE_KEY = 'iso_share_remove_'
PARTIAL = 'download.partial'
TIMEOUT = 43200


class PublicHosts:
    """The operator supplies the URL. The downloader checks public DNS and TLS at every hop."""

    def __contains__(self, _hostname):
        return True


def progress(percent, message):
    print(f'progress:{percent}:{message}', flush=True)


def fetch(url, target):
    def space_checked(written, length):
        # The downloader checks the announced size against free space before creating the file.
        if written == 0 and not length:
            raise media.MediaError("La source doit annoncer la taille de l’ISO avant le téléchargement.")

    return media.download(
        url, target, PublicHosts(),
        progress=lambda value: progress(value, 'Téléchargement de l’ISO…'),
        transfer=space_checked,
    )


def install(directory, request, *, download=fetch):
    expected = request.get('sha256', '')
    if not re.fullmatch(r'[0-9a-f]{64}', expected) or not share.valid_import_name(request.get('name')):
        raise media.MediaError('Paramètres de téléchargement invalides.')
    # This directory and its parents have already been checked by the native path guard.
    partial = directory / PARTIAL
    final = directory / share.IMPORT_FILE
    partial.unlink(missing_ok=True)
    if final.exists() and media.windows.fingerprint(final) == expected:
        # The previous worker may have died after publishing and before finishing the job.
        return
    try:
        progress(10, 'Vérification de la taille de l’ISO…')
        download(request['url'], partial)
        progress(90, 'Vérification de l’empreinte SHA-256…')
        if media.windows.fingerprint(partial) != expected:
            raise media.MediaError("L’empreinte SHA-256 de l’ISO ne correspond pas.")
        with partial.open('rb') as file:
            os.fchmod(file.fileno(), 0o644)
            os.fsync(file.fileno())
        partial.replace(final)
        fd = share.trusted_directory(directory)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
        progress(99, 'ISO vérifiée et conservée.')
    finally:
        partial.unlink(missing_ok=True)


def remove(http, id):
    directory = http.joinpath(share.IMPORT_ROOT, str(id))
    try:
        fd = share.Share(http).open_local(directory)
    except FileNotFoundError:
        return
    try:
        for name in (share.IMPORT_FILE, PARTIAL):
            try:
                os.unlink(name, dir_fd=fd)
            except FileNotFoundError:
                pass
        os.fsync(fd)
    finally:
        os.close(fd)
    directory.rmdir()


def target(db, job, kind, key):
    row = db.execute(
        'SELECT s.value FROM init_jobs j JOIN settings s ON s.key=?3 || j.id '
        "WHERE j.id=?1 AND j.job_type=?2 AND j.status='running'", (job, kind, key)).fetchone()
    if row is None:
        raise media.MediaError('La demande a été retirée.')
    return row[0]


def run(db, http, job, deleting):
    if deleting:
        id = int(target(db, job, REMOVE_JOB, REMOVE_KEY))
        if id <= 0:
            raise media.MediaError('Identifiant d’image invalide.')
        remove(http, id)
        # Keep the request until the bootstrap finishes so a restart can repeat the removal.
        with db:
            db.execute('DELETE FROM settings WHERE key=?', (share.IMAGE_KEY + str(id),))
        progress(99, 'ISO retirée.')
        return

    request = json.loads(target(db, job, share.IMPORT_JOB, share.IMAGE_KEY))
    relative = f'{share.IMPORT_ROOT}/{job}'
    # Check the FS type before traversing it; a network volume can stop answering.
    mount_points = share.parse_mounts(Path('/proc/self/mountinfo').read_text())
    kind = next((kind for path, kind in reversed(mount_points) if http.joinpath(relative).is_relative_to(path)), '')
    if kind in share.NETWORK_FILE_SYSTEMS or kind.startswith('fuse'):
        raise media.MediaError('Installez les ISO destinées au partage sur un disque local.')
    media.native.ensure_http_tree(http, relative)
    install(http / relative, request)
    with db:
        # Once the ISO exists, we only need the name and fingerprint.
        db.execute("UPDATE settings SET value=json_remove(value,'$.url') WHERE key=?", (share.IMAGE_KEY + str(job),))


def timed_out(_signal, _frame):
    raise media.MediaError('Le téléchargement de l’ISO a dépassé le délai maximal.')


def main():
    job = int(os.environ['WORKER_JOB_ID'])
    if job <= 0:
        raise media.MediaError('Identifiant de tâche invalide.')
    signal.signal(signal.SIGALRM, timed_out)
    signal.alarm(TIMEOUT)
    with closing(sqlite3.connect(os.environ['PXE_DB_PATH'], timeout=5)) as db:
        run(db, Path(os.environ['HTTP_ROOT']), job, os.environ.get('PXE_REMOVE_SHARED_ISO') == '1')


if __name__ == '__main__':
    try:
        main()
    except media.MediaError as failure:
        print(f'ERREUR : {failure}', file=sys.stderr)
        sys.exit(1)
    except OSError as failure:
        hint = ('Espace insuffisant pour télécharger l’ISO.' if failure.errno in (errno.ENOSPC, errno.EDQUOT)
                else 'Vérifiez l’accès à la source HTTPS et au stockage local.')
        print(f'ERREUR : {hint}', file=sys.stderr)
        sys.exit(1)
    except (ValueError, KeyError, TypeError, sqlite3.Error, media.HTTPException):
        print('ERREUR : la demande ou la réponse de téléchargement est illisible.', file=sys.stderr)
        sys.exit(1)
