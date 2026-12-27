"""Mot de passe Vault Ansible, saisi pour une seule exécution.

PHP dépose le mot de passe saisi dans `unlock`, un fichier du tmpfs. Le worker
le réclame au moment d'un ansible-playbook : renommer `unlock` le consomme.
Le worker transmet ensuite le contenu par un descripteur anonyme en mémoire,
fermé à la fin de l'exécution. L'ancien helper de fichier reste disponible
pour les appels historiques, mais le worker ne l'utilise plus.
"""

import contextlib
import os
import pwd
import stat
import tempfile
import uuid
from collections.abc import Iterator

UNLOCK_DIR = os.environ.get("PXE_VAULT_UNLOCK_DIR", "/dev/shm/pxe-vault")
UNLOCK_FILE = os.path.join(UNLOCK_DIR, "unlock")
WEB_ACCOUNT = "www-data"
LEGACY_VAULT_FILE = os.environ.get("PXE_ANSIBLE_VAULT_PATH", "/home/ansible/.vault_pass")


class VaultLocked(RuntimeError):
    """Aucun déverrouillage n'a été saisi pour l'exécution en cours."""


def unlock_pending() -> bool:
    return os.path.isfile(UNLOCK_FILE)


# The console accepts no longer password.
MAX_PASSWORD = 1024


def _trusted_owners() -> set[int]:
    """Whoever runs the worker, and the console that writes the password."""
    owners = {os.geteuid()}
    if os.geteuid() == 0:
        with contextlib.suppress(KeyError):
            owners.add(pwd.getpwnam(WEB_ACCOUNT).pw_uid)
    return owners


def _open_unlock_dir() -> int:
    """Only the directory reserved for the console is used."""
    directory = os.open(UNLOCK_DIR, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    info = os.fstat(directory)
    if info.st_uid not in _trusted_owners() or info.st_mode & 0o077:
        os.close(directory)
        raise PermissionError("Dossier de déverrouillage Vault inattendu")
    return directory


def purge_unlock_dir() -> None:
    """Efface les fichiers qu'un arrêt brutal du worker aurait laissés."""
    try:
        directory = _open_unlock_dir()
    except OSError:
        return
    try:
        for entry in os.scandir(directory):
            if not entry.is_dir(follow_symlinks=False):
                os.unlink(entry.name, dir_fd=directory)
    finally:
        os.close(directory)


def remove_legacy_vault_file() -> None:
    """Une version précédente écrivait le mot de passe Vault en clair à cet endroit."""
    with contextlib.suppress(FileNotFoundError):
        os.unlink(LEGACY_VAULT_FILE)


def _claim_password() -> bytes:
    claimed = f"claim-{uuid.uuid4().hex}"
    try:
        directory = _open_unlock_dir()
    except OSError:
        raise VaultLocked() from None
    try:
        os.rename("unlock", claimed, src_dir_fd=directory, dst_dir_fd=directory)
        try:
            source = os.open(claimed, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
            with os.fdopen(source, "rb") as content:
                info = os.fstat(content.fileno())
                if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_uid not in _trusted_owners():
                    raise VaultLocked()
                password = content.read(MAX_PASSWORD + 1)
                if len(password) > MAX_PASSWORD:
                    raise VaultLocked()
                return password
        finally:
            os.unlink(claimed, dir_fd=directory)
    except OSError:
        raise VaultLocked() from None
    finally:
        os.close(directory)


@contextlib.contextmanager
def ansible_vault_password_file() -> Iterator[str]:
    password = _claim_password()

    fd, path = tempfile.mkstemp(prefix="run-", dir=UNLOCK_DIR)
    try:
        with os.fdopen(fd, "wb") as output:
            output.write(password)
        yield path
    finally:
        os.unlink(path)


@contextlib.contextmanager
def ansible_vault_password_fd(uid: int, gid: int) -> Iterator[tuple[str, int]]:
    """Pass a one-use unlock to the unprivileged child through anonymous RAM."""
    if not hasattr(os, 'memfd_create') or not os.path.isdir('/proc/self/fd'):
        raise RuntimeError('Transmission temporaire du mot de passe Vault indisponible')
    fd = os.memfd_create('pxe-ansible-vault', flags=os.MFD_CLOEXEC)
    try:
        os.fchmod(fd, 0o600)
        if os.geteuid() == 0:
            os.fchown(fd, uid, gid)
        elif os.geteuid() != uid or os.getegid() != gid:
            raise RuntimeError('Identité Ansible invalide')
        password = _claim_password()
        with os.fdopen(os.dup(fd), 'wb') as output:
            output.write(password)
        os.lseek(fd, 0, os.SEEK_SET)
        yield f'/proc/self/fd/{fd}', fd
    finally:
        os.close(fd)
