# SPDX-License-Identifier: AGPL-3.0-only
from runpy import run_path
from secrets import token_urlsafe
from subprocess import CalledProcessError
from types import SimpleNamespace
from uuid import UUID

LOGIN_PATH = '/login'
FIXTURE = '0df49ab6-35ff-4cd7-842a-7854b9e930c2'
README = 'témoin du dossier de données Umami'


def signin(case, access, *, valid=True):
    with case.browser() as session:
        response = session.post(case.url + '/api/auth/login', timeout=15, json={
            'username': access['login'], 'password': access['password'],
        })
        if valid:
            assert response.ok, 'La connexion Umami a échoué.'
            payload = response.json()
            assert payload['user']['isAdmin'] and payload['user']['username'] == access['login']
            assert payload['token'] and not payload['user']['passwordChangeRequired']
        else:
            assert response.status_code == 401, 'Umami a accepté un mot de passe invalide.'


def endpoints(case):
    with case.browser() as session:
        assert session.get(case.url + '/login', timeout=15).status_code == 200
        assert session.get(case.url + '/api/heartbeat', timeout=15).json() == {'ok': True}
    signin(case, {'login': 'admin', 'password': 'umami'}, valid=False)


def fixture(case):
    check_failed_password_copy(case)
    website_id = UUID(FIXTURE)
    case.sql(f"""
INSERT INTO website (website_id, name, domain, user_id, created_by)
SELECT '{website_id}', 'Site de qualification', 'qualification.example.test', user_id, user_id
FROM "user" WHERE role = 'admin';
""")
    (case.instance / 'data/twt-qualification.txt').write_text(README)


def check_failed_password_copy(case):
    adapter = case.module / 'catalogue' / 'umami' / 'adapter.py'
    account = run_path(str(adapter))['account']
    password = token_urlsafe(36)
    case.secrets.add(password)
    constraint = 'twt_qualification_reject_copy'

    def reject_password_row(*arguments, data):
        column = 'password text) ON COMMIT DROP;'
        assert data.count(column) == 1, 'La table temporaire Umami est introuvable.'
        guarded = data.replace(column, f'password text CONSTRAINT {constraint} CHECK (false)) ON COMMIT DROP;')
        return case.compose('exec', '-T', *arguments, data=guarded)

    try:
        account(SimpleNamespace(login='qualification', cli=reject_password_row), password)
    except CalledProcessError as error:
        assert constraint in error.stderr, 'La contrainte de recette n’a pas interrompu COPY.'
        assert password not in error.stderr and password not in error.stdout, 'psql divulgue le mot de passe.'
    else:
        raise AssertionError('COPY a accepté la ligne que la recette devait refuser.')

    logs = case.compose('logs', 'db')
    assert constraint in logs, 'L’échec de COPY est absent du journal PostgreSQL.'
    assert password not in logs, 'Le journal PostgreSQL divulgue le mot de passe.'


def verify_fixture(case):
    assert (case.instance / 'data/twt-qualification.txt').read_text() == README
    assert case.sql(f"SELECT name FROM website WHERE website_id = '{FIXTURE}';") == 'Site de qualification'


def damage_fixture(case):
    case.sql(f"UPDATE website SET name = 'Site modifié' WHERE website_id = '{FIXTURE}';")
    (case.instance / 'data/twt-qualification.txt').write_text('fichier modifié')
