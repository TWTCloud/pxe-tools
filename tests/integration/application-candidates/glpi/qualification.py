# SPDX-License-Identifier: AGPL-3.0-only
from html.parser import HTMLParser
from urllib.parse import urljoin, urlsplit

LOGIN_PATH = '/'
SUPPLIER = 'Fournisseur qualification TWT'
CONTENTS = 'Fichier de qualification de GLPI.\n'


class LoginForm(HTMLParser):
    def __init__(self, content):
        super().__init__()
        self.action = None
        self.inputs = {}
        self.in_login = False
        self.feed(content)

    def handle_starttag(self, tag, attributes):
        fields = dict(attributes)
        if tag == 'form':
            action = fields.get('action') or ''
            self.in_login = urlsplit(action).path.endswith('/front/login.php')
            if self.in_login:
                self.action = action
        elif tag == 'input' and self.in_login and 'name' in fields and fields.get('type') != 'checkbox':
            self.inputs[fields['name']] = fields.get('value') or ''

    def handle_endtag(self, tag):
        if tag == 'form':
            self.in_login = False


def signin(case, access, *, valid=True):
    with case.browser() as session:
        page = session.get(case.url + LOGIN_PATH, timeout=15)
        assert page.status_code == 200
        form = LoginForm(page.text)
        assert form.action and 'login_password' in form.inputs, 'Formulaire de connexion GLPI introuvable.'
        form.inputs.update(login_name=access['login'], login_password=access['password'])
        session.post(urljoin(page.url, form.action), data=form.inputs,
                     headers={'Origin': case.url, 'Referer': page.url}, timeout=15)
        private = '/front/preference.php'
        response = session.get(case.url + private, timeout=15)
        signed_in = (response.status_code == 200 and urlsplit(response.url).path == private
                     and LoginForm(response.text).action is None)
        assert signed_in == valid, 'Le résultat de connexion GLPI ne correspond pas au mot de passe présenté.'


def endpoints(case):
    with case.browser() as session:
        assert session.get(case.url + LOGIN_PATH, timeout=15).status_code == 200
        for path in ('/install', '/install/install.php', '/install/update.php', '/index.php/install/install.php'):
            response = session.get(case.url + path, allow_redirects=False, timeout=15)
            assert response.status_code == 404, 'GLPI expose un chemin d’installation ou de migration.'
    for login, password in (('glpi', 'glpi'), ('tech', 'tech'), ('normal', 'normal'), ('post-only', 'postonly')):
        signin(case, {'login': login, 'password': password}, valid=False)


def mariadb(case, statement):
    return case.compose('exec', '-T', 'db', 'sh', '-ec', 'MYSQL_PWD="$MARIADB_PASSWORD" exec mariadb -uapp -N app',
                        data=statement).strip()


def upload(case):
    return case.instance / 'data/glpi/files/_uploads/qualification.txt'


def fixture(case):
    upload(case).write_text(CONTENTS)
    mariadb(case, f"INSERT INTO glpi_suppliers (name, is_active) VALUES ('{SUPPLIER}', 1);")


def verify_fixture(case):
    assert upload(case).read_text() == CONTENTS, 'Le contenu du fichier GLPI a changé.'
    assert mariadb(case, f"SELECT name FROM glpi_suppliers WHERE name = '{SUPPLIER}' AND is_active = 1;") == SUPPLIER


def damage_fixture(case):
    upload(case).write_text('modification de qualification')
    mariadb(case, f"UPDATE glpi_suppliers SET is_active = 0 WHERE name = '{SUPPLIER}';")
