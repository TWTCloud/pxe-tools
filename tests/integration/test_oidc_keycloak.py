#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Sign in to the Rust console through a disposable Keycloak, as a browser would.

Needs Docker. Keycloak only listens on 127.0.0.1, and every secret is generated for the run.
"""
import argparse
import base64
from contextlib import ExitStack, closing
from html.parser import HTMLParser
from http.client import HTTPConnection, HTTPSConnection
import json
import os
from pathlib import Path
import re
import secrets
import socket
import sqlite3
import ssl
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode, urlsplit

KEYCLOAK = ('quay.io/keycloak/keycloak:26.8.3@sha256:'
            'd4b6ba7b426d96b94d4b47d631d6eaa435c86a4857785491522aec92c51bc222')
REALM = 'pxe-tools'
CLIENT_ID = 'pxe-tools'
PENDING = '__Host-pxe-oidc'
OPERATORS = '/pxe/operateurs'
SESSION = '__Host-pxe-session'


def free_ports(count):
    with ExitStack() as reservations:
        ports = []
        for _ in range(count):
            sock = reservations.enter_context(socket.socket())
            sock.bind(('127.0.0.1', 0))
            ports.append(sock.getsockname()[1])
        return ports


class LoginForm(HTMLParser):
    def __init__(self):
        super().__init__()
        self.action = None

    def handle_starttag(self, tag, attributes):
        attributes = dict(attributes)
        if tag == 'form' and attributes.get('id') == 'kc-form-login':
            self.action = attributes.get('action')

    @classmethod
    def action_of(cls, page):
        parser = cls()
        parser.feed(page)
        assert parser.action, 'Keycloak did not show its login form'
        return parser.action


class Browser:
    """Keeps cookies per host and stops at every redirection, so that each step is checked."""

    def __init__(self, context, origin):
        self.context = context
        self.origin = origin
        self.jars = {}

    def cookie(self, url, name):
        return self.jars.get(urlsplit(url).netloc, {}).get(name)

    def request(self, url, form=None, cookies=None, origin=None):
        parts = urlsplit(url)
        jar = self.jars.setdefault(parts.netloc, {})
        headers = {'Accept': 'text/html'}
        sent = jar if cookies is None else cookies
        if sent:
            headers['Cookie'] = '; '.join(f'{name}={value}' for name, value in sent.items())
        body = None
        if form is not None:
            body = urlencode(form)
            headers['Content-Type'] = 'application/x-www-form-urlencoded'
            headers['Origin'] = origin or f'{parts.scheme}://{parts.netloc}'
        if parts.scheme == 'https':
            conn = HTTPSConnection(parts.hostname, parts.port, timeout=20, context=self.context)
        else:
            conn = HTTPConnection(parts.hostname, parts.port, timeout=20)
        try:
            target = parts.path + (f'?{parts.query}' if parts.query else '')
            conn.request('GET' if body is None else 'POST', target, body=body, headers=headers)
            response = conn.getresponse()
            page = response.read().decode(errors='replace')
            for name, value in response.getheaders():
                if name.lower() != 'set-cookie':
                    continue
                key, _, rest = value.partition('=')
                content, *attributes = rest.split(';')
                removed = not content or any(
                    attribute.strip().lower() == 'max-age=0' for attribute in attributes)
                if removed:
                    jar.pop(key, None)
                else:
                    jar[key] = content
            location = response.getheader('Location')
            if location and location.startswith('/'):
                location = f'{parts.scheme}://{parts.netloc}{location}'
            return response.status, location, page, response.getheaders()
        finally:
            conn.close()


def set_cookies(headers, name):
    return [value for key, value in headers
            if key.lower() == 'set-cookie' and value.startswith(name + '=')]


def link_code(page):
    match = re.search(r'<code>([0-9A-Z-]{14})</code>', page)
    assert match, page
    return match.group(1)


def realm(console, passwords, secret):
    def user(name):
        return {'username': name, 'enabled': True, 'email': f'{name}@example.test',
                'emailVerified': True, 'firstName': name.title(), 'lastName': 'Example',
                'groups': [OPERATORS] if name == 'alice' else [],
                'credentials': [{'type': 'password', 'value': passwords[name], 'temporary': False}]}

    return {
        'realm': REALM, 'enabled': True, 'sslRequired': 'none',
        'groups': [{'name': 'pxe', 'subGroups': [{'name': 'operateurs'}]}],
        'users': [user(name) for name in passwords],
        'clients': [{
            'clientId': CLIENT_ID, 'enabled': True, 'protocol': 'openid-connect',
            'publicClient': False, 'clientAuthenticatorType': 'client-secret', 'secret': secret,
            'standardFlowEnabled': True, 'directAccessGrantsEnabled': False,
            'redirectUris': [f'{console}/login/oidc/keycloak/callback'],
            'attributes': {'pkce.code.challenge.method': 'S256'},
            # The Group Membership mapper with full paths, as docs/connexion-oidc.md describes it.
            'protocolMappers': [{
                'name': 'groups', 'protocol': 'openid-connect',
                'protocolMapper': 'oidc-group-membership-mapper',
                'config': {'claim.name': 'groups', 'full.path': 'true', 'id.token.claim': 'true',
                           'access.token.claim': 'true', 'userinfo.token.claim': 'true'},
            }],
        }],
    }


def wait_for(description, probe, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            if probe():
                return
        except (OSError, TimeoutError):
            pass
        time.sleep(1)
    raise RuntimeError(f'{description} did not become ready')


def provider_sign_in(browser, console, username, password):
    """Starts at the console, signs in at Keycloak, and returns the callback URL Keycloak sends
    with the browser's pending sign-in cookie."""
    status, location, page, headers = browser.request(f'{console}/login/oidc/keycloak')
    assert status == 303, (status, page)
    pending = browser.cookie(console, PENDING)
    assert pending and set_cookies(headers, PENDING), headers
    status, _, page, _ = browser.request(location)
    assert status == 200, (status, page[:400])
    action = LoginForm.action_of(page)
    status, callback, page, _ = browser.request(
        action.replace('&amp;', '&'), form={'username': username, 'password': password, 'credentialId': ''})
    assert status == 302, (status, page[:400])
    assert callback.startswith(f'{console}/login/oidc/keycloak/callback?'), callback
    return callback, pending


def exercise(console, keycloak, context, passwords, database, stop_keycloak):
    root = ('root', passwords['root'])

    def browser():
        return Browser(context, console)

    status, _, page, _ = browser().request(f'{console}/login')
    assert status == 200 and 'Se connecter avec Keycloak' in page, page
    assert 'Compte de secours' in page, page

    # An unknown person is refused and receives a link code, without a session.
    visitor = browser()
    callback, _ = provider_sign_in(visitor, console, 'alice', passwords['alice'])
    status, _, page, headers = visitor.request(callback)
    assert status == 403, (status, page)
    assert not set_cookies(headers, SESSION), headers
    code = link_code(page)
    print('An unknown person was refused with a link code', flush=True)

    # An administrator creates her account with that code; Basic authentication is a password
    # sign-in, still open to the break-glass administrator.
    authorization = base64.b64encode(':'.join(root).encode()).decode()

    def manage(form):
        parts = urlsplit(console)
        conn = HTTPSConnection(parts.hostname, parts.port, timeout=20, context=context)
        try:
            conn.request('POST', '/admin/access/users', body=urlencode(form), headers={
                'Authorization': f'Basic {authorization}', 'Origin': console,
                'Content-Type': 'application/x-www-form-urlencoded'})
            response = conn.getresponse()
            return response.status, response.read().decode()
        finally:
            conn.close()

    for form in ({'action': 'create', 'username': 'alice', 'code': code},
                 {'action': 'create', 'username': 'dave', 'password': passwords['dave']},
                 {'action': 'group-create', 'provider': 'keycloak', 'group': OPERATORS,
                  'scope': 'devices.read'}):
        result = manage(form)
        assert result[0] == 303, result

    def rights(username):
        with closing(sqlite3.connect(database)) as db:
            return db.execute(
                'SELECT is_admin,permissions FROM users WHERE username=?', (username,)).fetchone()

    # Her next sign-in opens the usual session.
    person = browser()
    callback, pending = provider_sign_in(person, console, 'alice', passwords['alice'])
    status, _, page, headers = person.request(callback)
    assert status == 200, (status, page)
    assert '<meta http-equiv="refresh" content="0;url=/admin/">' in page, page
    [session] = set_cookies(headers, SESSION)
    assert session.endswith('; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=86400'), session
    status, _, page, _ = person.request(f'{console}/admin/profile')
    assert status == 200 and 'alice' in page and 'Keycloak' in page, (status, page[:400])
    print('A linked person signed in through Keycloak with the usual session', flush=True)

    # Keycloak sent her group's full path: its rights are hers, and leave when the group's do.
    assert rights('alice') == (0, 1), rights('alice')
    status, _, page, _ = person.request(f'{console}/admin/inventaire')
    assert status == 200, (status, page[:400])
    with closing(sqlite3.connect(database)) as db:
        [mapping] = db.execute('SELECT id FROM group_rights').fetchall()
        received = db.execute('SELECT name FROM identity_groups').fetchall()
    assert received == [(OPERATORS,)], received
    result = manage({'action': 'group-update', 'id': mapping[0], 'delete': '1'})
    assert result[0] == 303, result
    assert rights('alice') == (0, 0), rights('alice')
    status, _, page, _ = person.request(f'{console}/admin/inventaire')
    assert status == 403, (status, page[:400])
    assert rights('root') == (1, 0), rights('root')
    print('Rights came from the Keycloak group, and left with its mapping', flush=True)

    # The callback served once, even with the cookie of the browser that started it.
    assert person.cookie(console, PENDING) is None
    replay = person.request(callback, cookies={PENDING: pending})
    assert replay[0] == 400, replay[:3]
    assert not set_cookies(replay[3], SESSION)

    status, location, _, _ = person.request(f'{console}/logout', form={})
    assert status == 303 and location == f'{console}/login', (status, location)
    status, location, _, _ = person.request(f'{console}/admin/profile')
    assert status == 302 and '/login' in location, (status, location)
    print('Sign-out ends the console session only', flush=True)

    # A callback with another state is refused.
    forger = browser()
    status, location, _, _ = forger.request(f'{console}/login/oidc/keycloak')
    assert status == 303
    status, _, page, headers = forger.request(
        f'{console}/login/oidc/keycloak/callback?state=forged&code=forged&iss='
        f'{keycloak}/realms/{REALM}')
    assert status == 400 and not set_cookies(headers, SESSION), (status, page)
    # So is a genuine callback opened in another browser.
    victim = browser()
    callback, _ = provider_sign_in(victim, console, 'alice', passwords['alice'])
    status, _, _, headers = browser().request(callback)
    assert status == 400 and not set_cookies(headers, SESSION), status
    print('Forged and replayed callbacks were refused', flush=True)

    # With AUTH_LOCAL_ENABLED=false, a password only opens a break-glass account.
    status, _, page, _ = browser().request(
        f'{console}/login', form={'username': 'dave', 'password': passwords['dave'], 'next': '/admin/'})
    assert status == 401, (status, page[:400])

    stop_keycloak()
    # The discovery document stays cached: a new sign-in still leaves for Keycloak, and fails
    # there, not at the console.
    status, location, page, _ = browser().request(f'{console}/login/oidc/keycloak')
    assert status == 303 and location.startswith(keycloak), (status, location, page[:400])
    administrator = browser()
    status, location, page, headers = administrator.request(
        f'{console}/login', form={'username': root[0], 'password': root[1], 'next': '/admin/'})
    assert status == 303 and set_cookies(headers, SESSION), (status, page[:400])
    print('The break-glass administrator signed in while Keycloak was down', flush=True)

    # Linking from Mon profil is a form of the console that asks for the password again.
    link = f'{console}/admin/profile/oidc/keycloak'
    status, *_ = administrator.request(link)
    assert status == 405, status
    status, *_ = administrator.request(link, form={'current': root[1]}, origin='https://attacker.test')
    assert status == 403, status
    for password, notice in (('not-the-password', 'wrong-password'), (root[1], 'last-break-glass')):
        status, location, page, headers = administrator.request(link, form={'current': password})
        assert status == 303 and location.endswith(f'/admin/profile?identity={notice}'), (status, location)
        assert not set_cookies(headers, PENDING), headers
    with closing(sqlite3.connect(database)) as db:
        linked = db.execute('SELECT u.username FROM user_identities i JOIN users u ON u.id=i.user_id').fetchall()
    assert linked == [('alice',)], linked
    print('Linking needs the console, the password and another break-glass account', flush=True)


def run(binary):
    with tempfile.TemporaryDirectory(prefix='pxe-oidc-') as temp, ExitStack() as stack:
        root = Path(temp).resolve()
        data, credentials, public, conf, imports = (
            root/name for name in ('data', 'credentials', 'public', 'conf', 'keycloak'))
        for path in (data, credentials, public, conf, imports):
            path.mkdir()
        sessions = root/'sessions'
        sessions.mkdir(mode=0o700)
        (conf/'master.key').write_bytes(secrets.token_bytes(32))
        (conf/'master.key').chmod(0o600)
        setup_code = secrets.token_hex(24)
        (credentials/'setup-code').write_text(setup_code + '\n')
        subprocess.run(['openssl', 'req', '-x509', '-nodes', '-newkey', 'rsa:2048', '-days', '1',
                        '-subj', '/CN=localhost', '-addext', 'subjectAltName=IP:127.0.0.1',
                        '-keyout', str(credentials/'key.pem'), '-out', str(credentials/'cert.pem')],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        http_port, https_port, keycloak_port = free_ports(3)
        console = f'https://127.0.0.1:{https_port}'
        keycloak = f'http://127.0.0.1:{keycloak_port}'
        passwords = {name: secrets.token_urlsafe(18) for name in ('root', 'alice', 'dave')}
        client_secret = secrets.token_urlsafe(32)
        realm_file = imports/'pxe-tools-realm.json'
        realm_file.write_text(json.dumps(realm(console, {
            name: passwords[name] for name in ('alice',)}, client_secret)))
        imports.chmod(0o755)
        realm_file.chmod(0o644)
        secret_file = conf/'keycloak-client-secret'
        secret_file.write_text(client_secret)
        secret_file.chmod(0o600)

        container = f'pxe-tools-oidc-{secrets.token_hex(4)}'
        subprocess.run(['docker', 'run', '--detach', '--rm', '--name', container,
                        '--publish', f'127.0.0.1:{keycloak_port}:8080',
                        '--env', f'KC_BOOTSTRAP_ADMIN_PASSWORD={secrets.token_urlsafe(18)}',
                        '--env', 'KC_BOOTSTRAP_ADMIN_USERNAME=admin',
                        '--volume', f'{imports}:/opt/keycloak/data/import:ro',
                        KEYCLOAK, 'start-dev', '--import-realm'],
                       check=True, stdout=subprocess.DEVNULL)
        stopped = []

        def stop_keycloak():
            if not stopped:
                subprocess.run(['docker', 'stop', '--time', '5', container],
                               check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                stopped.append(True)

        stack.callback(stop_keycloak)

        def keycloak_ready():
            conn = HTTPConnection('127.0.0.1', keycloak_port, timeout=5)
            try:
                conn.request('GET', f'/realms/{REALM}/.well-known/openid-configuration')
                return conn.getresponse().status == 200
            finally:
                conn.close()

        try:
            wait_for('Keycloak', keycloak_ready, 180)
        except RuntimeError:
            subprocess.run(['docker', 'logs', container], check=False)
            raise

        database = data/'pxe-tools.sqlite'
        config = conf/'db.conf'
        env = {**os.environ, 'AUTH_MODE': 'local', 'CREDENTIALS_DIRECTORY': str(credentials),
               'HTTP_ROOT': str(public), 'PXE_DB_DRIVER': 'sqlite', 'PXE_DB_PATH': str(database),
               'PXE_SETUP_DATA_ROOT': str(data), 'PXE_HTTP_PORT': str(http_port),
               'PXE_HTTPS_PORT': str(https_port), 'PXE_PUBLIC_HOST': 'pxe.example.test',
               'PXE_TLS_IMPORT_DIR': str(root/'tls-import'), 'PXE_SESSION_DIR': str(sessions),
               'PXE_MASTER_KEY_PATH': str(conf/'master.key'), 'PXE_VAULT_UNLOCK_DIR': str(root/'vault'),
               'ANSIBLE_WORKDIR': str(root/'playbooks'), 'PXE_ANSIBLE_HOME': str(root/'ansible-home'),
               'AUTH_OIDC_PROVIDERS': 'keycloak',
               'AUTH_OIDC_KEYCLOAK_ISSUER': f'{keycloak}/realms/{REALM}',
               'AUTH_OIDC_KEYCLOAK_CLIENT_ID': CLIENT_ID,
               'AUTH_OIDC_KEYCLOAK_CLIENT_SECRET_FILE': str(secret_file),
               'AUTH_OIDC_KEYCLOAK_LABEL': 'Keycloak',
               'AUTH_OIDC_KEYCLOAK_GROUPS_CLAIM': 'groups',
               'AUTH_LOCAL_ENABLED': 'false'}
        server = stack.enter_context(subprocess.Popen([str(binary), '--serve-guided', str(config)], env=env))
        stack.callback(server.terminate)
        context = ssl.create_default_context(cafile=str(credentials/'cert.pem'))

        def console_ready():
            if server.poll() is not None:
                raise SystemExit('The console exited')
            conn = HTTPSConnection('127.0.0.1', https_port, timeout=5, context=context)
            try:
                conn.request('GET', '/healthz')
                return conn.getresponse().status == 200
            finally:
                conn.close()

        wait_for('The console', console_ready, 40)
        status, location, page, _ = Browser(context, console).request(f'{console}/init/admin', form={
            'code': setup_code, 'username': 'root',
            'password': passwords['root'], 'password_confirm': passwords['root']})
        assert status == 303, (status, location, page[:400])
        with closing(sqlite3.connect(database)) as db, db:
            db.execute("UPDATE settings SET value='1' WHERE key='wizard_completed'")
        exercise(console, keycloak, context, passwords, database, stop_keycloak)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path,
                        default=Path(__file__).resolve().parents[2]/'server/target/debug/pxe-tools-server')
    run(parser.parse_args().binary.resolve())
    print('OIDC sign-in through Keycloak verified', flush=True)
    return 0


if __name__ == '__main__':
    sys.exit(main())
