#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Run the real ansible-playbook: an exit code 0 is a success only when the target was acted on."""
from contextlib import contextmanager
import importlib.util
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
import worker

# Both hosts run locally: the callback only sees inventory names, as with SSH.
INVENTORY = '\n'.join(f'{name} ansible_connection=local ansible_python_interpreter={sys.executable}'
                      for name in ('target', 'other')) + '\n'
NOT_TARGETED = 'aucune tâche ne visait target'
NO_EFFECT = 'aucune tâche n’a agi sur target'


class TargetReceipt(unittest.TestCase):
    def playbook(self, plays: str, extra_env: dict | None = None) -> str | None:
        with tempfile.TemporaryDirectory(prefix='pxe-ansible-receipt-') as directory:
            work = Path(directory)
            (work / 'inventory').write_text(INVENTORY)
            (work / 'site.yml').write_text(plays)
            env = {'HOME': directory, 'PATH': '/usr/local/bin:/usr/bin:/bin', 'LANG': 'C.UTF-8',
                   'ANSIBLE_INVENTORY': str(work / 'inventory'), 'ANSIBLE_LOCAL_TEMP': str(work / 'local'),
                   'ANSIBLE_REMOTE_TEMP': str(work / 'remote'), 'ANSIBLE_NOCOLOR': '1', **(extra_env or {})}
            with worker.target_receipt() as receipt:
                run = subprocess.run(['ansible-playbook', 'site.yml', '--limit', 'target'], cwd=directory,
                                     env=worker.target_receipt_env(env, 'target', receipt), pass_fds=(receipt,),
                                     stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
                # Every case below is a run that ansible-playbook itself reports as successful.
                self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                return worker.target_untouched('target', receipt)

    def test_a_module_run_on_the_target_is_proof(self):
        self.assertIsNone(self.playbook(
            '- hosts: target\n  gather_facts: false\n  tasks:\n'
            '    - ansible.builtin.command: /bin/true\n      changed_when: false\n'))

    def test_proof_survives_an_operator_callback_path(self):
        with tempfile.TemporaryDirectory() as plugins:
            self.assertIsNone(self.playbook(
                '- hosts: all\n  tasks:\n    - ansible.builtin.file:\n        path: /tmp\n        state: directory\n',
                {'ANSIBLE_CALLBACK_PLUGINS': plugins}))

    def test_a_play_for_other_hosts_does_not_target_the_machine(self):
        result = self.playbook('- hosts: other\n  tasks:\n    - ansible.builtin.command: /bin/true\n')
        self.assertIn(NOT_TARGETED, result)
        self.assertIn('ligne hosts:', result)

    def test_local_checks_and_fact_gathering_do_not_act_on_the_target(self):
        result = self.playbook(
            '- hosts: target\n  tasks:\n'
            '    - debug:\n        msg: ready\n'
            '    - ansible.builtin.assert:\n        that: true\n'
            '    - set_fact:\n        configured: true\n'
            '    - ansible.builtin.ping:\n')
        self.assertIn(NO_EFFECT, result)

    def test_delegated_and_skipped_tasks_do_not_act_on_the_target(self):
        result = self.playbook(
            '- hosts: target\n  gather_facts: false\n  tasks:\n'
            '    - ansible.builtin.command: /bin/true\n      delegate_to: other\n'
            '    - local_action: ansible.builtin.command /bin/true\n'
            '    - ansible.builtin.command: /bin/true\n      when: false\n')
        self.assertIn(NO_EFFECT, result)

    def test_a_missing_receipt_is_not_proof(self):
        with worker.target_receipt() as receipt:
            self.assertIn('pxe_provision_receipt', worker.target_untouched('target', receipt))
            os.write(receipt, b'["target"]')
            self.assertIn('pxe_provision_receipt', worker.target_untouched('target', receipt))

    def redeploy(self, plays: str) -> dict:
        """Run the redeploy job itself; only the appliance's account, Vault and database are replaced."""
        with tempfile.TemporaryDirectory(prefix='pxe-ansible-redeploy-') as directory:
            work = Path(directory)
            (work / 'inventory').write_text(INVENTORY)
            (work / 'playbooks').mkdir()
            (work / 'playbooks/web.yml').write_text(plays)
            (work / 'vault').write_text('fixture-only\n')
            database = sqlite3.connect(':memory:')
            database.row_factory = sqlite3.Row
            database.execute('CREATE TABLE machines (id INTEGER PRIMARY KEY, hostname TEXT, install_config_json TEXT)')
            database.execute("INSERT INTO machines VALUES (5, 'target', '{\"ansible_role\": \"web\"}')")
            updates = []

            @contextmanager
            def vault(_uid, _gid):
                with open(work / 'vault', 'rb') as password:
                    yield str(work / 'vault'), password.fileno()

            environment = {'ANSIBLE_INVENTORY': str(work / 'inventory'), 'ANSIBLE_LOCAL_TEMP': str(work / 'local'),
                           'ANSIBLE_REMOTE_TEMP': str(work / 'remote'), 'ANSIBLE_NOCOLOR': '1'}
            runtime = (shutil.which('ansible-playbook'), os.getuid(), os.getgid(), {})
            with patch.dict(os.environ, environment), patch.multiple(
                    worker, WORKDIR=directory, db_connect=lambda: database, ansible_home=lambda: directory,
                    resolve_ansible_runtime=lambda: runtime, ensure_ansible_repository_current=lambda _log: True,
                    _repository_playbook=lambda role: f'playbooks/{role}.yml', ansible_target_user=lambda: 'fixture',
                    ansible_vault_password_fd=vault, _log_machine_event=lambda *_: None,
                    update_init_job=lambda _id, **fields: updates.append(fields)):
                worker.run_ansible_redeploy_job({'id': 1, 'job_type': 'machine:ansible_redeploy:5'})
            return updates[-1]

    def test_a_redeploy_without_effect_fails_with_its_cause(self):
        done = self.redeploy('- hosts: other\n  tasks:\n    - ansible.builtin.command: /bin/true\n')
        self.assertEqual(done['status'], 'failed', done.get('log'))
        self.assertIn(NOT_TARGETED, done['message'])
        self.assertIn('exit code = 0', done['log'])

    def test_a_redeploy_acting_on_the_target_succeeds(self):
        done = self.redeploy('- hosts: target\n  tasks:\n    - ansible.builtin.command: /bin/true\n')
        self.assertEqual(done['status'], 'success', done.get('log'))

    def test_the_callback_ships_with_the_runtime(self):
        spec = importlib.util.spec_from_file_location('stage_runtime', ROOT / 'rust/packaging/stage-runtime.py')
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        with tempfile.TemporaryDirectory() as directory:
            staged = Path(directory)
            stage.stage(ROOT, staged / 'app', staged / 'runtime')
            plugin = staged / 'app/callback_plugins/pxe_provision_receipt.py'
            self.assertTrue(plugin.is_file())
            self.assertEqual(Path(worker.TARGET_RECEIPT_PLUGINS).name, plugin.parent.name)


if __name__ == '__main__':
    unittest.main()
