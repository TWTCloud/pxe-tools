# SPDX-License-Identifier: AGPL-3.0-only
import sqlite3
from contextlib import closing

LOGIN_PATH = '/app/sign-in'
# The starting version still uses its mail-based recovery. Verify local reset after updating.
RESET_SUPPORTED = False
DATA = 'data/twt-status'
VALUE = 'base avant la mise a jour'
FILE_CONTENT = 'fichier avant la mise à jour'


def session_signin(case, session, access, *, valid=True):
    pre = session.get(case.url + '/api/v1/auth/pre-session', timeout=15)
    if pre.status_code != 200:
        raise AssertionError(f'La pré-session TWT Status répond {pre.status_code}.')
    reply = session.post(case.url + '/api/v1/auth/sign-in',
                         json={'email': access['login'], 'password': access['password']},
                         headers={'Origin': case.url, 'X-CSRF-Token': pre.json()['csrf_token']},
                         timeout=15)
    account = session.get(case.url + '/api/v1/account', timeout=15)
    if valid:
        if reply.status_code != 200 or account.status_code != 200 or account.json().get('email') != access['login']:
            raise AssertionError('TWT Status ne reconnaît pas le compte administrateur.')
    elif reply.status_code != 401 or account.status_code != 401:
        raise AssertionError('TWT Status ne refuse pas le mot de passe invalide comme prévu.')


def signin(case, access, *, valid=True):
    with case.browser() as session:
        session_signin(case, session, access, valid=valid)


def after_update(case, access):
    with case.browser() as session:
        session_signin(case, session, access)
        updated = case.operation('reset-access')['access']
        if updated['password'] == access['password']:
            raise AssertionError('La réinitialisation ne change pas le mot de passe.')
        if session.get(case.url + '/api/v1/account', timeout=15).status_code != 401:
            raise AssertionError('TWT Status conserve une session ouverte avant la réinitialisation.')
    signin(case, access, valid=False)
    return updated


def endpoints(case):
    with case.browser() as session:
        health = session.get(case.url + '/healthz', timeout=15)
        if health.status_code != 200 or health.json().get('database') != 'ok':
            raise AssertionError('La façade ne confirme pas l’état de la base TWT Status.')
        for method in ('GET', 'POST'):
            response = session.request(method, case.url + '/setup', timeout=15, allow_redirects=False)
            if response.status_code != 404:
                raise AssertionError('La façade permet d’accéder à la configuration initiale de TWT Status.')


def sql(path, statement, params=()):
    with closing(sqlite3.connect(f'{path / DATA / "status-page.sqlite3"}', timeout=10)) as db, db:
        return db.execute(statement, params).fetchall()


def fixture(case):
    (case.instance / DATA / 'pxe-tools-ci.txt').write_text(FILE_CONTENT, encoding='utf-8')
    sql(case.instance, 'CREATE TABLE pxe_tools_ci (value TEXT NOT NULL)')
    sql(case.instance, 'INSERT INTO pxe_tools_ci VALUES (?)', (VALUE,))


def verify_fixture(case):
    if (case.instance / DATA / 'pxe-tools-ci.txt').read_text(encoding='utf-8') != FILE_CONTENT:
        raise AssertionError('Le fichier TWT Status restauré a changé.')
    if sql(case.instance, 'SELECT value FROM pxe_tools_ci') != [(VALUE,)]:
        raise AssertionError('La valeur SQLite de TWT Status a changé.')


def damage_fixture(case):
    sql(case.instance, 'UPDATE pxe_tools_ci SET value = ?', ('valeur invalide',))
    (case.instance / DATA / 'pxe-tools-ci.txt').write_text('fichier invalide', encoding='utf-8')
