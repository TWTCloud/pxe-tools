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
    check_reset_recovery(case, access['login'])


def check_reset_recovery(case, login):
    orphan = 'twt-deploy-reset-' + '0' * 32
    other_scope = 'twt-deploy-reset-' + '1' * 32
    other_name = 'twt-deploy-reset-' + 'a' * 31 + 'z'
    tokens = {orphan: 'write:admin', other_scope: 'read:user', other_name: 'write:admin'}
    names = ', '.join(f"'{name}'" for name in tokens)
    query = f"""FROM access_token WHERE name IN ({names})
                AND uid = (SELECT id FROM "user" WHERE lower_name = '{login}')"""
    try:
        for name, scope in tokens.items():
            case.compose('exec', '-T', 'web', 'gitea', 'admin', 'user', 'generate-access-token',
                         '--username', login, '--token-name', name, '--scopes', scope, '--raw')
        assert case.sql(f'SELECT count(*) {query};') == '3', 'Les jetons de recette manquent.'
        repeated = case.operation('install')
        assert not repeated['changed'] and 'access' not in repeated
        remaining = case.sql(f'SELECT name {query} ORDER BY name;').splitlines()
        assert remaining == [other_scope, other_name], 'La reprise a conservé le jeton orphelin ou révoqué un témoin.'
    finally:
        case.sql(f'DELETE {query};')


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
