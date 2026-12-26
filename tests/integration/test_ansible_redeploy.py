#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""A redeploy runs a playbook as the installation did: same variables, same source approval."""
from contextlib import contextmanager
import hashlib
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
import repository_scope
import worker

APPROVED = '- hosts: all\n  tasks:\n    - debug:\n        msg: APPROVED_BYTES\n'
CHANGED = APPROVED.replace('APPROVED_BYTES', 'UNAPPROVED_BYTES')
VARIABLES = '{"site": "secret-demo"}'
# Stands for ansible-playbook: records what it was asked to run, and the bytes it would have read.
RECORDER = '''#!{python}
import json, os, sys
with open({record!r}, "w") as record:
    json.dump({{"argv": sys.argv[1:], "cwd": os.getcwd(), "playbook": open(sys.argv[1]).read(),
               "environment": {{k: v for k, v in os.environ.items() if k.startswith("ANSIBLE_")}}}}, record)
'''


class Redeploy(unittest.TestCase):
    def setUp(self):
        self.home = Path(tempfile.mkdtemp(prefix='pxe-redeploy-')).resolve()
        self.addCleanup(shutil.rmtree, self.home)
        self.repo = self.home / 'repo'
        (self.repo / 'playbooks').mkdir(parents=True)
        (self.repo / 'playbooks/web.yml').write_text(APPROVED)
        (self.repo / 'profile.json').write_text(json.dumps({
            'schema_version': 1, 'name': 'CI', 'presets_path': 'host_vars', 'paths': ['host_vars', 'playbooks'],
            'playbooks': {'web': 'playbooks/web.yml'}, 'ansible_approval_paths': ['playbooks/web.yml']}))
        self.git('init', '-q', '--initial-branch=main')
        self.commit()
        self.record = self.home / 'record.json'
        self.executable = self.home / 'ansible-playbook'
        self.executable.write_text(RECORDER.format(python=sys.executable, record=str(self.record)))
        self.executable.chmod(0o700)
        (self.home / 'vault').write_text('fixture-only\n')
        (self.home / 'inventory').write_text('target\n')
        self.pull = lambda: None
        self.environment = {}
        self.vault_opened = False
        self.db = sqlite3.connect(':memory:')
        self.db.row_factory = sqlite3.Row
        self.addCleanup(self.db.close)
        self.db.executescript('''
            CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT);
            CREATE TABLE machines (id INTEGER PRIMARY KEY, hostname TEXT, install_config_json TEXT);
            CREATE TABLE actions (id INTEGER PRIMARY KEY, machine_id INTEGER, type TEXT, status TEXT);
            CREATE TABLE installations (id INTEGER PRIMARY KEY, machine_id INTEGER, action_id INTEGER,
                                        ansible_status TEXT);
            CREATE TABLE ansible_action_sources (action_id INTEGER, machine_id INTEGER, receipt TEXT, digest TEXT);
        ''')
        self.setting('ansible_repo_profile', 'profile.json')
        self.configure({'ansible_role': 'web', 'ansible_extra_vars': VARIABLES})

    def git(self, *args):
        subprocess.run(['git', '-C', str(self.repo), '-c', 'user.name=Fixture',
                        '-c', 'user.email=fixture@example.invalid', '-c', 'commit.gpgsign=false', *args],
                       check=True, capture_output=True, timeout=30)

    def commit(self):
        self.git('add', '.')
        self.git('commit', '-qm', 'Fixture')

    def push(self):
        (self.repo / 'playbooks/web.yml').write_text(CHANGED)
        self.commit()

    def setting(self, key, value):
        self.db.execute('INSERT OR REPLACE INTO settings VALUES (?,?)', (key, value))

    def configure(self, config):
        self.db.execute('INSERT OR REPLACE INTO machines VALUES (5, ?, ?)', ('target', json.dumps(config)))

    def approve(self) -> str:
        """The receipt the console stores when an administrator approves the files of a role."""
        current = repository_scope.approved_sources(self.repo, 'profile.json')
        raw = json.dumps({'schema_version': 1, 'role': 'web', 'revisions': {'Config': current['revision']},
                          'playbook': current['playbooks']['web'], 'files': current['files']})
        self.setting('ansible_approved_sources', 'on')
        self.setting('ansible_approved_source:web', raw)
        return raw

    @contextmanager
    def appliance(self):
        """The worker's own code runs; its account, Vault, database and Git remote are replaced."""
        @contextmanager
        def vault(_uid, _gid):
            self.vault_opened = True
            with open(self.home / 'vault', 'rb') as password:
                yield str(self.home / 'vault'), password.fileno()

        @contextmanager
        def receipt():
            descriptor = os.open(os.devnull, os.O_RDONLY)
            try:
                yield descriptor
            finally:
                os.close(descriptor)

        def pull(_log):
            self.pull()
            return True

        runtime = (str(self.executable), os.getuid(), os.getgid(), {})
        environment = {'ANSIBLE_INVENTORY': str(self.home / 'inventory'), 'ANSIBLE_ROLES_PATH': '/mutable/roles'}
        environment.update(self.environment)
        with patch.dict(os.environ, environment), patch.multiple(
                worker, WORKDIR=str(self.repo), db_connect=lambda: self.db, ansible_home=lambda: str(self.home),
                resolve_ansible_runtime=lambda: runtime, ensure_ansible_repository_current=pull,
                ansible_vault_password_fd=vault, ansible_target_user=lambda: 'ansible',
                target_receipt=receipt, target_receipt_env=lambda env, *_: env, target_untouched=lambda *_: None):
            yield

    def redeploy(self) -> dict:
        updates = []
        with self.appliance(), patch.multiple(
                worker, _log_machine_event=lambda *_: None,
                update_init_job=lambda _id, **fields: updates.append(fields)):
            worker.run_ansible_redeploy_job({'id': 1, 'job_type': 'machine:ansible_redeploy:5'})
        return updates[-1]

    def ran(self) -> dict:
        return json.loads(self.record.read_text())

    def assert_refused(self, done: dict):
        self.assertEqual(done['status'], 'failed', done)
        self.assertIn('approuv', done['message'])
        self.assertFalse(self.record.exists(), 'ansible-playbook ran')
        self.assertFalse(self.vault_opened, 'a refusal must not consume the Vault password')

    def test_the_variables_of_the_machine_reach_the_playbook_but_not_the_log(self):
        done = self.redeploy()
        self.assertEqual(done['status'], 'success', done)
        self.assertEqual(self.ran()['argv'][-2:], ['-e', VARIABLES])
        self.assertIn('-e [valeurs masquées]', done['log'])
        self.assertNotIn('secret-demo', done['log'])

    def test_a_machine_without_variables_gets_no_extra_argument(self):
        self.configure({'ansible_role': 'web', 'ansible_extra_vars': None})
        self.assertEqual(self.redeploy()['status'], 'success')
        self.assertNotIn('-e', self.ran()['argv'])

    def test_a_role_that_was_never_approved_is_not_redeployed(self):
        self.setting('ansible_approved_sources', 'on')
        self.assert_refused(self.redeploy())

    def test_a_push_after_the_approval_stops_the_redeploy(self):
        self.approve()
        self.pull = self.push
        self.assert_refused(self.redeploy())

    def test_an_altered_approval_stops_the_redeploy(self):
        raw = self.approve()
        self.setting('ansible_approved_source:web', raw.replace('APPROVED_BYTES', 'UNAPPROVED_BYTES'))
        self.assert_refused(self.redeploy())

    def test_an_approved_redeploy_runs_the_approved_bytes_and_nothing_from_the_checkout(self):
        self.approve()
        # A file changed in place leaves the commit, therefore the approval, as they were.
        (self.repo / 'playbooks/web.yml').write_text(CHANGED)
        done = self.redeploy()
        self.assertEqual(done['status'], 'success', done)
        ran = self.ran()
        self.assertEqual(ran['playbook'], APPROVED)
        self.assertNotEqual(Path(ran['cwd']), self.repo)
        # The recorder reports its real directory; the temporary one may sit behind a symlink.
        self.assertEqual(os.path.realpath(os.path.dirname(ran['environment']['ANSIBLE_CONFIG'])),
                         os.path.realpath(ran['cwd']))
        self.assertEqual(os.path.basename(ran['environment']['ANSIBLE_CONFIG']), '.pxe-ansible.cfg')
        self.assertEqual(os.path.realpath(os.path.dirname(ran['environment']['ANSIBLE_ROLES_PATH'])),
                         os.path.realpath(ran['cwd']))
        self.assertEqual(ran['environment']['ANSIBLE_INVENTORY'], str(self.home / 'inventory'))
        self.assertEqual(ran['argv'][-2:], ['-e', VARIABLES])

    def test_approved_sources_require_an_explicit_inventory(self):
        self.approve()
        (self.home / 'inventory').unlink()
        done = self.redeploy()
        self.assertEqual(done['status'], 'failed', done)
        self.assertIn('inventaire', done['message'])
        self.assertFalse(self.record.exists(), 'ansible-playbook ran')

    def test_an_inventory_from_the_checkout_is_refused(self):
        # Ansible loads the variables next to an inventory and runs an executable one: none of it is approved.
        self.approve()
        (self.repo / 'inventory').write_text('target\n')
        (self.home / 'link').symlink_to(self.repo / 'inventory')
        (self.repo / 'outward').symlink_to(self.home / 'inventory')
        for inventory in (self.repo / 'inventory', self.home / 'link', self.repo / 'outward'):
            with self.subTest(inventory=inventory.name):
                self.environment = {'ANSIBLE_INVENTORY': str(inventory)}
                done = self.redeploy()
                self.assertEqual(done['status'], 'failed', done)
                self.assertIn('hors du dépôt', done['message'])
                self.assertFalse(self.record.exists(), 'ansible-playbook ran')

    def test_an_installation_and_its_redeploy_run_the_same_command(self):
        raw = self.approve()
        digest = hashlib.sha256(raw.encode()).hexdigest()
        config = {'ansible_role': 'web', 'ansible_extra_vars': VARIABLES,
                  '_pending_action_id': 7, '_approved_ansible_source': digest}
        self.configure(config)
        self.db.execute("INSERT INTO actions VALUES (7, 5, 'install_only', 'running')")
        self.db.execute("INSERT INTO installations VALUES (3, 5, 7, 'pending')")
        self.db.execute('INSERT INTO ansible_action_sources VALUES (7, 5, ?, ?)', (raw, digest))
        job = {'install_id': 3, 'machine_id': 5, 'action_id': 7, 'hostname': 'target', 'ansible_role': 'web',
               'ansible_extra_vars': VARIABLES, 'install_config_json': json.dumps(config)}
        log, updates = [], []

        def update_install(_id, **fields):
            updates.append(fields)
            self.db.execute('UPDATE installations SET ansible_status=?', (fields['ansible_status'],))

        with self.appliance(), patch.multiple(
                worker, is_ansible_enabled=lambda: True, update_install=update_install,
                append_install_log=lambda _id, line: log.append(line), update_machine_status=lambda *_: None,
                send_install_checkpoint=lambda *_, **__: None):
            worker.run_playbook(job)
        self.assertEqual(updates[-1], {'ansible_status': 'success'}, ''.join(log))
        installed = self.ran()
        self.record.unlink()

        self.assertEqual(self.redeploy()['status'], 'success')
        redeployed = self.ran()
        self.assertEqual(redeployed['argv'], installed['argv'])
        self.assertEqual(redeployed['playbook'], installed['playbook'])
        self.assertEqual(set(redeployed['environment']), set(installed['environment']))

    def test_real_ansible_gives_the_approved_playbook_the_variables(self):
        (self.repo / 'playbooks/web.yml').write_text(
            '- hosts: target\n  gather_facts: false\n  tasks:\n'
            '    - ansible.builtin.assert:\n        that: site == "secret-demo"\n'
            '    - ansible.builtin.command: /usr/bin/env true\n')
        self.commit()
        self.approve()
        (self.home / 'inventory').write_text(
            f'target ansible_connection=local ansible_python_interpreter={sys.executable}\n')
        self.executable = Path(shutil.which('ansible-playbook'))
        done = self.redeploy()
        self.assertEqual(done['status'], 'success', done.get('log'))


if __name__ == '__main__':
    unittest.main()
