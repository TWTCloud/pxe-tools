# SPDX-License-Identifier: AGPL-3.0-only
import json
import os
import secrets

from runtime import healthcheck, service, wait_for, write

PORT = 80
LOGIN_PATH = '/'
DENY = '(?i)^/+install([/.;]|$)'
STEPWISE = False


def validate(values):
    pass


def services(app):
    values = app.values
    return {
        'db': service(app.state['images']['db'], ['./data/db:/var/lib/mysql'], {
            'MARIADB_DATABASE': 'app', 'MARIADB_USER': 'app',
            'MARIADB_PASSWORD': app.state['db_password'], 'MARIADB_ROOT_PASSWORD': app.state['app_key'],
        }, command=['--character-set-server=utf8mb4', '--collation-server=utf8mb4_unicode_ci'],
            healthcheck=healthcheck('mariadb-admin', '--host=127.0.0.1', '--silent', 'ping')),
        'web': service(app.state['images']['web'], [
            './data/documents:/var/www/documents',
            './data/custom:/var/www/html/custom',
            './data/conf:/var/www/html/conf',
            './support:/var/pxe-tools-support:ro',
            './support/lock-install.conf:/etc/apache2/conf-enabled/pxe-tools-lock-install.conf:ro',
        ], {
            'DOLI_DB_HOST': 'db', 'DOLI_DB_NAME': 'app', 'DOLI_DB_USER': 'app',
            'DOLI_DB_PASSWORD': app.state['db_password'], 'DOLI_URL_ROOT': app.url,
            'DOLI_INSTANCE_UNIQUE_ID': app.state['app_key'], 'DOLI_INSTALL_AUTO': '0',
            'DOLI_ADMIN_LOGIN': app.login,
            'DOLI_COMPANY_NAME': values['company'], 'DOLI_COMPANY_COUNTRYCODE': values['country'],
            'DOLI_ENABLE_MODULES': ','.join(values['modules']),
        }, entrypoint=['/bin/bash', '/var/pxe-tools-support/start.sh'], command=['apache2-foreground']),
    }


def database(app, action, password=None):
    data = json.dumps({
        'action': action, 'login': app.login, 'password': password, 'version': app.state['version'],
        'name': app.values['admin_name'], 'email': app.values['admin_email'],
        'language': 'fr_FR' if app.values['language'] == 'fr' else 'en_US',
    })
    app.cli('web', 'php', '/var/pxe-tools-support/account.php', data=data)


def start(app, first_password, upgrade):
    documents = app.path / 'data/documents'
    if first_password:
        for directory in ('conf', 'custom'):
            os.chown(app.path / 'data' / directory, 33, 33)
    if first_password or upgrade:
        initial = app.path / 'support/initial-password'
        if upgrade:
            (documents / 'install.lock').unlink(missing_ok=True)
        try:
            write(initial, first_password or secrets.token_urlsafe(36))
            app.command('run', '--rm', '-T', '--no-deps', '-e', 'DOLI_INSTALL_AUTO=1',
                        '-e', 'DOLI_ADMIN_PASSWORD_FILE=/var/pxe-tools-support/initial-password', 'web', 'true')
        finally:
            initial.unlink(missing_ok=True)

    app.command('up', '-d', 'web')
    wait_for(lambda: app.http(LOGIN_PATH)[0] == 200, 120, 'Dolibarr ne répond pas sur son réseau privé.')
    database(app, 'check')
    if first_password:
        database(app, 'profile', first_password)


def reset(app, password):
    database(app, 'reset', password)
