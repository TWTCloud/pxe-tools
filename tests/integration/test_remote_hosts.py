#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""A server TWT Deploy did not install: its host key decides before SSH, its playbook runs as a redeploy does."""
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shlex
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_ansible_redeploy as redeploy
from test_ansible_redeploy import VARIABLES, worker
import remote_hosts
import remote_ssh

SCHEMA = (redeploy.ROOT / 'app/db/schema.sqlite.sql').read_text()


def host_key(byte: int, kind='ssh-ed25519') -> str:
    blob = len(kind).to_bytes(4, 'big') + kind.encode() + b'\0\0\0\x20' + bytes([byte]) * 32
    return f'{kind} {base64.b64encode(blob).decode()}'


def fingerprint(key: str) -> str:
    return remote_hosts.fingerprint(key.split()[1])


KEPT, OTHER = host_key(1), host_key(2)
READY = 'pxe:connection=yes\npxe:architecture=x86_64\npxe:sudo=yes\npxe:python=3.13.5\npxe:os_id=debian\n'
SCANNER = '''#!/bin/sh
printf '%s\\n' "$*" >> {home}/scans
while IFS= read -r key; do printf '%s %s\\n' '[192.0.2.10]:2222' "$key"; done < {home}/host_keys
'''
# Stands for ssh: keeps what it was given, and answers what the test chose.
CLIENT = '''#!/bin/sh
printf '%s\\n' "$@" > {home}/ssh_arguments
cat > /dev/null
cat {home}/answer
'''


class RemoteHosts(redeploy.Appliance):
    def setUp(self):
        super().setUp()
        for table in ('remote_hosts', 'access_events'):
            start = SCHEMA.index(f'CREATE TABLE IF NOT EXISTS {table} (')
            self.db.executescript(SCHEMA[start:SCHEMA.index(');', start) + 2])
        self.setting('remote_ssh_key', 'sealed')
        for name, script in (('ssh-keyscan', SCANNER), ('ssh', CLIENT)):
            tool = self.home / name
            tool.write_text(script.format(home=self.home))
            tool.chmod(0o700)
        (self.home / 'answer').write_text(READY)
        self.executable.write_text(self.executable.read_text().replace(
            '"cwd": os.getcwd()', '"cwd": os.getcwd(), "variables": open(sys.argv[-3][1:]).read()'))
        self.sessions = self.home / 'sessions'
        self.sessions.mkdir()
        self.local_accounts = {}
        self.serve(KEPT)
        # Stands for ansible-inventory: gives back the temporary inventory, and what the repository adds.
        lister = self.home / 'ansible-inventory'
        lister.write_text(f'''#!{sys.executable}
import json, os, sys
path = os.environ["ANSIBLE_INVENTORY"].split(",")[-1]
hosts = json.load(open(path))["all"]["hosts"]
extra = json.load(open({str(self.home / 'extra.json')!r}))
json.dump(sys.argv[1:], open({str(self.home / 'inventory_arguments')!r}, "w"))
print(json.dumps({{"_meta": {{"hostvars": {{name: {{**known, **extra}} for name, known in hosts.items()}}}},
                  "all": {{"hosts": list(hosts)}}}}))
''')
        config = self.home / 'ansible-config'
        config.write_text(f'''#!{sys.executable}
import json, os
print(json.dumps([{{"name": "DEFAULT_HOST_LIST", "value": [os.environ["ANSIBLE_INVENTORY"], "/nonexistent"]}}]))
''')
        config.chmod(0o700)
        (self.home / 'extra.json').write_text('{}')
        self.add()

    def serve(self, *keys):
        (self.home / 'host_keys').write_text(''.join(f'{key}\n' for key in keys))

    def add(self, state='ready', kept=KEPT, source='given'):
        self.db.execute('DELETE FROM remote_hosts')
        self.db.execute(
            "INSERT INTO remote_hosts(id,name,address,port,account,playbook,variables,host_group,state,fingerprint,"
            "identity_source,identity_by,created_by) VALUES(5,'vps-1','192.0.2.10',2222,'deploy','web',?,'edge',?,?,?,"
            "'local:admin','local:admin')", (VARIABLES, state, kept and fingerprint(kept), source))

    def row(self):
        return dict(self.db.execute('SELECT * FROM remote_hosts').fetchone())

    @contextmanager
    def stage_transport(self):
        """Keep the worker's launch and account options, without a listening socket."""
        home = self.home
        launched = self.launched = []

        class LocalPopen(subprocess.Popen):
            """subprocess.run goes through it too."""
            def __init__(self, command, *args, **options):
                tool = Path(command[0]).name
                if list(command[1:4]) == ['-I', remote_hosts.__file__, 'serve']:
                    tool = 'relay'
                    command = [sys.executable, '-I', '-c', 'import sys; sys.stdin.read()']
                elif list(command[1:4]) == ['-I', '-c', worker.PLAYBOOK_SUPERVISOR]:
                    tool = Path(command[4]).name
                launched.append((tool, options.get('umask')))
                if tool == 'ssh-keyscan':
                    command = [str(home / tool), *command[1:]]
                super().__init__(command, *args, **options)

        with patch.object(socket.socket, 'bind', lambda _listener, address: Path(address).touch()), \
                patch.object(socket.socket, 'listen'), patch.object(remote_hosts.subprocess, 'Popen', LocalPopen):
            yield

    def run_job(self, kind: str) -> dict:
        updates = []
        self.identities = []

        def identity(name=None):
            self.identities.append(name)
            return os.getuid(), os.getgid(), {'umask': 0o077} if name else {}

        with self.appliance(), self.stage_transport(), patch.object(remote_hosts, 'SCAN_PAUSE_S', 0), patch.multiple(
                worker, ansible_execution_identity=identity,
                is_ansible_enabled=lambda: True,
                update_init_job=lambda _id, **fields: updates.append(fields)), \
                patch.object(worker.pwd, 'getpwnam', side_effect=self.local_accounts.__getitem__), \
                patch.object(remote_hosts, 'session_root', lambda: str(self.sessions)), \
                patch.object(remote_hosts, 'SSH', str(self.home / 'ssh')), \
                patch.dict(sys.modules, {'crypto': type(sys)('crypto')}):
            sys.modules['crypto'].decrypt = lambda sealed: f'{sealed} opened\n'
            worker.run_bootstrap_job({'id': 1, 'job_type': f'remote:{kind}:5'})
        self.assertEqual(list(self.sessions.iterdir()), [], 'the decrypted key outlived the run')
        return updates[-1]

    def test_a_verified_server_is_ready(self):
        self.add(state='unverified')
        done = self.run_job('verify')
        self.assertEqual(done['status'], 'success', done)
        row = self.row()
        self.assertEqual(row['state'], 'ready')
        self.assertEqual(json.loads(row['checks_json'])['python'], '3.13.5')
        arguments = (self.home / 'ssh_arguments').read_text().splitlines()
        self.assertIn('StrictHostKeyChecking=yes', arguments)
        self.assertEqual(arguments[-4:], ['deploy', '--', '192.0.2.10', 'sh -s'])

    def test_verification_uses_the_remote_connection_account(self):
        self.assertEqual(self.run_job('verify')['status'], 'success')
        self.assertEqual(set(self.identities), {'pxe-tools-remote'})
        self.assertEqual(self.launched, [('ssh-keyscan', 0o077), ('ssh', 0o077)])

    def test_provisioning_uses_the_remote_connection_account(self):
        self.assertEqual(self.run_job('provision')['status'], 'success')
        self.assertEqual(set(self.identities), {'pxe-tools-remote'})
        self.assertIn(('relay', 0o077), self.launched)
        self.assertIn(('ansible-inventory', None), self.launched)
        self.assertIn(('ansible-playbook', None), self.launched)

    def test_remote_connection_requires_its_own_uid_and_group(self):
        uid, gid = os.getuid(), os.getgid()
        for name, ordinary in (('ansible', SimpleNamespace(pw_uid=uid, pw_gid=gid + 1)),
                               ('pxe-tools-ansible', SimpleNamespace(pw_uid=uid + 1, pw_gid=gid))):
            with self.subTest(account=name):
                self.local_accounts = {name: ordinary}
                done = self.run_job('verify')
                self.assertEqual(done['status'], 'failed')
                self.assertIn('son propre UID', done['message'])
                self.assertEqual(self.launched, [])

    def test_session_files_use_their_respective_accounts(self):
        remote_uid, remote_gid, ansible_gid = 401, 402, 403
        file_owners, directory_owners = {}, {}

        def own_file(fd, uid, gid):
            file_owners[os.fstat(fd).st_ino] = (uid, gid)

        def own_directory(path, uid, gid):
            directory_owners[Path(path)] = (uid, gid)

        with patch.object(remote_hosts, 'session_root', lambda: str(self.sessions)), \
                patch.multiple(remote_hosts.os, geteuid=lambda: 0, fchown=own_file, chown=own_directory), \
                remote_hosts.session(self.row(), KEPT, 'key\n', remote_uid, remote_gid, {}) as opened:
            opened.prepare_ansible(ansible_gid)
            key = Path(opened.key)
            private = key.parent
            inventory = Path(opened.inventory)
            self.assertEqual(directory_owners[private], (0, remote_gid))
            self.assertEqual(stat.S_IMODE(private.stat().st_mode), 0o750)
            self.assertEqual(file_owners[key.stat().st_ino], (remote_uid, remote_gid))
            self.assertEqual(stat.S_IMODE(key.stat().st_mode), 0o400)
            self.assertEqual(directory_owners[inventory.parent], (0, ansible_gid))
            self.assertEqual(stat.S_IMODE(inventory.parent.stat().st_mode), 0o750)
            self.assertEqual(file_owners[inventory.stat().st_ino], (0, ansible_gid))
            self.assertNotIn(opened.key, inventory.read_text())
            control = Path(opened.control).parent
            self.assertEqual(directory_owners[control], (remote_uid, remote_gid))
            self.assertEqual(stat.S_IMODE(control.stat().st_mode), 0o700)

    def test_a_missing_condition_leaves_the_server_unusable(self):
        for removed, reason in (('pxe:sudo=yes\n', 'sudo'), ('pxe:python=3.13.5\n', 'Python'),
                                ('pxe:connection=yes\n', 'connexion')):
            with self.subTest(reason):
                self.add(state='unverified')
                (self.home / 'answer').write_text(READY.replace(removed, ''))
                self.assertIn(reason, self.run_job('verify')['message'])
                self.assertEqual(self.row()['state'], 'failed')

    def test_another_host_key_blocks_before_any_connection(self):
        for kind in ('verify', 'provision'):
            with self.subTest(kind):
                self.add()
                self.serve(OTHER)
                done = self.run_job(kind)
                self.assertEqual(done['status'], 'failed')
                row = self.row()
                self.assertEqual((row['state'], row['fingerprint'], row['presented_fingerprint']),
                                 ('blocked', fingerprint(KEPT), fingerprint(OTHER)))
                self.assertFalse((self.home / 'ssh_arguments').exists(), 'ssh ran')
                self.assertFalse(self.record.exists(), 'ansible-playbook ran')
                self.assertFalse(self.vault_opened)
                # The right key coming back does not lift the block.
                self.serve(KEPT)
                (self.home / 'scans').unlink()
                self.assertEqual(self.run_job(kind)['status'], 'failed')
                self.assertFalse((self.home / 'scans').exists(), 'a blocked server was contacted')

    def test_a_server_with_several_keys_is_recognised_by_the_retained_one(self):
        self.serve(OTHER, host_key(1, 'ecdsa-sha2-nistp256'))
        self.add(kept=host_key(1, 'ecdsa-sha2-nistp256'))
        self.assertEqual(self.run_job('verify')['status'], 'success')

    def test_a_key_missing_from_one_reading_is_not_a_changed_key(self):
        self.serve(OTHER)
        scanner = self.home / 'ssh-keyscan'
        scanner.write_text(scanner.read_text() + f"echo '{KEPT}' >> {self.home}/host_keys\n")
        self.assertEqual(self.run_job('verify')['status'], 'success')
        self.assertEqual(self.row()['state'], 'ready')

    def test_first_contact_is_kept_only_when_it_was_asked_for(self):
        self.add(state='unverified', kept=None, source=None)
        self.assertEqual(self.run_job('verify')['status'], 'failed')
        self.assertIsNone(self.row()['fingerprint'])
        self.add(state='unverified', kept=None, source='first_contact')
        self.assertEqual(self.run_job('verify')['status'], 'success')
        self.assertEqual(self.row()['fingerprint'], fingerprint(KEPT))
        event = self.db.execute("SELECT * FROM access_events WHERE operation='remote.first_contact'").fetchone()
        self.assertEqual(event['actor'], 'local:admin')

    def test_an_unreachable_server_is_not_blocked(self):
        self.serve()
        self.assertEqual(self.run_job('provision')['status'], 'failed')
        self.assertEqual(self.row()['state'], 'ready')
        self.assertIn('192.0.2.10', self.run_job('verify')['message'])
        self.assertEqual(self.row()['state'], 'failed')

    def test_an_unverified_server_is_not_provisioned(self):
        self.add(state='failed')
        self.assertIn('vérifié', self.run_job('provision')['message'])
        self.assertFalse(self.record.exists())

    def test_the_playbook_reaches_the_server_of_the_record_only(self):
        done = self.run_job('provision')
        self.assertEqual(done['status'], 'success', done)
        ran = self.ran()
        self.assertEqual(ran['argv'][1:5], ['--limit', 'vps-1', '-u', 'deploy'])
        self.assertEqual((ran['argv'][-4], ran['argv'][-2]), ('-e', '-e'))
        self.assertTrue(ran['argv'][-3].startswith('@' + str(self.sessions)))
        self.assertEqual(ran['variables'], VARIABLES)
        self.assertNotIn('secret-demo', ' '.join(ran['argv']))
        ssh = json.loads(ran['argv'][-1])
        self.assertEqual(ssh['ansible_ssh_transfer_method'], 'piped')
        session, address = shlex.split(ssh['ansible_ssh_args'])[1:]
        self.assertTrue(session.startswith(str(self.sessions)))
        self.assertEqual(address, '192.0.2.10')
        # A container mounts the directory of the sessions without execution.
        self.assertEqual(ssh['ansible_ssh_executable'], str(Path(remote_hosts.__file__).with_name('remote_ssh.py')))
        self.assertTrue(os.access(ssh['ansible_ssh_executable'], os.X_OK))
        self.assertNotIn('--private-key', ran['argv'])
        configured, added = ran['environment']['ANSIBLE_INVENTORY'].split(',')
        self.assertEqual(configured, str(self.home / 'inventory'))
        self.assertTrue(added.startswith(str(self.sessions)))
        self.assertNotIn('secret-demo', done['log'])
        self.assertNotIn('opened', done['log'])
        self.assertIn('--playbook-dir', json.loads((self.home / 'inventory_arguments').read_text()))

    def test_a_repository_that_diverts_the_connection_is_refused(self):
        for name, value in (('ansible_host', '192.0.2.66'), ('ansible_ssh_host', '192.0.2.66'),
                            ('ansible_user', 'root'), ('ansible_connection', 'local'),
                            ('ansible_ssh_executable', '/tmp/ssh')):
            with self.subTest(name):
                (self.home / 'extra.json').write_text(json.dumps({name: value}))
                done = self.run_job('provision')
                self.assertEqual(done['status'], 'failed')
                self.assertIn(name, done['message'])
                self.assertFalse(self.record.exists(), 'ansible-playbook ran')
                self.assertNotIn(('relay', 0o077), self.launched)

    def test_unapproved_sources_and_variables_stop_a_remote_run(self):
        self.setting('ansible_approved_sources', 'on')
        self.assert_refused(self.run_job('provision'))
        self.approve(variables=None)
        self.assert_refused(self.run_job('provision'))
        self.approve()
        self.assertEqual(self.run_job('provision')['status'], 'success')

    def test_a_silent_remote_playbook_is_stopped_at_the_limit(self):
        self.executable.write_text(redeploy.STUCK.format(python=sys.executable, record=str(self.record)))
        with patch.multiple(worker, PLAYBOOK_TIMEOUT_S=1, PLAYBOOK_STOP_GRACE_S=1):
            done = self.run_job('provision')
        self.assertEqual(done['status'], 'failed')
        self.assertIn('Une commande déjà lancée sur « vps-1 » peut encore être en cours.', done['message'])

    def test_what_the_server_prints_is_cleaned_and_bounded(self):
        (self.home / 'answer').write_text(READY + 'pxe:os_name="\x1b[2J' + 'x' * 500 + '"\npxe:state=ready\n')
        self.run_job('verify')
        checks = json.loads(self.row()['checks_json'])
        self.assertNotIn('\x1b', checks['os_name'])
        self.assertLessEqual(len(checks['os_name']), 100)
        self.assertNotIn('state', checks)

    def shared(self, body: str) -> remote_hosts.SharedConnection:
        """A connection whose SSH notes each opening, then runs `body` for each command."""
        client = self.home / 'shared-ssh'
        client.write_text(f'''#!{sys.executable} -I
import os, pathlib, sys, time
if sys.argv[1] == '-M':
    # A server may show a long banner.
    sys.stderr.write('x' * 200000)
    with open({str(self.home / 'openings')!r}, 'a') as openings:
        print(os.getpid(), file=openings)
    pathlib.Path(sys.argv[4]).touch()
    time.sleep(60)
{body}
''')
        client.chmod(0o700)
        connection = remote_hosts.SharedConnection([str(client)], str(self.home / 'control'))
        self.addCleanup(connection.close)
        return connection

    def ask(self, connection, request) -> tuple[int, str]:
        client, server = socket.socketpair()
        read, write = os.pipe()
        with client, server, os.fdopen(read, 'rb') as lifetime, os.fdopen(write, 'wb'), \
                open(os.devnull, 'r+b') as null, (self.home / 'said').open('w+b') as said:
            socket.send_fds(client, [b'\x00'], [null.fileno(), null.fileno(), said.fileno()])
            client.sendall(json.dumps(request).encode() + b'\n')
            remote_hosts._serve_connection(server, connection, lifetime.fileno())
            said.seek(0)
            return int(client.recv(16)), said.read().decode()

    def openings(self) -> list[int]:
        return [int(line) for line in (self.home / 'openings').read_text().splitlines()]

    def test_the_commands_of_a_run_share_one_connection(self):
        connection = self.shared('sys.exit(int(sys.argv[-1]))')
        self.assertEqual([self.ask(connection, code)[0] for code in ('0', '3', '4')], [0, 3, 4])
        self.assertEqual(len(self.openings()), 1)
        # The server restarted.
        connection.process.kill()
        connection.process.wait()
        self.assertEqual(self.ask(connection, '5')[0], 5)
        self.assertEqual(len(self.openings()), 2)
        # Ansible asked for a new connection, for example after a change of groups.
        self.assertEqual(self.ask(connection, None)[0], 0)
        with self.assertRaises(ProcessLookupError):
            os.kill(self.openings()[-1], 0)
        self.assertEqual(self.ask(connection, '6')[0], 6)
        self.assertEqual(len(self.openings()), 3)

    def test_a_refused_connection_or_command_says_why(self):
        client = self.home / 'refused-ssh'
        client.write_text('#!/bin/sh\necho "deploy@192.0.2.10: Permission denied" >&2\nexit 255\n')
        client.chmod(0o700)
        connection = remote_hosts.SharedConnection([str(client)], str(self.home / 'control'))
        self.addCleanup(connection.close)
        self.assertEqual(self.ask(connection, 'true'), (255, 'deploy@192.0.2.10: Permission denied\n'))
        with patch.object(remote_hosts, 'COMMAND_LIMIT', 64):
            code, said = self.ask(connection, 'x' * 64)
        self.assertEqual(code, 255)
        self.assertIn('trop longue', said)

    def test_a_killed_relay_leaves_no_connection(self):
        client = self.shared('').ssh[0]
        with patch.object(remote_hosts, 'session_root', lambda: str(self.sessions)), \
                patch.object(remote_hosts, 'SSH', client), \
                remote_hosts.session(self.row(), KEPT, 'key\n', os.getuid(), os.getgid(), {}) as opened:
            opened.prepare_ansible(os.getgid())
            launched = []
            popen = subprocess.Popen

            def keep(*args, **options):
                launched.append(popen(*args, **options))
                return launched[-1]

            with patch.object(remote_hosts.subprocess, 'Popen', keep), opened.transport(os.getgid()):
                arguments = shlex.split(opened.ansible_ssh['ansible_ssh_args'])
                answered = subprocess.run([sys.executable, '-I', remote_hosts.CLIENT, *arguments, '192.0.2.10', 'true'],
                                          timeout=20, check=False)
                self.assertEqual(answered.returncode, 0)
                launched[0].kill()
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            try:
                os.kill(self.openings()[0], 0)
            except ProcessLookupError:
                return
            time.sleep(0.05)
        self.fail('the shared connection outlived the relay')

    def test_a_stopped_session_closes_the_shared_connection(self):
        connection = self.shared('')
        with tempfile.TemporaryDirectory(dir='.') as directory, socket.socket(socket.AF_UNIX) as listener:
            address = os.path.relpath(Path(directory) / 's')
            try:
                listener.bind(address)
            except PermissionError:
                self.skipTest('création d’un socket Unix interdite dans cet environnement')
            listener.listen(1)
            relay = subprocess.Popen(
                [sys.executable, '-I', remote_hosts.__file__, 'serve', str(listener.fileno()), connection.control,
                 *connection.ssh], stdin=subprocess.PIPE, pass_fds=(listener.fileno(),))
            with open(os.devnull, 'r+b') as null, socket.socket(socket.AF_UNIX) as channel:
                channel.connect(address)
                socket.send_fds(channel, [b'\x00'], [null.fileno()] * 3)
                channel.sendall('"é"\n'.encode())
                self.assertEqual(int(channel.recv(16)), 0)
            relay.stdin.close()
            self.assertEqual(relay.wait(timeout=5), 0)
        with self.assertRaises(ProcessLookupError):
            os.kill(self.openings()[0], 0)

    def test_transport_returns_the_streams_and_status_of_ssh(self):
        client, server = socket.socketpair()
        read, write = os.pipe()
        connection = self.shared('sys.stdout.buffer.write(sys.stdin.buffer.read()); '
                                 'print(sys.argv[-1], file=sys.stderr); sys.exit(7)')
        with client, server, os.fdopen(read, 'rb') as lifetime, os.fdopen(write, 'wb'), \
                (self.home / 'stdin').open('w+b') as stdin, (self.home / 'stdout').open('w+b') as stdout, \
                (self.home / 'stderr').open('w+b') as stderr, ThreadPoolExecutor(max_workers=1) as tasks:
            stdin.write(b'\x00fixture\n\xff')
            stdin.seek(0)
            client.settimeout(5)
            run = tasks.submit(remote_hosts._serve_connection, server, connection, lifetime.fileno())
            try:
                socket.send_fds(client, [b'\x00'], [stdin.fileno(), stdout.fileno(), stderr.fileno()])
                client.sendall(b'"remote-command"\n')
                self.assertEqual(int(client.recv(16)), 7)
                run.result(timeout=5)
            finally:
                client.close()
            stdout.seek(0)
            stderr.seek(0)
            self.assertEqual(stdout.read(), b'\x00fixture\n\xff')
            self.assertEqual(stderr.read(), b'remote-command\n')

    def test_a_stopped_worker_ends_the_command_in_progress(self):
        client, server = socket.socketpair()
        read, write = os.pipe()
        started = self.home / 'started'
        connection = self.shared(f'pathlib.Path({str(started)!r}).write_text(str(os.getpid())); time.sleep(60)')
        with client, server, os.fdopen(read, 'rb') as lifetime, open(os.devnull, 'r+b') as null, \
                ThreadPoolExecutor(max_workers=1) as tasks:
            run = tasks.submit(remote_hosts._serve_connection, server, connection, lifetime.fileno())
            try:
                socket.send_fds(client, [b'\x00'], [null.fileno()] * 3)
                client.sendall(b'"remote-command"\n')
                deadline = time.monotonic() + 10
                while not (started.exists() and started.read_text()) and time.monotonic() < deadline:
                    time.sleep(0.05)
            finally:
                os.close(write)
            run.result(timeout=5)
        with self.assertRaises(ProcessLookupError):
            os.kill(int(started.read_text()), 0)

    def test_a_task_for_another_server_never_opens_the_session(self):
        for command in (['192.0.2.99', 'true'], ['-O', 'stop', '192.0.2.99']):
            with self.subTest(command=command), patch.object(remote_ssh.socket, 'socket') as opened:
                self.assertEqual(remote_ssh.run(['--session', str(self.home / 's'), '192.0.2.10', *command]), 255)
                opened.assert_not_called()

    @unittest.skipUnless(shutil.which('ansible') and shutil.which('ssh'), 'ansible-core absent')
    def test_ansible_transfers_and_runs_a_script_using_the_session(self):
        with tempfile.TemporaryDirectory(dir='.') as directory, socket.socket(socket.AF_UNIX) as listener:
            try:
                listener.bind(os.path.relpath(Path(directory) / 'socket'))
            except PermissionError:
                self.skipTest('création d’un socket Unix interdite dans cet environnement')
        (self.home / 'group_vars').mkdir()
        (self.home / 'group_vars/all.yml').write_text(json.dumps({
            name: '-o LogLevel=QUIET'
            for name in ('ansible_ssh_args', 'ansible_ssh_common_args', 'ansible_ssh_extra_args',
                         'ansible_sftp_extra_args', 'ansible_scp_extra_args')}))
        calls = self.home / 'calls'
        client = self.home / 'ssh'
        # A local stand-in for the server shell. Its temporary files stay in the fixture.
        client.write_text(f'''#!/bin/sh
printf '%s\\n' "$@" >> {shlex.quote(str(calls))}
if [ "$1" = -M ]; then touch "$4"; exec sleep 60; fi
for command do :; done
cd {shlex.quote(str(self.home))}
export HOME=$PWD
exec /bin/sh -c "$command"
''')
        script = self.home / 'script.sh'
        script.write_text('#!/bin/sh\nprintf "session-script-ran\\n"\n')
        with patch.object(remote_hosts, 'session_root', lambda: str(self.sessions)), \
                patch.object(remote_hosts, 'SSH', str(client)), \
                remote_hosts.session(self.row(), KEPT, 'key\n', os.getuid(), os.getgid(), {}) as opened:
            opened.prepare_ansible(os.getgid())
            environment = {**os.environ, 'HOME': str(self.home), 'PATH': f"{self.home}:{os.environ['PATH']}",
                           'ANSIBLE_LOCAL_TEMP': str(self.home / 'local'),
                           'ANSIBLE_REMOTE_TEMP': str(self.home / 'remote'),
                           'ANSIBLE_INVENTORY': f"{self.home / 'inventory'},{opened.inventory}",
                           'ANSIBLE_SSH_COMMON_ARGS': '-o LogLevel=QUIET'}
            with opened.transport(os.getgid()):
                run = subprocess.run([shutil.which('ansible'), 'vps-1', '-m', 'ansible.builtin.script', '-a', str(script),
                                      '-e', json.dumps(opened.ansible_ssh)],
                                     env=environment, cwd=self.home, capture_output=True, text=True, timeout=60)
            self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
            self.assertIn('session-script-ran', run.stdout)
        used = calls.read_text()
        self.assertIn('KnownHostsCommand=none', used)
        self.assertIn('StrictHostKeyChecking=yes', used)
        self.assertIn('HostKeyAlias=pxe-remote-5', used)
        self.assertIn('192.0.2.10', used)
        self.assertIn('dd of=', used)
        self.assertEqual(used.splitlines().count('-M'), 1)
        self.assertNotIn('LogLevel=QUIET', used)

    @unittest.skipUnless(shutil.which('ansible-inventory') and shutil.which('ssh'), 'ansible-core absent')
    def test_ansible_and_ssh_read_the_session_as_intended(self):
        host = {**self.row(), 'address': '2001:db8::10'}
        (self.home / 'group_vars').mkdir()
        (self.home / 'group_vars/all.yml').write_text('ansible_user: other\nansible_ssh_private_key_file: /other\n')
        (self.home / 'group_vars/edge.yml').write_text('from_group: true\n')
        with patch.object(remote_hosts, 'session_root', lambda: str(self.sessions)), \
                remote_hosts.session(host, KEPT, 'key\n', os.getuid(), os.getgid(), {}) as opened:
            opened.prepare_ansible(os.getgid())
            environment = {**os.environ, 'HOME': str(self.home),
                           'ANSIBLE_LOCAL_TEMP': str(self.home / 'local'),
                           'ANSIBLE_INVENTORY': f"{self.home / 'inventory'},{opened.inventory}"}
            listing = subprocess.run(['ansible-inventory', '--list'], env=environment, cwd=self.home,
                                     check=True, capture_output=True, text=True, timeout=60)
            hostvars = json.loads(listing.stdout)['_meta']['hostvars']['vps-1']
            self.assertEqual(opened.diverted(hostvars), [])
            self.assertTrue(hostvars['from_group'])
            read = subprocess.run(['ssh', *opened.options, '-o', 'StrictHostKeyChecking=no',
                                   '-o', 'UserKnownHostsFile=/dev/null', '-G', 'vps.example.test'],
                                  check=True, capture_output=True, text=True, timeout=30).stdout.splitlines()
            self.assertIn('stricthostkeychecking true', read)
            self.assertIn(f'userknownhostsfile {opened.known_hosts}', read)


if __name__ == '__main__':
    unittest.main()
