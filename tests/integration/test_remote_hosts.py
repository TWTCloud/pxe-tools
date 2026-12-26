#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""A server PXE Tools did not install: its host key decides before SSH, its playbook runs as a redeploy does."""
import base64
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_ansible_redeploy as redeploy
from test_ansible_redeploy import VARIABLES, worker
import remote_hosts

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

    def run_job(self, kind: str) -> dict:
        updates = []
        home = self.home

        class LocalPopen(subprocess.Popen):
            """subprocess.run goes through it too."""
            def __init__(self, command, *args, **options):
                if command[0] in ('ssh', 'ssh-keyscan'):
                    command = [str(home / command[0]), *command[1:]]
                super().__init__(command, *args, **options)

        with self.appliance(), patch.object(remote_hosts, 'SCAN_PAUSE_S', 0), patch.multiple(
                worker, ansible_execution_identity=lambda: (os.getuid(), os.getgid(), {}),
                is_ansible_enabled=lambda: True,
                update_init_job=lambda _id, **fields: updates.append(fields)), \
                patch.object(remote_hosts, 'session_root', lambda: str(self.sessions)), \
                patch.object(remote_hosts.subprocess, 'Popen', LocalPopen), \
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
        self.assertEqual(arguments[-3:], ['deploy', '192.0.2.10', 'sh -s'])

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
        ssh = json.loads(ran['argv'][-1])['ansible_ssh_args']
        self.assertIn('-o StrictHostKeyChecking=yes', ssh)
        self.assertIn('-o HostKeyAlias=pxe-remote-5', ssh)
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
        self.assertIn(worker.PLAYBOOK_TIMED_OUT, done['message'])

    def test_what_the_server_prints_is_cleaned_and_bounded(self):
        (self.home / 'answer').write_text(READY + 'pxe:os_name="\x1b[2J' + 'x' * 500 + '"\npxe:state=ready\n')
        self.run_job('verify')
        checks = json.loads(self.row()['checks_json'])
        self.assertNotIn('\x1b', checks['os_name'])
        self.assertLessEqual(len(checks['os_name']), 100)
        self.assertNotIn('state', checks)

    @unittest.skipUnless(shutil.which('ansible') and shutil.which('ssh'), 'ansible-core absent')
    def test_repository_ssh_arguments_never_reach_ssh(self):
        (self.home / 'group_vars').mkdir()
        (self.home / 'group_vars/all.yml').write_text(json.dumps({
            name: f'-o KnownHostsCommand=/hostile/{name} -S /hostile/{name} -J hostile'
            for name in ('ansible_ssh_args', 'ansible_ssh_common_args', 'ansible_ssh_extra_args',
                         'ansible_sftp_extra_args', 'ansible_scp_extra_args')}))
        calls = self.home / 'calls'
        client = self.home / 'ssh'
        client.write_text(f"#!/bin/sh\nprintf '%s\\n' \"$@\" >> {calls}\nexit 255\n")
        with patch.object(remote_hosts, 'session_root', lambda: str(self.sessions)), \
                remote_hosts.session(self.row(), KEPT, 'key\n', os.getuid(), os.getgid()) as opened:
            environment = {**os.environ, 'PATH': f"{self.home}:{os.environ['PATH']}",
                           'ANSIBLE_INVENTORY': f"{self.home / 'inventory'},{opened.inventory}",
                           'ANSIBLE_SSH_COMMON_ARGS': '-J hostile'}
            subprocess.run([shutil.which('ansible'), 'vps-1', '-m', 'raw', '-a', 'true',
                            '-e', json.dumps(opened.ansible_ssh)],
                           env=environment, cwd=self.home, capture_output=True, timeout=60)
        used = calls.read_text()
        self.assertIn('KnownHostsCommand=none', used)
        self.assertIn('192.0.2.10', used)
        self.assertNotIn('hostile', used)

    @unittest.skipUnless(shutil.which('ansible-inventory') and shutil.which('ssh'), 'ansible-core absent')
    def test_ansible_and_ssh_read_the_session_as_intended(self):
        host = {**self.row(), 'address': '2001:db8::10'}
        (self.home / 'group_vars').mkdir()
        (self.home / 'group_vars/all.yml').write_text('ansible_user: other\nansible_ssh_private_key_file: /other\n')
        (self.home / 'group_vars/edge.yml').write_text('from_group: true\n')
        with patch.object(remote_hosts, 'session_root', lambda: str(self.sessions)), \
                remote_hosts.session(host, KEPT, 'key\n', os.getuid(), os.getgid()) as opened:
            environment = {**os.environ, 'ANSIBLE_INVENTORY': f"{self.home / 'inventory'},{opened.inventory}"}
            listing = subprocess.run(['ansible-inventory', '--list'], env=environment, cwd=self.home,
                                     check=True, capture_output=True, text=True, timeout=60)
            hostvars = json.loads(listing.stdout)['_meta']['hostvars']['vps-1']
            self.assertEqual(opened.diverted(hostvars), [])
            self.assertTrue(hostvars['from_group'])
            read = subprocess.run(['ssh', *opened.options, '-o', 'StrictHostKeyChecking=no',
                                   '-o', 'UserKnownHostsFile=/dev/null', '-G', 'vps.example.test'],
                                  check=True, capture_output=True, text=True, timeout=30).stdout.splitlines()
            self.assertIn('stricthostkeychecking true', read)
            self.assertIn(f'userknownhostsfile {opened.directory}/known_hosts', read)


if __name__ == '__main__':
    unittest.main()
