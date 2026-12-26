# SPDX-License-Identifier: LGPL-3.0-only
"""SSH access to the servers PXE Tools did not install.

The host key is compared with the retained fingerprint before every connection, and SSH then
accepts that single key. Nothing here can turn the comparison off: a different key raises
HostKeyChanged, and the caller blocks the server until an administrator decides."""
import base64
import binascii
from contextlib import contextmanager
from dataclasses import dataclass
import hashlib
import json
import os
import shutil
import stat
import subprocess
import tempfile
import threading
import time

KEY_TYPES = ('ssh-ed25519', 'ecdsa-sha2-nistp256', 'ecdsa-sha2-nistp384', 'ecdsa-sha2-nistp521', 'ssh-rsa')
SESSION_PREFIX = 'pxe-remote-'
SCAN_ATTEMPTS = 3
SCAN_PAUSE_S = 2
PROBE_LIMIT_S = 60
PROBE_MAX_BYTES = 16384
PROBE = r'''
printf 'pxe:connection=yes\npxe:architecture=%s\n' "$(uname -m)"
[ "$(sudo -n id -u 2>/dev/null)" = 0 ] && printf 'pxe:sudo=yes\n'
for python in python3 /usr/libexec/platform-python; do
    command -v "$python" >/dev/null 2>&1 || continue
    "$python" -c 'import sys; print("pxe:python=%d.%d.%d" % sys.version_info[:3])' 2>/dev/null && break
done
sed -n -e 's/^ID=/pxe:os_id=/p' -e 's/^VERSION_ID=/pxe:os_version=/p' -e 's/^PRETTY_NAME=/pxe:os_name=/p' \
    /etc/os-release 2>/dev/null
'''
PROBE_FIELDS = ('connection', 'architecture', 'sudo', 'python', 'os_id', 'os_version', 'os_name')


class Unreachable(RuntimeError):
    """The server did not present a host key."""


class HostKeyChanged(RuntimeError):
    """The server presents another key than the retained one."""

    def __init__(self, presented: str):
        super().__init__(f"L’empreinte du serveur a changé ({presented}). Aucune connexion n’est ouverte avant "
                         "qu’un administrateur l’ait vérifiée et validée.")
        self.presented = presented


def fingerprint(blob: str) -> str:
    digest = hashlib.sha256(base64.b64decode(blob, validate=True)).digest()
    return 'SHA256:' + base64.b64encode(digest).decode().rstrip('=')


def presented_keys(host: dict, options: dict) -> dict[str, str]:
    """The host keys the server presents, preferred type first: {fingerprint: 'type base64'}."""
    try:
        scan = subprocess.run(
            ['ssh-keyscan', '-T', '10', '-p', str(host['port']), '-t', 'ed25519,ecdsa,rsa', host['address']],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=60,
            env={'PATH': '/usr/local/bin:/usr/bin:/bin', 'LANG': 'C.UTF-8'}, **options)
    except (OSError, subprocess.SubprocessError) as error:
        raise Unreachable('Lecture de la clé d’hôte impossible') from error
    keys = {}
    for line in scan.stdout.decode('ascii', 'replace').splitlines():
        fields = line.split()
        if len(fields) == 3 and fields[1] in KEY_TYPES:
            try:
                keys[fingerprint(fields[2])] = (fields[1], fields[2])
            except (binascii.Error, ValueError):
                continue
    if not keys:
        raise Unreachable(f"Aucun service SSH ne répond à {host['address']}, port {host['port']}.")
    ordered = sorted(keys.items(), key=lambda item: KEY_TYPES.index(item[1][0]))
    return {name: ' '.join(key) for name, key in ordered}


def expected_key(host: dict, presented: dict[str, str]) -> tuple[str, str]:
    """The (fingerprint, key) this run accepts. Without a retained fingerprint, only a server whose
    first contact an administrator asked to accept gets one."""
    retained = host['fingerprint']
    first = next(iter(presented))
    if retained is None:
        if host['identity_source'] != 'first_contact':
            raise Unreachable('L’identité du serveur est inconnue : préparez-le, ou donnez son empreinte.')
        return first, presented[first]
    if retained not in presented:
        raise HostKeyChanged(first)
    return retained, presented[retained]


def accepted_key(host: dict, options: dict) -> tuple[str, str]:
    """expected_key, asked again before it concludes that the key changed.

    ssh-keyscan opens a connection for each key type: a busy server can drop the one of the
    retained key and answer the others."""
    presented = presented_keys(host, options)
    for _ in range(SCAN_ATTEMPTS - 1):
        if host['fingerprint'] is None or host['fingerprint'] in presented:
            break
        time.sleep(SCAN_PAUSE_S)
        presented = {**presented_keys(host, options), **presented}
    return expected_key(host, presented)


def session_root() -> str:
    """In memory where possible: the decrypted key must not reach a disk."""
    return '/dev/shm' if os.path.isdir('/dev/shm') else tempfile.gettempdir()


def purge_sessions() -> None:
    """Delete what a killed worker left. Remote jobs run one at a time: none is in use here."""
    for entry in os.scandir(session_root()):
        if entry.name.startswith(SESSION_PREFIX) and entry.is_dir(follow_symlinks=False) \
                and entry.stat(follow_symlinks=False).st_uid == os.geteuid():
            shutil.rmtree(entry.path, ignore_errors=True)


@dataclass(frozen=True)
class Session:
    """What one run needs to reach one server, and nothing else."""
    host: dict
    directory: str
    gid: int

    @property
    def key(self) -> str:
        return os.path.join(self.directory, 'key')

    @property
    def inventory(self) -> str:
        return os.path.join(self.directory, 'inventory.yml')

    @property
    def options(self) -> list[str]:
        """SSH keeps the first value given to an option: these come before any other."""
        # KnownHostsCommand accepts keys on its own; OpenSSH before 8.5 does not know it.
        values = ('IgnoreUnknown=KnownHostsCommand', 'KnownHostsCommand=none', 'StrictHostKeyChecking=yes', f'UserKnownHostsFile={self.directory}/known_hosts',
                  'GlobalKnownHostsFile=/dev/null', f"HostKeyAlias={SESSION_PREFIX}{self.host['id']}",
                  'UpdateHostKeys=no', 'VerifyHostKeyDNS=no', 'IdentitiesOnly=yes', 'IdentityAgent=none',
                  'ForwardAgent=no', 'ConnectTimeout=10', 'ServerAliveInterval=15', 'ServerAliveCountMax=4')
        return ['-F', '/dev/null', *(word for value in values for word in ('-o', value))]

    @property
    def ansible_ssh(self) -> dict:
        """Extra variables, which nothing in the repository can replace. Ansible appends the other
        arguments to ours, and some SSH options (-S, -J, HostName) would divert the connection."""
        arguments = ' '.join([*self.options, '-o', 'ControlMaster=auto', '-o', 'ControlPersist=60s',
                              '-o', f'ControlPath={self.directory}/cp/%C'])
        return {'ansible_ssh_args': arguments, 'ansible_ssh_common_args': '', 'ansible_ssh_extra_args': '',
                'ansible_sftp_extra_args': '', 'ansible_scp_extra_args': ''}

    def variables_file(self, text: str) -> str:
        """The extra variables may hold secrets, and every local account can read arguments."""
        path = os.path.join(self.directory, 'variables.json')
        _write(path, text, self.gid)
        return path

    @property
    def connection(self) -> dict:
        """Every name Ansible reads for these values: the last one it finds wins, so one left out
        could be set by the repository for all its machines and send the run elsewhere."""
        host = self.host
        return {'ansible_connection': 'ssh', 'ansible_ssh_executable': 'ssh',
                'ansible_host': host['address'], 'ansible_ssh_host': host['address'],
                'ansible_port': host['port'], 'ansible_ssh_port': host['port'],
                'ansible_user': host['account'], 'ansible_ssh_user': host['account'],
                'ansible_private_key_file': self.key, 'ansible_ssh_private_key_file': self.key}

    def diverted(self, hostvars: dict) -> list[str]:
        """The connection variables that the repository replaces for this server."""
        return sorted(name for name, value in self.connection.items() if hostvars.get(name) != value)


def _write(path: str, content: str, gid: int) -> None:
    """Owned by root, SSH accepts a key its group reads, and the playbook cannot rewrite it."""
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o400)
    with os.fdopen(descriptor, 'w', encoding='utf-8') as file:
        file.write(content)
        if os.geteuid() == 0:
            os.fchown(file.fileno(), 0, gid)
            os.fchmod(file.fileno(), stat.S_IRUSR | stat.S_IRGRP)


@contextmanager
def session(host: dict, host_key: str, private_key: str, uid: int, gid: int):
    purge_sessions()
    directory = tempfile.mkdtemp(prefix=SESSION_PREFIX, dir=session_root())
    try:
        opened = Session(host, directory, gid)
        _write(opened.key, private_key, gid)
        _write(os.path.join(directory, 'known_hosts'), f"{SESSION_PREFIX}{host['id']} {host_key}\n", gid)
        inventory = {'all': {'hosts': {host['name']: opened.connection}}}
        if host['host_group']:
            inventory['all']['children'] = {host['host_group']: {'hosts': {host['name']: {}}}}
        _write(opened.inventory, json.dumps(inventory), gid)
        sockets = os.path.join(directory, 'cp')
        os.mkdir(sockets, 0o700)
        if os.geteuid() == 0:
            os.chown(sockets, uid, gid)
            os.chown(directory, 0, gid)
            os.chmod(directory, 0o750)
        yield opened
    finally:
        shutil.rmtree(directory, ignore_errors=True)


def _printable(text: str, limit: int) -> str:
    return ''.join(character for character in text if character.isprintable()).strip()[:limit]


def probe(opened: Session, options: dict) -> dict:
    """What the server answers after its identity is established. Its output is not trusted."""
    host = opened.host
    process = subprocess.Popen(
        ['ssh', *opened.options, '-o', 'BatchMode=yes', '-o', 'LogLevel=ERROR', '-i', opened.key,
         '-p', str(host['port']), '-l', host['account'], host['address'], 'sh -s'],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        env={'PATH': '/usr/local/bin:/usr/bin:/bin', 'LANG': 'C.UTF-8'}, **options)
    limit = threading.Timer(PROBE_LIMIT_S, process.kill)
    limit.start()
    try:
        try:
            process.stdin.write(PROBE.encode())
            process.stdin.close()
        except BrokenPipeError:
            pass
        output = process.stdout.read(PROBE_MAX_BYTES).decode('utf-8', 'replace')
    finally:
        limit.cancel()
        process.kill()
        process.stdout.close()
        process.wait()
    checks, others = {}, []
    for line in output.splitlines():
        name, separator, value = line.removeprefix('pxe:').partition('=')
        if line.startswith('pxe:') and separator and name in PROBE_FIELDS:
            checks[name] = _printable(value.strip('"\''), 100)
        elif text := _printable(line, 300):
            others.append(text)
    if 'connection' not in checks and others:
        checks['detail'] = others[-1]
    return checks


def missing(checks: dict) -> str | None:
    """Why this server cannot be configured, or None."""
    if checks.get('connection') != 'yes':
        return 'connexion SSH refusée : lancez la commande de préparation sur le serveur'
    if checks.get('sudo') != 'yes':
        return 'le compte n’obtient pas sudo sans mot de passe'
    if not checks.get('python'):
        return 'Python 3 est absent du serveur'
    return None
