# SPDX-License-Identifier: AGPL-3.0-only
"""SSH access to the servers TWT Deploy did not install.

The host key is compared with the retained fingerprint before every connection, and SSH then
accepts that single key. Nothing here can turn the comparison off: a different key raises
HostKeyChanged, and the caller blocks the server until an administrator decides."""
import base64
import binascii
from contextlib import contextmanager, suppress
from dataclasses import dataclass
import hashlib
import json
import os
import select
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time

KEY_TYPES = ('ssh-ed25519', 'ecdsa-sha2-nistp256', 'ecdsa-sha2-nistp384', 'ecdsa-sha2-nistp521', 'ssh-rsa')
SESSION_PREFIX = 'pxe-remote-'
ACCOUNT = 'pxe-tools-remote'
SSH = '/usr/bin/ssh'
CLIENT = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'remote_ssh.py')
SSH_ENV = {'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8'}
# Linux accepts 128 KiB for the command; JSON can double it.
COMMAND_LIMIT = 256 * 1024 + 3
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
    process_options: dict

    @property
    def key(self) -> str:
        return os.path.join(self.directory, 'ssh', 'key')

    @property
    def known_hosts(self) -> str:
        return os.path.join(self.directory, 'ssh', 'known_hosts')

    @property
    def inventory(self) -> str:
        return os.path.join(self.directory, 'ansible', 'inventory.yml')

    @property
    def relay(self) -> str:
        return os.path.join(self.directory, 'ansible', 's')

    @property
    def control(self) -> str:
        return os.path.join(self.directory, 'control', 's')

    @property
    def options(self) -> list[str]:
        """SSH keeps the first value given to an option: these come before any other."""
        # KnownHostsCommand accepts keys on its own; OpenSSH before 8.5 does not know it.
        values = ('IgnoreUnknown=KnownHostsCommand', 'KnownHostsCommand=none', 'StrictHostKeyChecking=yes',
                  f'UserKnownHostsFile={self.known_hosts}',
                  'GlobalKnownHostsFile=/dev/null', f"HostKeyAlias={SESSION_PREFIX}{self.host['id']}",
                  'UpdateHostKeys=no', 'VerifyHostKeyDNS=no', 'IdentitiesOnly=yes', 'IdentityAgent=none',
                  'ForwardAgent=no', 'BatchMode=yes', 'ConnectTimeout=10',
                  'ServerAliveInterval=15', 'ServerAliveCountMax=4')
        return ['-F', '/dev/null', *(word for value in values for word in ('-o', value))]

    def ssh_command(self) -> list[str]:
        return [SSH, *self.options, '-T', '-i', self.key, '-p', str(self.host['port']),
                '-l', self.host['account'], '--', self.host['address']]

    @property
    def ansible_ssh(self) -> dict:
        """Piped transfers use the same SSH executable as remote commands."""
        return {'ansible_ssh_executable': CLIENT,
                'ansible_ssh_transfer_method': 'piped', 'ansible_ssh_use_tty': False,
                'ansible_ssh_args': shlex.join(['--session', self.relay, self.host['address']]),
                'ansible_ssh_common_args': '', 'ansible_ssh_extra_args': ''}

    def variables_file(self, text: str, gid: int) -> str:
        """The extra variables may hold secrets, and every local account can read arguments."""
        path = os.path.join(self.directory, 'ansible', 'variables.json')
        _write(path, text, gid)
        return path

    @property
    def connection(self) -> dict:
        """Every name Ansible reads for these values: the last one it finds wins, so one left out
        could be set by the repository for all its machines and send the run elsewhere."""
        host = self.host
        return {'ansible_connection': 'ssh', 'ansible_ssh_executable': CLIENT,
                'ansible_host': host['address'], 'ansible_ssh_host': host['address'],
                'ansible_port': host['port'], 'ansible_ssh_port': host['port'],
                'ansible_user': host['account'], 'ansible_ssh_user': host['account'],
                'ansible_private_key_file': None, 'ansible_ssh_private_key_file': None}

    def diverted(self, hostvars: dict) -> list[str]:
        """The connection variables that the repository replaces for this server."""
        return sorted(name for name, value in self.connection.items() if hostvars.get(name) != value)

    def prepare_ansible(self, gid: int) -> None:
        inventory = {'all': {'hosts': {self.host['name']: self.connection}}}
        if self.host['host_group']:
            inventory['all']['children'] = {self.host['host_group']: {'hosts': {self.host['name']: {}}}}
        _write(self.inventory, json.dumps(inventory), gid)
        directory = os.path.dirname(self.inventory)
        if os.geteuid() == 0:
            os.chown(directory, 0, gid)
        os.chmod(directory, 0o750)

    @contextmanager
    def transport(self, gid: int):
        """The playbook sends commands and transfers to SSH through a socket for this run."""
        address = self.relay
        with socket.socket(socket.AF_UNIX) as listener:
            listener.bind(min(address, os.path.relpath(address), key=len))
            if os.geteuid() == 0:
                os.chown(address, 0, gid)
            os.chmod(address, 0o660)
            listener.listen(1)
            process = subprocess.Popen(
                [sys.executable, '-I', os.path.abspath(__file__), 'serve', str(listener.fileno()), self.control,
                 *self.ssh_command()],
                cwd='/', env=SSH_ENV, stdin=subprocess.PIPE, start_new_session=True,
                pass_fds=(listener.fileno(),), **self.process_options)
        try:
            yield
        finally:
            process.stdin.close()
            with suppress(subprocess.TimeoutExpired):
                process.wait(timeout=5)
            # A relay that was killed leaves its SSH behind.
            with suppress(ProcessLookupError, PermissionError):
                os.killpg(process.pid, signal.SIGKILL)
            process.wait()


def _write(path: str, content: str, gid: int, *, uid: int = 0, mode: int = 0o440) -> None:
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o400)
    with os.fdopen(descriptor, 'w', encoding='utf-8') as file:
        file.write(content)
        if os.geteuid() == 0:
            os.fchown(file.fileno(), uid, gid)
        os.fchmod(file.fileno(), mode)


@contextmanager
def session(host: dict, host_key: str, private_key: str, uid: int, gid: int, process_options: dict):
    purge_sessions()
    directory = tempfile.mkdtemp(prefix=SESSION_PREFIX, dir=session_root())
    try:
        opened = Session(host, directory, process_options)
        private = os.path.dirname(opened.key)
        os.mkdir(private, 0o700)
        os.mkdir(os.path.dirname(opened.inventory), 0o700)
        os.mkdir(os.path.dirname(opened.control), 0o700)
        _write(opened.key, private_key, gid, uid=uid, mode=0o400)
        _write(opened.known_hosts, f"{SESSION_PREFIX}{host['id']} {host_key}\n", gid)
        if os.geteuid() == 0:
            os.chown(private, 0, gid)
            os.chmod(private, 0o750)
            os.chown(os.path.dirname(opened.control), uid, gid)
            os.chmod(directory, 0o711)
        yield opened
    finally:
        shutil.rmtree(directory, ignore_errors=True)


class SharedConnection:
    """The SSH connection that carries every command of a run: Ansible starts several for each
    task, and a server may refuse connections that follow each other too quickly."""

    def __init__(self, ssh: list[str], control: str):
        self.ssh, self.control = ssh, control
        self.process = self.errors = None

    def command(self, remote: str) -> list[str]:
        return [self.ssh[0], '-S', self.control, *self.ssh[1:], remote]

    def open(self, abandoned) -> bytes | None:
        """Connect unless it is done, again if the server restarted. Returns what SSH says of a failure."""
        if self.process and self.process.poll() is None and os.path.exists(self.control):
            return None
        self.close()
        # A pipe nobody reads would fill up and stop SSH.
        self.errors = tempfile.TemporaryFile(dir=os.path.dirname(self.control))
        # ControlPersist would detach SSH from the process group that the worker stops.
        self.process = subprocess.Popen([self.ssh[0], '-M', '-N', '-S', self.control, *self.ssh[1:]],
                                        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=self.errors)
        while not os.path.exists(self.control):
            if self.process.poll() is not None:
                self.errors.seek(0)
                return self.errors.read(PROBE_MAX_BYTES)
            if abandoned(0.05):
                return b''
        return None

    def close(self) -> None:
        if self.process:
            self.process.kill()
            self.process.wait()
            self.errors.close()
            self.process = None
        with suppress(FileNotFoundError):
            os.unlink(self.control)


def _requested(line: bytes) -> str | None:
    """The remote command, or None to close the shared connection."""
    if not line.endswith(b'\n'):
        raise ValueError('commande distante trop longue')
    command = json.loads(line.decode('utf-8', 'surrogateescape'))
    if command is not None and (not isinstance(command, str) or not command or '\0' in command):
        raise ValueError('commande distante invalide')
    return command


def _serve_connection(channel: socket.socket, connection: SharedConnection, lifetime: int = 0) -> None:
    # The listener and SSH arguments were set by the worker. The client supplies only the
    # remote command and its standard streams. EOF on the worker pipe ends the session.
    channel.settimeout(2)

    def abandoned(delay: float) -> bool:
        return bool(select.select([channel, lifetime], [], [], delay)[0])

    _, descriptors, flags, _ = socket.recv_fds(channel, 1, 3)
    try:
        if len(descriptors) != 3 or flags & socket.MSG_CTRUNC:
            return
        with channel.makefile('rb') as request:
            line = request.readline(COMMAND_LIMIT)
        try:
            command = _requested(line)
        except ValueError as error:
            os.write(descriptors[2], f'TWT Deploy : {error}.\n'.encode())
            channel.sendall(b'255\n')
            return
        if command is None:
            connection.close()
            channel.sendall(b'0\n')
            return
        if (failure := connection.open(abandoned)) is not None:
            os.write(descriptors[2], failure)
            channel.sendall(b'255\n')
            return
        process = subprocess.Popen(connection.command(command), stdin=descriptors[0],
                                   stdout=descriptors[1], stderr=descriptors[2])
    finally:
        for descriptor in descriptors:
            os.close(descriptor)
    try:
        while process.poll() is None:
            if abandoned(0.1):
                return
        channel.sendall(f'{process.returncode if process.returncode >= 0 else 255}\n'.encode())
    finally:
        if process.poll() is None:
            process.kill()
        process.wait()


def _serve(descriptor: str, control: str, *ssh: str) -> None:
    connection = SharedConnection(list(ssh), control)
    try:
        with socket.socket(fileno=int(descriptor)) as listener:
            while True:
                readable, _, _ = select.select([listener, 0], [], [])
                if 0 in readable:
                    return
                channel, _ = listener.accept()
                with channel, suppress(OSError, ValueError):
                    _serve_connection(channel, connection)
    finally:
        connection.close()


def _printable(text: str, limit: int) -> str:
    return ''.join(character for character in text if character.isprintable()).strip()[:limit]


def probe(opened: Session) -> dict:
    """What the server answers after its identity is established. Its output is not trusted."""
    process = subprocess.Popen(
        [*opened.ssh_command(), 'sh -s'], cwd='/',
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        env=SSH_ENV, **opened.process_options)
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


if __name__ == '__main__':
    action, *arguments = sys.argv[1:]
    if action == 'purge':
        purge_sessions()
    elif action == 'serve':
        _serve(*arguments)
