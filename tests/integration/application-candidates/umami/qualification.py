# SPDX-License-Identifier: AGPL-3.0-only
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
    website_id = UUID(FIXTURE)
    case.sql(f"""
INSERT INTO website (website_id, name, domain, user_id, created_by)
SELECT '{website_id}', 'Site de qualification', 'qualification.example.test', user_id, user_id
FROM "user" WHERE role = 'admin';
""")
    (case.instance / 'data/twt-qualification.txt').write_text(README)


def verify_fixture(case):
    assert (case.instance / 'data/twt-qualification.txt').read_text() == README
    assert case.sql(f"SELECT name FROM website WHERE website_id = '{FIXTURE}';") == 'Site de qualification'


def damage_fixture(case):
    case.sql(f"UPDATE website SET name = 'Site modifié' WHERE website_id = '{FIXTURE}';")
    (case.instance / 'data/twt-qualification.txt').write_text('fichier modifié')
