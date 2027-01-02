# SPDX-License-Identifier: AGPL-3.0-only
import fcntl
import importlib.util
import json
import os
import platform
import re
import secrets
import shutil
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from edge import Edge
from runtime import (NETWORK, PROJECT, Refusal, archive, compose, extract, facade,
                     private_json, project_logs, redact, request, run, save, settings, start_services,
                     state_secrets, write)

ROOT = Path('/var/lib/pxe-tools-applications')
CATALOGUE = Path(__file__).resolve().parents[1] / 'catalogue'
ARCHITECTURES = {'x86_64': 'amd64', 'aarch64': 'arm64'}
ACTION_FIELDS = {
    'install': {'settings', 'facade', 'version'},
    'update': {'version'},
    'rollback': {'version'},
    'recover': set(),
    'backup': {'backup'},
    'restore': {'backup', 'facade'},
    'reset-access': set(),
    'remove': {'purge'},
}


def password():
    return secrets.token_urlsafe(36) + 'aA9!'


def version_order(version):
    release, marker, prerelease = version.partition('-')
    parts = tuple((0, int(part)) if part.isdigit() else (1, part) for part in prerelease.split('.'))
    return tuple(map(int, release.split('.'))), not marker, parts


def select_version(manifest, target, previous=None, stepwise=False):
    if target is None:
        target = manifest['version']
    if not isinstance(target, str) or target not in manifest['images']['web']:
        raise Refusal('Choisissez une version du catalogue.')
    if previous is not None:
        old, new = version_order(previous), version_order(target)
        if new < old or (stepwise and new[0][0] > old[0][0] + 1):
            raise Refusal('Le passage à cette version est refusé.')
    return target


def read_request(path):
    payload = private_json(path)
    if not isinstance(payload, dict):
        raise Refusal('Le fichier de demande doit contenir un objet JSON.')
    action = payload.get('action')
    app_id = payload.get('application')
    if not isinstance(action, str) or action not in ACTION_FIELDS:
        raise Refusal('Choisissez une action du module.')
    if not isinstance(app_id, str) or not re.fullmatch(r'[a-z][a-z0-9-]{0,30}', app_id):
        raise Refusal('Indiquez un identifiant d’application du catalogue.')
    if not (CATALOGUE / app_id / 'application.json').is_file():
        raise Refusal('Choisissez une application du catalogue.')
    if payload.keys() - ACTION_FIELDS[action] - {'action', 'application'}:
        raise Refusal('La demande contient un champ inconnu.')
    if 'purge' in payload and type(payload['purge']) is not bool:
        raise Refusal('Indiquez explicitement true ou false pour purge.')
    if action in ('backup', 'restore'):
        backup = payload.get('backup')
        if not isinstance(backup, str) or not Path(backup).is_absolute():
            raise Refusal('Indiquez le chemin absolu de la sauvegarde sur la cible.')
        path = Path(backup)
        if path.is_symlink() or path.resolve().is_relative_to(ROOT / 'apps'):
            raise Refusal('Placez la sauvegarde en dehors des dossiers des applications.')
    return payload


class App:
    def __init__(self, app_id, progress):
        self.id = app_id
        self.report = progress
        self.step = None
        self.replaced_backup = None
        self.source = CATALOGUE / app_id
        self.path = ROOT / 'apps' / app_id
        self.record = self.path / 'state.json'
        self.pending = ROOT / f'{app_id}.pending.json'
        self.project = f'{PROJECT}-{app_id}'
        self.edge = Edge(ROOT)
        self.manifest = json.loads((self.source / 'application.json').read_text())
        spec = importlib.util.spec_from_file_location('adapter', self.source / 'adapter.py')
        self.adapter = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.adapter)
        self.state = private_json(self.record) if self.record.exists() else None
        self.secrets = state_secrets(self.manifest['fields'], self.state)
        self.failure_log = None

    def progress(self, step, status='ok'):
        # Pendant un retour, seule l’étape « retour » est annoncée : l’étape en échec reste lisible.
        if self.step != 'retour' or step == 'retour':
            self.step = step
            self.report(step, status)

    def new_password(self):
        value = password()
        self.secrets.add(value)
        return value

    def diagnose(self, error):
        if self.failure_log is not None:
            return
        self.secrets.update(state_secrets(self.manifest['fields'], self.state))
        detail = f'{type(error).__name__} : {error}'
        if isinstance(error, subprocess.CalledProcessError):
            output = '\n'.join((error.stdout or '', error.stderr or ''))
            tail = '\n'.join(output.split('\n')[-30:])
            detail = f'Commande : {json.dumps(error.cmd, ensure_ascii=False)}\nCode de retour : {error.returncode}\n{tail}'
        path = ROOT / f'{self.id}.failure.log'
        try:
            write(path, redact(f'{detail}\n\n{project_logs(self.project)}\n', self.secrets))
            self.failure_log = path
        except (OSError, UnicodeError):
            pass

    @property
    def values(self):
        return self.state['settings']

    @property
    def url(self):
        return 'https://' + self.values['hostname']

    @property
    def login(self):
        if 'admin_login' in self.values:
            return self.values['admin_login']
        return self.values['admin_email']

    @property
    def route(self):
        return {'hostname': self.values['hostname'], 'port': self.adapter.PORT, 'deny': self.adapter.DENY}

    def command(self, *args, **kwargs):
        result = compose(self.path, self.project, *args, **kwargs)
        if args[:1] == ('up',) and 'web' in args:
            self.progress('application', 'demarree')
        return result

    def cli(self, *args, data=None):
        return self.command('exec', '-T', *args, data=data).stdout

    def http(self, path):
        container = self.command('ps', '-q', 'web').stdout.strip()
        address = run(['docker', 'inspect', '-f',
                       '{{(index .NetworkSettings.Networks "' + self.project + '_default").IPAddress}}',
                       container], check=False).stdout.strip()
        if not address:
            raise OSError('Service indisponible')
        return request(address, self.adapter.PORT, self.values['hostname'], path)

    def images(self, version):
        return dict(self.manifest['images'], web=self.manifest['images']['web'][version])

    def configure(self):
        self.path.mkdir(exist_ok=True)
        (self.path / 'data').mkdir(exist_ok=True)
        (self.path / 'support').mkdir(exist_ok=True)
        (self.path / 'support').chmod(0o755)
        for source in (self.source / 'support').glob('*'):
            shutil.copyfile(source, self.path / 'support' / source.name)
            (self.path / 'support' / source.name).chmod(0o644)
        services = self.adapter.services(self)
        for definition in services.values():
            for volume in definition['volumes']:
                source, destination, *_ = volume.split(':')
                if source.startswith('./data/'):
                    directory = self.path / source
                    postgres_parent = destination == '/var/lib/postgresql' and not directory.exists()
                    directory.mkdir(parents=True, exist_ok=not postgres_parent)
                    if postgres_parent:
                        directory.chmod(0o755)
        services['web']['networks'] = {'default': {}, 'edge': {'aliases': [self.id]}}
        services['web']['depends_on'] = {
            unit: {'condition': 'service_healthy' if 'healthcheck' in definition else 'service_started'}
            for unit, definition in services.items() if unit != 'web'
        }
        save(self.path / 'compose.json', {
            'services': services,
            'networks': {'edge': {'external': True, 'name': NETWORK}},
        })
        save(self.record, self.state)

    def start(self, first_password=None, upgrade=False):
        self.edge.ensure(self.state['facade'], self.state['images']['caddy'])
        self.progress('base', 'en_cours')
        units = [unit for unit in ('db', 'cache') if unit in self.state['images']]
        if units:
            start_services(self.path, self.project, 95, *units)
        self.progress('base')
        self.progress('application', 'en_cours')
        self.adapter.start(self, first_password, upgrade)
        self.progress('application')

    def activate(self, first_password=None, upgrade=False):
        self.start(first_password, upgrade)
        self.edge.route(self.id, self.route)
        self.edge.verify(self.route, self.state['facade'], self.adapter.LOGIN_PATH, self.progress)
        self.state['active'] = True
        save(self.record, self.state)

    def stop(self):
        if (self.path / 'compose.json').is_file():
            self.command('down', '--timeout', '60', '--remove-orphans')

    def snapshot(self, destination, restart):
        if destination.exists():
            raise Refusal('Choisissez un nouveau fichier de sauvegarde.')
        default_data_service = 'db' if 'db' in self.state['images'] else 'web'
        data_service = getattr(self.adapter, 'DATA_SERVICE', default_data_service)
        data_container = self.command('ps', '-aq', data_service).stdout.strip()
        if self.state['active'] and not data_container:
            raise Refusal('Le service qui héberge la base est introuvable.')
        try:
            self.command('stop', '--timeout', '60', 'web', timeout=75)
            self.command('stop', '--timeout', '60', timeout=150)
            if data_container and run(['docker', 'inspect', '-f', '{{.State.ExitCode}}', data_container]).stdout.strip() != '0':
                raise Refusal('La base doit s’arrêter proprement avant la sauvegarde.')
            archive(self.path, destination)
            self.progress('base', 'sauvegardee')
            self.progress('application', 'sauvegardee')
        except Exception as error:
            self.diagnose(error)
            self.progress(self.step or 'machine', 'echec')
            if restart and self.state['active']:
                self.resume()
            raise
        if restart and self.state['active']:
            self.activate()

    def resume(self):
        self.progress('retour', 'en_cours')
        try:
            self.activate()
        except Exception:
            self.progress('retour', 'echec')
            raise
        self.progress('retour')

    def before_replace(self):
        rollback = None
        if self.state is not None:
            backups = ROOT / 'backups'
            rollback = backups / f'{self.id}-{secrets.token_hex(8)}.tar'
            try:
                self.snapshot(rollback, restart=False)
            except Exception:
                if self.state['active']:
                    self.resume()
                raise
        self.replaced_backup = str(rollback) if rollback else None
        save(self.pending, {'backup': self.replaced_backup})

    def recover(self):
        pending = private_json(self.pending)
        with tempfile.TemporaryDirectory(dir=self.path.parent) as temp:
            restored = Path(temp)
            if pending['backup']:
                extract(pending['backup'], restored)
            self.edge.route(self.id, None)
            self.stop()
            if self.path.is_dir():
                shutil.rmtree(self.path)
            self.state = None
            if pending['backup']:
                restored.rename(self.path)
                self.state = private_json(self.record)
                if self.state['active']:
                    self.activate()
        self.pending.unlink()

    def abandon(self):
        if self.step != 'retour':
            self.progress(self.step or 'machine', 'echec')
        self.progress('retour', 'en_cours')
        try:
            self.recover()
        except Exception as error:
            self.diagnose(error)
            self.progress('retour', 'echec')
            raise Refusal('La reprise a échoué. Les données de retour arrière sont conservées.') from None
        self.progress('retour')

    def install(self, payload):
        values = None
        if self.state is None or 'settings' in payload:
            values = settings(self.manifest['fields'], payload.get('settings', {}))
            self.adapter.validate(values)
        if self.state is not None:
            if values is not None and values != self.values:
                raise Refusal('Réutilisez les réglages de l’application déjà installée.')
            if 'facade' in payload and facade(payload['facade']) != self.state['facade']:
                raise Refusal('Réutilisez le réglage de la façade de cette application.')
            self.edge.check(self.id, self.values['hostname'], self.state['facade'])
            self.activate()
            return None
        config = facade(payload.get('facade'))
        self.edge.check(self.id, values['hostname'], config)
        version = select_version(self.manifest, payload.get('version'))
        self.before_replace()
        self.state = {
            'id': self.id, 'version': version, 'images': self.images(version),
            'settings': values, 'facade': config, 'db_password': password(),
            'app_key': secrets.token_hex(64), 'active': False,
        }
        first_password = self.new_password()
        try:
            self.configure()
            self.activate(first_password)
        except Exception as error:
            self.diagnose(error)
            self.abandon()
            raise
        self.pending.unlink()
        return {'login': self.login, 'password': first_password}

    def update(self, payload):
        version = select_version(self.manifest, payload.get('version'), self.state['version'], self.adapter.STEPWISE)
        if version == self.state['version']:
            self.activate()
            return
        self.replace(version, self.images(version), upgrade=True)

    def rollback(self, payload):
        version = select_version(self.manifest, payload.get('version'))
        if version_order(version) >= version_order(self.state['version']):
            raise Refusal('Choisissez une version plus ancienne que celle installée.')
        # Les autres services gardent leur version : une base plus ancienne ne relit pas toujours les données.
        images = dict(self.state['images'], web=self.manifest['images']['web'][version])
        self.replace(version, images, upgrade=False)

    def replace(self, version, images, upgrade):
        self.edge.check(self.id, self.values['hostname'], self.state['facade'])
        self.before_replace()
        try:
            self.edge.route(self.id, None)
            self.state.update(version=version, images=images, active=False)
            self.configure()
            self.activate(upgrade=upgrade)
        except Exception as error:
            self.diagnose(error)
            self.abandon()
            raise Refusal('La mise à jour a échoué. La version précédente a été restaurée.' if upgrade else
                          'Le retour a échoué. La version en place a été restaurée.') from None
        self.pending.unlink()

    def restore(self, payload):
        if not Path(payload['backup']).is_file():
            raise Refusal('La sauvegarde demandée est introuvable sur le serveur.')
        with tempfile.TemporaryDirectory(dir=self.path.parent) as temp:
            restored = Path(temp)
            extract(payload['backup'], restored)
            candidate = private_json(restored / 'state.json')
            if candidate['id'] != self.id or not (restored / 'compose.json').is_file():
                raise Refusal('Cette sauvegarde ne correspond pas à l’application.')
            candidate['facade'] = facade(payload['facade']) if 'facade' in payload else candidate['facade']
            self.edge.check(self.id, candidate['settings']['hostname'], candidate['facade'])
            self.before_replace()
            try:
                self.edge.route(self.id, None)
                self.stop()
                if self.path.exists():
                    shutil.rmtree(self.path)
                restored.rename(self.path)
                self.state = candidate
                before_restore = getattr(self.adapter, 'before_restore', None)
                if before_restore is not None:
                    self.edge.ensure(self.state['facade'], self.state['images']['caddy'])
                    before_restore(self)
                self.activate()
            except Exception as error:
                self.diagnose(error)
                self.abandon()
                raise
            self.pending.unlink()

    def remove(self, purge):
        if self.state is None:
            self.progress('application', 'retiree')
            return
        self.edge.route(self.id, None)
        self.stop()
        if purge:
            shutil.rmtree(self.path)
            self.state = None
        else:
            self.state['active'] = False
            save(self.record, self.state)
        self.progress('application', 'retiree')

    def execute(self, payload):
        action = payload['action']
        if self.pending.exists():
            if action == 'recover':
                self.progress('retour', 'en_cours')
            self.recover()
            if action == 'recover':
                self.progress('retour')
            self.step = None
        elif action == 'recover' and self.state is not None:
            self.activate()
        if action in ('update', 'rollback', 'backup', 'reset-access', 'recover') and not (self.state and self.state['active']):
            raise Refusal('Installez d’abord l’application.')
        supported = self.manifest.get('architectures')
        if supported and action in ('install', 'update', 'restore') and ARCHITECTURES.get(platform.machine()) not in supported:
            raise Refusal(f"{self.manifest['name']} demande un serveur {' ou '.join(supported).upper()}.")
        result = {'changed': True}
        if action == 'install':
            result['changed'] = not (self.state and self.state['active'])
            access = self.install(payload)
            if access:
                result['access'] = access
        if action == 'update':
            result['changed'] = payload.get('version', self.manifest['version']) != self.state['version']
            self.update(payload)
        if action == 'rollback':
            self.rollback(payload)
        if action == 'recover':
            self.progress('controle')
        if action == 'backup':
            self.snapshot(Path(payload['backup']), restart=True)
            result['backup'] = payload['backup']
        if action == 'restore':
            self.restore(payload)
        if action == 'reset-access':
            fresh = self.new_password()
            self.adapter.reset(self, fresh)
            self.progress('application')
            result['access'] = {'login': self.login, 'password': fresh}
        if action == 'remove':
            result['changed'] = bool(self.state and (self.state['active'] or payload.get('purge')))
            self.remove(payload.get('purge', False))
        if self.replaced_backup:
            result['replaced_backup'] = self.replaced_backup
        result['address'] = self.url if self.state and self.state['active'] else None
        result['version'] = self.state['version'] if self.state else None
        return result


def main():
    os.umask(0o077)
    payload_file, result_file, progress_file = map(Path, sys.argv[1:])
    stage, failed = 'machine', False
    app = None

    def progress(step, status='ok'):
        nonlocal stage, failed
        stage, failed = step, failed or status == 'echec'
        print(json.dumps({'etape': step, 'etat': status, 'at': int(time.time())}), file=events, flush=True)

    with progress_file.open('x') as events:
        try:
            payload = read_request(payload_file)
            ROOT.mkdir(exist_ok=True)
            if ROOT.is_symlink() or stat.S_IMODE(ROOT.stat().st_mode) != 0o700 or ROOT.stat().st_uid != 0:
                raise Refusal('Le dossier du module doit appartenir à root et avoir les droits 0700.')
            (ROOT / 'apps').mkdir(exist_ok=True)
            with (ROOT / 'lock').open('a') as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                progress('machine')
                app = App(payload['application'], progress)
                try:
                    save(result_file, app.execute(payload))
                except Exception as error:
                    app.diagnose(error)
                    raise
        except Exception as error:
            if not failed:
                progress(stage, 'echec')
            print(error if isinstance(error, Refusal) else 'L’opération a échoué.')
            if app is not None and app.failure_log is not None:
                print(f'Journal technique sur la cible : {app.failure_log}')
            return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
