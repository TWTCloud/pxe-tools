#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Ansible reaches a Windows Server through the SSH it opened, trusting only the host key it reported."""
import base64
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'app'))
import ansible_approved_sources
import worker


def host_key(seed: int) -> str:
    blob = b'\0\0\0\x0bssh-ed25519\0\0\0\x20' + bytes([seed]) * 32
    return 'ssh-ed25519 ' + base64.b64encode(blob).decode()


REPORTED = host_key(7)
ADDRESS = '192.0.2.50'
# The worker passes only ANSIBLE_* variables on to ansible-playbook.
FAKE_PLAYBOOK = '#!/usr/bin/env python3\nimport json, os, sys\n' \
    'with open(os.environ["ANSIBLE_FIXTURE_ARGV"], "w") as argv:\n    json.dump(sys.argv[1:], argv)\n'


def lookup(known_hosts: Path, name: str) -> list[str]:
    found = subprocess.run(['ssh-keygen', '-F', name, '-f', str(known_hosts)],
                           capture_output=True, text=True, check=False).stdout
    return [line.split(' ', 1)[1] for line in found.splitlines() if line and not line.startswith('#')]


class WindowsProvision(unittest.TestCase):
    def setUp(self):
        self.fresh_home()

    def fresh_home(self):
        self.home = Path(tempfile.mkdtemp(prefix='pxe-windows-ansible-'))
        self.addCleanup(shutil.rmtree, self.home)
        (self.home / '.ssh').mkdir(mode=0o700)
        self.known_hosts = self.home / '.ssh/known_hosts'

    def test_the_reported_key_replaces_what_was_known_of_the_machine(self):
        stale = host_key(1)
        hashed = subprocess.run(['ssh-keygen', '-H', '-f', '-'], input=f'{ADDRESS} {stale}\n',
                                capture_output=True, text=True, check=False).stdout
        if not hashed.startswith('|1|'):
            hashed_file = self.home / 'hashed'
            hashed_file.write_text(f'{ADDRESS} {stale}\n')
            subprocess.run(['ssh-keygen', '-q', '-H', '-f', str(hashed_file)], check=True, capture_output=True)
            hashed = hashed_file.read_text()
        self.known_hosts.write_text(f'pxe-srv-01 {stale}\n{hashed}other.invalid {stale}\n')

        with patch.object(worker, 'ansible_home', lambda: str(self.home)):
            worker.trust_windows_host_key('PXE-SRV-01', ADDRESS, REPORTED, {})

        self.assertEqual(lookup(self.known_hosts, 'pxe-srv-01'), [REPORTED])
        self.assertEqual(lookup(self.known_hosts, ADDRESS), [REPORTED])
        self.assertEqual(lookup(self.known_hosts, 'other.invalid'), [stale])
        self.assertFalse((self.home / '.ssh/known_hosts.old').exists())

    @contextmanager
    def appliance(self, checkpoint: str | None):
        database = self.home / 'pxe.db'
        with sqlite3.connect(database) as db:
            db.execute('CREATE TABLE machine_events (id INTEGER PRIMARY KEY, machine_id INTEGER, '
                       'message TEXT, checkpoint TEXT, action_id INTEGER)')
            db.execute("INSERT INTO machine_events (machine_id, message, checkpoint, action_id) "
                       "VALUES (5, 'Ouverture de SSH par Windows attendue', 'os_first_boot_expected', 7)")
            if checkpoint is not None:
                db.execute("INSERT INTO machine_events (machine_id, message, checkpoint, action_id) "
                           "VALUES (5, ?, 'os_first_boot', 7)", (checkpoint,))
        executable = self.home / 'ansible-playbook'
        executable.write_text(FAKE_PLAYBOOK)
        executable.chmod(0o700)
        lister = self.home / 'ansible-inventory'
        lister.write_text('#!/usr/bin/env python3\nprint(\'{"ungrouped": {"hosts": ["PXE-SRV-01"]}}\')\n')
        lister.chmod(0o700)
        (self.home / 'playbooks').mkdir()
        (self.home / 'playbooks/baseline.yml').write_text('- hosts: PXE-SRV-01\n')
        (self.home / 'vault').write_text('fixture-only\n')

        @contextmanager
        def vault(_uid, _gid):
            with open(self.home / 'vault', 'rb') as password:
                yield str(self.home / 'vault'), password.fileno()

        @contextmanager
        def receipt():
            descriptor = os.open(os.devnull, os.O_RDONLY)
            try:
                yield descriptor
            finally:
                os.close(descriptor)

        self.seen = {'log': [], 'install': [], 'machine': [], 'postboot': []}
        runtime = (str(executable), os.getuid(), os.getgid(), {})
        with patch.dict(os.environ, {'ANSIBLE_FIXTURE_ARGV': str(self.home / 'argv.json')}), patch.multiple(
                worker, WORKDIR=str(self.home), ansible_home=lambda: str(self.home),
                resolve_ansible_runtime=lambda: runtime, ensure_ansible_repository_current=lambda _log: True,
                ansible_vault_password_fd=vault, _repository_playbook=lambda role: f'playbooks/{role}.yml',
                ansible_target_user=lambda: 'ansible', is_ansible_enabled=lambda: True,
                db_connect=lambda: sqlite3.connect(database), db_setting=lambda _key, default='': '192.0.2.1', db_set_setting=lambda *_: None,
                wait_for_os_first_boot=lambda *_, **__: self.fail('Windows has already confirmed SSH'),
                render_postboot_for_action=lambda *args: self.seen['postboot'].append(args),
                target_receipt=receipt, target_receipt_env=lambda env, *_: env, target_untouched=lambda *_: None,
                append_install_log=lambda _id, line: self.seen['log'].append(line),
                update_install=lambda _id, **fields: self.seen['install'].append(fields),
                update_machine_status=lambda _id, status: self.seen['machine'].append(status),
                send_install_checkpoint=lambda *_, **__: None), \
                patch.object(ansible_approved_sources, 'approved_workspace', lambda *_, **__: None):
            yield

    def provision(self, checkpoint: str | None) -> None:
        job = {'install_id': 3, 'machine_id': 5, 'action_id': 7, 'action_token': 'a' * 64,
               'mac': '02:00:00:00:00:01', 'hostname': 'PXE-SRV-01', 'ansible_role': 'baseline',
               'ansible_extra_vars': '{"site": "demo"}',
               'install_config_json': json.dumps({'hostname': 'PXE-SRV-01', 'target_os': 'windows',
                                                  'ansible_role': 'baseline'})}
        with self.appliance(checkpoint):
            worker.run_playbook(job)
        self.seen['log'] = ''.join(self.seen['log'])

    # An extra var would also apply to localhost tasks: the inventory names the shell of this host.
    def test_the_playbook_runs_with_the_reported_key(self):
        payload = {'ssh_host_key': REPORTED, '_observed_remote_ip': ADDRESS}
        self.provision('checkpoint:os_first_boot ' + json.dumps(payload))

        self.assertEqual(self.seen['install'][-1], {'ansible_status': 'success'}, self.seen['log'])
        self.assertEqual(self.seen['machine'], ['provisioned'])
        argv = json.loads((self.home / 'argv.json').read_text())
        self.assertEqual(argv[argv.index('-u') + 1], 'ansible')
        self.assertEqual(argv[-2:], ['-e', '{"site": "demo"}'])
        self.assertNotIn('ansible_shell_type=powershell', argv)
        self.assertEqual(self.seen['postboot'], [], 'postboot.sh is the Linux first-boot service')
        self.assertEqual(lookup(self.known_hosts, ADDRESS), [REPORTED])
        self.assertIn('ansible_shell_type: powershell', self.seen['log'])

    def test_without_a_valid_reported_key_the_playbook_does_not_run(self):
        for payload in (None, {'ssh_host_key': REPORTED + ' extra', '_observed_remote_ip': ADDRESS},
                        {'ssh_host_key': REPORTED, '_observed_remote_ip': 'pxe-srv-01.invalid'}):
            with self.subTest(payload=payload):
                self.fresh_home()
                self.provision(None if payload is None else 'checkpoint:os_first_boot ' + json.dumps(payload))
                self.assertEqual(self.seen['install'][-1], {'ansible_status': 'failed'})
                self.assertEqual(self.seen['machine'], ['failed'])
                self.assertIn('Clé d’hôte SSH de Windows absente', self.seen['log'])
                self.assertFalse((self.home / 'argv.json').exists())


if __name__ == '__main__':
    unittest.main()
