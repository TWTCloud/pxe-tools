# SPDX-License-Identifier: AGPL-3.0-only
import json
from urllib.parse import quote
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from runtime import Refusal, postgres, service, wait_for

PORT = 3000
LOGIN_PATH = '/sign_in'
DENY = '(?i)^/+setup([/.;]|$)'
STEPWISE = False


def validate(values):
    try:
        ZoneInfo(values['timezone'])
    except (ValueError, ZoneInfoNotFoundError):
        raise Refusal('Indiquez un fuseau horaire IANA valide.') from None
    if bool(values['smtp_host']) != bool(values['smtp_from']):
        raise Refusal('Renseignez le serveur SMTP et l’adresse d’expédition ensemble.')
    if values['smtp_password'] and not (values['smtp_host'] and values['smtp_user']):
        raise Refusal('Renseignez aussi le serveur et l’identifiant SMTP.')


def services(app):
    values = app.values
    db_password = quote(app.state['db_password'], safe='')
    variables = {
        'DATABASE_URL': f'postgresql://app:{db_password}@db:5432/app',
        'SECRET_KEY_BASE': app.state['app_key'],
        'REDIS_URL': 'redis://cache:6379/0',
        'FORCE_SSL': 'true',
    }
    if values['smtp_host']:
        variables.update(SMTP_ADDRESS=values['smtp_host'], SMTP_PORT=values['smtp_port'], SMTP_FROM=values['smtp_from'])
        if values['smtp_user']:
            variables['SMTP_USERNAME'] = values['smtp_user']
        if values['smtp_password']:
            variables['SMTP_PASSWORD'] = values['smtp_password']
    return {
        'db': postgres(app, 18),
        'cache': service(app.state['images']['cache'], ['./data/cache:/data'],
                         command=['valkey-server', '--appendonly', 'yes']),
        'web': service(app.state['images']['web'], [
            './data/docuseal:/data/docuseal',
            './support:/var/pxe-tools-support:ro',
        ], variables),
    }


def account(app, action, password, running=True):
    command = ('bin/rails', 'runner', '/var/pxe-tools-support/account.rb')
    data = json.dumps({
        'action': action, 'password': password, 'email': app.login, 'url': app.url,
        'name': app.values['admin_name'], 'company': app.values['company'],
        'locale': 'fr-FR' if app.values['language'] == 'fr' else 'en-US',
        'timezone': app.values['timezone'],
    })
    if running:
        app.cli('-w', '/app', 'web', *command, data=data)
    else:
        app.command('run', '--rm', '-T', '--no-deps', '-w', '/app', 'web', *command, data=data)


def start(app, first_password, upgrade):
    if first_password or upgrade:
        app.command('run', '--rm', '-T', '--no-deps', '-w', '/app', 'web', 'bin/rails', 'db:prepare')
    if first_password:
        account(app, 'create', first_password, running=False)
    app.command('up', '-d', 'web')

    def ready():
        code, version = app.http('/version')
        return (code == 200 and version.decode().strip() == app.state['version']
                and app.http('/up')[0] == 200 and app.http(LOGIN_PATH)[0] == 200)

    wait_for(ready,
             120, 'DocuSeal ne confirme pas que la connexion est prête.')


def reset(app, password):
    account(app, 'reset', password)
