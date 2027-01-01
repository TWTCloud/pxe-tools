# SPDX-License-Identifier: AGPL-3.0-only
import time

LOGIN_PATH = '/accounts/login/'
TITLE = 'Document qualification TWT'
CONTENTS = b'Paperless-ngx qualification de restauration.\n'


def authenticate(case, session, access):
    url = case.url + LOGIN_PATH
    response = session.get(url, timeout=15)
    response.raise_for_status()
    csrf = session.cookies['csrftoken']
    session.post(url, data={'login': access['login'], 'password': access['password'], 'csrfmiddlewaretoken': csrf},
                 headers={'Origin': case.url, 'Referer': url}, timeout=15)
    return session.get(case.url + '/api/users/', allow_redirects=False, timeout=15)


def signin(case, access, *, valid=True):
    with case.browser() as session:
        response = authenticate(case, session, access)
        if valid:
            assert response.status_code == 200, 'Le compte Paperless-ngx ne peut pas gérer les utilisateurs.'
            case.paperless_access = access
        else:
            assert response.status_code in (401, 403), 'Paperless-ngx accepte un mot de passe invalidé.'


def endpoints(case):
    with case.browser() as session:
        assert session.get(case.url + LOGIN_PATH, timeout=15).status_code == 200
        for path in ('/accounts/signup/', '/api/auth/headless/browser/v1/auth/signup',
                     '/api/auth/headless/app/v1/auth/signup'):
            response = session.post(case.url + path, allow_redirects=False, timeout=15)
            assert response.status_code == 404, 'Paperless-ngx expose une route de création de compte.'


def django(case, code):
    return case.compose('exec', '-T', 'web', 's6-setuidgid', 'paperless', 'python3', 'manage.py', 'shell',
                        data='from documents.models import Document\n' + code + '\n')


def fixture(case):
    with case.browser() as session:
        assert authenticate(case, session, case.paperless_access).status_code == 200
        response = session.post(
            case.url + '/api/documents/post_document/', data={'title': TITLE},
            files={'document': ('qualification.txt', CONTENTS, 'text/plain')},
            headers={'Origin': case.url, 'Referer': case.url + '/', 'X-CSRFToken': session.cookies['csrftoken']},
            timeout=30,
        )
        assert response.status_code == 200, f'Import du document Paperless-ngx : {response.status_code}.'
        for _ in range(60):
            response = session.get(case.url + '/api/documents/', params={'title__iexact': TITLE}, timeout=15)
            response.raise_for_status()
            if any(document['title'] == TITLE for document in response.json()['results']):
                break
            time.sleep(2)
        else:
            raise AssertionError('Paperless-ngx n’a pas importé le document de qualification.')
    verify_fixture(case)


def verify_fixture(case):
    django(case, f'document = Document.objects.get(title={TITLE!r})\n'
                 f'assert document.source_path.read_bytes() == {CONTENTS!r}, "Le document original a changé."')


def damage_fixture(case):
    django(case, f'document = Document.objects.get(title={TITLE!r})\n'
                 'document.source_path.write_bytes(b"modification de qualification")\n'
                 'Document.objects.filter(pk=document.pk).update(title="titre modifie")')
