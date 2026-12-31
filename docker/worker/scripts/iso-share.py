#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Share the retained ISOs with hypervisors: read-only NFS, for the listed addresses only.

`start` publishes the images and withdraws everything when it cannot; `stop` withdraws.
`wanted` tells whether the settings ask for the share.
"""
from contextlib import closing
import hashlib
import importlib.util
import ipaddress
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import sqlite3
import stat
import subprocess
import sys

from atomic_publish import publish

# Assumptions that a real Proxmox VE has to confirm (docs/plan-images-et-sans-pxe.md, lot 8).
# Proxmox VE lists the files placed directly in this directory of a storage.
ISO_DIRECTORY = 'template/iso'
# Each ISO keeps its place: a link in ISO_DIRECTORY names it in this directory, where NFSv4
# clients follow the mounted image directories.
SOURCES = 'sources'
# Installer ISOs kept as their publisher made them. The Proxmox VE one is left out: it is
# prepared for this server and installs without asking anything.
ORIGINAL_ISOS = ('debian', 'ubuntu')
IMPORT_JOB = 'system:import_shared_iso'
IMAGE_KEY = 'iso_share_image_'
IMPORT_ROOT = 'netboot/shared-iso'
IMPORT_FILE = 'image.iso'
# subtree_check keeps a client from reaching the rest of the file system that holds an image.
EXPORT_OPTIONS = 'ro,all_squash,sync,subtree_check'
# The packaged firewalld service opens the same port: NFSv4 needs no other one.
PORT = '2049'

SHARE = Path('/var/lib/pxe-tools-share')
EXPORTS = Path('/etc/exports.d/pxe-tools.exports')
FIREWALLD_SERVICE = 'pxe-tools-nfs'
UFW_COMMENT = 'PXE Tools NFS'
RETAINED = '.pxe-retained-iso-v1'
VOLUME_MARKER = '.pxe-iso-storage-v1'
# The kernel cannot export these reliably, and reading a mute one would never return.
NETWORK_FILE_SYSTEMS = {'nfs', 'nfs4', 'cifs', 'smb3', 'smbfs', 'ceph', '9p', 'virtiofs', 'glusterfs'}


def trusted_directory(path):
    source = Path(__file__).with_name('prepare-debian-shim.py')
    spec = importlib.util.spec_from_file_location('pxe_trusted_directory', source)
    guard = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(guard)
    return guard.trusted_directory(path)


def wanted(db):
    """The allowed clients, or nothing while the share is off."""
    settings = dict(db.execute(
        "SELECT key,value FROM settings WHERE key IN ('iso_share_enabled','iso_share_clients')"))
    if settings.get('iso_share_enabled') != 'on':
        return []
    # The console has validated them. Anything else here must not become an export.
    clients = json.loads(settings.get('iso_share_clients') or '[]')
    if not isinstance(clients, list) or not all(isinstance(client, str) for client in clients):
        raise ValueError('liste d’adresses autorisées illisible')
    for client in clients:
        if ipaddress.IPv4Network(client).prefixlen < 8:
            raise ValueError('sous-réseau autorisé trop large')
    return clients


def images(db):
    marks = ','.join('?' * len(ORIGINAL_ISOS))
    for parts in db.execute(
            f"""SELECT DISTINCT distro, COALESCE(version_full,version), arch FROM os_images
                WHERE enabled=1 AND status='downloaded' AND distro IN ({marks}) ORDER BY 1,2,3""", ORIGINAL_ISOS):
        if all(re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._+-]{0,99}', part or '') and '..' not in part for part in parts):
            yield parts
    for image_id, metadata in db.execute(
            "SELECT j.id, i.value FROM init_jobs j JOIN settings i ON i.key=?2 || j.id "
            "WHERE j.job_type=?1 AND j.status='success' ORDER BY j.id", (IMPORT_JOB, IMAGE_KEY)):
        name = json.loads(metadata).get('name')
        if image_id > 0 and valid_import_name(name):
            yield ('iso', str(image_id), name.removesuffix('.iso'))


def valid_import_name(name):
    return (isinstance(name, str) and len(name) <= 100 and '..' not in name
            and bool(re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._+-]*\.iso', name)))


def parse_mounts(text):
    """Mount points and their file system, in mount order."""
    mounts = []
    for line in text.splitlines():
        fields, _, details = line.partition(' - ')
        target = re.sub(r'\\([0-7]{3})', lambda match: chr(int(match[1], 8)), fields.split()[4])
        mounts.append((Path(target), details.split()[0]))
    return mounts


def file_system_id(path):
    """A stable identifier, so that clients keep their file handles across restarts."""
    return hashlib.sha256(os.fsencode(path)).hexdigest()[:32]


class Share:
    def __init__(self, http_root, *, share=SHARE, exports=EXPORTS, run=subprocess.run, which=shutil.which,
                 mounts=lambda: parse_mounts(Path('/proc/self/mountinfo').read_text()),
                 open_directory=trusted_directory, owner=0):
        self.http_root = Path(http_root)
        self.share = Path(share)
        self.exports = Path(exports)
        self.runner = run
        self.which = which
        self.mounts = mounts
        self.open_directory = open_directory
        self.owner = owner

    def run(self, *command, check=True, **options):
        return self.runner(command, check=check, stdout=subprocess.PIPE, text=True, timeout=60,
                           env={**os.environ, 'LC_ALL': 'C'}, **options)

    def open_iso_directory(self, parts):
        """Open the protected directory that holds the ISO of an image, or say why it cannot."""
        if parts[0] == 'iso':
            directory = self.open_local(self.http_root.joinpath(IMPORT_ROOT, parts[1]))
            try:
                self.protected_file(directory, IMPORT_FILE).close()
            except BaseException:
                os.close(directory)
                raise
            return directory
        directory = self.open_local(self.http_root.joinpath('netboot', *parts))
        try:
            try:
                record = self.protected_file(directory, RETAINED)
            except FileNotFoundError:
                pass
            else:
                with record:
                    volume = Path(os.fsdecode(record.readline().removesuffix(b'\n')))
                os.close(directory)
                directory = None
                directory = self.open_local(volume)
                self.protected_file(directory, VOLUME_MARKER).close()
                os.close(directory)
                directory = None
                directory = self.open_local(volume.joinpath('pxe-netboot-iso', *parts))
            self.protected_file(directory, 'source.iso').close()
        except BaseException:
            if directory is not None:
                os.close(directory)
            raise
        return directory

    def open_local(self, path):
        kind = next((kind for target, kind in reversed(self.mounts()) if path.is_relative_to(target)), '')
        if kind in NETWORK_FILE_SYSTEMS or kind.startswith('fuse'):
            raise ValueError('volume réseau : raccordez l’hyperviseur directement à ce volume')
        return self.open_directory(path)

    def protected_file(self, directory, name):
        file = os.fdopen(os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory), 'rb')
        info = os.fstat(file.fileno())
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != self.owner or info.st_nlink != 1
                or info.st_mode & 0o022 or not info.st_size):
            file.close()
            raise ValueError('fichier non protégé')
        return file

    def start(self, clients, wanted_images):
        try:
            if clients:
                self.publish(clients, wanted_images)
                return
        except BaseException:
            # A partial or outdated share must not outlive the settings that it no longer follows.
            self.stop()
            raise
        self.stop()

    def publish(self, clients, wanted_images):
        for directory in (self.share, self.share / 'template', self.share / ISO_DIRECTORY, self.share / SOURCES):
            directory.mkdir(mode=0o755, exist_ok=True)
        os.close(self.open_directory(self.share / ISO_DIRECTORY))
        os.close(self.open_directory(self.share / SOURCES))
        names = []
        for parts in wanted_images:
            name = '-'.join(parts)
            try:
                self.mount(name, parts)
                names.append((name, IMPORT_FILE if parts[0] == 'iso' else 'source.iso'))
                print(f'Image partagée : {name}.iso')
            except FileNotFoundError:
                print(f'Image non partagée : {name}, son ISO n’est pas conservée ou son volume est absent.')
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                print(f'Image non partagée : {name}, {error}.')
        kept = [name for name, _ in names]
        self.write_exports(clients, kept)
        self.clean(kept)
        for name, filename in names:
            link = self.share / ISO_DIRECTORY / f'{name}.iso'
            target = os.path.relpath(self.share / SOURCES / name / filename, link.parent)
            if not link.is_symlink():
                link.symlink_to(target)
        self.firewall(clients)
        print(f'Partage NFS actif pour {", ".join(clients)}.')

    def mount(self, name, parts):
        target = self.share / SOURCES / name
        source = self.open_iso_directory(parts)
        try:
            if target in self.mounted():
                if os.path.samestat(os.fstat(source), target.stat()):
                    return
                self.unmount(target)
            target.mkdir(mode=0o755, exist_ok=True)
            self.run('mount', '--bind', f'/proc/self/fd/{source}', str(target), pass_fds=(source,))
            try:
                self.run('mount', '-o', 'remount,bind,ro', str(target))
            except BaseException:
                self.unmount(target)
                raise
        finally:
            os.close(source)

    def mounted(self):
        parent = self.share / SOURCES
        return [target for target, _ in self.mounts() if target.parent == parent]

    def unmount(self, target):
        # A virtual machine may still read the image: its mount goes when the last file is closed.
        self.run('umount', '--lazy', str(target))

    def write_exports(self, clients, names):
        lines = []
        for path in [self.share, *(self.share / SOURCES / name for name in names)]:
            # No `mountpoint` option: the NFS server does not see a mount point in a bind mount
            # from the same file system, and would leave the client with the empty directory below.
            options = f'{EXPORT_OPTIONS},fsid={file_system_id(path)}'
            lines.append(' '.join([f'"{path}"', *(f'{client}({options})' for client in clients)]))
        publish(self.exports, ('\n'.join(lines) + '\n').encode(), mode=0o644)
        self.run('exportfs', '-ra')

    def clean(self, kept=()):
        """Remove links, mounts and empty directories, never the content of an image."""
        isos = self.share / ISO_DIRECTORY
        for link in isos.iterdir() if isos.is_dir() else ():
            if link.is_symlink() and link.name.removesuffix('.iso') not in kept:
                link.unlink()
        for target in reversed(self.mounted()):
            if target.name not in kept:
                self.unmount(target)
        sources = self.share / SOURCES
        for directory in sources.iterdir() if sources.is_dir() else ():
            if directory.name not in kept:
                directory.rmdir()

    def stop(self):
        failures = []
        for step in (self.withdraw_exports, self.firewall, self.clean):
            try:
                step()
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                failures.append(str(error))
        if failures:
            raise RuntimeError('retrait incomplet du partage : ' + ' ; '.join(failures))

    def withdraw_exports(self):
        self.exports.unlink(missing_ok=True)
        if self.which('exportfs'):
            self.run('exportfs', '-ra')

    def firewall(self, clients=()):
        """Leave in the local firewall exactly the rules of these clients."""
        if self.which('firewall-cmd') and self.run('firewall-cmd', '--state', check=False,
                                                   stderr=subprocess.DEVNULL).returncode == 0:
            self.firewalld(clients)
        if self.which('ufw'):
            self.ufw(clients)

    def firewalld(self, clients):
        zone = self.run('firewall-cmd', '--get-default-zone').stdout.strip()
        rules = [(zone, f'rule family="ipv4" source address="{client}" service name="{FIREWALLD_SERVICE}" accept')
                 for client in clients]
        # The permanent rules survive a reload, the others apply at once.
        for scope in ((), ('--permanent',)):
            present = []
            for line in self.run('firewall-cmd', *scope, '--list-all-zones').stdout.splitlines():
                if line and not line[0].isspace():
                    current = line.split()[0]
                elif f'service name="{FIREWALLD_SERVICE}"' in line:
                    present.append((current, line.strip()))
            for name, rule in present:
                if (name, rule) not in rules:
                    self.run('firewall-cmd', *scope, f'--zone={name}', f'--remove-rich-rule={rule}')
            for name, rule in rules:
                if (name, rule) not in present:
                    self.run('firewall-cmd', *scope, f'--zone={name}', f'--add-rich-rule={rule}')

    def ufw(self, clients):
        wanted_rules = [['allow', 'from', client, 'to', 'any', 'port', PORT, 'proto', 'tcp'] for client in clients]
        present = []
        for line in self.run('ufw', 'show', 'added').stdout.splitlines():
            words = shlex.split(line) if UFW_COMMENT in line else []
            if words[:1] == ['ufw'] and words[-2:] == ['comment', UFW_COMMENT]:
                present.append(words[1:-2])
        for rule in present:
            if rule not in wanted_rules:
                self.run('ufw', 'delete', *rule)
        for rule in wanted_rules:
            if rule not in present:
                self.run('ufw', *rule, 'comment', UFW_COMMENT)


def settings():
    sys.path.insert(0, os.environ.get('PXE_APP_DIR', '/app'))
    from database_selection import select_database
    path = Path(select_database()[0])
    if not path.exists():
        return [], []
    with closing(sqlite3.connect(path.as_uri() + '?mode=ro', uri=True, timeout=5)) as db:
        return wanted(db), list(images(db))


def main():
    action = sys.argv[1] if len(sys.argv) == 2 else ''
    if action == 'wanted':
        print('on' if settings()[0] else 'off')
    elif action == 'stop':
        Share(os.environ['HTTP_ROOT']).stop()
    elif action == 'start':
        share = Share(os.environ['HTTP_ROOT'])
        try:
            clients, wanted_images = settings()
        except BaseException:
            share.stop()
            raise
        share.start(clients, wanted_images)
    else:
        raise ValueError('utilisation : iso-share.py start|stop|wanted')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, RuntimeError, sqlite3.Error, subprocess.SubprocessError) as failure:
        print(f'ERREUR : {failure}', file=sys.stderr)
        sys.exit(1)
