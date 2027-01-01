# SPDX-License-Identifier: AGPL-3.0-only
import hmac
import json
import os

from runtime import healthcheck, run, service, wait_for

PORT = 80
LOGIN_PATH = '/wp-login.php'
DENY = '(?i)^/+wp-admin/+(install|setup-config|upgrade)[.]php([/.;]|$)'
STEPWISE = True


def validate(values):
    pass


def services(app):
    wordpress_config = {
        'WORDPRESS_DB_HOST': 'db',
        'WORDPRESS_DB_USER': 'app',
        'WORDPRESS_DB_NAME': 'app',
        'WORDPRESS_DB_PASSWORD': app.state['db_password'],
        'TWT_WORDPRESS_URL': app.url,
    }
    for purpose in ('AUTH', 'SECURE_AUTH', 'LOGGED_IN', 'NONCE'):
        for suffix in ('KEY', 'SALT'):
            label = f'WORDPRESS_{purpose}_{suffix}'
            wordpress_config[label] = hmac.digest(app.state['app_key'].encode(), label.encode(), 'sha256').hex()
    return {
        'db': service(app.state['images']['db'], ['./data/db:/var/lib/mysql'], {
            'MARIADB_DATABASE': 'app', 'MARIADB_USER': 'app',
            'MARIADB_PASSWORD': app.state['db_password'], 'MARIADB_ROOT_PASSWORD': app.state['app_key'],
        }, healthcheck=healthcheck('healthcheck.sh', '--connect', '--innodb_initialized')),
        'web': service(app.state['images']['web'], [
            './data/content:/usr/src/wordpress/wp-content',
            './support:/var/pxe-tools-support:ro',
            './support/config.php:/usr/src/wordpress/wp-config.php:ro',
            './support/apache.conf:/etc/apache2/sites-enabled/000-default.conf:ro',
        ], wordpress_config, working_dir='/usr/src/wordpress', read_only=True, tmpfs=[
            '/tmp:mode=1777', '/run/apache2', '/var/lock/apache2', '/var/www/html',
            '/var/lib/php/sessions:mode=1733',
        ]),
    }


def account(app, action, password=None, *, one_shot=False):
    data = json.dumps({
        'action': action,
        'login': app.login,
        'password': password,
        'email': app.values['admin_email'],
        'title': app.values['site_title'],
        'version': app.state['version'],
    })
    arguments = ('--user', 'www-data', 'web', 'php', '/var/pxe-tools-support/account.php')
    if one_shot:
        app.command('run', '--rm', '-T', '--no-deps', *arguments, data=data)
    else:
        app.cli(*arguments, data=data)


def start(app, first_password, upgrade):
    if first_password:
        content = app.path / 'data/content'
        os.chown(content, 33, 33)
        run(['docker', 'run', '--rm', '--network', 'none', '--user', '33:33',
             '--volume', f'{content}:/var/lib/wordpress-content:z', '--entrypoint', 'sh',
             app.state['images']['web'], '-ec',
             'cp -R /usr/src/wordpress/wp-content/. /var/lib/wordpress-content/'], timeout=1200)
        account(app, 'install', first_password, one_shot=True)
    if upgrade:
        account(app, 'upgrade', one_shot=True)
    app.command('up', '-d', 'web')
    wait_for(lambda: app.http(LOGIN_PATH)[0] == 200, 120, 'WordPress ne répond pas sur son réseau privé.')
    account(app, 'check')


def reset(app, password):
    account(app, 'reset', password)
