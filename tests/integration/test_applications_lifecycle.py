# SPDX-License-Identifier: AGPL-3.0-only
"""Run the playbook and exercise the real services on a dedicated Linux target."""
import concurrent.futures
import json
import os
import platform
import runpy
import re
import shutil
import stat
import subprocess
import sys
import time
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urljoin, urlsplit

import requests

ROOT = Path('/var/lib/pxe-tools-applications')
WORK = Path(os.environ.get('PXE_APPLICATIONS_TEST_WORK', '/var/tmp/pxe-tools-applications-ci'))
EXPORT = WORK / 'export'
SOURCE = Path(__file__).resolve().parents[2] / 'modules/applications'
sys.path.insert(0, str(SOURCE / 'common'))
from runtime import project_logs, redact, setting_secrets, state_secrets

CA = ROOT / 'caddy/data/caddy/pki/authorities/local/root.crt'
FACADE = {'mode': 'lan', 'bind': '127.0.0.1'}
LOGIN = {'nextcloud': '/login', 'dolibarr': '/', 'docuseal': '/sign_in'}
FILES = {'nextcloud': 'data/nextcloud/data', 'dolibarr': 'data/documents', 'docuseal': 'data/docuseal/attachments'}
ACCOUNT_NAME = 'Compte de qualification'


class Forms(HTMLParser):
    def __init__(self):
        super().__init__()
        self.forms = []

    def handle_starttag(self, tag, attributes):
        attributes = dict(attributes)
        if tag == 'form':
            self.forms.append((attributes.get('action') or '', {}))
        if tag == 'input' and self.forms and 'name' in attributes:
            self.forms[-1][1][attributes['name']] = attributes.get('value') or ''


def shell(*args, data=None, check=True, timeout=None):
    return subprocess.run(args, input=data or '', text=True, capture_output=True, check=check, timeout=timeout)


def json_write(path, data):
    path.write_text(json.dumps(data))
    path.chmod(0o600)


def require(condition, message):
    if not condition:
        raise AssertionError(message)


class Lifecycle:
    def __init__(self, app, *, candidate=False):
        system = platform.freedesktop_os_release()['ID']
        self.compose_command = ('docker-compose',) if system == 'debian' else ('docker', 'compose')
        self.app = app
        self.host = f'{app}.example.test'
        self.url = f'https://{self.host}'
        self.instance = ROOT / 'apps' / app
        self.project = 'pxe-tools-applications-' + app
        self.module = WORK / 'module'
        fixture_dir = Path(__file__).with_name('application-candidates') / app
        fixture = fixture_dir / 'qualification.py'
        self.hooks = runpy.run_path(str(fixture)) if fixture.is_file() else {}
        self.login_path = self.hooks.get('LOGIN_PATH') or LOGIN[app]
        self.reset_refusal = self.hooks.get('RESET_REFUSAL')
        shutil.copytree(SOURCE, self.module)
        app_dir = self.module / 'catalogue' / app
        if candidate:
            require(not app_dir.exists(), 'Le candidat est déjà dans le catalogue.')
            app_dir.mkdir()
            architecture = 'arm64' if platform.machine() == 'aarch64' else platform.machine()
            manifest = fixture_dir / f'application.{architecture}.json'
            if not manifest.is_file():
                manifest = fixture_dir / 'application.json'
            shutil.copyfile(manifest, app_dir / 'application.json')
            shutil.copyfile(fixture_dir / 'adapter.py', app_dir / 'adapter.py')
            if (fixture_dir / 'support').is_dir():
                shutil.copytree(fixture_dir / 'support', app_dir / 'support')
        self.manifest = json.loads((app_dir / 'application.json').read_text())
        self.transcripts = []
        self.arguments = set()
        self.secrets = set()
        self.last_run = None
        self.counter = 0
        self.fault_ready = WORK / 'fault-ready'
        self.fault_done = WORK / 'fault-done'
        with Path('/etc/hosts').open('a') as hosts:
            hosts.write(f'\n127.0.0.1 {self.host}\n')

    def operation(self, action, *, fails=False, damage=None, reason='La version précédente a été restaurée.', **values):
        self.counter += 1
        print(f'{self.app} · {action} ({self.counter})', flush=True)
        request = WORK / f'request-{self.counter}.json'
        result = WORK / f'result-{self.counter}.json'
        json_write(request, dict(application=self.app, action=action, **values))
        self.secrets.update(setting_secrets(self.manifest['fields'], values.get('settings', {})))
        self.remember_state_secrets()
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(
                shell, 'ansible-playbook', '-i', 'localhost,', '-c', 'local',
                '-e', f'applications_request={request}', '-e', f'applications_result={result}',
                str(self.module / 'applications.yml'), check=False,
            )
            while not future.done():
                self.arguments.update(shell('ps', '-ww', '-eo', 'args').stdout.splitlines())
                if damage is not None and self.fault_ready.exists():
                    try:
                        damage(self)
                    finally:
                        self.fault_done.touch()
                    damage = None
                time.sleep(0.15)
            run = future.result()
        self.last_run = run
        self.transcripts.append(run.stdout + run.stderr)
        self.remember_state_secrets()
        if (run.returncode != 0) != fails:
            raise AssertionError(f'Ansible a renvoyé {run.returncode} durant {action}.')
        if fails:
            require(damage is None, 'La panne est survenue avant la corruption des données de recette.')
            require(not result.exists(), 'Un échec a produit un résultat de succès.')
            require(reason in run.stdout, 'La raison attendue de l’échec est absente.')
            journal = ROOT / f'{self.app}.failure.log'
            require(str(journal) in run.stdout, 'Le journal technique est absent de la sortie Ansible.')
            info = journal.stat()
            require(stat.S_IMODE(info.st_mode) == 0o600 and info.st_uid == 0, 'Le journal technique n’est pas privé.')
            return None
        require(stat.S_IMODE(result.stat().st_mode) == 0o600, 'Le résultat est accessible à un autre compte.')
        outcome = json.loads(result.read_text())
        if 'access' in outcome:
            self.secrets.add(outcome['access']['password'])
        return outcome

    def remember_state_secrets(self):
        state = self.instance / 'state.json'
        if state.exists():
            self.secrets.update(state_secrets(self.manifest['fields'], json.loads(state.read_text())))

    def failure_output(self, error):
        details = [str(error)]
        if self.last_run is not None:
            output = self.last_run.stdout + '\n' + self.last_run.stderr
            stages = re.findall(r'\bPXE_APPLICATION_STEP ([a-z]+ [a-z_]+)\b', self.last_run.stdout)
            details.extend([f"Étapes Ansible : {', '.join(stages) or 'aucune'}.",
                            'Fin de la sortie Ansible :', '\n'.join(output.splitlines()[-60:])])
            journal = ROOT / f'{self.app}.failure.log'
            if str(journal) in output and journal.is_file():
                details.extend(['Journal technique de la cible :', journal.read_text()])
        details.extend(['Journaux des conteneurs du projet :', project_logs(self.project)])
        return redact('\n'.join(details), self.secrets)

    def browser(self):
        session = requests.Session()
        session.trust_env = False
        session.verify = str(CA)
        return session

    def signin(self, access, *, valid=True):
        if 'signin' in self.hooks:
            self.hooks['signin'](self, access, valid=valid)
            return
        with self.browser() as session:
            if self.app == 'nextcloud':
                response = session.request('PROPFIND', self.url + '/remote.php/dav/files/' + access['login'] + '/',
                                           headers={'Depth': '0'}, auth=(access['login'], access['password']), timeout=15)
                require(response.status_code == (207 if valid else 401), f'Connexion DAV : {response.status_code}.')
                return
            user_field = 'username' if self.app == 'dolibarr' else 'user[email]'
            password_field = 'password' if self.app == 'dolibarr' else 'user[password]'
            page = session.get(self.url + self.login_path, timeout=15)
            forms = Forms()
            forms.feed(page.text)
            action, inputs = next((form for form in forms.forms if password_field in form[1]), ('', {}))
            require(bool(inputs), 'Le formulaire de connexion est introuvable.')
            inputs.update({user_field: access['login'], password_field: access['password']})
            session.post(urljoin(page.url, action), data=inputs,
                         headers={'Origin': self.url, 'Referer': page.url}, timeout=15)
            if self.app == 'docuseal':
                response = session.get(self.url + '/settings/users', allow_redirects=False, timeout=15)
                if valid:
                    forms = Forms()
                    forms.feed(response.text)
                    require(response.status_code == 200 and not any(password_field in data for _, data in forms.forms),
                            'Le compte DocuSeal ne peut pas accéder à la gestion des utilisateurs.')
                else:
                    require(response.status_code == 302 and urlsplit(response.headers.get('Location', '')).path == '/sign_in',
                            'DocuSeal ne redirige pas vers la connexion après un mot de passe invalide.')
                return
            private = '/user/card.php?id=1'
            response = session.get(self.url + private, timeout=15)
            forms = Forms()
            forms.feed(response.text)
            still_login = any(password_field in data for _, data in forms.forms)
            require((response.ok and not still_login and urlsplit(response.url).path != '/sign_in') == valid,
                    'Le résultat de la connexion ne correspond pas au mot de passe présenté.')

    def endpoints(self):
        if 'endpoints' in self.hooks:
            self.hooks['endpoints'](self)
            return
        with self.browser() as session:
            response = session.get(self.url + self.login_path, timeout=15)
            require(response.ok, 'La page de connexion ne répond pas.')
            if self.app == 'docuseal':
                for path in ('/setup', '/setup.json', '/setup/'):
                    require(session.get(self.url + path, timeout=10).status_code == 404, 'DocuSeal expose /setup.')
                require(session.post(self.url + '/setup', timeout=10).status_code == 404, 'DocuSeal accepte POST /setup.')
            if self.app == 'dolibarr':
                for path in ('/install', '/install/index.php', '/install/upgrade.php'):
                    require(session.get(self.url + path, timeout=10).status_code == 404, 'Dolibarr expose son installateur.')

    def compose(self, *args, data=None, check=True):
        return shell(*self.compose_command, '-p', self.project, '-f', str(self.instance / 'compose.json'),
                     *args, data=data, check=check, timeout=30).stdout

    def sql(self, sql):
        command = ('sh', '-ec', 'MYSQL_PWD="$MARIADB_ROOT_PASSWORD" exec mariadb -N app') if self.app == 'dolibarr' else (
            'psql', '-U', 'app', '-d', 'app', '-v', 'ON_ERROR_STOP=1', '-At', '-q'
        )
        return self.compose('exec', '-T', 'db', *command, data=sql).strip()

    def fixture(self):
        if 'fixture' in self.hooks:
            self.hooks['fixture'](self)
            return
        path = self.instance / FILES[self.app] / 'pxe-tools-ci.txt'
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('fichier avant la mise à jour')
        self.sql("CREATE TABLE pxe_tools_ci (value varchar(40)); INSERT INTO pxe_tools_ci VALUES ('base avant la mise a jour');")

    def verify_fixture(self):
        if 'verify_fixture' in self.hooks:
            self.hooks['verify_fixture'](self)
            return
        path = self.instance / FILES[self.app] / 'pxe-tools-ci.txt'
        require(path.read_text() == 'fichier avant la mise à jour', 'Les données du fichier ont changé.')
        require(self.sql('SELECT value FROM pxe_tools_ci;') == 'base avant la mise a jour', 'La base a changé.')

    def check_secrets(self):
        logs = ''.join(self.transcripts) + self.compose('logs', check=False)
        args = '\n'.join(self.arguments)
        for secret in self.secrets:
            require(secret not in logs, 'Un secret apparaît dans un journal.')
            require(secret not in args, 'Un secret apparaît dans les arguments d’un processus.')

    def fail_control(self):
        script = self.module / 'common/manage.py'
        original = script.read_text()
        anchor = '        self.edge.verify(self.route, self.state'
        require(original.count(anchor) == 1, 'Point de contrôle introuvable.')
        fault = f"""        if upgrade:
            import time
            self.progress('controle', 'en_cours')
            Path({str(self.fault_ready)!r}).touch()
            until = time.monotonic() + 35
            while not Path({str(self.fault_done)!r}).exists():
                if time.monotonic() >= until:
                    raise Refusal('La recette ne répond pas.')
                time.sleep(0.1)
            raise subprocess.CalledProcessError(23, ['controle-de-recette'])
"""
        script.write_text(original.replace(anchor, fault + anchor))
        try:
            self.operation('update', fails=True, damage=self.hooks.get('damage_fixture', Lifecycle.damage_fixture))
            journal = (ROOT / f'{self.app}.failure.log').read_text()
            require('Code de retour : 23' in journal, 'Le journal technique a perdu le code de la commande.')
            for secret in self.secrets:
                require(secret not in journal, 'Un secret apparaît dans le journal technique.')
        finally:
            script.write_text(original)
            self.fault_ready.unlink(missing_ok=True)
            self.fault_done.unlink(missing_ok=True)

    def damage_fixture(self):
        self.sql("UPDATE pxe_tools_ci SET value = 'migration invalide';")
        (self.instance / FILES[self.app] / 'pxe-tools-ci.txt').write_text('fichier invalide')

    def check_network_and_reboot(self):
        for container in self.compose('ps', '-q').splitlines():
            inspected = json.loads(shell('docker', 'inspect', container).stdout)[0]
            bindings = inspected['HostConfig']['PortBindings']
            require(not bindings, 'Un service d’application publie un port.')
            require(inspected['HostConfig']['RestartPolicy']['Name'] == 'unless-stopped', 'Redémarrage Docker absent.')
        require(shell('systemctl', 'is-enabled', 'docker.service').stdout.strip() == 'enabled',
                'Le démarrage des conteneurs n’est pas activé.')
        shell('systemctl', 'restart', 'docker.service')
        for _ in range(45):
            try:
                with self.browser() as session:
                    if session.get(self.url + self.login_path, timeout=4).status_code == 200:
                        break
            except requests.RequestException:
                pass
            time.sleep(2)
        else:
            raise AssertionError('La façade ne répond pas après redémarrage de Docker.')
        self.endpoints()

    def return_to(self, version, backup):
        floor = self.manifest.get('releases', {}).get(self.manifest['version'], {}).get('data_compatible_from')
        kept = floor is not None and tuple(map(int, floor.split('.'))) <= tuple(map(int, version.split('.')))
        outcome = self.operation('rollback', version=version) if kept else self.operation('restore', backup=backup)
        require(outcome['version'] == version, 'Le retour choisi n’a pas remis la version demandée.')
        require(Path(outcome['replaced_backup']).is_file(), 'L’état quitté par le retour n’a pas été copié.')

    def refuse_reset(self, access):
        self.operation('reset-access', fails=True, reason=self.reset_refusal)
        self.signin(access)
        self.signin(dict(access, password=access['password'] + 'x'), valid=False)

    def lifecycle(self):
        supplied = {'hostname': self.host, 'admin_name': ACCOUNT_NAME, 'admin_email': 'tester@example.test',
                    'admin_login': 'tester', 'company': 'Entreprise de qualification', 'quota_gib': 2,
                    'modules': ['Societe', 'Propale', 'Facture', 'Stock']}
        supplied.update(self.hooks.get('SETTINGS', {}))
        values = {field['name']: supplied[field['name']] for field in self.manifest['fields'] if field['name'] in supplied}
        old_version = self.manifest['previous_version']
        initial = self.operation('install', version=old_version, settings=values, facade=FACADE)
        require(initial['version'] == old_version and initial['address'] == self.url, 'Résultat initial incorrect.')
        self.endpoints()
        self.signin(initial['access'])
        if self.app == 'dolibarr':
            self.signin({'login': 'admin', 'password': 'admin'}, valid=False)
        before = (self.instance / 'state.json').read_bytes(), self.compose('ps', '-q')
        repeated = self.operation('install', version=old_version, settings=values, facade=FACADE)
        require(not repeated['changed'] and 'access' not in repeated, 'La relance a modifié l’accès.')
        require(before == ((self.instance / 'state.json').read_bytes(), self.compose('ps', '-q')), 'La relance a recréé un service.')
        access = initial['access']
        if self.reset_refusal is None:
            access = self.operation('reset-access')['access']
            require(access['password'] != initial['access']['password'], 'Le mot de passe n’a pas changé.')
            self.signin(access)
            self.signin(initial['access'], valid=False)
        else:
            self.refuse_reset(access)
        self.fixture()
        backup = WORK / 'previous.tar'
        self.operation('backup', backup=str(backup))
        require(stat.S_IMODE(backup.stat().st_mode) == 0o600, 'La sauvegarde n’est pas privée.')
        self.hooks.get('damage_fixture', Lifecycle.damage_fixture)(self)
        restored = self.operation('restore', backup=str(backup))
        require(restored['version'] == old_version, 'La restauration locale a changé de version.')
        self.verify_fixture()
        self.fail_control()
        require(json.loads((self.instance / 'state.json').read_text())['version'] == old_version, 'L’image précédente manque.')
        self.verify_fixture()
        self.signin(access)
        latest = self.operation('update')
        require(latest['version'] == self.manifest['version'], 'Mise à jour incomplète.')
        self.verify_fixture()
        self.compose('stop', 'web')
        recovered = self.operation('recover')
        require(recovered['version'] == latest['version'], 'La remise en service a changé de version.')
        self.signin(access)
        self.return_to(old_version, latest['replaced_backup'])
        self.verify_fixture()
        self.signin(access)
        self.endpoints()
        self.operation('update')
        self.verify_fixture()
        if 'after_update' in self.hooks:
            access = self.hooks['after_update'](self, access)
        self.signin(access)
        if self.reset_refusal is not None:
            self.refuse_reset(access)
        self.endpoints()
        self.check_secrets()
        EXPORT.mkdir()
        self.operation('backup', backup=str(EXPORT / 'backup.tar'))
        json_write(EXPORT / 'access.json', access)
        self.operation('remove')
        require(self.instance.is_dir() and not self.compose('ps', '-q'), 'Le retrait simple a perdu les données ou laissé un service actif.')
        routes = json.loads((ROOT / 'caddy/routes.json').read_text())
        require(self.app not in routes, 'La façade présente encore une application retirée.')
        reactivated = self.operation('install', settings=values, facade=FACADE)
        require('access' not in reactivated and self.instance.is_dir(), 'La reprise a remplacé le compte existant.')
        self.verify_fixture()
        self.signin(access)
        self.operation('remove', purge=True)
        require(not self.instance.exists() and (EXPORT / 'backup.tar').exists(), 'Le retrait avec purge est incorrect.')
        self.check_secrets()

    def restore(self):
        require(not self.instance.exists(), 'Le serveur de restauration doit être neuf.')
        access = json.loads((EXPORT / 'access.json').read_text())
        self.secrets.add(access['password'])
        result = self.operation('restore', backup=str(EXPORT / 'backup.tar'), facade=FACADE)
        require(result['version'] == self.manifest['version'] and result['address'] == self.url, 'Restauration incomplète.')
        self.verify_fixture()
        self.signin(access)
        self.endpoints()
        self.check_network_and_reboot()
        self.verify_fixture()
        self.signin(access)
        self.check_secrets()


if __name__ == '__main__':
    os.umask(0o077)
    WORK.mkdir(exist_ok=True)
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('phase', choices=('lifecycle', 'restore'))
    parser.add_argument('application')
    parser.add_argument('--candidate', action='store_true')
    args = parser.parse_args()
    scenario = Lifecycle(args.application, candidate=args.candidate)
    try:
        getattr(scenario, args.phase)()
    except Exception as error:
        raise SystemExit(scenario.failure_output(error)) from None
