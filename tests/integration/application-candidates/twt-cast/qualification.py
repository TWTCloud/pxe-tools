# SPDX-License-Identifier: AGPL-3.0-only
import sqlite3
from contextlib import closing
from html.parser import HTMLParser
from urllib.parse import urlsplit

LOGIN_PATH = '/login'
DATA = 'data/twt-cast'
VALUE = 'base avant la mise a jour'
FILE_CONTENT = 'fichier avant la mise à jour'


class LoginForm(HTMLParser):
    def __init__(self):
        super().__init__()
        self.csrf = None

    def handle_starttag(self, tag, attributes):
        attrs = dict(attributes)
        if tag == 'input' and attrs.get('name') == 'csrf':
            self.csrf = attrs.get('value')


def signin(case, access, *, valid=True):
    with case.browser() as session:
        page = session.get(case.url + LOGIN_PATH, timeout=15, allow_redirects=False)
        form = LoginForm()
        form.feed(page.text)
        if page.status_code != 200 or not form.csrf:
            raise AssertionError('La page de connexion TWT Cast ne fournit pas le formulaire attendu.')
        reply = session.post(case.url + LOGIN_PATH,
                             data={'email': access['login'], 'password': access['password'], 'csrf': form.csrf},
                             headers={'Origin': case.url, 'Referer': page.url}, timeout=15, allow_redirects=False)
        account = session.get(case.url + '/account', timeout=15, allow_redirects=False)
        if valid:
            account_path = urlsplit(account.headers.get('Location', '')).path
            ready = account.status_code == 200 or (account.status_code == 302 and account_path == '/app/')
            if reply.status_code not in (302, 303) or not ready:
                raise AssertionError('TWT Cast refuse l’accès au compte enregistré.')
        elif (account.status_code not in (302, 303)
              or urlsplit(account.headers.get('Location', '')).path != LOGIN_PATH):
            raise AssertionError('TWT Cast ouvre le compte avec un mot de passe invalide.')


def endpoints(case):
    with case.browser() as session:
        for path in ('/setup', '/signup'):
            for method in ('GET', 'POST'):
                response = session.request(method, case.url + path, timeout=15, allow_redirects=False)
                if response.status_code != 404:
                    raise AssertionError(f'La façade TWT Cast expose {path}.')
        if (case.instance / DATA / 'setup.code').exists():
            raise AssertionError('TWT Cast a gardé son code d’installation après le premier compte.')


def sql(path, statement, params=()):
    with closing(sqlite3.connect(path / DATA / 'controller.sqlite3', timeout=10)) as db, db:
        return db.execute(statement, params).fetchall()


def fixture(case):
    (case.instance / DATA / 'pxe-tools-ci.txt').write_text(FILE_CONTENT, encoding='utf-8')
    sql(case.instance, 'CREATE TABLE pxe_tools_ci (value TEXT NOT NULL)')
    sql(case.instance, 'INSERT INTO pxe_tools_ci VALUES (?)', (VALUE,))


def verify_fixture(case):
    if (case.instance / DATA / 'pxe-tools-ci.txt').read_text(encoding='utf-8') != FILE_CONTENT:
        raise AssertionError('Le fichier TWT Cast restauré a changé.')
    if sql(case.instance, 'SELECT value FROM pxe_tools_ci') != [(VALUE,)]:
        raise AssertionError('La valeur SQLite de TWT Cast a changé.')


def damage_fixture(case):
    sql(case.instance, 'UPDATE pxe_tools_ci SET value = ?', ('valeur invalide',))
    (case.instance / DATA / 'pxe-tools-ci.txt').write_text('fichier invalide', encoding='utf-8')
