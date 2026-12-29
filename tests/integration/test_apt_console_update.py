#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the web updater and actual APT upgrade in the disposable Linux guest."""

import base64
from hashlib import sha256
from http.client import HTTPSConnection
import json
import os
from pathlib import Path
from platform import freedesktop_os_release
import runpy
import sqlite3
import ssl
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode

ORIGIN = 'https://127.0.0.1'
ROUTE = '/settings/updates'
MODULE = '/settings/ansible'
CORE_PACKAGE = subprocess.check_output(
    ['dpkg-deb', '-f', '/var/tmp/pxe-tools.deb', 'Package'], text=True).strip() if __name__ == '__main__' else 'pxe-tools'
MODULE_PACKAGE = CORE_PACKAGE + '-ansible'
MODULE_DEB = Path('/var/tmp/pxe-tools-ansible.deb')
MODULE_ACTION = {'action': 'install-ansible'}
ACTIVATE_MODULE = {'ansible_enabled': 'on'}
NOTIFICATIONS = '/admin/notifications'
RELEASES = 'https://github.com/TWTCloud/twt-deploy/releases'
WORK = Path('/var/tmp/apt-update-fixture')
UPDATER = '/usr/lib/pxe-tools/native/apt-console-update.py'
AUTH = 'Basic ' + base64.b64encode(b'setup-fixture:fixture-only-password').decode()
CONTEXT = ssl._create_unverified_context()


def request(path, form=None, *, authenticate=True, origin=ORIGIN, as_json=False, authorization=AUTH):
    options = {'Authorization': authorization} if authenticate else {}
    if as_json:
        options['Accept'] = 'application/json'
    if form is not None:
        options.update({'Origin': origin, 'Content-Type': 'application/x-www-form-urlencoded'})
    conn = HTTPSConnection('127.0.0.1', context=CONTEXT, timeout=6)
    try:
        conn.request('GET' if form is None else 'POST', path,
                     urlencode(form).encode() if form is not None else None, options)
        reply = conn.getresponse()
        return reply.status, reply.read()
    finally:
        conn.close()


def wait_for(expected, timeout=100, *, starting=None):
    deadline = time.monotonic() + timeout
    latest = None
    while time.monotonic() < deadline:
        try:
            code, body = request(ROUTE + '/status')
            if code == 200:
                latest = json.loads(body)['phase']
                if latest == expected:
                    return
                if latest != starting and latest not in (
                    'queued', 'checking', 'install_queued', 'installing', 'reboot_queued', 'rebooting',
                ):
                    break
        except (OSError, TimeoutError):
            pass  # the console restarts during the actual upgrade
        time.sleep(1)
    raise AssertionError(f'Expected update phase {expected!r}, got {latest!r}')


def command(*args, **options):
    return subprocess.run(args, check=True, **options)


def notifications(db_path):
    assert request(NOTIFICATIONS, authenticate=False)[0] == 401
    assert request(NOTIFICATIONS, {'action': 'read'})[0] == 405
    mac = '02:00:00:00:00:98'
    with sqlite3.connect(db_path) as db:
        db.execute('PRAGMA foreign_keys=ON')
        machine = db.execute(
            "INSERT INTO machines(mac,hostname) VALUES(?, 'console-test-device')", [mac],
        ).lastrowid
        for _ in range(2):
            db.execute(
                "INSERT INTO machine_events(machine_id,message,checkpoint) "
                "VALUES(?, 'internal boot data', 'pxe_boot_observed')", [machine],
            )
        db.execute(
            "INSERT INTO discoveries(machine_id,discovery_status,ended_at) "
            "VALUES(?, 'success', CURRENT_TIMESTAMP)", [machine],
        )
        db.execute(
            "INSERT INTO disk_tests(machine_id,job_status,jobs_json,ended_at) "
            "VALUES(?, 'failed', '[]', CURRENT_TIMESTAMP)", [machine],
        )
        task = db.execute(
            "INSERT INTO actions(machine_id,type,status,token,ended_at) "
            "VALUES(?, 'install_only','success', 'private-action-token', CURRENT_TIMESTAMP)", [machine],
        ).lastrowid
        db.execute("""INSERT INTO users(username,password_hash,managed_password_hash,is_admin,permissions)
                   SELECT 'notification-inventory',password_hash,managed_password_hash,0,1
                   FROM users WHERE username='setup-fixture'""")
    try:
        code, body = request(NOTIFICATIONS)
        assert code == 200 and b'internal boot data' not in body and b'private-action-token' not in body
        items = {row['title']: row for row in json.loads(body)}
        assert len(json.loads(body)) == len(items) == 4
        assert items['Provisionnement terminé']['href'] == f'/tasks/{task}'
        assert items['Inventaire reçu']['href'] == f'/admin/inventaire/{machine}'
        assert items['Échec du test disque']['tone'] == 'error'
        reader = 'Basic ' + base64.b64encode(b'notification-inventory:fixture-only-password').decode()
        assert request(ROUTE, MODULE_ACTION, authorization=reader)[0] == 403
        status, restricted = request(NOTIFICATIONS, authorization=reader)
        assert status == 200
        assert {item['title'] for item in json.loads(restricted)} == {'Inventaire reçu', 'Démarrage PXE détecté'}
    finally:
        with sqlite3.connect(db_path) as db:
            db.execute('PRAGMA foreign_keys=ON')
            db.execute("DELETE FROM users WHERE username='notification-inventory'")
            db.execute('DELETE FROM machines WHERE id=?', [machine])


def signed_fixture(current, target, *, stable_target=None):
    WORK.mkdir(mode=0o755)
    repo = WORK / 'repo'
    repo.mkdir()
    gnupg = WORK / 'gnupg'
    gnupg.mkdir(mode=0o700)
    gpg = ['gpg', '--homedir', str(gnupg), '--batch', '--pinentry-mode', 'loopback', '--passphrase', '']
    command(*gpg, '--quick-gen-key', 'PXE Update Fixture <test@example.invalid>', 'ed25519', 'sign', '1d')
    arch = command('dpkg', '--print-architecture', capture_output=True, text=True).stdout.strip()
    versions = {'stable': target} if stable_target is None else {'stable': stable_target, 'test': target}
    for channel, version in versions.items():
        unpack = WORK / f'unpack-{channel}'
        command('dpkg-deb', '-R', '/var/tmp/pxe-tools.deb', str(unpack))
        for name, before, after in (
            ('DEBIAN/control', f'Version: {current}\n', f'Version: {version}\n'),
            ('DEBIAN/preinst', f"'{current}'", f"'{version}'"),
            ('usr/lib/pxe-tools/native/default.env', f'PXE_APT_PACKAGE_VERSION={current}\n',
             f'PXE_APT_PACKAGE_VERSION={version}\n'),
        ):
            file = unpack / name
            text = file.read_text()
            assert text.count(before) == 1, (name, before)
            file.write_text(text.replace(before, after))
        control = unpack / 'DEBIAN/control'
        fields = control.read_text().splitlines()
        depends = next(index for index, line in enumerate(fields) if line.startswith('Depends: '))
        fields[depends] += ', hello'  # A new dependency available only from the system's repositories.
        control.write_text('\n'.join(fields) + '\n')
        pool = repo / 'pool' / channel
        pool.mkdir(parents=True)
        command('dpkg-deb', '--root-owner-group', '-Zgzip', '-b', str(unpack), str(pool / 'pxe-tools.deb'))
        if MODULE_DEB.is_file() and (stable_target is None or channel == 'test'):
            (pool / 'pxe-tools-ansible.deb').write_bytes(MODULE_DEB.read_bytes())
        release_dir = repo / 'dists' / channel
        index = release_dir / 'main' / f'binary-{arch}'
        index.mkdir(parents=True)
        packages = command('apt-ftparchive', 'packages', f'pool/{channel}', cwd=repo,
                           capture_output=True).stdout
        (index / 'Packages').write_bytes(packages)
        release = command('apt-ftparchive', '-o', f'APT::FTPArchive::Release::Suite={channel}',
                          '-o', f'APT::FTPArchive::Release::Codename={channel}',
                          '-o', f'APT::FTPArchive::Release::Architectures={arch}',
                          '-o', 'APT::FTPArchive::Release::Components=main', 'release', str(release_dir),
                          capture_output=True).stdout
        (release_dir / 'Release').write_bytes(release)
        command(*gpg, '--output', str(release_dir / 'InRelease'), '--clearsign', str(release_dir / 'Release'))
    key = WORK / 'archive.gpg'
    key.write_bytes(command(*gpg, '--export', capture_output=True).stdout)
    source = WORK / 'fixture.sources'
    source.write_text(f'Types: deb\nURIs: file:{repo}\nSuites: stable\nComponents: main\n'
                      f'Architectures: {arch}\nSigned-By: {key}\n')

    module = runpy.run_path(UPDATER)
    official = module['SOURCE']
    keyring = module['KEYRING']
    keyring.parent.mkdir(exist_ok=True)
    keyring.write_bytes(key.read_bytes())
    standard = (f'Types: deb\nURIs: {module["REPOSITORY"]}\nSuites: stable\nComponents: main\n'
                f'Architectures: {arch}\nSigned-By: {keyring}\n')
    with tempfile.TemporaryDirectory(dir=WORK) as temporary:
        work = Path(temporary)
        configure = module['configured_apt']
        official.write_text(standard)
        assert configure('test', work) is not None
        assert (work / 'pxe-tools.sources').read_text() == standard.replace('Suites: stable', 'Suites: test')
        assert official.read_text() == standard
        assert module['source_channel']() == 'stable'
        official.write_text(standard.replace('Suites: stable', 'Suites: test'))
        assert module['source_channel']() == 'test'
        assert configure('stable', work) is not None
        assert (work / 'pxe-tools.sources').read_text() == standard
        official.write_text(standard.replace('Suites: stable', 'Suites: stable test'))
        assert configure('stable', work) is None
        assert module['source_channel']() is None
        official.write_text(standard + 'Trusted: yes\n')
        assert configure('stable', work) is None
    official.unlink()
    list_source = module['LIST_SOURCE']
    one_line = f'deb [arch=amd64 signed-by={keyring}] {module["REPOSITORY"]} stable main\n'
    with tempfile.TemporaryDirectory(dir=WORK) as temporary:
        list_source.write_text(one_line)
        assert configure('test', Path(temporary)) is not None
        assert 'Suites: test\n' in (Path(temporary) / 'pxe-tools.sources').read_text()
        assert list_source.read_text() == one_line
        list_source.write_text(one_line.replace('arch=amd64 ', 'arch=amd64 trusted=yes '))
        assert configure('stable', Path(temporary)) is None
    keyring.unlink()
    legacy_source = list_source
    legacy_keyring = module['LEGACY_KEYRING']
    legacy_keyring.write_bytes(key.read_bytes())
    legacy_source.write_text(f'deb [signed-by={legacy_keyring}] {module["REPOSITORY"]}/ stable main\n')
    assert module['source_channel']() == 'stable'
    legacy_source.write_text(f'deb [signed-by={legacy_keyring}] {module["REPOSITORY"]}/ test main\n')
    assert module['source_channel']() == 'test'
    legacy_source.unlink()
    legacy_keyring.unlink()

    launcher = WORK / 'launch.py'
    launcher.write_text(f"""
from pathlib import Path
import runpy
main = runpy.run_path({UPDATER!r})['main']
main.__globals__.update(SOURCE=Path({str(source)!r}), KEYRING=Path({str(key)!r}), REPOSITORY={f'file:{repo}'!r})
main()
""".lstrip())
    dropin = Path('/etc/systemd/system/pxe-tools-apt-update.service.d')
    dropin.mkdir()
    (dropin / 'fixture.conf').write_text(f'[Service]\nExecStart=\nExecStart=/usr/bin/python3 {launcher}\n')
    command('systemctl', 'daemon-reload')
    return source


def welcome_install(current):
    """Upgrade from the signed fixture through the real worker, before any account exists."""
    target = current + '+welcome-test1'
    config = Path('/etc/pxe-tools/db.conf')
    assert Path('/.dockerenv').is_file() and not config.exists()
    source = signed_fixture(current, target)
    updater = Path(UPDATER)
    text = updater.read_text()
    repository = f'file:{WORK / "repo"}'
    for variable, value in {
        'SOURCE': f'Path({str(source)!r})',
        'KEYRING': f'Path({str(WORK / "archive.gpg")!r})',
        'REPOSITORY': repr(repository),
    }.items():
        start = f'{variable} = '
        original, = (line for line in text.splitlines() if line.startswith(start))
        text = text.replace(original, start + value)
    updater.write_text(text)

    def page(path, form=None, **options):
        return request(path, form, authenticate=False, **options)

    def wait_welcome(marker):
        limit = time.monotonic() + 180
        while time.monotonic() < limit:
            try:
                status, body = page('/init/update-status')
                if status == 200 and marker in body:
                    return body
                assert 'La mise à jour n’a pas abouti'.encode() not in body, body
            except OSError:
                pass  # The packaged web service restarts during APT.
            time.sleep(.5)
        raise AssertionError(f'No startup update state for {marker!r}')

    console = ['systemctl', 'show', '-p', 'MainPID', '--value', 'pxe-tools-pxe-http.service']
    pid = command(*console, capture_output=True, text=True).stdout
    assert pid.strip().isdigit() and pid.strip() != '0'
    command('systemctl', 'stop', 'pxe-tools-worker.service')
    assert page('/init/welcome')[0] == 200
    offer = wait_welcome(b'data-startup-install')
    assert target.encode() in offer and b'action="/init/update-install"' in offer
    setup_code = Path('/run/pxe-tools-guided/setup-code').read_text().strip()
    apply = '/init/update-install'
    valid = {'version': target, 'code': setup_code}
    assert page(apply)[0] == 405
    assert page(apply, valid, origin='https://outside.example')[0] == 403
    assert page(apply, {'version': target})[0] == 403
    assert page(apply, {**valid, 'code': 'invalid'})[0] == 403
    assert page(apply, {**valid, 'version': target + '99'})[0] == 409
    assert not config.exists()
    assert page(apply, valid)[0] == 303
    assert page(apply, valid)[0] == 409
    status, progress = page('/init/update-status')
    assert status == 202 and b'data-startup-installing' in progress
    auth = {'code': setup_code, 'username': 'would-be-admin', 'password': 'fixture-only-password',
            'password_confirm': 'fixture-only-password'}
    assert page('/init/admin', auth)[0] == 409
    db_path = json.loads(config.read_text())['path']
    with sqlite3.connect(db_path) as db:
        state = json.loads(db.execute("SELECT value FROM settings WHERE key='apt_console_update'").fetchone()[0])
        assert state['phase'] == 'install_queued' and state['initial_setup'] is True
        assert state['candidates'] == {CORE_PACKAGE: target}
        assert db.execute('SELECT COUNT(*) FROM users').fetchone() == (0,)
    tls = Path('/var/lib/pxe-tools-native/tls/cert.pem')
    certificate = sha256(tls.read_bytes()).digest()
    command('systemctl', 'start', 'pxe-tools-worker.service')
    completed = wait_welcome(b'data-startup-installed')
    assert target.encode() in completed and b'Commencer' in completed
    assert command(*console, capture_output=True, text=True).stdout != pid
    assert sha256(tls.read_bytes()).digest() == certificate
    assert command('dpkg-query', '-W', '-f=${Version}', CORE_PACKAGE,
                   capture_output=True, text=True).stdout == target
    assert subprocess.run(['dpkg-query', '-W', MODULE_PACKAGE],
                          capture_output=True, check=False).returncode != 0
    status, code_page = page('/init/code')
    assert status == 200 and b'name="code"' in code_page
    with sqlite3.connect(db_path) as db:
        assert db.execute('SELECT COUNT(*) FROM users').fetchone() == (0,)
        assert db.execute("SELECT value FROM settings WHERE key='pxe_enabled'").fetchone() == ('off',)
    print('The authorized welcome click upgraded the signed core package through systemd before the first account.')


def main():
    current = sys.argv[1]
    target = current + '+console-test1'
    stable_target = current + '+console-stable1'
    stable_channel = {'action': 'set-channel', 'channel': 'stable'}
    test_channel = {'action': 'set-channel', 'channel': 'test'}
    code, page = request(ROUTE)
    assert code == 200 and current.encode() in page
    assert 'Vérifier les mises à jour'.encode() in page
    assert b'data-update-activity hidden' in page
    assert b'data-update-action="install" hidden' in page
    assert b'data-update-review-open hidden' in page
    assert b'<dialog id="update-review"' in page
    assert b'role="switch" aria-checked="true"' in page
    assert 'Canal de mise à jour'.encode() in page
    assert b'<option value="stable" selected>' in page
    expected_notes = RELEASES if '+git.' in current else f"{RELEASES}/tag/v{current.replace('~', '-')}"
    assert f'href="{expected_notes}"'.encode() in page
    assert page.count(b'<details class="profile-menu">') == 1
    assert b'data-notifications="/admin/notifications"' in page
    assert b'data-check-updates' in page and b'data-update-notice' not in page
    assert b'<span class="profile-name" title="setup-fixture">setup-fixture</span>' in page
    assert b'href="/admin/profile/tokens"' in page and b'action="/logout"' in page
    assert request(ROUTE + '/status', authenticate=False)[0] == 401
    assert request(ROUTE, {'action': 'auto'}, origin='https://example.invalid')[0] == 403
    assert request(ROUTE, test_channel, authenticate=False)[0] == 401
    assert request(ROUTE, test_channel, origin='https://example.invalid')[0] == 403
    assert request(ROUTE, {**test_channel, 'channel': 'stable test'})[0] == 422
    db_path = json.loads(Path('/etc/pxe-tools/db.conf').read_text())['path']
    notifications(db_path)

    command('systemctl', 'stop', 'pxe-tools-worker.service')
    try:
        command('systemctl', 'stop', 'pxe-tools-apt-update.service')
        with sqlite3.connect(db_path) as db:
            db.execute("DELETE FROM settings WHERE key='apt_console_update'")
        assert request(ROUTE, {'action': 'auto-disable'}, authenticate=False)[0] == 401
        assert request(ROUTE, {'action': 'auto-disable'}, origin='https://example.invalid')[0] == 403
        assert request(ROUTE, {'action': 'auto-disable'})[0] == 303
        assert b'role="switch" aria-checked="false"' in request(ROUTE)[1]
        code, response = request(ROUTE, {'action': 'auto'})
        assert code == 200 and json.loads(response)['phase'] == 'idle'
        code, response = request(ROUTE, {'action': 'auto-enable'}, as_json=True)
        assert code == 200 and json.loads(response) == {'automatic': True}
        with sqlite3.connect(db_path) as db:
            db.execute(
                "INSERT INTO settings (key,value) VALUES ('apt_console_update',?) "
                "ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [json.dumps({'phase': 'up_to_date', 'checked_at': int(time.time()) - 120})],
            )
        code, response = request(ROUTE, {'action': 'auto'})
        assert code == 200 and json.loads(response)['phase'] == 'up_to_date'
        assert request('/login', {'username': 'setup-fixture', 'password': 'fixture-only-password',
                                  'next': ROUTE}, authenticate=False)[0] == 303
        wait_for('queued', timeout=10, starting='up_to_date')
        assert request(ROUTE, test_channel, as_json=True)[0] == 409
        code, response = request(ROUTE, {'action': 'check'}, as_json=True)
        assert code == 200 and json.loads(response)['message'] == 'Recherche des mises à jour…'
        code, page = request(ROUTE)
        assert code == 200 and b'data-update-phase="queued"' in page
        assert '<h2 id="update-heading">État des paquets</h2>'.encode() in page
        assert 'Vérifier les mises à jour'.encode() in page
        assert 'Actualiser l’état'.encode() not in page and 'planifiée'.encode() not in page
        assert b'data-update-progress>' in page
        assert b'<progress id="update-progress" max="100"' in page
        assert b'data-update-progress value=' not in page
    finally:
        command('systemctl', 'start', 'pxe-tools-worker.service')
    wait_for('unavailable')
    code, response = request(ROUTE, {'action': 'auto'})
    assert code == 200 and json.loads(response)['phase'] == 'unavailable'
    system = json.loads(response)['system']
    release = freedesktop_os_release()
    expected_name = release['PRETTY_NAME']
    if release['ID'] == 'debian':
        expected_name = 'Debian ' + Path('/etc/debian_version').read_text().strip()
    assert system['name'] == expected_name
    assert isinstance(system['packages'], list)
    assert all(row['name'].split(':')[0] not in ('pxe-tools', 'pxe-tools-ansible', 'twt-deploy', 'twt-deploy-ansible') for row in system['packages'])
    command('systemctl', 'is-active', '--quiet', 'dbus.socket')

    code, page = request(MODULE)
    assert code == 200 and 'Non installé'.encode() in page
    assert b'name="action" value="install-ansible"' in page
    assert b'name="ansible_enabled"' not in page and b'name="target_user"' not in page
    assert b'name="vault_password"' not in page
    assert b'type="checkbox" name="preset_git_enabled"' in page
    assert request(ROUTE, MODULE_ACTION, authenticate=False)[0] == 401
    assert request(ROUTE, MODULE_ACTION, origin='https://example.invalid')[0] == 403
    assert request(MODULE, ACTIVATE_MODULE, authenticate=False)[0] == 401
    assert request(MODULE, ACTIVATE_MODULE, origin='https://example.invalid')[0] == 403
    assert request(MODULE, ACTIVATE_MODULE)[0] == 409
    assert request(MODULE, {'section': 'git', 'repo_branch': 'main'})[0] == 303
    assert request(MODULE, {'section': 'git', 'target_user': 'fixture'})[0] == 422
    assert request(MODULE + '/vault-unlock', {'vault_password': 'fixture'})[0] == 409
    assert request(ROUTE, MODULE_ACTION)[0] == 303
    wait_for('unavailable')
    code, page = request(ROUTE)
    assert code == 200 and 'dépôt APT signé'.encode() in page
    assert b'data-update-package="pxe-tools-ansible">' in page
    assert 'href="/settings/ansible">Paramètres du module</a>'.encode() in page
    assert 'Voir la dernière tentative'.encode() in request(MODULE)[1]
    with sqlite3.connect(db_path) as db:
        assert db.execute("SELECT value FROM settings WHERE key='ansible_enabled'").fetchone() == ('off',)

    source = signed_fixture(current, target, stable_target=stable_target)
    query = subprocess.run(['dpkg-query', '-W', '-f=${db:Status-Status}', 'hello'],
                           capture_output=True, text=True)
    assert query.stdout != 'installed'
    probe = subprocess.run(
        ['runuser', '-u', 'www-data', '--', '/usr/bin/python3', '-B', '-c', """
import runpy
import sys
from pathlib import Path
probe = runpy.run_path(sys.argv[1])['probe_available']
probe.__globals__.update(SOURCE=Path(sys.argv[2]), KEYRING=Path(sys.argv[3]), REPOSITORY=sys.argv[4])
probe()
""", UPDATER, source, WORK / 'archive.gpg', f'file:{WORK / "repo"}'], capture_output=True, text=True,
    )
    assert probe.returncode == 0, probe.stderr
    expected_probe = {'installed': current, 'candidate': stable_target, 'channel': 'stable'}
    if CORE_PACKAGE != 'pxe-tools':
        expected_probe['package'] = CORE_PACKAGE
    assert json.loads(probe.stdout) == expected_probe

    def forget_checks():
        command('systemctl', 'stop', 'pxe-tools-worker.service')
        with sqlite3.connect(db_path) as db:
            db.execute("DELETE FROM settings WHERE key='apt_console_update'")
        command('systemctl', 'start', 'pxe-tools-worker.service')
        wait_for('available', starting='idle')

    # A server installed from Test: nobody has touched the selector.
    stable_source = source.read_text()
    source.write_text(stable_source.replace('Suites: stable', 'Suites: test'))
    forget_checks()
    status = json.loads(request(ROUTE + '/status')[1])
    assert status['channel'] == 'test' and status['candidates'] == {'pxe-tools': target}
    assert b'<option value="test" selected>' in request(ROUTE)[1]
    # Leaving Test in the console holds, although the source still says Test.
    assert request(ROUTE, stable_channel)[0] == 303
    wait_for('available')
    status = json.loads(request(ROUTE + '/status')[1])
    assert status['channel'] == 'stable' and status['candidates'] == {'pxe-tools': stable_target}
    source.write_text(stable_source)
    forget_checks()
    stable_offer = json.loads(request(ROUTE + '/status')[1])
    assert stable_offer['channel'] == 'stable' and stable_offer['candidates'] == {'pxe-tools': stable_target}
    code, body = request(ROUTE, test_channel, as_json=True)
    queued = json.loads(body)
    assert code == 200 and queued['phase'] == 'queued' and queued['channel'] == 'test'
    assert queued['candidates'] == {} and not queued['available']
    wait_for('available')
    assert request(ROUTE, {'action': 'install', 'plan': stable_offer['plan']})[0] == 409
    code, page = request(ROUTE)
    assert code == 200 and target.encode() in page and b'Installer la mise' in page
    assert b'<option value="test" selected>' in page
    assert b'data-update-action="install"' in page and b'type="checkbox"' not in page
    assert b'data-update-review-open>' in page
    assert b'data-update-review-candidate>' + target.encode() + b'</strong>' in page
    assert b'data-update-review-list hidden>' in page
    success, body = request(ROUTE + '/status')
    status = json.loads(body)
    assert success == 200 and status['installed']['pxe-tools'] == current
    assert status['channel'] == 'test' and status['candidates'] == {'pxe-tools': target}
    assert status['release_notes'] == RELEASES
    assert status['release_notes'].encode() in page
    code, body = request(NOTIFICATIONS)
    assert code == 200
    update, = json.loads(body)
    assert update['title'] == 'Mise à jour disponible' and target in update['detail']
    assert update['href'] == ROUTE + '?review=1#update-review'
    install = {'action': 'install', 'plan': status['plan']}
    assert request(ROUTE, {**install, 'plan': '{}'})[0] == 409
    _, same_versions = json.loads(status['plan'])
    assert request(ROUTE, {**install, 'plan': json.dumps(['stable', same_versions], separators=(',', ':'))})[0] == 409
    code, body = request(ROUTE, {**install, 'plan': '{}'}, as_json=True)
    assert code == 409 and json.loads(body)['plan'] == status['plan']
    with sqlite3.connect(db_path) as db:
        fixture = db.execute("INSERT INTO init_jobs(job_type,status) VALUES('fixture','running')").lastrowid
        inventory = db.execute(
            "INSERT INTO machines(mac,hostname,status) VALUES('02:00:00:00:00:91','console-inventory','inventorying')",
        ).lastrowid
    assert request(ROUTE, install)[0] == 303
    wait_for('busy')
    code, page = request(ROUTE)
    assert code == 200 and 'Des tâches PXE sont en cours'.encode() in page
    assert f'href="/jobs/{fixture}"'.encode() in page
    assert f'href="/admin/inventaire/{inventory}"'.encode() in page and b'console-inventory' in page
    blockers = json.loads(request(ROUTE + '/status')[1])['blockers']
    assert {entry['href'] for entry in blockers} == {f'/jobs/{fixture}', f'/admin/inventaire/{inventory}'}
    assert any('console-inventory' in entry['title'] and 'découverte' in entry['detail']
               for entry in blockers if entry['detail'])
    with sqlite3.connect(db_path) as db:
        db.execute('DELETE FROM init_jobs WHERE id=?', (fixture,))
        db.execute('DELETE FROM machines WHERE id=?', (inventory,))

    key = Path('/etc/pxe-tools/master.key')
    cert = Path('/var/lib/pxe-tools-native/tls/cert.pem')
    before = [sha256(file.read_bytes()).hexdigest() for file in (key, cert)]
    code, body = request(ROUTE, install, as_json=True)
    queued = json.loads(body)
    assert code == 200 and queued['phase'] == 'install_queued'
    assert queued['blockers'] == []
    assert queued['message'] == 'Préparation de l’installation…'
    wait_for('installed', timeout=220)
    assert command('dpkg-query', '-W', '-f=${Version}', CORE_PACKAGE,
                   capture_output=True, text=True).stdout == target
    assert command('dpkg-query', '-W', '-f=${db:Status-Status}', 'hello',
                   capture_output=True, text=True).stdout == 'installed'
    assert [sha256(file.read_bytes()).hexdigest() for file in (key, cert)] == before
    code, page = request(ROUTE)
    assert code == 200 and target.encode() in page and b'data-update-action="install" hidden' in page
    assert 'Mise à jour terminée'.encode() in page
    assert json.loads(request(NOTIFICATIONS)[1]) == []
    assert request(ROUTE, stable_channel)[0] == 303
    wait_for('up_to_date')
    status = json.loads(request(ROUTE + '/status')[1])
    assert status['channel'] == 'stable' and status['installed']['pxe-tools'] == target
    assert not status['available'] and not status['candidates']
    assert request(ROUTE, install, as_json=True)[0] == 409
    assert command('dpkg-query', '-W', '-f=${Version}', CORE_PACKAGE,
                   capture_output=True, text=True).stdout == target
    assert source.read_text().splitlines()[2] == 'Suites: stable'
    code, page = request(ROUTE)
    assert code == 200
    marker = Path('/run/reboot-required')
    existed = marker.exists()
    if not existed:
        assert b'data-update-restart hidden' in page
        assert request(ROUTE, {'action': 'reboot'}, as_json=True)[0] == 409
        marker.touch()
    try:
        with sqlite3.connect(db_path) as db:
            fixture = db.execute("INSERT INTO init_jobs(job_type,status) VALUES('fixture','running')").lastrowid
        try:
            assert json.loads(request(ROUTE + '/status')[1])['reboot_required'] is True
            assert b'data-update-restart hidden' not in request(ROUTE)[1]
            assert request(ROUTE, {'action': 'reboot'}, origin='https://example.invalid')[0] == 403
            code, body = request(ROUTE, {'action': 'reboot'}, as_json=True)
            assert code == 200 and json.loads(body)['phase'] == 'reboot_queued'
            wait_for('reboot_busy')
            blockers = json.loads(request(ROUTE + '/status')[1])['blockers']
            assert [entry['href'] for entry in blockers] == [f'/jobs/{fixture}']
        finally:
            with sqlite3.connect(db_path) as db:
                db.execute('DELETE FROM init_jobs WHERE id=?', (fixture,))
    finally:
        if not existed:
            marker.unlink()
    command('systemctl', 'is-active', '--quiet', 'pxe-tools-worker.service')
    if MODULE_DEB.is_file():
        assert request(ROUTE, test_channel)[0] == 303
        wait_for('up_to_date')
        with sqlite3.connect(db_path) as db:
            fixture = db.execute("INSERT INTO init_jobs(job_type,status) VALUES('fixture','running')").lastrowid
        try:
            assert request(ROUTE, MODULE_ACTION)[0] == 303
            wait_for('busy', timeout=180)
            assert 'Voir la dernière tentative'.encode() in request(MODULE)[1]
        finally:
            with sqlite3.connect(db_path) as db:
                db.execute('DELETE FROM init_jobs WHERE id=?', [fixture])
        worker = ('systemctl', 'show', 'pxe-tools-worker.service', '--property=InvocationID', '--value')
        previous = command(*worker, capture_output=True, text=True).stdout
        assert request(ROUTE, MODULE_ACTION)[0] == 303
        wait_for('installed', timeout=240)
        result = json.loads(request(ROUTE + '/status')[1])
        assert result['message'] == 'Le module Ansible est installé.'
        assert not result['available'] and result['installed']['pxe-tools-ansible'] == current
        assert result['installed']['pxe-tools'] == target
        assert b'name="action" value="install-ansible"' not in request(MODULE)[1]
        assert b'name="ansible_enabled" value="on">' in request(MODULE)[1]
        assert request(MODULE, ACTIVATE_MODULE)[0] == 303
        assert b'name="ansible_enabled" value="on" checked' in request(MODULE)[1]
        assert request(MODULE, {})[0] == 303
        assert request(MODULE, ACTIVATE_MODULE)[0] == 303
        assert request(ROUTE, MODULE_ACTION)[0] == 303
        assert json.loads(request(ROUTE + '/status')[1])['phase'] == 'installed'
        deadline = time.monotonic() + 15
        while command(*worker, capture_output=True, text=True).stdout == previous:
            assert time.monotonic() < deadline, 'Ansible package did not restart the PXE worker'
            time.sleep(0.5)
        command('systemctl', 'is-active', '--quiet', 'pxe-tools-worker.service')
        with sqlite3.connect(db_path) as db:
            assert db.execute("SELECT value FROM settings WHERE key='ansible_enabled'").fetchone() == ('on',)
            assert db.execute("SELECT COUNT(*) FROM actions WHERE status IN ('queued','running')").fetchone() == (0,)
        print('Installed the optional module from signed APT in the console, restarted the worker and preserved the core version.')
    print('Native web-triggered signed APT update restored HTTPS, SQLite, the master key and TLS.')


if __name__ == '__main__':
    os.umask(0o022)
    if sys.argv[2:] == ['--welcome']:
        welcome_install(sys.argv[1])
    else:
        main()
