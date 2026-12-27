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
import ansible_approved_sources
import worker

# Both hosts run locally: the callback only sees inventory names, as with SSH.
INVENTORY = '\n'.join(f'{name} ansible_connection=local ansible_python_interpreter={sys.executable}'
                      for name in ('target', 'other')) + '\n'
NOT_TARGETED = 'aucune tâche ne visait target'
NO_EFFECT = 'aucune tâche n’a agi sur target'
ACTS = '- hosts: target\n  gather_facts: false\n  tasks:\n    - ansible.builtin.command: /bin/true\n'
MISSES = '- hosts: other\n  tasks:\n    - ansible.builtin.command: /bin/true\n'
# A stdout callback found only through the repository's ansible.cfg.
REPOSITORY_OUTPUT = '''from ansible.plugins.callback import CallbackBase
class CallbackModule(CallbackBase):
    CALLBACK_VERSION = 2.0
    CALLBACK_TYPE = "stdout"
    CALLBACK_NAME = "repository_output"
    def v2_playbook_on_stats(self, stats):
        self._display.display("REPOSITORY OUTPUT")
'''


@contextmanager
def repository(plays: str, files: dict | None = None):
    with tempfile.TemporaryDirectory(prefix='pxe-ansible-receipt-') as directory:
        work = Path(directory)
        (work / 'inventory').write_text(INVENTORY)
        (work / 'playbooks').mkdir()
        (work / 'playbooks/web.yml').write_text(plays)
        for name, text in (files or {}).items():
            (work / name).parent.mkdir(parents=True, exist_ok=True)
            (work / name).write_text(text)
        yield work


@contextmanager
def appliance(work: Path):
    """The worker's own code runs; only its account, Vault, database and Git checkout are replaced."""
    (work / 'vault').write_text('fixture-only\n')

    @contextmanager
    def vault(_uid, _gid):
        with open(work / 'vault', 'rb') as password:
            yield str(work / 'vault'), password.fileno()

    environment = {'ANSIBLE_INVENTORY': str(work / 'inventory'), 'ANSIBLE_LOCAL_TEMP': str(work / 'local'),
                   'ANSIBLE_REMOTE_TEMP': str(work / 'remote'), 'ANSIBLE_NOCOLOR': '1'}
    runtime = (shutil.which('ansible-playbook'), os.getuid(), os.getgid(), {})
    with patch.dict(os.environ, environment), patch.multiple(
            worker, WORKDIR=str(work), ansible_home=lambda: str(work), resolve_ansible_runtime=lambda: runtime,
            ensure_ansible_repository_current=lambda _log: True, ansible_vault_password_fd=vault,
            _repository_playbook=lambda role: f'playbooks/{role}.yml', ansible_target_user=lambda: 'fixture'):
        yield


class TargetReceipt(unittest.TestCase):
    def playbook(self, plays: str, files: dict | None = None, extra_env: dict | None = None) -> str | None:
        with repository(plays, files) as work:
            env = {'HOME': str(work), 'PATH': '/usr/local/bin:/usr/bin:/bin', 'LANG': 'C.UTF-8',
                   'ANSIBLE_INVENTORY': str(work / 'inventory'), 'ANSIBLE_LOCAL_TEMP': str(work / 'local'),
                   'ANSIBLE_REMOTE_TEMP': str(work / 'remote'), 'ANSIBLE_NOCOLOR': '1', **(extra_env or {})}
            executable = shutil.which('ansible-playbook')
            with worker.target_receipt() as receipt:
                run = subprocess.run([executable, 'playbooks/web.yml', '--limit', 'target'], cwd=work,
                                     env=worker.target_receipt_env(env, 'target', receipt, executable, str(work), {}),
                                     pass_fds=(receipt,), stdin=subprocess.DEVNULL, capture_output=True,
                                     text=True, timeout=120)
                # Every case below is a run that ansible-playbook itself reports as successful.
                self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                self.output = run.stdout
                return worker.target_untouched('target', receipt)

    def test_a_module_run_on_the_target_is_proof(self):
        self.assertIsNone(self.playbook(ACTS))

    def test_a_task_delegated_to_the_target_itself_is_proof(self):
        self.assertIsNone(self.playbook(
            '- hosts: target\n  gather_facts: false\n  tasks:\n'
            '    - ansible.builtin.command: /bin/true\n      delegate_to: "{{ inventory_hostname }}"\n'))

    def test_the_operator_callbacks_still_load(self):
        with tempfile.TemporaryDirectory() as plugins:
            self.assertIsNone(self.playbook(ACTS, extra_env={'ANSIBLE_CALLBACK_PLUGINS': plugins}))
        self.assertIsNone(self.playbook(ACTS, files={
            'ansible.cfg': '[defaults]\ncallback_plugins = ./callbacks\nstdout_callback = repository_output\n',
            'callbacks/repository_output.py': REPOSITORY_OUTPUT}))
        self.assertIn('REPOSITORY OUTPUT', self.output)

    def test_a_play_for_other_hosts_does_not_target_the_machine(self):
        result = self.playbook(MISSES)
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
        database = sqlite3.connect(':memory:')
        database.row_factory = sqlite3.Row
        database.execute('CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT)')
        database.execute('CREATE TABLE machines (id INTEGER PRIMARY KEY, hostname TEXT, install_config_json TEXT)')
        database.execute("INSERT INTO machines VALUES (5, 'target', '{\"ansible_role\": \"web\"}')")
        updates = []
        with repository(plays) as work, appliance(work), patch.multiple(
                worker, db_connect=lambda: database, _log_machine_event=lambda *_: None,
                update_init_job=lambda _id, **fields: updates.append(fields)):
            worker.run_ansible_redeploy_job({'id': 1, 'job_type': 'machine:ansible_redeploy:5'})
        return updates[-1]

    def test_a_redeploy_without_effect_fails_with_its_cause(self):
        done = self.redeploy(MISSES)
        self.assertEqual(done['status'], 'failed', done.get('log'))
        self.assertIn(NOT_TARGETED, done['message'])
        self.assertIn('exit code = 0', done['log'])

    def test_a_redeploy_acting_on_the_target_succeeds(self):
        done = self.redeploy(ACTS)
        self.assertEqual(done['status'], 'success', done.get('log'))

    def provision(self, plays: str) -> dict:
        job = {'install_id': 3, 'machine_id': 5, 'action_id': 7, 'action_token': 'a' * 64,
               'mac': '02:00:00:00:00:01', 'hostname': 'target', 'ansible_role': 'web'}
        seen = {'log': [], 'install': [], 'machine': [], 'checkpoints': []}
        with repository(plays) as work, appliance(work), patch.multiple(
                worker, is_ansible_enabled=lambda: True, db_connect=lambda: sqlite3.connect(':memory:'),
                wait_for_os_first_boot=lambda *_, **__: True, db_setting=lambda _key, default='': default,
                append_install_log=lambda _id, line: seen['log'].append(line),
                update_install=lambda _id, **fields: seen['install'].append(fields),
                update_machine_status=lambda _id, status: seen['machine'].append(status),
                send_install_checkpoint=lambda _job, *args, **kwargs: seen['checkpoints'].append((args, kwargs))), \
                patch.object(ansible_approved_sources, 'approved_workspace', lambda *_, **__: None):
            worker.run_playbook(job)
        seen['log'] = ''.join(seen['log'])
        return seen

    def test_a_provisioning_without_effect_fails_with_its_cause(self):
        seen = self.provision(MISSES)
        self.assertEqual(seen['install'][-1], {'ansible_status': 'failed'}, seen['log'])
        self.assertEqual(seen['machine'], ['failed'])
        (code, payload), options = seen['checkpoints'][-1]
        self.assertEqual((code, payload['returncode'], options), ('ansible_finished', 0, {'level': 'error'}))
        self.assertIn(NOT_TARGETED, payload['error'])
        self.assertIn(NOT_TARGETED, seen['log'])

    def test_a_provisioning_acting_on_the_target_succeeds(self):
        seen = self.provision(ACTS)
        self.assertEqual(seen['install'][-1], {'ansible_status': 'success'}, seen['log'])
        self.assertEqual(seen['machine'], ['provisioned'])
        self.assertEqual(seen['checkpoints'][-1], (('ansible_finished', {'returncode': 0}), {'level': None}))

    def test_the_callback_ships_with_the_runtime(self):
        spec = importlib.util.spec_from_file_location('stage_runtime', ROOT / 'server/packaging/stage-runtime.py')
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
