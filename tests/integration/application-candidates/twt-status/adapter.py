# SPDX-License-Identifier: AGPL-3.0-only
import json
import os
import tempfile
from pathlib import Path

from runtime import Refusal, save, service, wait_for

PORT = 8787
LOGIN_PATH = '/app/sign-in'
DENY = r'^/setup(?:[/.]|$)'
STEPWISE = False
APP_DIR = '/var/lib/twt-status'
BINARY = '/usr/local/bin/twt-status'
UID = 65532
VERSIONS_WITHOUT_LOCAL_RESET = {'1.4.0', '1.5.0'}


def validate(values):
    if len(values['admin_email']) > 254:
        raise Refusal('Renseignez une adresse e-mail de 254 caractères au maximum.')


def services(app):
    config = app.path / 'support/settings.json'
    save(config, {
        'listen': f'0.0.0.0:{PORT}',
        'data_dir': APP_DIR,
        'public_url': app.url,
        'secret_key_file': f'{APP_DIR}/instance.key',
        'mode': 'self-hosted',
    })
    config.chmod(0o644)
    return {'web': service(app.state['images']['web'], [
        f'./data/twt-status:{APP_DIR}', './support:/etc/twt-status:ro',
    ], {'TWT_STATUS_UPDATE_CHECK': '0'}, read_only=True, cap_drop=['ALL'],
        security_opt=['no-new-privileges:true'],
        sysctls={'net.ipv4.ping_group_range': f'{UID} {UID}'})}


def password_command(app, command, password):
    with tempfile.TemporaryDirectory(dir=app.path) as temporary:
        secret = Path(temporary) / 'password'
        secret.write_text(password, encoding='utf-8')
        secret.chmod(0o600)
        os.chown(secret, UID, UID)
        app.command('run', '--rm', '--no-deps', '-T',
                    '--volume', f'{secret}:/operator-password:ro,z', 'web',
                    command, '--email', app.login, '--password-file', '/operator-password')


def start(app, first_password, upgrade):
    if first_password:
        data = app.path / 'data/twt-status'
        data.chmod(0o700)
        os.chown(data, UID, UID)
        password_command(app, 'create-admin', first_password)
    app.command('up', '-d', 'web')

    def ready():
        code, body = app.http('/healthz')
        return code == 200 and json.loads(body).get('database') == 'ok'

    wait_for(ready, 90, 'TWT Status ne confirme pas que sa base répond.')
    if app.cli('web', BINARY, '--version').strip() != app.state['version']:
        raise Refusal('TWT Status n’annonce pas la version attendue.')


def reset(app, password):
    if app.state['version'] in VERSIONS_WITHOUT_LOCAL_RESET:
        raise Refusal('Cette version de TWT Status réinitialise les mots de passe par son formulaire de récupération.')
    password_command(app, 'reset-admin-password', password)
