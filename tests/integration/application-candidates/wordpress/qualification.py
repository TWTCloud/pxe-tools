# SPDX-License-Identifier: AGPL-3.0-only
from urllib.parse import urlsplit

LOGIN_PATH = '/wp-login.php'
SETTINGS = {'site_title': 'Site de qualification'}
FIXTURE_PATH = 'data/content/uploads/twt-qualification.txt'
FIXTURE = 'Contenu WordPress de qualification'


def signin(case, access, *, valid=True):
    with case.browser() as session:
        page = session.get(case.url + '/wp-login.php', timeout=15)
        assert page.ok, 'Le formulaire WordPress ne répond pas.'
        session.post(page.url, data={
            'log': access['login'], 'pwd': access['password'], 'testcookie': '1',
            'redirect_to': case.url + '/wp-admin/users.php',
        }, timeout=15)
        admin = session.get(case.url + '/wp-admin/users.php', timeout=15)
        allowed = admin.ok and urlsplit(admin.url).path == '/wp-admin/users.php'
        assert allowed == valid, 'Le contrôle du compte WordPress a échoué.'


def endpoints(case):
    with case.browser() as session:
        assert session.get(case.url + '/wp-login.php', timeout=15).status_code == 200
        for path in ('/wp-admin/install.php', '/wp-admin/setup-config.php', '/wp-admin/upgrade.php'):
            assert session.get(case.url + path, timeout=15).status_code == 404
            assert session.post(case.url + path, timeout=15).status_code == 404


def php(case, program):
    return case.compose('exec', '-T', '--user', 'www-data', 'web', 'php', data=
                        "<?php require '/usr/src/wordpress/wp-load.php'; " + program).strip()


def fixture(case):
    php(case, "add_option('twt_qualification', 'Contenu WordPress de qualification');")
    php(case, "wp_mkdir_p(WP_CONTENT_DIR . '/uploads'); "
        "if (!file_put_contents(WP_CONTENT_DIR . '/uploads/twt-qualification.txt', "
        "'Contenu WordPress de qualification')) { exit(1); }")


def verify_fixture(case):
    assert php(case, "echo get_option('twt_qualification');") == FIXTURE
    assert (case.instance / FIXTURE_PATH).read_text() == FIXTURE


def damage_fixture(case):
    php(case, "update_option('twt_qualification', 'Contenu modifié');")
    php(case, "if (!file_put_contents(WP_CONTENT_DIR . '/uploads/twt-qualification.txt', "
        "'Fichier modifié')) { exit(1); }")
