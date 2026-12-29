# SPDX-License-Identifier: AGPL-3.0-only
import json
import os

from runtime import Refusal, healthcheck, service, wait_for

PORT = 80
LOGIN_PATH = '/'
DENY = r'(?i)^/+(?:index[.]php/+)?install(?:[/.;]|$)'
STEPWISE = True


def validate(values):
    if values['admin_login'].lower() in {'glpi', 'normal', 'post-only', 'tech', 'glpi-system'}:
        raise Refusal('Choisissez un identifiant différent des comptes fournis par GLPI.')
    if len(values['admin_name']) > 255 or len(values['admin_email']) > 255:
        raise Refusal('Raccourcissez le nom ou l’adresse e-mail du compte GLPI.')


def services(app):
    return {
        'db': service(app.state['images']['db'], ['./data/db:/var/lib/mysql'], {
            'MARIADB_DATABASE': 'app', 'MARIADB_USER': 'app',
            'MARIADB_PASSWORD': app.state['db_password'], 'MARIADB_ROOT_PASSWORD': app.state['app_key'],
        }, command=['--character-set-server=utf8mb4', '--collation-server=utf8mb4_unicode_ci'],
            healthcheck=healthcheck('healthcheck.sh', '--connect', '--innodb_initialized')),
        'web': service(app.state['images']['web'], [
            './data/glpi:/var/glpi',
            './support:/var/pxe-tools-support:ro',
            './support/session.ini:/usr/local/etc/php/conf.d/zz-pxe-tools-session.ini:ro',
            './support/proxy-https.conf:/etc/apache2/conf-enabled/zz-pxe-tools-proxy-https.conf:ro',
        ], {'GLPI_SKIP_AUTOINSTALL': 'true', 'GLPI_SKIP_AUTOUPDATE': 'true'}),
    }


def account(app, action, password=None, *, one_off=False):
    data = json.dumps({
        'action': action, 'login': app.login, 'password': password, 'version': app.state['version'],
        'name': app.values['admin_name'], 'email': app.values['admin_email'],
        'language': 'fr_FR' if app.values['language'] == 'fr' else 'en_GB',
        'db_password': app.state['db_password'],
    })
    command = ('web', 'php', '/var/pxe-tools-support/account.php')
    if one_off:
        app.command('run', '--rm', '-T', '--no-deps', *command, data=data, timeout=300)
    else:
        app.cli(*command, data=data)


def start(app, first_password, upgrade):
    if first_password:
        os.chown(app.path / 'data/glpi', 33, 33)
        account(app, 'install', one_off=True)
        account(app, 'bootstrap', first_password, one_off=True)
    if upgrade:
        app.command('run', '--rm', '-T', '--no-deps', 'web', 'php', 'bin/console',
                    'database:update', '--no-interaction', '--quiet', timeout=300)
    app.command('up', '-d', 'web')
    wait_for(lambda: app.http(LOGIN_PATH)[0] == 200, 150, 'GLPI ne répond pas sur son réseau privé.')
    account(app, 'check')


def reset(app, password):
    account(app, 'reset', password)
