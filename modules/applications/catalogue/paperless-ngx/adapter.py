# SPDX-License-Identifier: AGPL-3.0-only
import json

from runtime import Refusal, healthcheck, postgres, service, wait_for

PORT = 8000
LOGIN_PATH = '/accounts/login/'
DENY = r'(?i)^/+(?:accounts/signup|api/auth/headless/(?:browser|app)/v1/auth/signup)(?:[/.;]|$)'
STEPWISE = True


def validate(values):
    if values['admin_login'].casefold() in {'consumer', 'anonymoususer'}:
        raise Refusal('Choisissez un identifiant différent des comptes techniques de Paperless-ngx.')
    if len(values['admin_name']) > 150 or len(values['admin_email']) > 254:
        raise Refusal('Raccourcissez le nom ou l’adresse e-mail du compte Paperless-ngx.')


def services(app):
    images = app.state['images']
    volumes = [f'./data/{directory}:/usr/src/paperless/{directory}'
               for directory in ('data', 'media', 'consume', 'export')]
    return {
        'db': postgres(app, 18),
        'cache': service(images['cache'], ['./data/cache:/data'],
                         command=['valkey-server', '--appendonly', 'yes'],
                         healthcheck=healthcheck('valkey-cli', 'ping')),
        'web': service(images['web'], [*volumes, './support:/var/pxe-tools-support:ro'], {
            'PAPERLESS_ACCOUNT_ALLOW_SIGNUPS': 'false',
            'PAPERLESS_SOCIALACCOUNT_ALLOW_SIGNUPS': 'false',
            'PAPERLESS_COOKIE_SECURE': 'true',
            'PAPERLESS_DBPASS': app.state['db_password'],
            'PAPERLESS_DBENGINE': 'postgresql',
            'PAPERLESS_DBHOST': 'db',
            'PAPERLESS_DBNAME': 'app',
            'PAPERLESS_DBUSER': 'app',
            'PAPERLESS_PROXY_SSL_HEADER': '["HTTP_X_FORWARDED_PROTO", "https"]',
            'PAPERLESS_REDIS': 'redis://cache:6379/0',
            'PAPERLESS_SECRET_KEY': app.state['app_key'],
            'PAPERLESS_URL': app.url,
        }, stop_grace_period='60s'),
    }


def account(app, action, password=None):
    data = json.dumps({
        'action': action, 'login': app.login, 'password': password, 'version': app.state['version'],
        'name': app.values['admin_name'], 'email': app.values['admin_email'],
    })
    app.cli('web', 's6-setuidgid', 'paperless', 'python3', 'manage.py', 'shell', '-c',
            "exec(compile(open('/var/pxe-tools-support/account.py', 'rb').read(), 'account.py', 'exec'))", data=data)


def start(app, first_password, upgrade):
    app.command('up', '-d', 'web')
    wait_for(lambda: app.http(LOGIN_PATH)[0] == 200, 150,
             'Paperless-ngx ne répond pas sur son réseau privé après ses migrations.')
    account(app, 'bootstrap' if first_password else 'check', first_password)


def reset(app, password):
    account(app, 'reset', password)
