# SPDX-License-Identifier: AGPL-3.0-only
import json
import os
import re
import secrets

from runtime import Refusal, postgres, service, wait_for

PORT = 3000
LOGIN_PATH = '/user/login'
DENY = '(?i)^/+install([/.;]|$)'
STEPWISE = False
RESET_PREFIX = 'twt-deploy-reset-'
RESET_SCOPE = 'write:admin'


def validate(values):
    pass


def services(app):
    return {
        'db': postgres(app, 17),
        'web': service(app.state['images']['web'], [
            './data/gitea:/var/lib/gitea',
            './data/config:/etc/gitea',
        ], {
            'GITEA__database__DB_TYPE': 'postgres',
            'GITEA__database__HOST': 'db:5432',
            'GITEA__database__NAME': 'app',
            'GITEA__database__USER': 'app',
            'GITEA__database__PASSWD': app.state['db_password'],
            'GITEA__database__SSL_MODE': 'disable',
            'GITEA__security__INSTALL_LOCK': 'true',
            'GITEA__security__SECRET_KEY': app.state['app_key'],
            'GITEA__server__ROOT_URL': app.url + '/',
            'GITEA__server__DISABLE_SSH': 'true',
            'GITEA__service__DISABLE_REGISTRATION': 'true',
            'GITEA__repository__ROOT': '/var/lib/gitea/git/repositories',
        }),
    }


def create(app, password):
    command = ('web', 'gitea', 'admin', 'user', 'create', '--admin',
               '--username', app.login, '--email', app.values['admin_email'])
    if app.state['version'].startswith('29.'):
        app.cli(*command, '--password-file', '-', data=password + '\n')
        return
    # In 28.5, the CLI prints the password it has generated. Docker exec sends
    # stdout only to the caller. Discard it and keep a failure message generic.
    created = app.command('exec', '-T', *command, '--random-password', '--random-password-length', '48', check=False)
    if created.returncode:
        raise Refusal('Impossible de créer le premier compte Gitea.')
    reset(app, password)


def start(app, first_password, upgrade):
    if first_password:
        for directory in ('gitea', 'config'):
            os.chown(app.path / 'data' / directory, 1000, 1000)
    app.command('up', '-d', 'web')
    wait_for(lambda: app.http('/api/healthz')[0] == 200 and app.http(LOGIN_PATH)[0] == 200,
             150, 'Gitea ne répond pas sur son réseau privé.')
    if first_password:
        create(app, first_password)
        result = json.loads(api(app, '/api/v1/user', user=f'{app.login}:{first_password}'))
        if not result.get('is_admin') or result.get('login') != app.login:
            raise Refusal('Le compte Gitea ne peut pas se connecter avant l’ouverture de la façade.')
    else:
        revoke_reset_tokens(app)


def api(app, path, **options):
    config = ''.join(f'{key} = {json.dumps(value)}\n' for key, value in {
        'url': 'http://127.0.0.1:3000' + path,
        **options,
    }.items())
    return app.cli('web', 'curl', '--config', '-', '--header', 'Content-Type: application/json',
                   '--max-time', '20', '--fail', '--silent', '--show-error', data=config)


def revoke_reset_tokens(app, name=None):
    specific = f"AND name = '{name}'" if name else ''
    app.cli('db', 'psql', '-X', '-U', 'app', '-d', 'app', '-q', '-v', 'ON_ERROR_STOP=1', data=f"""
DELETE FROM access_token
WHERE uid = (SELECT id FROM "user" WHERE lower_name = '{app.login}')
  AND scope = '{RESET_SCOPE}'
  AND name ~ '^{RESET_PREFIX}[0-9a-f]{{32}}$'
  {specific};
""")


def reset(app, password):
    # A previous process may have stopped after minting its access token.
    revoke_reset_tokens(app)
    name = RESET_PREFIX + secrets.token_hex(16)
    try:
        # Keep the temporary credential on the local container interface and out
        # of command lines. The API applies Gitea's usual password-change logic.
        output = app.command('exec', '-T', 'web', 'gitea', 'admin', 'user', 'generate-access-token',
                             '--username', app.login, '--token-name', name,
                             '--scopes', RESET_SCOPE, '--raw', check=False)
        token = output.stdout.strip().splitlines()[-1] if output.stdout.strip() else ''
        if output.returncode or not re.fullmatch(r'[0-9a-f]{40}', token):
            raise Refusal('Impossible d’autoriser la réinitialisation Gitea.')
        app.secrets.add(token)
        api(app, f'/api/v1/admin/users/{app.login}', request='PATCH', header='Authorization: token ' + token,
            data=json.dumps({'source_id': 0, 'password': password, 'must_change_password': False}))
    finally:
        # The token-management API requires the user's password and may require
        # their second factor. Revoke the single token by its unique name.
        revoke_reset_tokens(app, name)
