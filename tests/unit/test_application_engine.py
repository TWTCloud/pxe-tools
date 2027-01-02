#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
import base64
import contextlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import textwrap
import threading
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[2]
NATIVE = ROOT / 'packaging/native'
sys.path[:0] = [str(ROOT / 'app'), str(NATIVE)]
import crypto
import remote_hosts
import worker


class Engine(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        key = self.root / 'key'
        key.write_bytes(bytes(range(32)))
        self.enterContext(patch.dict(os.environ, PXE_MASTER_KEY_PATH=str(key), PXE_ANSIBLE_MODE='system'))
        self.enterContext(patch.object(worker, 'DB_PATH', str(self.root / 'db.sqlite')))
        with worker.db_connect() as db:
            db.executescript((ROOT / 'app/db/schema.sqlite.sql').read_text())
            db.executescript("""
                INSERT INTO settings(key,value) VALUES ('ansible_enabled','on');
                INSERT INTO machines(id,mac) VALUES(7,'02:00:00:00:00:07');
                INSERT INTO actions(id,machine_id,type,status,token) VALUES(8,7,'install_only','success','fixture');
                INSERT INTO installations(machine_id,action_id,install_status,ansible_status)
                    VALUES(7,8,'success','no_role');
                INSERT INTO remote_hosts(id,name,address,account,playbook,state,fingerprint,created_by)
                    VALUES(9,'debian','192.0.2.9','technique','base','ready','fixture','test');
            """)

    def test_pxe_target_uses_the_installer_fingerprint_and_boot_address(self):
        key = 'SHA256:' + 'A' * 43
        with worker.db_connect() as db:
            db.execute("INSERT INTO machine_events(machine_id,action_id,level,message) VALUES (7,8,'info',?)",
                       (f'Empreinte SSH déclarée par Debian Installer : {key}',))
            db.execute("INSERT INTO machine_events(machine_id,action_id,level,checkpoint,message) "
                       "VALUES (7,8,'info','os_first_boot',?)",
                       ('checkpoint:os_first_boot {"_observed_remote_ip":"192.0.2.7"}',))
        job = {'machine_action_id': 8, 'machine_id': 7}
        with patch.object(worker, 'ansible_execution_identity', return_value=(1, 1, {})),                 patch.object(remote_hosts, 'presented_keys', return_value={'SHA256:other': 'wrong-key'}),                 patch.object(remote_hosts, 'SCAN_ATTEMPTS', 1),                 patch.object(remote_hosts, 'session') as opened:
            with self.assertRaises(remote_hosts.HostKeyChanged), worker.application_machine_session(job):
                pass
            opened.assert_not_called()
        with worker.db_connect() as db:
            db.execute("UPDATE installations SET ansible_status='failed'")
        with self.assertRaisesRegex(worker.RemoteRefused, 'configuration Ansible'), worker.application_machine_session(job):
            pass

    def test_new_linux_installer_binds_personal_ansible_to_the_first_boot_and_snapshotted_account(self):
        fingerprint = 'SHA256:' + 'B' * 43
        with worker.db_connect() as db:
            db.execute("UPDATE machines SET install_config_json=?",
                       (json.dumps({'linux_deployment': {'ansible': {'user': 'pxe-test'}}}),))
            db.execute("UPDATE installations SET ansible_status='running'")
            db.execute("UPDATE actions SET status='running'")
            db.execute("INSERT INTO machine_events(machine_id,action_id,level,checkpoint,message) "
                       "VALUES (7,8,'info','install_ssh_identity',?)",
                       (f'Empreinte SSH déclarée par l’installateur : {fingerprint}',))
        with patch.object(worker, 'ansible_execution_identity', return_value=(1, 1, {})), \
                patch.object(remote_hosts, 'accepted_key', return_value=(fingerprint, 'retained-key')) as scan, \
                patch.object(subprocess, 'run', return_value=Mock(stdout='fixture-key')), \
                patch.object(remote_hosts, 'session') as opened:
            with self.assertRaisesRegex(worker.RemoteRefused, 'premier démarrage'), \
                    worker.machine_session(7, 8, hostname='demo', installing=True):
                pass
            scan.assert_not_called()
            with worker.db_connect() as db:
                db.execute("INSERT INTO machine_events(machine_id,action_id,level,checkpoint,message) "
                           "VALUES (7,8,'info','os_first_boot',?)",
                           ('checkpoint:os_first_boot {"ip":"192.0.2.10","_observed_remote_ip":"192.0.2.7"}',))
            with worker.machine_session(7, 8, hostname='demo', installing=True):
                pass
            host = scan.call_args.args[0]
            self.assertEqual((host['name'], host['account'], host['address'], host['fingerprint']),
                             ('demo', 'pxe-test', '192.0.2.7', fingerprint))
            opened.assert_called_once()

    def test_pxe_target_with_a_contested_identity_is_not_contacted(self):
        with worker.db_connect() as db:
            db.executescript("""
                UPDATE machines SET install_config_json='{"linux_deployment":{"ansible":{"user":"exemple"}}}';
                INSERT INTO machine_events(machine_id,action_id,level,checkpoint,message) VALUES
                    (7,8,'warning','install_identity_contested','Identité contestée'),
                    (7,8,'info','os_first_boot','checkpoint:os_first_boot {"_observed_remote_ip":"192.0.2.7"}');
            """)
            db.execute("INSERT INTO machine_events(machine_id,action_id,level,checkpoint,message) "
                       "VALUES (7,8,'info','install_ssh_identity',?)",
                       ('Empreinte SSH déclarée par l’installateur : SHA256:' + 'A' * 43,))
        job = {'machine_action_id': 8, 'machine_id': 7}
        with (patch.object(worker, 'ansible_execution_identity', return_value=(1, 1, {})),
              patch.object(remote_hosts, 'accepted_key', return_value=('fixture', 'fixture')) as scan,
              patch.object(subprocess, 'run', return_value=Mock(stdout='fixture-key')),
              patch.object(remote_hosts, 'session') as opened):
            with self.assertRaisesRegex(worker.RemoteRefused, "Vérifiez la machine, puis relancez l’installation"), \
                    worker.application_machine_session(job):
                pass
            scan.assert_not_called()
            opened.assert_not_called()

    def test_linux_redeployment_reuses_the_identity_of_the_last_installation(self):
        with worker.db_connect() as db:
            db.execute("UPDATE machines SET hostname='srv-demo',install_config_json=?",
                       (json.dumps({'ansible_role': 'base', 'linux_deployment': {}}),))
        opened = object()
        with (patch.object(worker, 'machine_session', return_value=contextlib.nullcontext(opened)) as session,
              patch.object(worker, 'update_init_job'),
              patch.object(worker, 'run_standalone_playbook') as run):
            worker.run_ansible_redeploy_job({'id': 10, 'job_type': 'machine:ansible_redeploy:7'})
            session.assert_called_once_with(7, 8, hostname='srv-demo')
            self.assertIs(run.call_args.kwargs['remote'], opened)

    def test_a_remote_request_cannot_follow_a_changed_identity(self):
        with patch.object(remote_hosts, 'accepted_key') as scan:
            with self.assertRaisesRegex(worker.RemoteRefused, 'identité'), worker.remote_session(9, 'obsolete'):
                pass
            scan.assert_not_called()

    def test_worker_stores_only_real_steps_and_encrypts_private_result(self):
        with worker.db_connect() as db:
            db.execute("INSERT INTO application_installs(remote_host_id,remote_fingerprint,application,version,"
                       "settings_json,settings_cipher,facade_json,status) VALUES (9,'fixture','nextcloud','1.2.3',"
                       "'{\"hostname\":\"app.example.test\"}',?,'{\"mode\":\"behind\"}','running')",
                       (crypto.encrypt(json.dumps({'smtp_password': 'fixture-secret'})),))
        opened = remote_hosts.Session(
            {'id': 9, 'name': 'debian', 'address': '192.0.2.9', 'account': 'technique', 'port': 22, 'host_group': None},
            str(self.root), {})
        Path(opened.inventory).parent.mkdir()

        observed = threading.Event()
        record = worker.db_connect

        @contextlib.contextmanager
        def db_connect():
            with record() as db:
                yield db
            if threading.current_thread() is not threading.main_thread():
                observed.set()

        def run(command, report, *, env, **_):
            variables = json.loads(command[-1])
            request = Path(variables['applications_request'])
            self.assertEqual(request.stat().st_mode & 0o777, 0o600)
            self.assertEqual(json.loads(request.read_text())['settings']['smtp_password'], 'fixture-secret')
            self.assertNotIn('fixture-secret', ' '.join(command))
            self.assertEqual(env['ANSIBLE_INVENTORY'], opened.inventory)
            self.assertEqual(Path(env['ANSIBLE_CONFIG']).read_text(), '[defaults]\n')
            inventory = json.loads(Path(opened.inventory).read_text())
            self.assertEqual(list(inventory['all']['hosts']), ['debian'])
            report('unrelated output with fixture-secret')
            report('    "msg": "/tmp/pxe-tools-applications-fixture/progress.jsonl"\n')
            self.assertTrue(observed.wait(3))
            with worker.db_connect() as db:
                self.assertEqual(tuple(db.execute("SELECT step,step_status FROM application_installs").fetchone()),
                                 ('base', 'en_cours'))
            report('    "msg": "PXE_APPLICATION_STEP controle ok"\n')
            result = Path(variables['applications_result'])
            result.write_text(json.dumps({'address': 'https://app.example.test', 'version': '1.2.3',
                                          'access': {'login': 'technique', 'password': 'fixture-password'}}))
            result.chmod(0o600)
            return 0

        journal = subprocess.CompletedProcess([], 0, stdout='{"etape":"base","etat":"en_cours"}\n{"etape":"inconnue"}')
        with patch.object(worker, 'db_connect', db_connect), \
                patch.object(subprocess, 'run', return_value=journal) as ssh, \
                patch.object(worker, 'is_ansible_enabled', return_value=True), \
                patch.object(worker, 'remote_identity', return_value=(os.getuid(), os.getgid(), {})), \
                patch.object(worker, 'resolve_ansible_runtime', return_value=('ansible-playbook', os.getuid(), os.getgid(), {})), \
                patch.object(worker, 'remote_session', return_value=contextlib.nullcontext(opened)), \
                patch.object(remote_hosts.Session, 'transport', return_value=contextlib.nullcontext()), \
                patch.object(os, 'chown'), patch.object(worker, 'run_limited_playbook', side_effect=run):
            worker.run_application(1, [('applications.yml', '---\n')])
        executable, *arguments = opened.ssh_command()
        self.assertEqual(ssh.call_args.args[0], [executable, '-S', opened.control, *arguments,
                                                 'sudo', '-n', 'head', '-c', '65536', '--',
                                                 '/tmp/pxe-tools-applications-fixture/progress.jsonl'])
        with worker.db_connect() as db:
            row = db.execute("SELECT *,access_expires_at-unixepoch() AS remaining FROM application_installs").fetchone()
        self.assertEqual((row['status'], row['step'], row['address']), ('success', 'controle', 'https://app.example.test'))
        self.assertGreaterEqual(row['remaining'], 86395)
        self.assertNotIn('fixture-password', row['access_cipher'])
        self.assertEqual(json.loads(crypto.decrypt(row['access_cipher']))['password'], 'fixture-password')

    def test_real_ansible_prints_the_progress_marker(self):
        executable = shutil.which('ansible-playbook')
        if not executable:
            self.skipTest('ansible-playbook indisponible')
        with socket.socket(socket.AF_UNIX) as probe:
            try:
                probe.bind(str(self.root / 'rpc-test'))
            except PermissionError:
                self.skipTest('socket local interdit dans le bac à sable')
        playbook = self.root / 'progress.yml'
        source = (ROOT / 'modules/applications/applications.yml').read_text()
        task = source.split('        - name: Journal de progression\n', 1)[1].split('\n\n', 1)[0]
        events = 'eyJldGFwZSI6ICJjb250cm9sZSIsICJldGF0IjogIm9rIiwgImF0IjogMTc2NzM0ODAwMH0K'
        playbook.write_text(
            '---\n- hosts: localhost\n  gather_facts: false\n'
            f'  vars:\n    application_progress:\n      content: {events}\n'
            '  tasks:\n    - name: Journal de progression\n' +
            '\n'.join(line[4:] for line in task.splitlines()) + '\n')
        config = self.root / 'ansible.cfg'
        config.write_text('[defaults]\n')
        run = subprocess.run([executable, '-i', 'localhost,', '-c', 'local', playbook],
                                env={**os.environ, 'HOME': str(self.root), 'ANSIBLE_NOCOLOR': '1',
                                     'ANSIBLE_CONFIG': str(config), 'ANSIBLE_STDOUT_CALLBACK': 'default'},
                                cwd=self.root, text=True, capture_output=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        steps = [match.groups() for line in run.stdout.splitlines() if (match := worker.APPLICATION_STEP.fullmatch(line))]
        self.assertEqual(steps, [('controle', 'ok', '1767348000')])

    def test_delegated_application_io_works_without_the_default_ssh_home(self):
        executable = shutil.which('ansible-playbook')
        if not executable:
            self.skipTest('ansible-playbook indisponible')
        with socket.socket(socket.AF_UNIX) as probe:
            try:
                probe.bind(str(self.root / 'rpc-test'))
            except PermissionError:
                self.skipTest('socket local interdit dans le bac à sable')
        source = (ROOT / 'modules/applications/applications.yml').read_text()
        tasks = []
        for marker in ('    - name: Examiner la demande et la destination sur le contrôleur\n',
                       '        - name: Écrire le résultat privé sur le contrôleur\n'):
            task = marker + source.split(marker, 1)[1].split('\n\n', 1)[0]
            tasks.append(textwrap.indent(textwrap.dedent(task), '    '))
        playbook = self.root / 'controller-io.yml'
        playbook.write_text('---\n- hosts: target\n  gather_facts: false\n  tasks:\n' + '\n'.join(tasks) + '\n')
        request = self.root / 'request.json'
        request.write_text('{}')
        request.chmod(0o600)
        result = self.root / 'result.json'
        outcome = {'changed': False}
        variables = {'applications_request': str(request), 'applications_result': str(result),
                     'application_outcome': {'content': base64.b64encode(json.dumps(outcome).encode()).decode()}}
        unavailable_home = self.root / 'unavailable-home'
        unavailable_home.touch()
        config = self.root / 'ansible.cfg'
        config.write_text('[defaults]\n')
        run = subprocess.run([executable, '-i', 'target,', '-e', json.dumps(variables), playbook],
                             env={**os.environ, 'HOME': str(self.root), 'ANSIBLE_NOCOLOR': '1',
                                  'ANSIBLE_CONFIG': str(config), 'ANSIBLE_STDOUT_CALLBACK': 'default',
                                  'ANSIBLE_REMOTE_TMP': str(unavailable_home / 'tmp'), 'ANSIBLE_PIPELINING': '0'},
                             cwd=self.root, text=True, capture_output=True, timeout=30)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        self.assertEqual(json.loads(result.read_text()), outcome)
        self.assertEqual(result.stat().st_mode & 0o777, 0o600)

    def test_worker_runs_maintenance_and_preserves_backup_metadata(self):
        address = 'https://app.example.test'
        initial = crypto.encrypt(json.dumps({'login': 'gestion', 'password': 'initial-fictif'}))
        with worker.db_connect() as db:
            db.execute("INSERT INTO application_installs(remote_host_id,remote_fingerprint,application,version,"
                       "address,settings_json,facade_json,status,access_cipher,access_expires_at) "
                       "VALUES(9,'fixture','nextcloud','1.2.3',?,'{\"hostname\":\"app.example.test\"}','{}','success',?,unixepoch()+60)",
                       (address, initial))

        cases = [
            ('update', 12, {'version': '2.0.0'}, 'controle'),
            ('backup', 13, {'backup': '/var/lib/pxe-tools-applications/backups/api-1-13.tar'}, 'controle'),
            ('reset-access', 14, {}, 'application'),
            ('remove', -15, {}, 'application'),
            ('restore', -16, {'backup': '/var/lib/pxe-tools-applications/backups/api-1-13.tar'}, 'controle'),
            ('backup', 17, {'backup': '/var/lib/pxe-tools-applications/backups/api-1-17.tar'}, 'base'),
            ('backup', 18, {'backup': '/var/lib/pxe-tools-applications/backups/api-1-18.tar'}, None),
        ]
        for action, identifier, fields, step in cases:
            with self.subTest(action=action, identifier=identifier):
                failed = identifier == 17
                with worker.db_connect() as db:
                    db.execute("UPDATE application_installs SET operation=?,operation_id=?,update_version=?,"
                               "status='running',step=NULL,step_status=NULL",
                               (action, identifier, fields.get('version')))
                directory = self.root / str(identifier)
                directory.mkdir()
                opened = remote_hosts.Session(
                    {'name': 'debian', 'address': '192.0.2.9', 'account': 'technique', 'port': 22, 'host_group': None},
                    str(directory), {})
                Path(opened.inventory).parent.mkdir()

                def run(command, report, **_):
                    paths = json.loads(command[-1])
                    self.assertEqual(json.loads(Path(paths['applications_request']).read_text()),
                                     {'action': action, 'application': 'nextcloud', **fields})
                    if step is None:
                        return None
                    if failed:
                        report('    "msg": "PXE_APPLICATION_STEP base echec"\n')
                        message = 'L’opération a échoué.\nJournal technique sur la cible : '
                        for path in ('/var/lib/pxe-tools-applications/nextcloud.failure.log', '/etc/key.failure.log'):
                            report('    "msg": ' + json.dumps(message + path, ensure_ascii=False) + '\n')
                        return 2
                    if action == 'backup':
                        report('    "msg": "PXE_APPLICATION_STEP base sauvegardee"\n')
                        with worker.db_connect() as db:
                            self.assertEqual(db.execute("SELECT step_status FROM application_installs").fetchone()[0],
                                             'sauvegardee')
                    state = 'retiree' if action == 'remove' else 'ok'
                    report(f'    "msg": "PXE_APPLICATION_STEP {step} {state}"\n')
                    result = Path(paths['applications_result'])
                    result.write_text(json.dumps({'address': None if action == 'remove' else address,
                                                  'version': '1.2.3' if action == 'restore' else '2.0.0',
                                                  'access': {'login': 'gestion', 'password': 'renouvele-fictif'},
                                                  **(fields if action == 'backup' else {})}))
                    result.chmod(0o600)
                    return 0

                with patch.object(worker, 'remote_identity', return_value=(os.getuid(), os.getgid(), {})), \
                        patch.object(worker, 'resolve_ansible_runtime', return_value=('ansible-playbook', os.getuid(), os.getgid(), {})), \
                        patch.object(worker, 'remote_session', return_value=contextlib.nullcontext(opened)) as session, \
                        patch.object(remote_hosts.Session, 'transport', return_value=contextlib.nullcontext()), \
                        patch.object(os, 'chown'), patch.object(worker, 'run_limited_playbook', side_effect=run):
                    worker.run_application(1, [('applications.yml', '---\n')])
                session.assert_called_once_with(9, 'fixture')
                with worker.db_connect() as db:
                    row = db.execute("SELECT * FROM application_installs").fetchone()
                if step is None:
                    self.assertEqual(row['status'], 'failed')
                    self.assertIn('Une commande déjà lancée sur « debian » peut encore être en cours.', row['reason'])
                    continue
                if failed:
                    self.assertEqual((row['status'], row['step'], row['step_status']), ('failed', 'base', 'echec'))
                    self.assertIn('Journal technique sur la machine : /var/lib/pxe-tools-applications/nextcloud.failure.log', row['reason'])
                    self.assertNotIn('/etc/key', row['reason'])
                    self.assertEqual(row['last_backup'], '/var/lib/pxe-tools-applications/backups/api-1-13.tar')
                    continue
                self.assertEqual((row['status'], row['version'], row['step']),
                                 ('success', '1.2.3' if action == 'restore' else '2.0.0', step))
                self.assertEqual(row['address'], None if action == 'remove' else address)
                if action == 'backup':
                    self.assertEqual(row['last_backup'], fields['backup'])
                    backup_at = row['last_backup_at']
                    self.assertIsNotNone(backup_at)
                if action == 'restore':
                    self.assertEqual(row['last_backup'], fields['backup'])
                    self.assertEqual(row['last_backup_at'], backup_at)
                if action == 'reset-access':
                    self.assertEqual(row['access_request_id'], identifier)
                    self.assertEqual(json.loads(crypto.decrypt(row['access_cipher']))['password'], 'renouvele-fictif')
                elif action in ('update', 'backup'):
                    self.assertEqual(row['access_cipher'], initial)

    def test_a_failed_update_then_chosen_returns_are_recorded_step_by_step(self):
        address = 'https://app.example.test'
        backups = '/var/lib/pxe-tools-applications/backups/'
        with worker.db_connect() as db:
            db.execute("INSERT INTO application_installs(remote_host_id,remote_fingerprint,application,version,"
                       "address,settings_json,facade_json,status) "
                       "VALUES(9,'fixture','nextcloud','1.2.3',?,'{\"hostname\":\"app.example.test\"}','{}','success')",
                       (address,))
            for version in ('1.2.3', '2.0.0'):
                db.execute("INSERT INTO application_releases(application,name,version,digest,images_json,files_json) "
                           "VALUES('nextcloud','Nextcloud',?,?,'{}','{}')", (version, version))
        cases = [
            ('update', 20, '2.0.0', 2, None, {'version': '2.0.0'},
             ['base sauvegardee 100', 'controle echec 160', 'retour en_cours 161', 'retour ok 190'], None),
            ('update', 21, '2.0.0', 2, None, {'version': '2.0.0'},
             ['controle echec 260', 'retour echec 290'], None),
            ('recover', 22, None, None, None, {}, ['controle ok 300'], ('1.2.3', None, None)),
            ('update', 23, '2.0.0', 2, None, {'version': '2.0.0'}, ['controle ok 400'], ('2.0.0', 2, 'un.tar')),
            ('rollback', 24, '1.2.3', 1, None, {'version': '1.2.3'}, ['controle ok 500'], ('1.2.3', 1, 'deux.tar')),
            ('restore', 25, '2.0.0', 2, backups + 'deux.tar', {'backup': backups + 'deux.tar'},
             ['controle ok 600'], ('2.0.0', 2, 'trois.tar')),
        ]
        for action, identifier, target, release, source, fields, steps, outcome in cases:
            with self.subTest(action=action, identifier=identifier):
                with worker.db_connect() as db:
                    db.execute("UPDATE application_installs SET operation=?,operation_id=?,update_version=?,"
                               "target_release_id=?,restore_from=?,status='running',step=NULL,step_status=NULL,"
                               "failed_step=NULL,steps_json=NULL,replaced_backup=NULL",
                               (action, identifier, target, release, source))
                directory = self.root / str(identifier)
                directory.mkdir()
                opened = remote_hosts.Session(
                    {'name': 'debian', 'address': '192.0.2.9', 'account': 'technique', 'port': 22, 'host_group': None},
                    str(directory), {})
                Path(opened.inventory).parent.mkdir()

                def run(command, report, **_):
                    paths = json.loads(command[-1])
                    self.assertEqual(json.loads(Path(paths['applications_request']).read_text()),
                                     {'action': action, 'application': 'nextcloud', **fields})
                    for step in steps:
                        report(f'    "msg": "PXE_APPLICATION_STEP {step}"\n')
                    if outcome is None:
                        return 2
                    version, _, backup = outcome
                    result = Path(paths['applications_result'])
                    result.write_text(json.dumps({'address': address, 'version': version,
                                                  **({'replaced_backup': backups + backup} if backup else {})}))
                    result.chmod(0o600)
                    return 0

                with patch.object(worker, 'remote_identity', return_value=(os.getuid(), os.getgid(), {})), \
                        patch.object(worker, 'resolve_ansible_runtime', return_value=('ansible-playbook', os.getuid(), os.getgid(), {})), \
                        patch.object(worker, 'remote_session', return_value=contextlib.nullcontext(opened)), \
                        patch.object(remote_hosts.Session, 'transport', return_value=contextlib.nullcontext()), \
                        patch.object(os, 'chown'), patch.object(worker, 'run_limited_playbook', side_effect=run):
                    worker.run_application(1, [('applications.yml', '---\n')])
                with worker.db_connect() as db:
                    row = db.execute("SELECT * FROM application_installs").fetchone()
                    event = db.execute("SELECT * FROM application_history ORDER BY id DESC LIMIT 1").fetchone()
                self.assertEqual([f'{step} {state} {at}' for step, state, at in json.loads(row['steps_json'])], steps)
                self.assertEqual((event['operation'], event['steps_json']), (action, row['steps_json']))
                if outcome is None:
                    self.assertEqual((row['status'], row['version'], row['failed_step']), ('failed', '1.2.3', 'controle'))
                    self.assertEqual((event['step'], event['to_version']), ('retour', '2.0.0'))
                    self.assertIn('ont été remises' if steps[-1].startswith('retour ok') else 'n’a pas pu être remis', row['reason'])
                    continue
                version, release, backup = outcome
                self.assertEqual((row['status'], row['version'], row['release_id']), ('success', version, release))
                self.assertEqual(row['replaced_backup'], backups + backup if backup else None)
                self.assertEqual((event['to_version'], event['backup']), (version, row['replaced_backup']))

    def test_only_a_running_application_blocks_a_native_upgrade(self):
        spec = importlib.util.spec_from_file_location('upgrade_lifecycle', NATIVE / 'upgrade-lifecycle.py')
        upgrade_lifecycle = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(upgrade_lifecycle)
        with worker.db_connect() as db:
            db.execute("INSERT INTO application_installs(remote_host_id,remote_fingerprint,application,version,"
                       "settings_json,facade_json) VALUES (9,'fixture','nextcloud','1.2.3','{}','{}')")
            self.assertEqual(upgrade_lifecycle.Lifecycle.blockers(db), [])
            db.execute("UPDATE application_installs SET status='running'")
            self.assertEqual(upgrade_lifecycle.Lifecycle.blockers(db), [{'source': 'application_installs', 'id': 1}])


if __name__ == '__main__':
    unittest.main()
