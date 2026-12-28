# SPDX-License-Identifier: AGPL-3.0-only
import json
import os

from runtime import Refusal, postgres, service, wait_for

PORT = 80
LOGIN_PATH = '/login'
DENY = None
STEPWISE = True


def validate(values):
    if bool(values['smtp_host']) != bool(values['smtp_from']):
        raise Refusal('Renseignez le serveur SMTP et l’adresse d’expédition ensemble.')
    if values['smtp_password'] and not (values['smtp_host'] and values['smtp_user']):
        raise Refusal('Renseignez aussi le serveur et l’identifiant SMTP.')


def services(app):
    variables = {
        'APACHE_DISABLE_REWRITE_IP': '1',
        'OVERWRITEPROTOCOL': 'https',
        'OVERWRITECLIURL': app.url,
    }
    values = app.values
    if values['smtp_host']:
        sender, domain = values['smtp_from'].rsplit('@', 1)
        variables.update(SMTP_HOST=values['smtp_host'], SMTP_PORT=values['smtp_port'],
                         SMTP_SECURE='tls', MAIL_FROM_ADDRESS=sender, MAIL_DOMAIN=domain)
        if values['smtp_user']:
            variables.update(SMTP_NAME=values['smtp_user'], SMTP_PASSWORD=values['smtp_password'] or '')
    return {
        'db': postgres(app, 17),
        'web': service(app.state['images']['web'], [
            './data/nextcloud:/var/www/html',
            './support:/var/pxe-tools-support:ro',
        ], variables),
    }


def occ(app, *args):
    return app.cli('-u', 'www-data', 'web', 'php', '/var/www/html/occ', *args)


def account(app, action, password, **options):
    app.cli('-u', 'www-data', 'web', 'php', '/var/pxe-tools-support/occ.php', action,
            data=json.dumps(dict(login=app.login, password=password, **options)))


def start(app, first_password, upgrade):
    if first_password:
        os.chown(app.path / 'data/nextcloud', 33, 33)
    app.command('up', '-d', 'web')

    def status():
        code, body = app.http('/status.php')
        return json.loads(body) if code == 200 else {}

    if first_password:
        wait_for(status, 150, 'Nextcloud ne répond pas sur son réseau privé.')
        account(app, 'install', first_password, db_password=app.state['db_password'])
        occ(app, 'config:system:set', 'trusted_domains', '1', '--value=' + app.values['hostname'])
        occ(app, 'config:system:set', 'default_language', '--value=' + app.values['language'])
        quota = f'{app.values["quota_gib"]} GB' if app.values['quota_gib'] else 'none'
        occ(app, 'config:app:set', 'files', 'default_quota', '--value=' + quota)
        account(app, 'profile', None, name=app.values['admin_name'], email=app.values['admin_email'], quota=quota)
        for extension in ('calendar', 'contacts'):
            if app.values[extension]:
                occ(app, 'app:install', extension)

    def ready():
        current = status()
        return (current.get('installed') and not current.get('maintenance') and not current.get('needsDbUpgrade')
                and current.get('versionstring') == app.state['version'])

    wait_for(ready, 180, 'Nextcloud ne confirme pas la version attendue et la fin de la migration.')


def reset(app, password):
    account(app, 'reset', password)
