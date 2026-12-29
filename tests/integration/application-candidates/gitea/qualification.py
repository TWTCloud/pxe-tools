# SPDX-License-Identifier: AGPL-3.0-only
from base64 import b64encode
from pathlib import Path

LOGIN_PATH = '/user/login'
REPOSITORY = 'qualification-twt'
DESCRIPTION = 'Dépôt Gitea de qualification'
CONTENT = 'Données Git conservées'
MARKER = 'twt-qualification.txt'


def signin(case, access, *, valid=True):
    with case.browser() as session:
        response = session.get(case.url + '/api/v1/user', auth=(access['login'], access['password']), timeout=15)
        if valid:
            assert response.status_code == 200, 'Le compte Gitea ne peut pas se connecter.'
            assert response.json()['login'] == access['login'] and response.json()['is_admin']
            case.gitea_access = access
        else:
            assert response.status_code == 401, 'Gitea a accepté un mot de passe invalide.'


def endpoints(case):
    with case.browser() as session:
        assert session.get(case.url + LOGIN_PATH, timeout=15).status_code == 200
        assert session.get(case.url + '/api/healthz', timeout=15).status_code == 200
        assert session.get(case.url + '/install', timeout=15).status_code == 404
        assert session.post(case.url + '/install', timeout=15).status_code == 404
        assert 'name="user_name"' not in session.get(case.url + '/user/sign_up', timeout=15).text


def fixture(case):
    access = case.gitea_access
    with case.browser() as session:
        session.auth = access['login'], access['password']
        result = session.post(case.url + '/api/v1/user/repos', json={
            'name': REPOSITORY, 'description': DESCRIPTION, 'auto_init': True, 'private': True,
        }, timeout=20)
        assert result.status_code == 201, 'La création du dépôt de recette a échoué.'
        result = session.post(case.url + f'/api/v1/repos/{access["login"]}/{REPOSITORY}/contents/qualif.txt', json={
            'content': b64encode(CONTENT.encode()).decode(), 'message': 'Vérifier la restauration',
        }, timeout=20)
        assert result.status_code == 201, 'La création de la révision Git de recette a échoué.'
    (case.instance / repo_path(case) / MARKER).write_text(CONTENT)


def repo_path(case):
    owner = case.sql(f"SELECT owner_name FROM repository WHERE lower_name = '{REPOSITORY}';")
    assert owner.isascii() and all(char.isalnum() or char in '-_.' for char in owner) and owner not in ('', '.', '..')
    return Path('data/gitea/git/repositories') / owner / (REPOSITORY + '.git')


def verify_fixture(case):
    path = repo_path(case)
    assert (case.instance / path / MARKER).read_text() == CONTENT
    git_dir = str(Path('/var/lib/gitea') / path.relative_to('data/gitea'))
    assert case.compose('exec', '-T', 'web', 'git', '--git-dir', git_dir, 'show', 'HEAD:qualif.txt').strip() == CONTENT
    assert case.sql(f"SELECT description FROM repository WHERE lower_name = '{REPOSITORY}';") == DESCRIPTION


def damage_fixture(case):
    (case.instance / repo_path(case) / MARKER).write_text('fichier modifié')
    case.sql(f"UPDATE repository SET description = 'Dépôt modifié' WHERE lower_name = '{REPOSITORY}';")
