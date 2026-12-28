#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Validate protected publication paths and recover the Docker TLS identity."""
from contextlib import contextmanager
import importlib.util
import os
from pathlib import Path
import pwd
import re
import secrets
import stat
import subprocess
import sys

path = Path(__file__).with_name('prepare-debian-shim.py')
spec = importlib.util.spec_from_file_location('pxe_trusted_directory', path)
if spec is None or spec.loader is None:
    raise SystemExit('Native path guard unavailable')
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)


def ensure_mok(path):
    path = Path(path)
    if not path.is_absolute() or '..' in path.parts or not path.name:
        raise ValueError('invalid MOK path')
    parent = guard.trusted_directory(path.parent)
    try:
        try:
            os.mkdir(path.name, 0o700, dir_fd=parent)
        except FileExistsError:
            pass
        fd = os.open(path.name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
        try:
            info = os.fstat(fd)
            if info.st_uid != 0 or info.st_mode & 0o077:
                raise ValueError('MOK directory must be root-owned and private')
        finally:
            os.close(fd)
    finally:
        os.close(parent)


@contextmanager
def tls_directory(path):
    path = Path(path)
    if not path.is_absolute() or '..' in path.parts or not path.name:
        raise ValueError('invalid TLS path')
    parent = guard.trusted_directory(path.parent)
    try:
        try:
            os.mkdir(path.name, 0o700, dir_fd=parent)
        except FileExistsError:
            pass
        directory = os.open(path.name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
        try:
            info = os.fstat(directory)
            if info.st_uid != 0 or stat.S_IMODE(info.st_mode) != 0o700:
                raise ValueError('TLS directory must be root-owned and private')
            yield directory
        finally:
            os.close(directory)
    finally:
        os.close(parent)

def tls_material(directory):
    material = {}
    for name in ('cert.pem', 'key.pem'):
        try:
            fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
        except FileNotFoundError:
            continue
        with os.fdopen(fd, 'rb') as source:
            info = os.fstat(source.fileno())
            mode = stat.S_IMODE(info.st_mode)
            if (not stat.S_ISREG(info.st_mode) or info.st_uid != 0 or info.st_nlink != 1
                    or mode & 0o022 or (name == 'key.pem' and mode & 0o077)):
                raise ValueError('TLS certificate or key must be a protected root-owned file')
            material[name] = source.read()
    return material


def ensure_tls(path):
    with tls_directory(path) as directory:
        if len(tls_material(directory)) == 1:
            raise ValueError('TLS certificate and key must be present together')


def legacy_docker_tls(path):
    path = Path(path)
    parent = guard.trusted_directory(path.parent.parent)
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    try:
        try:
            data = os.open(path.parent.name, flags, dir_fd=parent)
        except FileNotFoundError:
            return {}
        try:
            # The application may own the data volume. Never follow its links.
            try:
                directory = os.open(path.name, flags, dir_fd=data)
            except FileNotFoundError:
                return {}
            try:
                info = os.fstat(directory)
                # The beta 12 image pre-created this directory as www-data.
                # The certificate and key must still be protected root-owned files.
                if info.st_uid not in (0, pwd.getpwnam('www-data').pw_uid) or info.st_mode & 0o022:
                    raise ValueError('legacy TLS directory is not protected')
                return tls_material(directory)
            finally:
                os.close(directory)
        finally:
            os.close(data)
    finally:
        os.close(parent)


def migrate_docker_tls(destination, legacy):
    with tls_directory(destination) as directory:
        current = tls_material(directory)
        if len(current) == 2:
            return
        original = legacy_docker_tls(legacy)
        if not current and not original:
            return
        if len(original) != 2 or any(original[name] != content for name, content in current.items()):
            raise ValueError('legacy TLS pair is incomplete or differs from the protected copy')
        try:
            certificate = subprocess.run(
                ['/usr/bin/openssl', 'x509', '-noout', '-pubkey'], input=original['cert.pem'],
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True, timeout=5,
            ).stdout
            private = subprocess.run(
                ['/usr/bin/openssl', 'pkey', '-pubout'], input=original['key.pem'],
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True, timeout=5,
            ).stdout
        except subprocess.SubprocessError as error:
            raise ValueError('cannot read the legacy TLS pair') from error
        if not certificate or certificate != private:
            raise ValueError('legacy TLS key does not match its certificate')
        for name, content in original.items():
            if name in current:
                continue
            temporary = f'.legacy-tls-{secrets.token_hex(16)}'
            fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=directory)
            try:
                with os.fdopen(fd, 'wb') as output:
                    output.write(content)
                    output.flush()
                    os.fsync(output.fileno())
                os.rename(temporary, name, src_dir_fd=directory, dst_dir_fd=directory)
                os.fsync(directory)
            finally:
                try:
                    os.unlink(temporary, dir_fd=directory)
                except FileNotFoundError:
                    pass
        print('[bootstrap-tls] certificat et clé Docker existants repris')


# Variables read by the HTTPS service for its managed certificate.
ACME_SETTING = re.compile(
    r'(PXE_ACME|PXE_ACME_EMAIL|PXE_ACME_DIRECTORY_URL|PXE_ACME_CA_FILE|PXE_PUBLIC_HOST)'
    r'=(?:"[^"\\]*"|\'[^\'\\]*\'|[^"\'\\]*)')


def migrate_acme(directory, previous):
    """Take over the settings once; the previous file is kept but no longer loaded."""
    try:
        fd = os.open(previous, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        return
    except OSError:
        print(f'[acme] {previous} ignoré : fichier ordinaire attendu', file=sys.stderr)
        return
    with os.fdopen(fd, 'rb') as source:
        info = os.fstat(source.fileno())
        if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > 65536
                or info.st_uid != os.geteuid() or info.st_mode & 0o022):
            print(f'[acme] {previous} ignoré : fichier ordinaire de root attendu, modifiable par lui seul',
                  file=sys.stderr)
            return
        lines = source.read(65536).decode(errors='replace').split('\n')
    try:
        os.stat('acme.env', dir_fd=directory, follow_symlinks=False)
    except FileNotFoundError:
        pass
    else:
        print(f"[acme] {previous} n'est plus lu ; modifier acme.env dans le dossier natif")
        return
    lines = [line.strip() for line in lines]
    kept = [line for line in lines if line.isprintable() and ACME_SETTING.fullmatch(line)]
    left = [line.partition('=')[0].strip()[:64] if '=' in line else '?' for line in lines
            if line and not line.startswith(('#', ';')) and line not in kept]
    if left:
        print(f'[acme] lignes de {previous} non reprises : {ascii(left)}', file=sys.stderr)
    temporary = f'.acme-{secrets.token_hex(16)}'
    fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=directory)
    try:
        with os.fdopen(fd, 'w', encoding='utf-8') as output:
            output.writelines(line + '\n' for line in kept)
            output.flush()
            os.fsync(output.fileno())
        os.rename(temporary, 'acme.env', src_dir_fd=directory, dst_dir_fd=directory)
        os.fsync(directory)
    finally:
        try:
            os.unlink(temporary, dir_fd=directory)
        except FileNotFoundError:
            pass
    print(f'[acme] réglages de {previous} repris dans le dossier natif')


def ensure_http_tree(root, relative):
    parts = relative.split('/')
    if (not parts or any(not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._+\-]{0,99}', p)
                         or '..' in p for p in parts)):
        raise ValueError('invalid HTTP tree component')
    fd = guard.trusted_directory(root)
    try:
        for part in parts:
            created = False
            try:
                os.mkdir(part, 0o755, dir_fd=fd)
                created = True
            except FileExistsError:
                pass
            child = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=fd)
            os.close(fd)
            fd = child
            info = os.fstat(fd)
            if info.st_uid != 0 or info.st_mode & 0o022:
                raise ValueError('HTTP tree must be root-owned and not group/world writable')
            if created:
                os.fchmod(fd, 0o755)
    finally:
        os.close(fd)


if __name__ == '__main__':
    try:
        if len(sys.argv) not in (3, 4) or os.geteuid() != 0:
            raise ValueError('expected root, guard mode and absolute path')
        if sys.argv[1] == 'tftp' and len(sys.argv) == 3:
            os.close(guard.trusted_directory(sys.argv[2]))
        elif sys.argv[1] == 'mok' and len(sys.argv) == 3:
            ensure_mok(sys.argv[2])
        elif sys.argv[1] == 'tls' and len(sys.argv) == 3:
            ensure_tls(sys.argv[2])
        elif sys.argv[1] == 'docker-tls' and len(sys.argv) == 3 and sys.argv[2] == '/var/lib/pxe-tools-tls':
            migrate_docker_tls(sys.argv[2], '/var/lib/pxe-tools/tls')
        elif sys.argv[1] == 'acme' and len(sys.argv) == 4:
            directory = guard.trusted_directory(sys.argv[2])
            try:
                migrate_acme(directory, sys.argv[3])
            finally:
                os.close(directory)
        elif sys.argv[1] == 'http-tree' and len(sys.argv) == 4:
            ensure_http_tree(sys.argv[2], sys.argv[3])
        else:
            raise ValueError('invalid guard mode')
    except (OSError, ValueError) as exc:
        raise SystemExit(f'Native runtime path refused: {exc}')
