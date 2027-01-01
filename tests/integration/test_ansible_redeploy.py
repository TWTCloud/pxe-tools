#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""A redeploy runs a playbook as the installation did: same variables, same source approval."""
from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'app'))
import ansible_approved_sources
import repository_scope
import worker

APPROVED = '- hosts: all\n  tasks:\n    - debug:\n        msg: APPROVED_BYTES\n'
CHANGED = APPROVED.replace('APPROVED_BYTES', 'UNAPPROVED_BYTES')
VARIABLES = '{"site": "secret-demo"}'
# Valid JSON that Ansible does not read as Python does when handed as written.
DISGUISED = '{"z": {"__ansible_unsafe": 1}, "z": 0, "line": "one\x85\x85two"}'
# Stands for ansible-playbook: records what it was asked to run, and the bytes it would have read.
RECORDER = '''#!{python}
import json, os, sys
with open({record!r}, "w") as record:
    json.dump({{"argv": sys.argv[1:], "cwd": os.getcwd(), "playbook": open(sys.argv[1]).read(),
               "environment": {{k: v for k, v in os.environ.items() if k.startswith("ANSIBLE_")}}}}, record)
'''
# Stands for a playbook that hangs without a word. Its child shares the output, ignores the polite
# stop and locks the record for as long as it lives.
STUCK = '''#!{python}
import fcntl, os, signal, time
record = open({record!r}, "w")
fcntl.flock(record, fcntl.LOCK_EX)
signal.signal(signal.SIGTERM, signal.SIG_IGN)
if os.fork() == 0:
    time.sleep(60)
    os._exit(0)
def stop(*_):
    os.write(1, b", STOPPED POLITELY")
    os._exit(0)
signal.signal(signal.SIGTERM, stop)
os.write(1, b"FIRST TASK\\nUNFINISHED LINE")
time.sleep(60)
'''
# Stands for a playbook whose task left for a session of its own, as ansible-core 2.19 workers do,
# and ignores the polite stop that ends the playbook.
ESCAPED = '''#!{python}
import fcntl, os, signal, time
record = open({record!r}, "w")
fcntl.flock(record, fcntl.LOCK_EX)
if os.fork() == 0:
    os.setsid()
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    os.write(1, b"ESCAPED TASK\\n")
    time.sleep(60)
    os._exit(0)
time.sleep(60)
'''
# Stands for a playbook that ends well but leaves a detached process holding its output.
DETACHED = '''#!{python}
import subprocess
subprocess.Popen(["sleep", "30"], start_new_session=True)
print("LAST TASK", flush=True)
'''
# Stands for ansible-inventory: the machines sit in one group of their own.
LISTER = '''#!{python}
import json
print(json.dumps({{"_meta": {{"hostvars": {{}}}}, "all": {{"children": ["ungrouped", "servers"]}},
                  "servers": {{"hosts": ["target", "SRV-01", "pve_01.example.test", "All", "café"]}}}}))
'''


class Appliance(unittest.TestCase):
    """A repository, its approvals and stand-ins for Ansible, shared with test_remote_hosts.py."""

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
        lister = self.home / 'ansible-inventory'
        lister.write_text(LISTER.format(python=sys.executable))
        lister.chmod(0o700)
        self.hostname = 'target'
        (self.home / 'vault').write_text('fixture-only\n')
        (self.home / 'inventory').write_text('target\n')
        self.pull = lambda: None
        self.environment = {}
        self.vault_opened = False
        self.db = sqlite3.connect(':memory:')
        self.db.row_factory = sqlite3.Row
        self.addCleanup(self.db.close)
        self.db.executescript('''
            CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT, updated_at TEXT);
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
        self.db.execute('INSERT OR REPLACE INTO settings (key, value) VALUES (?,?)', (key, value))

    def configure(self, config):
        self.db.execute('INSERT OR REPLACE INTO machines VALUES (5, ?, ?)', (self.hostname, json.dumps(config)))

    def approve_variables(self, variables=VARIABLES, role='web'):
        """What the console stores when an administrator approves the extra variables of a role."""
        digest = hashlib.sha256(f'{role}\0{variables}'.encode()).hexdigest()
        self.setting(f'ansible_approved_variables:{digest}', variables)

    def approve(self, variables=VARIABLES) -> str:
        """The receipt the console stores when an administrator approves the files of a role."""
        current = repository_scope.approved_sources(self.repo, 'profile.json')
        raw = json.dumps({'schema_version': 1, 'role': 'web', 'revisions': {'Config': current['revision']},
                          'playbook': current['playbooks']['web'], 'files': current['files']})
        self.setting('ansible_approved_sources', 'on')
        self.setting('ansible_approved_source:web', raw)
        if variables is not None:
            self.approve_variables(variables)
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

    def pending_installation(self, approval: str | None, variables=VARIABLES) -> dict:
        """A scheduled installation of the machine, bound to the approved files when there are some."""
        config = {'ansible_role': 'web', 'ansible_extra_vars': variables, '_pending_action_id': 7}
        self.db.execute("INSERT INTO actions VALUES (7, 5, 'install_only', 'running')")
        self.db.execute("INSERT INTO installations VALUES (3, 5, 7, 'pending')")
        if approval is not None:
            digest = hashlib.sha256(approval.encode()).hexdigest()
            config['_approved_ansible_source'] = digest
            self.db.execute('INSERT INTO ansible_action_sources VALUES (7, 5, ?, ?)', (approval, digest))
        self.configure(config)
        return config

    def install(self, config: dict, first_boot=None) -> tuple[dict, str]:
        """run_playbook on that installation; `first_boot` stands for the wait for the installed system."""
        job = {'install_id': 3, 'machine_id': 5, 'action_id': 7, 'hostname': self.hostname, 'ansible_role': 'web',
               'ansible_extra_vars': config['ansible_extra_vars'], 'install_config_json': json.dumps(config)}
        if first_boot is not None:
            job.update(action_token='fixture-token', mac='02:00:00:00:00:05')
        log, updates, self.checkpoints, self.events = [], [], [], []

        def update_install(_id, **fields):
            updates.append(fields)
            self.db.execute('UPDATE installations SET ansible_status=?', (fields['ansible_status'],))

        with self.appliance(), patch.multiple(
                worker, is_ansible_enabled=lambda: True, update_install=update_install,
                append_install_log=lambda _id, line: log.append(line), update_machine_status=lambda *_: None,
                send_install_checkpoint=lambda _job, code, payload=None, **__: self.checkpoints.append((code, payload)),
                _log_machine_event=lambda *event: self.events.append(event),
                wait_for_os_first_boot=first_boot):
            worker.run_playbook(job)
        return updates[-1], ''.join(log)

    def ran(self) -> dict:
        return json.loads(self.record.read_text())

    def assert_refused(self, done: dict):
        self.assertEqual(done['status'], 'failed', done)
        self.assertIn('approuv', done['message'])
        self.assertFalse(self.record.exists(), 'ansible-playbook ran')
        self.assertFalse(self.vault_opened, 'a refusal must not consume the Vault password')


class Redeploy(Appliance):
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
        updated, log = self.install(self.pending_installation(self.approve()))
        self.assertEqual(updated, {'ansible_status': 'success'}, log)
        installed = self.ran()
        self.record.unlink()

        self.assertEqual(self.redeploy()['status'], 'success')
        redeployed = self.ran()
        self.assertEqual(redeployed['argv'], installed['argv'])
        self.assertEqual(redeployed['playbook'], installed['playbook'])
        self.assertEqual(set(redeployed['environment']), set(installed['environment']))

    def test_the_key_of_approved_variables_is_shared_with_the_console(self):
        # server/src/web/ansible_settings.rs holds this value too.
        self.approve_variables('{"site":"demo"}')
        self.assertIsNotNone(self.db.execute(
            "SELECT 1 FROM settings WHERE key='ansible_approved_variables:"
            "e9964891f65e9579e94e633d93692b528582fb4f24b22443997361aedf3004a8'").fetchone())
        ansible_approved_sources.require_approved_variables(self.db, 'web', ' {"site":"demo"} ')

    def test_variables_nobody_approved_stop_the_redeploy(self):
        for label, approval in (('none approved', None), ('other text approved', ('{"site": "other"}', 'web')),
                                ('another role approved', (VARIABLES, 'db'))):
            with self.subTest(label):
                self.db.execute("DELETE FROM settings WHERE key LIKE 'ansible_approved_variables:%'")
                self.approve(variables=None)
                if approval is not None:
                    self.approve_variables(*approval)
                done = self.redeploy()
                self.assertEqual(done['status'], 'failed', done)
                self.assertIn('Variables Ansible', done['message'])
                self.assertNotIn('secret-demo', done['message'] + done['log'])
                self.assertFalse(self.record.exists(), 'ansible-playbook ran')
                self.assertFalse(self.vault_opened, 'a refusal must not consume the Vault password')

    def test_variables_nobody_approved_stop_the_installation(self):
        updated, log = self.install(self.pending_installation(self.approve(variables=None)))
        self.assertEqual(updated, {'ansible_status': 'failed'}, log)
        self.assertIn('Variables Ansible non approuvées', log)
        self.assertNotIn('secret-demo', log)
        self.assertFalse(self.record.exists(), 'ansible-playbook ran')
        self.assertFalse(self.vault_opened, 'a refusal must not consume the Vault password')

    def test_an_installation_without_approval_runs_after_the_first_boot(self):
        updated, log = self.install(self.pending_installation(None), first_boot=lambda *_, **__: True)
        self.assertEqual(updated, {'ansible_status': 'success'}, log)
        self.assertTrue(self.record.exists(), log)

    def test_an_approval_required_during_the_first_boot_wait_stops_the_installation(self):
        def require(*_, **__):
            self.setting('ansible_approved_sources', 'on')
            return True

        updated, log = self.install(self.pending_installation(None), first_boot=require)
        self.assertEqual(updated, {'ansible_status': 'failed'}, log)
        self.assertFalse(self.record.exists(), 'ansible-playbook ran')
        self.assertFalse(self.vault_opened, 'a refusal must not consume the Vault password')
        self.assertEqual([code for code, _ in self.checkpoints], ['ansible_started', 'ansible_finished'])

    def test_an_approval_changed_during_the_first_boot_wait_stops_the_installation(self):
        for label, change in (
                ('requirement lifted', "UPDATE settings SET value='off' WHERE key='ansible_approved_sources'"),
                ('variables no longer approved',
                 "DELETE FROM settings WHERE key LIKE 'ansible_approved_variables:%'"),
                ('bound files altered',
                 "UPDATE ansible_action_sources SET receipt=replace(receipt, 'APPROVED_BYTES', 'OTHER_BYTES')")):
            with self.subTest(label):
                for table in ('actions', 'installations', 'ansible_action_sources'):
                    self.db.execute(f'DELETE FROM {table}')

                def alter(*_, **__):
                    self.assertEqual(self.db.execute(change).rowcount, 1)
                    return True

                updated, log = self.install(self.pending_installation(self.approve()), first_boot=alter)
                self.assertEqual(updated, {'ansible_status': 'failed'}, log)
                self.assertIn('refusé avant lancement', log)
                self.assertFalse(self.record.exists(), 'ansible-playbook ran')
                self.assertFalse(self.vault_opened, 'a refusal must not consume the Vault password')
                self.assertEqual([code for code, _ in self.checkpoints], ['ansible_started', 'ansible_finished'])

    def test_a_stuck_playbook_is_stopped_with_everything_it_started(self):
        self.executable.write_text(STUCK.format(python=sys.executable, record=str(self.record)))
        started = time.monotonic()
        with patch.multiple(worker, PLAYBOOK_TIMEOUT_S=3, PLAYBOOK_STOP_GRACE_S=5):
            updated, log = self.install(self.pending_installation(None), first_boot=lambda *_, **__: True)
        with open(self.record) as record:
            fcntl.flock(record, fcntl.LOCK_EX)  # Granted once the child is gone too.
        self.assertLess(time.monotonic() - started, 30)
        self.assertEqual(updated, {'ansible_status': 'failed'}, log)
        self.assertIn('FIRST TASK\nUNFINISHED LINE, STOPPED POLITELY', log)
        self.assertNotIn('exit code', log)
        self.assertEqual([code for code, _ in self.checkpoints], ['ansible_started', 'ansible_finished'])
        (machine, action, _level, message), = self.events
        self.assertEqual((machine, action), (5, 7))
        for shown in (log, message, self.checkpoints[-1][1]['error']):
            self.assertIn('le serveur TWT Deploy a arrêté le playbook après 30 minutes', shown)
            self.assertIn('Une commande déjà lancée sur « target » peut encore être en cours.', shown)
            self.assertIn('Consultez le journal Ansible', shown)
            self.assertIn('Laissez toute mise à jour en cours se terminer.', shown)
            self.assertIn('vérifiez sur cette machine que la tâche est terminée avant de relancer', shown)

    @unittest.skipUnless(sys.platform == 'linux', 'child subreaper and /proc are Linux')
    def test_a_stuck_playbook_is_stopped_in_other_sessions_too(self):
        self.executable.write_text(ESCAPED.format(python=sys.executable, record=str(self.record)))
        stranger = subprocess.Popen(['sleep', '60'], start_new_session=True)
        self.addCleanup(stranger.wait)
        self.addCleanup(stranger.kill)
        started = time.monotonic()
        with patch.multiple(worker, PLAYBOOK_TIMEOUT_S=3, PLAYBOOK_STOP_GRACE_S=5):
            updated, log = self.install(self.pending_installation(None), first_boot=lambda *_, **__: True)
        with open(self.record) as record:
            fcntl.flock(record, fcntl.LOCK_EX)  # Granted once the escaped task is gone too.
        self.assertLess(time.monotonic() - started, 30)
        self.assertIsNone(stranger.poll())
        self.assertEqual(updated, {'ansible_status': 'failed'}, log)
        self.assertIn('ESCAPED TASK\n', log)
        self.assertIn('a arrêté le playbook après 30 minutes', log)

    def test_a_process_left_behind_does_not_hold_a_finished_playbook(self):
        self.executable.write_text(DETACHED.format(python=sys.executable))
        started = time.monotonic()
        updated, log = self.install(self.pending_installation(None))
        self.assertLess(time.monotonic() - started, 20)
        self.assertEqual(updated, {'ansible_status': 'success'}, log)
        self.assertIn('LAST TASK\n', log)
        self.assertEqual(self.events, [])

    def test_a_stuck_redeploy_is_stopped_as_an_installation_is(self):
        self.executable.write_text(STUCK.format(python=sys.executable, record=str(self.record)))
        started = time.monotonic()
        with patch.multiple(worker, PLAYBOOK_TIMEOUT_S=3, PLAYBOOK_STOP_GRACE_S=5):
            done = self.redeploy()
        with open(self.record) as record:
            fcntl.flock(record, fcntl.LOCK_EX)  # Granted once the child is gone too.
        self.assertLess(time.monotonic() - started, 30)
        self.assertEqual(done['status'], 'failed', done)
        self.assertIn('FIRST TASK\nUNFINISHED LINE, STOPPED POLITELY', done['log'])
        for shown in (done['message'], done['log']):
            self.assertIn('Une commande déjà lancée sur « target » peut encore être en cours.', shown)
            self.assertIn('vérifiez sur cette machine que la tâche est terminée avant de relancer', shown)

    def test_ansible_receives_the_approved_object_written_again(self):
        expected = json.dumps(json.loads(DISGUISED))
        self.assertTrue(expected.isascii())
        self.assertNotIn('__ansible', expected)
        self.configure({'ansible_role': 'web', 'ansible_extra_vars': DISGUISED})
        self.approve(variables=DISGUISED)
        done = self.redeploy()
        self.assertEqual(done['status'], 'success', done)
        self.assertEqual(self.ran()['argv'][-2:], ['-e', expected])
        self.record.unlink()

        config = self.pending_installation(self.approve(variables=DISGUISED), variables=DISGUISED)
        updated, log = self.install(config)
        self.assertEqual(updated, {'ansible_status': 'success'}, log)
        self.assertEqual(self.ran()['argv'][-2:], ['-e', expected])

    def test_approved_variables_that_are_not_a_plain_json_object_are_refused(self):
        for variables in ('{"x": {"__ansible_vault": "data"}}', '[{"site": "demo"}]', 'site=demo', '@vars.yml'):
            with self.subTest(variables):
                self.configure({'ansible_role': 'web', 'ansible_extra_vars': variables})
                self.approve(variables=variables)
                done = self.redeploy()
                self.assertEqual(done['status'], 'failed', done)
                self.assertFalse(self.record.exists(), 'ansible-playbook ran')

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

    def test_real_ansible_reads_the_variables_as_the_administrator_did(self):
        (self.repo / 'playbooks/web.yml').write_text(
            '- hosts: target\n  gather_facts: false\n  tasks:\n'
            "    - ansible.builtin.assert:\n        that: line.split('\\n') | length == 1\n"
            '    - ansible.builtin.command: /usr/bin/env true\n')
        self.commit()
        self.configure({'ansible_role': 'web', 'ansible_extra_vars': DISGUISED})
        self.approve(variables=DISGUISED)
        (self.home / 'inventory').write_text(
            f'target ansible_connection=local ansible_python_interpreter={sys.executable}\n')
        self.executable = Path(shutil.which('ansible-playbook'))
        done = self.redeploy()
        self.assertEqual(done['status'], 'success', done.get('log'))

    def assert_never_launched(self, done: dict):
        self.assertEqual(done['status'], 'failed', done)
        self.assertIn(f'« {self.hostname} »', done['message'])
        self.assertFalse(self.record.exists(), 'ansible-playbook ran')

    def test_a_name_ansible_reads_as_something_else_is_never_launched(self):
        # Devices recorded before the console refused these names keep them.
        for name in ('all', 'ungrouped', 'localhost', '127.0.0.1', 'web*', 'a,b', 'a:b', 'web 01', '~web', '!x', '@x'):
            with self.subTest(name):
                self.hostname = name
                self.configure({'ansible_role': 'web'})
                self.assert_never_launched(self.redeploy())
                self.assertFalse(self.vault_opened, 'a refusal known in advance must not consume the Vault password')

    def test_an_installation_of_a_reserved_name_is_never_launched(self):
        self.hostname = 'all'
        updated, log = self.install(self.pending_installation(None), first_boot=lambda *_, **__: self.fail('waited'))
        self.assertEqual(updated, {'ansible_status': 'failed'}, log)
        self.assertIn('« all »', log)
        self.assertFalse(self.record.exists(), 'ansible-playbook ran')
        self.assertFalse(self.vault_opened)

    def test_an_ordinary_name_of_any_case_still_runs(self):
        for name in ('target', 'SRV-01', 'pve_01.example.test', 'All', 'café'):
            with self.subTest(name):
                self.hostname = name
                self.configure({'ansible_role': 'web'})
                self.assertEqual(self.redeploy()['status'], 'success')

    def test_an_inventory_that_cannot_be_listed_stops_the_launch(self):
        (self.home / 'ansible-inventory').write_text(f'#!{sys.executable}\nraise SystemExit("broken inventory")\n')
        done = self.redeploy()
        self.assertEqual(done['status'], 'failed', done)
        self.assertIn('Inventaire Ansible illisible', done['message'])
        self.assertIn('broken inventory', done['log'])
        self.assertFalse(self.record.exists(), 'ansible-playbook ran')

    def test_a_name_the_inventory_does_not_list_is_never_launched(self):
        # A source Ansible could not read leaves a partial listing: what is missing may be a group.
        self.hostname = 'absent'
        self.configure({'ansible_role': 'web'})
        done = self.redeploy()
        self.assert_never_launched(done)
        self.assertIn('Aucune machine nommée', done['message'])

    def test_an_inventory_that_takes_too_long_to_list_stops_the_launch(self):
        def expire(command, *args, **kwargs):
            # CPython keeps the captured output as bytes, even in text mode.
            raise subprocess.TimeoutExpired(command, kwargs['timeout'], stderr=b'still reading the cloud')

        run = subprocess.run
        with patch.object(worker.subprocess, 'run', lambda command, *args, **kwargs: (
                expire if command[0].endswith('ansible-inventory') else run)(command, *args, **kwargs)):
            done = self.redeploy()
        self.assertEqual(done['status'], 'failed', done)
        self.assertIn('Inventaire Ansible illisible', done['message'])
        self.assertIn('still reading the cloud', done['log'])

    def real_machines(self, inventory: str) -> Path:
        """A real inventory, listed by the real ansible-inventory; each machine acted on leaves a file."""
        touched = self.home / 'touched'
        touched.mkdir()
        (self.repo / 'playbooks/web.yml').write_text(
            '- hosts: all\n  gather_facts: false\n  tasks:\n'
            f'    - ansible.builtin.command: /usr/bin/touch {touched}/{{{{ inventory_hostname }}}}\n')
        self.commit()
        local = f'ansible_connection=local ansible_python_interpreter={sys.executable}'
        (self.home / 'inventory').write_text(inventory.format(local=local))
        self.executable = Path(shutil.which('ansible-playbook'))
        return touched

    def published_groups(self) -> list:
        row = self.db.execute("SELECT value FROM settings WHERE key='ansible_inventory_groups'").fetchone()
        return json.loads(row[0])

    def test_real_ansible_runs_the_machine_that_shares_its_name_with_a_group(self):
        # Ansible prefers the machine to the group: a common shape, `[pihole]` holding `pihole`.
        touched = self.real_machines('[target]\ntarget {local}\nneighbour {local}\n')
        done = self.redeploy()
        self.assertEqual(done['status'], 'success', done.get('log'))
        self.assertEqual(os.listdir(touched), ['target'])
        self.assertNotIn('target', self.published_groups())

    def test_ansible_messages_do_not_hide_the_inventory(self):
        touched = self.real_machines('target {local}\n')
        self.environment = {'ANSIBLE_VERBOSITY': '1'}
        done = self.redeploy()
        self.assertEqual(done['status'], 'success', done.get('log'))
        self.assertEqual(os.listdir(touched), ['target'])

    def grouped_fleet(self) -> Path:
        """`web-servers` is a group of two machines, and the name the device bears."""
        touched = self.real_machines('[web-servers]\ntarget {local}\nneighbour {local}\n')
        self.hostname = 'web-servers'
        self.configure({'ansible_role': 'web'})
        return touched

    def test_real_ansible_redeploys_no_machine_of_the_group_named_like_the_device(self):
        touched = self.grouped_fleet()
        done = self.redeploy()
        self.assertEqual(sorted(os.listdir(touched)), [], done.get('log'))
        self.assertEqual(done['status'], 'failed', done)
        self.assertIn('« web-servers »', done['message'])
        self.assertIn('web-servers', self.published_groups())

    def test_real_ansible_installs_no_machine_of_the_group_named_like_the_device(self):
        touched = self.grouped_fleet()
        updated, log = self.install(self.pending_installation(None, variables=None),
                                    first_boot=lambda *_, **__: True)
        self.assertEqual(sorted(os.listdir(touched)), [], log)
        self.assertEqual(updated, {'ansible_status': 'failed'}, log)
        self.assertIn('« web-servers »', log)
        self.assertEqual([code for code, _ in self.checkpoints], ['ansible_started', 'ansible_finished'])


if __name__ == '__main__':
    unittest.main()
