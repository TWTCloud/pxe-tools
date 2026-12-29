#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Prepare the verified Alpine netboot files and service overlay."""

import argparse
import errno
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import traceback

sys.dont_write_bytecode = True
from atomic_publish import publish as publish_small
import alpine_service as alpine
import importlib.util


DIRECTORY = Path(__file__).parent
spec = importlib.util.spec_from_file_location(
    'publish_verified', DIRECTORY / 'publish-verified-image.py'
)
verified = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verified)
RELEASE = json.loads((DIRECTORY / 'alpine-release.json').read_text())
MAX_ARCHIVE = 640 * 1024**2
MEMBERS = {
    'boot/vmlinuz-lts': ('linux', 40 * 1024**2),
    'boot/initramfs-lts': ('initrd.gz', 96 * 1024**2),
    'boot/modloop-lts': ('modloop', 448 * 1024**2),
}
STAGES = Path('/var/tmp')
STAGE_PREFIX = 'pxe-image.alpine-'
FAILURE = 'Échec de la préparation d’Alpine · '
UNREACHABLE = ('Le serveur de téléchargement d’Alpine est injoignable, ou la connexion a été coupée. '
               'Vérifiez l’accès à Internet de ce serveur, puis relancez le téléchargement.')
NO_SPACE = 'La place manque sur le disque de ce serveur. Libérez-en, puis relancez le téléchargement.'
CURL_ERRORS = {
    22: 'Le serveur de téléchargement d’Alpine a refusé le fichier demandé. Réessayez plus tard.',
    23: NO_SPACE,
    60: 'Le certificat du serveur de téléchargement est refusé. Vérifiez la date et l’heure de ce serveur.',
}
PACKAGES = (
    'smartmontools e2fsprogs-extra util-linux-misc blkid pciutils dmidecode parted '
    'mdadm lvm2 cryptsetup dosfstools xfsprogs curl'
)


class DownloadError(Exception):
    """curl stopped before the end; its own message is already in the log."""

    def __init__(self, code):
        super().__init__(CURL_ERRORS.get(code, UNREACHABLE))


def announced(headers):
    """Size given by the last answer, once redirections are followed."""
    try:
        sizes = re.findall(rb'^content-length:\s*([0-9]+)\s*$', headers.read_bytes(), re.I | re.M)
    except FileNotFoundError:
        return 0
    return int(sizes[-1]) if sizes else 0


def fetch(url, destination, maximum, progress=None):
    headers = destination.with_name(destination.name + '.headers')
    with subprocess.Popen([
        'curl', '--disable', '--fail', '--silent', '--show-error', '--location',
        '--proto', '=https', '--proto-redir', '=https', '--max-time', '900',
        '--max-filesize', str(maximum), '--retry', '2', '--dump-header', str(headers),
        '--output', str(destination), url,
    ]) as curl:
        while True:
            try:
                code = curl.wait(timeout=2)
                break
            except subprocess.TimeoutExpired:
                if progress is not None and destination.exists():
                    progress(destination.stat().st_size, announced(headers))
    if code:
        raise DownloadError(code)


def verify(archive, signature, expected):
    with archive.open('rb') as content:
        if hashlib.file_digest(content, 'sha256').hexdigest() != expected:
            raise ValueError('La somme SHA256 de l’archive Alpine est inattendue.')
    result = subprocess.run([
        'gpgv', '--status-fd', '1', '--keyring', str(DIRECTORY / 'alpine-release.gpg'),
        str(signature), str(archive),
    ], check=True, capture_output=True, text=True)
    rows = [line.split() for line in result.stdout.splitlines()
            if line.startswith('[GNUPG:] VALIDSIG ')]
    if len(rows) != 1 or rows[0][-1] != RELEASE['fingerprint']:
        raise ValueError('L’archive Alpine n’est pas signée par la clé de publication attendue.')


def unpack(archive, stage):
    found = set()
    with tarfile.open(archive, mode='r|gz') as tar:
        for entry in tar:
            name = entry.name.removeprefix('./')
            if name not in MEMBERS:
                continue
            target, maximum = MEMBERS[name]
            if name in found or not entry.isreg() or not 0 < entry.size <= maximum:
                raise ValueError(f'Entrée de démarrage Alpine invalide ({name}).')
            with tar.extractfile(entry) as source, (stage / target).open('xb') as dest:
                shutil.copyfileobj(source, dest, 1024**2)
            found.add(name)
    if found != MEMBERS.keys():
        raise ValueError('L’archive Alpine ne contient pas tous les fichiers LTS.')


def overlay():
    """Configure OpenRC in the transient root and install only the required tools."""
    files = {
        'etc/.default_boot_services': (b'', 0o644),
        'etc/apk/world': (('alpine-base\n' + PACKAGES.replace(' ', '\n') + '\n').encode(), 0o644),
        'etc/local.d/pxe-service.start': ((DIRECTORY / 'alpine-service.sh').read_bytes(), 0o755),
        # The rescue shell is started on the local console only for rescue-mode boots.
        'etc/inittab': (b'::sysinit:/sbin/openrc sysinit\n::sysinit:/sbin/openrc boot\n'
                        b'::wait:/sbin/openrc default\n::shutdown:/sbin/openrc shutdown\n', 0o644),
    }
    archive = io.BytesIO()
    with tarfile.open(fileobj=archive, mode='w') as tar:
        for path, (content, mode) in files.items():
            member = tarfile.TarInfo(path)
            member.mode = mode
            member.size = len(content)
            tar.addfile(member, io.BytesIO(content))
        member = tarfile.TarInfo('etc/runlevels/default/local')
        member.type = tarfile.SYMTYPE
        member.linkname = '/etc/init.d/local'
        tar.addfile(member)
    return gzip.compress(archive.getvalue(), mtime=0)


def prepared(http, destination):
    if not alpine.complete(destination) or alpine.recorded(destination) is None:
        return False
    if alpine.altered(destination) is None:
        # After a key renewal the image keeps serving BIOS clients until it is signed again.
        return not alpine.outdated(http, destination)
    # A failed download must not leave the altered image marked as ready.
    (destination / alpine.MARKER).unlink()
    return False


def discard_interrupted(destination):
    """Remove what a stopped preparation left behind; none of it was ever served."""
    leftovers = [*STAGES.glob(STAGE_PREFIX + '*')]
    if not destination.is_symlink():
        leftovers += [*destination.glob('.pxe-image-*'), *destination.glob('.pxe-stage-*')]
    for path in leftovers:
        # /var/tmp is shared: only a directory of the worker itself is removed.
        info = path.lstat()
        if stat.S_ISDIR(info.st_mode) and info.st_uid == os.geteuid():
            shutil.rmtree(path)


def prepare(http, arch, source, progress=lambda share, message: None):
    version = RELEASE['version']
    destination = http / 'netboot/alpine-service' / version / arch
    if prepared(http, destination):
        return
    if os.environ.get('PXE_SERVICE_MANAGER') == 'systemd':
        subprocess.run([
            'python3', str(DIRECTORY / 'validate-native-runtime.py'), 'http-tree',
            str(http), f'netboot/alpine-service/{version}/{arch}',
        ], check=True)
    discard_interrupted(destination)
    upstream = source['upstream_arch']
    artifact = f'alpine-netboot-{version}-{upstream}.tar.gz'
    url = f'https://dl-cdn.alpinelinux.org/alpine/{RELEASE["branch"]}/releases/{upstream}/{artifact}'
    print(f'Préparation d’Alpine {version} pour {arch}…', flush=True)

    def downloading(received, total):
        size = f'{received // 10**6} Mo' + (f' sur {total // 10**6}' if total else '')
        progress(0.85 * min(received / total, 1) if total else 0,
                 f'Téléchargement d’Alpine {version} pour {arch} · {size}')

    progress(0, f'Téléchargement d’Alpine {version} pour {arch}')
    with tempfile.TemporaryDirectory(prefix=STAGE_PREFIX, dir=STAGES) as private:
        stage = Path(private)
        archive = stage / artifact
        signature = stage / 'release.asc'
        fetch(url, archive, MAX_ARCHIVE, downloading)
        fetch(url + '.asc', signature, 16 * 1024)
        progress(0.85, f'Vérification d’Alpine {version} pour {arch}')
        verify(archive, signature, source['sha256'])
        unpack(archive, stage)
        sign_kernel(stage)
        # Digests come from the verified private files, not from the served copies.
        (stage / 'service.apkovl.tar.gz').write_bytes(overlay())
        marker = alpine.marker(stage, version)
        progress(0.95, f'Installation d’Alpine {version} pour {arch}')
        # The publication marker is written only after all files are complete.
        for name, _ in MEMBERS.values():
            verified.publish(stage / name, destination / name)
        publish_small(destination / 'service.apkovl.tar.gz', (stage / 'service.apkovl.tar.gz').read_bytes(),
                      mode=0o644)
        publish_small(destination / alpine.MARKER, marker, mode=0o644)
        print(f'Image Alpine vérifiée et prête ({arch}).', flush=True)


def sign_kernel(stage):
    mok = Path(os.environ.get('MOK_DIR', '/etc/pxe-tools/mok'))
    if os.environ.get('PXE_SERVICE_MANAGER') == 'systemd':
        subprocess.run([
            'python3', str(DIRECTORY / 'validate-native-runtime.py'), 'mok', str(mok),
        ], check=True)
    kernel = stage / 'linux'
    signed = stage / 'linux.signed'
    subprocess.run(['sbsign', '--key', str(mok / 'MOK.key'), '--cert', str(mok / 'MOK.pem'),
                    '--output', str(signed), str(kernel)], check=True)
    subprocess.run(['sbverify', '--cert', str(mok / 'MOK.pem'), str(signed)], check=True)
    signed.replace(kernel)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--arch', choices=RELEASE['images'])
    args = parser.parse_args()
    http = Path(os.environ.get('HTTP_ROOT', '/srv/http'))
    if os.geteuid() != 0 or not http.is_absolute() or not http.is_dir():
        raise ValueError('Racine HTTP PXE absolue et accès worker requis.')
    selected = [(arch, source) for arch, source in RELEASE['images'].items() if args.arch in (None, arch)]
    for index, (arch, source) in enumerate(selected):
        prepare(http, arch, source, lambda share, message:
                report(10 + 88 * (index + share) / len(selected), message))
    report(100, f'Alpine {RELEASE["version"]} est téléchargée et vérifiée.')


def report(percent, message):
    """Read by the worker (server/src/worker/bootstrap.rs)."""
    print(f'progress:{int(percent)}:{message}', flush=True)


def reason(error):
    """What to tell the operator; the log keeps the technical details."""
    if isinstance(error, OSError) and error.errno == errno.ENOSPC:
        return NO_SPACE
    if isinstance(error, (DownloadError, ValueError)):
        return str(error)
    if isinstance(error, subprocess.CalledProcessError):
        tool = Path(error.cmd[0]).name
        if tool == 'gpgv':
            return 'La signature de l’archive Alpine n’est pas valable. Relancez le téléchargement.'
        if tool in ('sbsign', 'sbverify'):
            return 'Le noyau Alpine n’a pas pu être signé avec la clé Secure Boot de ce serveur.'
    return 'Erreur inattendue. Consultez le journal de la tâche.'


if __name__ == '__main__':
    try:
        main()
    except Exception as error:  # The job must always end with a readable reason.
        traceback.print_exc()
        sys.stderr.flush()
        print(FAILURE + reason(error), flush=True)
        sys.exit(1)
