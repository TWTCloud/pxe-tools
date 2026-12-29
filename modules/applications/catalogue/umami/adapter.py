# SPDX-License-Identifier: AGPL-3.0-only
import hmac
import json
from urllib.parse import quote

from runtime import postgres, service, wait_for

PORT = 3000
LOGIN_PATH = '/login'
DENY = None
STEPWISE = True

SEED_USER = '41e2b680-648e-4b09-bcd7-3e2b10c06264'
SEED_HASH = '$2b$10$BUli0c.muyCW1ErNJc3jL.vFRFtFJWrT8/GcR4A.sUdCznaXiqFXa'


def validate(values):
    pass


def services(app):
    password = quote(app.state['db_password'], safe='')
    return {
        'db': postgres(app, 15),
        'web': service(app.state['images']['web'], ['./support:/var/pxe-tools-support:ro'], {
            'DATABASE_URL': f'postgresql://app:{password}@db:5432/app',
            'APP_SECRET': app.state['app_key'],
            'TWO_FACTOR_ENCRYPTION_KEY': hmac.digest(app.state['app_key'].encode(),
                                                    b'umami two factor', 'sha256').hex(),
        }, init=True),
    }


def account(app, password, *, first=False):
    expected = f"AND u.username = 'admin' AND u.password = '{SEED_HASH}'" if first else (
        f"AND u.username = access.username AND u.password <> '{SEED_HASH}'"
    )
    # COPY supplies the password separately from SQL text. Suppress COPY's row
    # context in both server and client errors during this transaction.
    app.cli('db', 'psql', '-X', '-U', 'app', '-d', 'app', '-q', '-v', 'ON_ERROR_STOP=1', data=f"""
\\set VERBOSITY terse
BEGIN;
SET LOCAL log_error_verbosity = 'terse';
CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE TEMP TABLE first_access (username text, password text) ON COMMIT DROP;
COPY first_access FROM STDIN;
{app.login}\t{password}
\\.
UPDATE "user" AS u
SET username = access.username,
    password = crypt(access.password, gen_salt('bf', 10)),
    updated_at = now()
FROM first_access AS access
WHERE u.user_id = '{SEED_USER}' AND u.role = 'admin' AND u.deleted_at IS NULL
  {expected}
RETURNING u.user_id AS updated_user
\\gset
COMMIT;
""")


def start(app, first_password, upgrade):
    if first_password:
        app.command('run', '--rm', '-T', '--no-deps', 'web', 'sh', '-ec',
                    'PATH="$PWD/node_modules/.bin:$PATH" exec node scripts/check-db.js')
        account(app, first_password, first=True)
    app.command('up', '-d', 'web')
    wait_for(lambda: app.http('/api/heartbeat')[0] == 200 and app.http(LOGIN_PATH)[0] == 200,
             120, 'Umami ne répond pas sur son réseau privé.')
    if first_password:
        app.cli('web', 'node', '/var/pxe-tools-support/check-account.mjs',
                data=json.dumps({'username': app.login, 'password': first_password}))


def reset(app, password):
    account(app, password)
