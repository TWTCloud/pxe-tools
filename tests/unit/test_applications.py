# SPDX-License-Identifier: AGPL-3.0-only
import contextlib
import copy
import io
import json
import os
import re
import runpy
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import MagicMock, Mock, patch
from urllib.parse import quote

import yaml
from jsonschema import Draft202012Validator, ValidationError

MODULE = Path(__file__).resolve().parents[2] / 'modules/applications'
sys.path.insert(0, str(MODULE / 'common'))
import edge
import manage
import runtime


def definitions():
    for path in sorted((MODULE / 'catalogue').glob('*/application.json')):
        yield path.parent.name, json.loads(path.read_text())


class Catalogue(unittest.TestCase):
    def test_module_does_not_invoke_podman(self):
        for path in MODULE.rglob('*'):
            if path.suffix in ('.py', '.yml', '.yaml', '.json', '.sh', '.php', '.rb', '.conf'):
                self.assertNotRegex(path.read_text(), r'\bpodman\b(?!-docker\b)', str(path.relative_to(MODULE)))

    def test_the_playbook_names_the_docker_client_instead_of_relying_on_recommendations(self):
        playbook = yaml.safe_load((MODULE / 'applications.yml').read_text())
        apt = next(task['ansible.builtin.apt'] for task in playbook[0]['tasks'] if 'ansible.builtin.apt' in task)
        for package in ('docker.io', 'docker-cli', 'docker-compose', 'docker-compose-v2'):
            self.assertIn(f"'{package}'", apt['name'])
        dockerfile = (MODULE.parents[1] / 'tests/ci/applications.Dockerfile').read_text()
        self.assertIn('APT::Install-Recommends "false";', dockerfile)
        self.assertNotIn('docker.io', dockerfile)

    def test_schema_and_negative_examples(self):
        schema = json.loads((MODULE / 'application.schema.json').read_text())
        Draft202012Validator.check_schema(schema)
        validator = Draft202012Validator(schema)
        for app_id, manifest in definitions():
            with self.subTest(application=app_id):
                validator.validate(manifest)
                self.assertEqual(set(manifest['releases']), set(manifest['images']['web']))
                for version, release in manifest['releases'].items():
                    self.assertLessEqual(manage.version_order(release.get('data_compatible_from', version)),
                                         manage.version_order(version))
                invalid = copy.deepcopy(manifest)
                invalid['images']['db'] = 'postgres:latest'
                with self.assertRaises(ValidationError):
                    validator.validate(invalid)
                invalid = copy.deepcopy(manifest)
                invalid['fields'][0]['label'].pop('en')
                with self.assertRaises(ValidationError):
                    validator.validate(invalid)
                invalid = copy.deepcopy(manifest)
                invalid['fields'][0].update(type='string', secret=True, default='example')
                with self.assertRaises(ValidationError):
                    validator.validate(invalid)

    def test_architectures_are_optional_and_known(self):
        validator = Draft202012Validator(json.loads((MODULE / 'application.schema.json').read_text()))
        manifest = dict(definitions())['twt-cast']
        self.assertEqual(manifest['architectures'], ['amd64'])
        for invalid in ([], ['x86_64'], ['amd64', 'amd64']):
            with self.assertRaises(ValidationError):
                validator.validate(dict(manifest, architectures=invalid))

    def test_candidates_use_the_same_schema_and_stay_out_of_the_catalogue(self):
        validator = Draft202012Validator(json.loads((MODULE / 'application.schema.json').read_text()))
        candidates = MODULE.parents[1] / 'tests/integration/application-candidates'
        for path in candidates.glob('*/application*.json'):
            manifest = json.loads(path.read_text())
            with self.subTest(manifest=str(path.relative_to(candidates))):
                validator.validate(manifest)
                self.assertEqual(path.parent.name, manifest['id'])
                self.assertEqual(set(manifest['images']['web']), {manifest['previous_version'], manifest['version']})
                self.assertLess(manage.version_order(manifest['previous_version']), manage.version_order(manifest['version']))
                self.assertFalse((MODULE / 'catalogue' / path.parent.name).exists())
                self.assertTrue(path.with_name('adapter.py').is_file())
                self.assertTrue(path.with_name('qualification.py').is_file())

    def test_versions_fields_and_defaults(self):
        expected = {'nextcloud', 'dolibarr', 'docuseal'}
        self.assertTrue(expected <= {item[0] for item in definitions()})
        for app_id, manifest in definitions():
            with self.subTest(application=app_id):
                self.assertEqual(app_id, manifest['id'])
                self.assertEqual(manifest['version'], manage.select_version(manifest, None))
                self.assertEqual(set(manifest['images']['web']), {manifest['version'], manifest['previous_version']})
                self.assertLess(manage.version_order(manifest['previous_version']), manage.version_order(manifest['version']))
                for version, image in manifest['images']['web'].items():
                    self.assertRegex(image, r':v?' + re.escape(version) + r'(?:-[A-Za-z0-9_.-]+)?@sha256:[0-9a-f]{64}$')
                fields = manifest['fields']
                self.assertEqual(len(fields), len({field['name'] for field in fields}))
                self.assertEqual(set(manifest['field_groups']), {field['group'] for field in fields if field['group'] is not None})
                for field in fields:
                    if 'choices' in field:
                        self.assertEqual(set(field['choices']), set(field['choice_labels']))
                    if field['default'] is not None:
                        self.assertEqual(runtime.settings([field], {})[field['name']], field['default'])
                with self.assertRaises(runtime.Refusal):
                    runtime.settings(fields, {'unknown': 'value'})

    def test_nextcloud_upgrade_cannot_skip_a_major_or_downgrade(self):
        manifest = dict(definitions())['nextcloud']
        next_release = manifest['version']
        self.assertEqual(manage.select_version(manifest, next_release, manifest['previous_version'], True), next_release)
        with self.assertRaises(runtime.Refusal):
            manage.select_version(manifest, next_release, '32.0.1', True)
        with self.assertRaises(runtime.Refusal):
            manage.select_version(manifest, manifest['previous_version'], next_release, True)

    def test_prereleases_are_ordered_before_their_stable_release(self):
        releases = ['0.9.0-beta.2', '0.9.0-beta.10', '0.9.0-rc.1', '0.9.0', '0.10.0-beta1']
        self.assertEqual(sorted(reversed(releases), key=manage.version_order), releases)

    def test_password_has_no_default_and_is_distinct(self):
        passwords = {manage.password() for _ in range(32)}
        self.assertEqual(32, len(passwords))
        for value in passwords:
            self.assertGreaterEqual(len(value), 36)
            self.assertLess(len(value), 72)


class Deployment(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        apps = self.root / 'apps'
        apps.mkdir()
        root = patch.object(manage, 'ROOT', self.root)
        root.start()
        self.addCleanup(root.stop)

    def test_private_input(self):
        path = self.root / 'input.json'
        path.write_text('{"action":"remove","application":"docuseal"}')
        path.chmod(0o644)
        with self.assertRaises(runtime.Refusal):
            manage.read_request(path)
        path.chmod(0o600)
        self.assertEqual(manage.read_request(path)['action'], 'remove')
        link = self.root / 'link.json'
        link.symlink_to(path)
        with self.assertRaises(OSError):
            manage.read_request(link)

    def test_an_application_refuses_an_architecture_without_a_published_image(self):
        app = manage.App('twt-cast', lambda *_: None)
        payload = {'action': 'install', 'settings': {}, 'facade': {'mode': 'public'}}
        with patch.object(app, 'install', return_value=None) as install:
            with patch.object(manage.platform, 'machine', return_value='aarch64'):
                for action in ('install', 'update', 'restore'):
                    app.state = {'active': True}
                    with self.assertRaisesRegex(runtime.Refusal, 'TWT Cast demande un serveur AMD64'):
                        app.execute(dict(payload, action=action))
                install.assert_not_called()
            app.state = None
            with patch.object(manage.platform, 'machine', return_value='x86_64'):
                app.execute(payload)
            install.assert_called_once_with(payload)
        self.assertEqual(list((self.root / 'apps').iterdir()), [])

    def test_twt_status_refuses_a_local_reset_without_touching_the_service(self):
        app = manage.App('twt-status', lambda *_: None)
        for version in app.manifest['images']['web']:
            app.state = {'active': True, 'version': version, 'settings': {'admin_email': 'tester@example.test'}}
            with patch.object(app, 'command') as command:
                with self.assertRaisesRegex(runtime.Refusal, 'formulaire de récupération'):
                    app.execute({'action': 'reset-access'})
                command.assert_not_called()

    def test_repeated_removal_of_an_absent_application_confirms_the_final_step(self):
        progress = Mock()
        app = manage.App('docuseal', progress)
        result = app.execute({'action': 'remove'})
        self.assertEqual(result, {'changed': False, 'address': None, 'version': None})
        progress.assert_called_once_with('application', 'retiree')

    def test_compose_specs_use_private_network_and_only_pinned_images(self):
        for app_id, manifest in definitions():
            with self.subTest(application=app_id):
                app = manage.App(app_id, lambda *_: None)
                supplied = dict(hostname=f'{app_id}.example.test', admin_email='tester@example.test',
                                admin_name='Compte de test', admin_login='tester', company='Exemple',
                                site_title='Site de qualification')
                values = runtime.settings(manifest['fields'], {
                    field['name']: supplied[field['name']]
                    for field in manifest['fields'] if field['name'] in supplied
                })
                app.state = dict(facade={'mode': 'lan', 'bind': '127.0.0.1'}, version=manifest['version'],
                                 settings=values, images=app.images(manifest['version']),
                                 db_password=manage.password(), app_key=manage.password())
                app.configure()
                compose = runtime.private_json(app.path / 'compose.json')
                for service in compose['services'].values():
                    self.assertNotIn('ports', service)
                    self.assertEqual(service['restart'], 'unless-stopped')
                    self.assertRegex(service['image'], r'@sha256:[a-f0-9]{64}$')
                    for volume in service['volumes']:
                        self.assertRegex(volume, r'^[^:]+:[^:]+:(?:ro,)?z$')
                self.assertEqual(compose['services']['web']['networks']['edge']['aliases'], [app_id])
                if 'db' in compose['services']:
                    self.assertNotIn('networks', compose['services']['db'])
                    self.assertEqual(compose['services']['web']['depends_on']['db']['condition'], 'service_healthy')
                self.assertEqual((app.path / 'support').stat().st_mode & 0o777, 0o755)
                self.assertEqual((app.path / 'compose.json').stat().st_mode & 0o777, 0o600)
                if shutil.which('docker-compose'):
                    app.command('config', '--quiet')

    def test_facade_modes_and_installers(self):
        routes = {'docuseal': {'hostname': 'sign.example.test', 'port': 3000, 'deny': '(?i)^/+setup([/.;]|$)'}}
        public = runtime.facade({'mode': 'public'})
        behind = runtime.facade({'mode': 'behind'})
        local = runtime.facade({'mode': 'lan', 'bind': '192.168.10.20'})
        self.assertEqual(edge.listeners(public), ['80:80', '443:443'])
        self.assertEqual(edge.listeners(behind), ['127.0.0.1:8080:8080'])
        self.assertEqual(edge.listeners(local), ['192.168.10.20:80:80', '192.168.10.20:443:443'])
        self.assertIn('sign.example.test {', edge.caddyfile(routes, 'public'))
        self.assertIn('http://sign.example.test:8080 {', edge.caddyfile(routes, 'behind'))
        self.assertIn('header_up X-Forwarded-Proto https', edge.caddyfile(routes, 'behind'))
        self.assertIn('tls internal', edge.caddyfile(routes, 'lan'))
        self.assertIn('respond @setup 404', edge.caddyfile(routes, 'lan'))
        with self.assertRaises(runtime.Refusal):
            runtime.facade({'mode': 'lan', 'bind': '0.0.0.0'})
        self.assertFalse(runtime.hostname('name.example.test\nrespond 200'))
        front = edge.Edge(self.root)
        with patch.object(edge, 'run') as docker, patch.object(edge, 'start_services'):
            docker.return_value.returncode = 0
            front.ensure(local, dict(definitions())['docuseal']['images']['caddy'])
        runtime.save(front.index, routes)
        with self.assertRaises(runtime.Refusal):
            front.check('nextcloud', 'sign.example.test', local)
        with self.assertRaises(runtime.Refusal):
            front.check('nextcloud', 'files.example.test', behind)
        if shutil.which('docker-compose'):
            runtime.compose(front.path, runtime.PROJECT, 'config', '--quiet')

    def test_postgres_18_parent_mode_survives_restore_and_reconfiguration(self):
        app = manage.App('docuseal', lambda *_: None)
        version = app.manifest['version']
        app.state = dict(id=app.id, version=version, images=app.images(version), db_password='fixture', app_key='fixture',
                         settings={'hostname': 'app.example.test', 'smtp_host': None},
                         facade={'mode': 'lan', 'bind': '127.0.0.1'})
        previous = os.umask(0o077)
        self.addCleanup(os.umask, previous)
        app.configure()
        volume = app.path / 'data/db'
        self.assertEqual(stat.S_IMODE(volume.stat().st_mode), 0o755)
        for directory in (self.root, app.path, app.path / 'data', app.path / 'data/cache'):
            self.assertEqual(stat.S_IMODE(directory.stat().st_mode), 0o700)

        backup = self.root / 'db.tar'
        runtime.archive(app.path, backup)
        shutil.rmtree(app.path)
        app.state = None
        with patch.object(app, 'activate') as activate:
            app.restore({'backup': backup})
            activate.assert_called_once()
        self.assertEqual(stat.S_IMODE(volume.stat().st_mode), 0o755)
        volume.chmod(0o750)
        app.configure()
        self.assertEqual(stat.S_IMODE(volume.stat().st_mode), 0o750)

    def test_service_start_retries_only_temporary_docker_hub_blob_errors(self):
        bad_gateway = subprocess.CalledProcessError(
            1, ['docker', 'compose', 'up'], stderr=(
                'unexpected status from GET request to '
                'https://registry-1.docker.io/v2/library/mariadb/blobs/sha256:example: 502 Bad Gateway'
            ),
        )
        unhealthy = subprocess.CalledProcessError(1, ['docker', 'compose', 'up'],
                                                   stderr='container db is unhealthy')
        with patch.object(runtime.time, 'sleep'), patch.object(runtime, 'compose') as compose:
            compose.side_effect = [bad_gateway, None]
            runtime.start_services(self.root, 'test', 95, 'db')
            self.assertEqual(compose.call_count, 2)

            compose.reset_mock(side_effect=True)
            compose.side_effect = unhealthy
            with self.assertRaises(subprocess.CalledProcessError) as failure:
                runtime.start_services(self.root, 'test', 95, 'db')
            self.assertIs(failure.exception, unhealthy)
            compose.assert_called_once()

            compose.reset_mock(side_effect=True)
            compose.side_effect = bad_gateway
            with self.assertRaises(subprocess.CalledProcessError) as failure:
                runtime.start_services(self.root, 'test', 95, 'db')
            self.assertIs(failure.exception, bad_gateway)
            self.assertEqual(compose.call_count, 3)

    def test_install_failure_keeps_a_private_redacted_log_before_rollback(self):
        db_password, admin_password, smtp_password = 'base-aA9!', 'admin-aA9!', 'smtp$fixture'
        payload = {'action': 'install', 'application': 'docuseal',
                   'settings': {'hostname': 'docuseal.example.test', 'admin_email': 'tester@example.test',
                                'admin_name': 'Compte de test', 'company': 'Exemple', 'smtp_password': smtp_password,
                                'smtp_host': 'mail.example.test', 'smtp_user': 'mailer',
                                'smtp_from': 'mailer@example.test'},
                   'facade': {'mode': 'lan', 'bind': '127.0.0.1'}}
        request, result, progress = (self.root / name for name in ('request.json', 'result.json', 'progress.jsonl'))
        runtime.save(request, payload)
        journal = self.root / 'docuseal.failure.log'
        instance = self.root / 'apps/docuseal'
        original_stat = Path.stat

        def pretend_root(path, **options):
            info = original_stat(path, **options)
            return Mock(st_mode=info.st_mode, st_uid=0) if path == self.root else info

        def docker(args, **kwargs):
            self.assertTrue(instance.is_dir())
            if args[1] == 'ps':
                self.assertEqual(args[2:], ['-aq', '--filter', 'label=com.docker.compose.project=pxe-tools-applications-docuseal'])
                return subprocess.CompletedProcess(args, 0, 'db-id\n', '')
            self.assertEqual(args[1:], ['logs', '--tail', '30', 'db-id'])
            return subprocess.CompletedProcess(args, 0, f'base : {db_password}\n', f'conteneur : {admin_password}\n')

        failure = subprocess.CalledProcessError(23, ['docker-compose', 'up', db_password],
                                                stderr=f'cause du démarrage : {quote(db_password, safe="")} {smtp_password}')
        stdout = io.StringIO()
        previous = os.umask(0o077)
        self.addCleanup(os.umask, previous)
        with (patch.object(Path, 'stat', pretend_root),
              patch.object(manage, 'password', side_effect=[db_password, admin_password]),
              patch.object(runtime, 'run', side_effect=docker) as docker_run,
              patch.object(manage.App, 'start', side_effect=failure),
              patch.object(manage.App, 'stop'),
              patch.object(sys, 'argv', ['manage.py', str(request), str(result), str(progress)]),
              patch.object(sys, 'stdout', stdout)):
            self.assertEqual(manage.main(), 1)
        self.assertEqual(docker_run.call_count, 2)
        self.assertFalse(instance.exists())
        self.assertFalse(result.exists())
        self.assertEqual(stat.S_IMODE(journal.stat().st_mode), 0o600)
        self.assertEqual(stdout.getvalue(), f'L’opération a échoué.\nJournal technique sur la cible : {journal}\n')
        log = journal.read_text()
        for snippet in ('["docker-compose", "up", "***"]', 'Code de retour : 23',
                        'cause du démarrage : *** ***', 'base : ***', 'conteneur : ***'):
            self.assertIn(snippet, log)
        for secret in (db_password, admin_password, smtp_password, quote(db_password, safe='')):
            self.assertNotIn(secret, log)

    def test_smtp_and_company_settings_reach_the_official_images(self):
        for app_id, address, sender in [('nextcloud', 'SMTP_HOST', 'MAIL_FROM_ADDRESS'),
                                        ('docuseal', 'SMTP_ADDRESS', 'SMTP_FROM')]:
            app = manage.App(app_id, lambda *_: None)
            fields = app.manifest['fields']
            values = runtime.settings(fields, {
                'hostname': 'app.example.test', 'admin_name': 'Compte de test',
                'admin_email': 'tester@example.test', 'smtp_host': 'mail.example.test',
                'smtp_from': 'expediteur@example.test', 'smtp_user': 'compte-smtp',
                'smtp_password': 'exemple$fixture',
                **({'admin_login': 'tester'} if app_id == 'nextcloud' else {'company': 'Exemple'}),
            })
            app.state = dict(settings=values, images=app.images(app.manifest['version']),
                             db_password=manage.password(), app_key=manage.password())
            app.adapter.validate(values)
            env = app.adapter.services(app)['web']['environment']
            self.assertEqual(env[address], 'mail.example.test')
            expected_sender = 'expediteur' if app_id == 'nextcloud' else 'expediteur@example.test'
            self.assertEqual(env[sender], expected_sender)
            self.assertEqual(env['SMTP_PASSWORD'], 'exemple$$fixture')
            with self.assertRaises(runtime.Refusal):
                app.adapter.validate(dict(values, smtp_from=None))
        app = manage.App('dolibarr', lambda *_: None)
        values = runtime.settings(app.manifest['fields'], {
            'hostname': 'app.example.test', 'admin_login': 'tester', 'admin_name': 'Compte de test',
            'admin_email': 'tester@example.test', 'company': 'Exemple', 'country': 'BE',
            'modules': ['Societe', 'Facture', 'Stock'],
        })
        app.state = dict(settings=values, images=app.images(app.manifest['version']),
                         db_password=manage.password(), app_key=manage.password())
        env = app.adapter.services(app)['web']['environment']
        self.assertEqual(env['DOLI_COMPANY_NAME'], 'Exemple')
        self.assertEqual(env['DOLI_COMPANY_COUNTRYCODE'], 'BE')
        self.assertEqual(env['DOLI_ENABLE_MODULES'], 'Societe,Facture,Stock')

    def test_nextcloud_initial_settings_use_the_application_cli(self):
        app = Mock()
        app.path = self.root
        app.login = 'tester'
        app.values = dict(hostname='app.example.test', quota_gib=2, calendar=True, contacts=True,
                          language='fr', admin_name='Compte de test', admin_email='tester@example.test')
        app.state = {'db_password': 'exemple', 'version': '34.0.7'}
        app.http.return_value = (200, b'{"installed":true,"versionstring":"34.0.7"}')
        adapter = manage.App('nextcloud', lambda *_: None).adapter
        with patch.object(adapter.os, 'chown'):
            adapter.start(app, 'exemple', False)
        calls = [call.args[5:] for call in app.cli.call_args_list if call.args[4] == '/var/www/html/occ']
        self.assertIn(('config:app:set', 'files', 'default_quota', '--value=2 GB'), calls)
        self.assertIn(('app:install', 'calendar'), calls)
        self.assertIn(('app:install', 'contacts'), calls)
        self.assertIn(('config:system:set', 'default_language', '--value=fr'), calls)

    def test_no_route_before_application_check_and_failed_check_removes_state(self):
        app = manage.App('docuseal', lambda *_: None)
        payload = {'settings': {'hostname': 'docuseal.example.test', 'admin_email': 'tester@example.test',
                                'admin_name': 'Compte de test', 'company': 'Exemple'},
                   'facade': {'mode': 'lan', 'bind': '127.0.0.1'}}
        with (patch.object(app, 'start', side_effect=runtime.Refusal('contrôle')) as start,
              patch.object(app.edge, 'route') as route, patch.object(app, 'stop')):
            with self.assertRaises(runtime.Refusal):
                app.install(payload)
            start.assert_called_once()
            route.assert_called_once_with('docuseal', None)
            self.assertFalse(app.path.exists())
            self.assertFalse(app.pending.exists())

    def test_archive_roundtrip_and_existing_archive(self):
        source, target = self.root / 'source', self.root / 'extracted'
        source.mkdir(mode=0o700)
        target.mkdir(mode=0o700)
        runtime.save(source / 'state.json', {'version': '2.0.0'})
        (source / 'link').symlink_to('state.json')
        archive = self.root / 'backup.tar'
        runtime.archive(source, archive)
        with self.assertRaises(FileExistsError):
            runtime.archive(source, archive)
        runtime.extract(archive, target)
        self.assertEqual(runtime.private_json(target / 'state.json'), {'version': '2.0.0'})
        self.assertEqual((target / 'link').readlink(), Path('state.json'))

    def test_backup_stops_web_before_database_and_restarts_on_error(self):
        app = manage.App('docuseal', lambda *_: None)
        app.state = {'active': True, 'images': {'db': 'postgres'}}
        with (patch.object(app, 'command') as command, patch.object(app, 'activate') as activate,
              patch.object(manage, 'run') as run,
              patch.object(manage, 'archive', side_effect=OSError('Disque plein'))):
            command.return_value.stdout = 'db-container'
            run.return_value.stdout = '0'
            with self.assertRaises(OSError):
                app.snapshot(self.root / 'archive.tar', restart=True)
            self.assertEqual([call.args for call in command.call_args_list], [
                ('ps', '-aq', 'db'), ('stop', '--timeout', '60', 'web'), ('stop', '--timeout', '60'),
            ])
            activate.assert_called_once()

    def test_interrupted_replacement_uses_saved_files_and_configuration(self):
        app = manage.App('docuseal', lambda *_: None)
        app.path.mkdir()
        before = {'id': app.id, 'version': '3.4.4', 'active': True}
        runtime.save(app.record, before)
        fixture = app.path / 'fixture'
        fixture.write_text('data before update')
        backup = self.root / 'before.tar'
        runtime.archive(app.path, backup)
        runtime.save(app.pending, {'backup': str(backup)})
        runtime.save(app.record, dict(before, version='3.4.5'))
        fixture.write_text('data after unsuccessful update')
        with (patch.object(app.edge, 'route'), patch.object(app, 'stop'), patch.object(app, 'activate') as activate):
            app.recover()
            activate.assert_called_once()
        self.assertEqual(fixture.read_text(), 'data before update')
        self.assertEqual(runtime.private_json(app.record), before)
        self.assertFalse(app.pending.exists())

    def installed(self, version='3.4.5'):
        events = []
        app = manage.App('docuseal', lambda step, state='ok': events.append((step, state)))
        app.path.mkdir()
        app.state = {'id': app.id, 'version': version, 'active': True, 'facade': {'mode': 'lan', 'bind': '127.0.0.1'},
                     'settings': {'hostname': 'docuseal.example.test'}, 'images': {**app.images(version), 'db': 'base-en-place'}}
        runtime.save(app.record, app.state)
        (app.path / 'fixture').write_text('données en place')
        return app, events

    def replacing(self, app, **activate):
        return (patch.object(app, 'command'), patch.object(app.edge, 'check'), patch.object(app.edge, 'route'),
                patch.object(app, 'stop'), patch.object(app, 'configure'), patch.object(app, 'diagnose'),
                patch.object(app, 'activate', **activate))

    def test_rollback_changes_only_the_application_image_and_copies_the_state_left(self):
        app, _ = self.installed()
        for item in (*self.replacing(app), patch.object(app, 'snapshot')):
            self.enterContext(item)
        for refused in ('3.4.5', '9.9.9'):
            with self.assertRaises(runtime.Refusal):
                app.rollback({'version': refused})
        app.rollback({'version': '3.4.4'})
        self.assertEqual(app.state['version'], '3.4.4')
        self.assertEqual(app.state['images']['web'], app.manifest['images']['web']['3.4.4'])
        self.assertEqual(app.state['images']['db'], 'base-en-place')
        app.activate.assert_called_once_with(upgrade=False)
        app.snapshot.assert_called_once_with(Path(app.replaced_backup), restart=False)
        self.assertFalse(app.pending.exists())

    def test_a_failed_replacement_names_the_failed_step_then_the_return(self):
        for recovery, last, message in (
                (None, ('retour', 'ok'), 'La version précédente a été restaurée.'),
                (OSError('Disque plein'), ('retour', 'echec'), 'La reprise a échoué.')):
            with self.subTest(last=last):
                shutil.rmtree(self.root / 'apps/docuseal', ignore_errors=True)
                app, events = self.installed('3.4.4')

                def activate(**_):
                    app.progress('controle', 'en_cours')
                    raise runtime.Refusal('contrôle')

                with contextlib.ExitStack() as stack:
                    for item in self.replacing(app, side_effect=activate):
                        stack.enter_context(item)
                    stack.enter_context(patch.object(app, 'snapshot'))
                    stack.enter_context(patch.object(app, 'recover', side_effect=recovery))
                    with self.assertRaisesRegex(runtime.Refusal, message):
                        app.update({})
                self.assertEqual(events[-4:], [('controle', 'en_cours'), ('controle', 'echec'), ('retour', 'en_cours'), last])
                app.pending.unlink(missing_ok=True)

    def test_recover_finishes_an_interrupted_return_or_starts_the_application_again(self):
        app, events = self.installed()
        app.pending.write_text('{}')
        with patch.object(app, 'recover', side_effect=app.pending.unlink) as recover, patch.object(app, 'activate') as activate:
            self.assertEqual(app.execute({'action': 'recover'})['version'], '3.4.5')
            recover.assert_called_once()
            activate.assert_not_called()
            self.assertEqual(events, [('retour', 'en_cours'), ('retour', 'ok'), ('controle', 'ok')])
            app.execute({'action': 'recover'})
            activate.assert_called_once()

    def test_restore_refuses_a_missing_backup_before_touching_the_service(self):
        app, _ = self.installed()
        with patch.object(app, 'stop') as stop, self.assertRaisesRegex(runtime.Refusal, 'introuvable'):
            app.restore({'backup': str(self.root / 'absente.tar')})
        stop.assert_not_called()

    def test_extract_refuses_path_escape(self):
        archive = self.root / 'backup.tar'
        with tarfile.open(archive, 'w') as stream:
            entry = tarfile.TarInfo('../outside')
            entry.size = 3
            stream.addfile(entry, io.BytesIO(b'bad'))
        archive.chmod(0o600)
        with self.assertRaises(tarfile.FilterError):
            runtime.extract(archive, self.root / 'apps')
        self.assertFalse((self.root / 'outside').exists())

    def test_dolibarr_launcher_passes_password_and_sql_outside_argv(self):
        path = MODULE / 'catalogue/dolibarr/support/start.sh'
        body = path.read_text().split('source /usr/local/bin/docker-run.sh')[0]
        client = self.root / 'mysql'
        client.write_text('#!/bin/bash\nprintf "%s\\n" "$@" "$MYSQL_PWD"\ncat\n')
        client.chmod(0o700)
        env = dict(os.environ, PATH=str(self.root) + ':' + os.environ['PATH'])
        result = subprocess.run(
            ['bash'], env=env, input=body + "\nDOLI_DB_PASSWORD=fixture_password\n"
            "mysql -u app -pfixture_password -e 'SELECT fixture_value'\n",
            text=True, capture_output=True, check=True,
        )
        self.assertEqual(result.stdout.splitlines(), ['-u', 'app', 'fixture_password', 'SELECT fixture_value;'])


class LifecycleChecks(unittest.TestCase):
    def setUp(self):
        source = MODULE.parents[1] / 'tests/integration/test_applications_lifecycle.py'
        lifecycle = runpy.run_path(str(source))['Lifecycle']
        self.scenario = lifecycle.__new__(lifecycle)
        self.scenario.app = 'docuseal'
        self.scenario.hooks = {}
        self.scenario.login_path = '/sign_in'
        self.scenario.url = 'https://docuseal.example.test'

    def test_docuseal_signin_requires_the_administrator_page_or_signin_redirect(self):
        scenario = self.scenario
        access = {'login': 'tester@example.test', 'password': 'fixture'}
        signin = Mock(url=scenario.url + '/sign_in',
                      text='<form action="/sign_in"><input name="user[password]"></form>')
        admin = Mock(status_code=200, url=scenario.url + '/settings/users', text='<p>Utilisateurs</p>')
        redirect = Mock(status_code=302, headers={'Location': '/sign_in'}, text='')
        for valid, response in ((True, admin), (False, redirect), (False, admin)):
            with self.subTest(valid=valid, status=response.status_code):
                browser = MagicMock()
                session = browser.__enter__.return_value
                session.get.side_effect = [signin, response]
                scenario.browser = Mock(return_value=browser)
                if not valid and response is admin:
                    with self.assertRaises(AssertionError):
                        scenario.signin(access, valid=valid)
                else:
                    scenario.signin(access, valid=valid)
                session.get.assert_called_with(scenario.url + '/settings/users', allow_redirects=False, timeout=15)

    def test_failure_diagnostics_use_ansible_step_markers_and_mask_both_outputs(self):
        scenario = self.scenario
        scenario.project = 'fixture-project'
        scenario.secrets = {'mot-de-passe-fixture'}
        scenario.last_run = subprocess.CompletedProcess(
            [], 2, 'ancienne ligne\n' * 70 + '    "msg": "PXE_APPLICATION_STEP base en_cours"\n',
            'cause Ansible : mot-de-passe-fixture\n',
        )
        with patch.dict(scenario.failure_output.__globals__, {
            'project_logs': Mock(return_value='cause Docker : mot-de-passe-fixture'),
        }):
            output = scenario.failure_output(AssertionError('Ansible a renvoyé 2.'))
        self.assertIn('Étapes Ansible : base en_cours.', output)
        self.assertIn('cause Ansible : ***', output)
        self.assertIn('cause Docker : ***', output)
        self.assertNotIn('ancienne ligne\n' * 60, output)
        self.assertNotIn('mot-de-passe-fixture', output)


if __name__ == '__main__':
    unittest.main()
