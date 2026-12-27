#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Run the normal worker and real Ansible in an isolated GitHub Actions container."""
from contextlib import closing, ExitStack
from hashlib import sha256
import grp
import json
import os
from pathlib import Path
import pwd
import re
import secrets
import socket
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time

from test_server_initial_setup import Client, ConfirmationInputs, debian_boot_fixture, generate_tls_pair, setup

PROJECT = Path(__file__).resolve().parents[2]
FILES = {
    'playbooks/base.yml': '''- hosts: all
  gather_facts: false
  pre_tasks:
    - name: Read the effective execution account
      ansible.builtin.command: /usr/bin/id -un
      changed_when: false
      register: approved_account
    - name: Confirm the dedicated unprivileged account
      ansible.builtin.assert:
        that: approved_account.stdout == "pxe-tools-ansible"
        success_msg: Effective account is pxe-tools-ansible
    - name: Hash the five approved files
      ansible.builtin.stat:
        path: "{{ playbook_dir }}/../{{ item.key }}"
        checksum_algorithm: sha256
      loop: "{{ approved_hashes | dict2items }}"
      register: approved_check
    - name: Confirm every checksum
      ansible.builtin.assert:
        that:
          - item.stat.checksum == item.item.value
        success_msg: Approved file checksum matched
      loop: "{{ approved_check.results }}"
  roles: [base]
''',
    'roles/base/meta/main.yml': 'dependencies: [audit_fixture]\n',
    'roles/base/tasks/main.yml': '- ansible.builtin.debug:\n    msg: PINNED_APPROVED_BYTES\n',
    'roles/audit_fixture/tasks/main.yml': '- ansible.builtin.debug:\n    msg: PINNED_APPROVED_DEPENDENCY\n',
    'collections/requirements.yml': 'collections: []\n',
}


def digest(raw):
    return sha256(raw.encode()).hexdigest()


def git(path, *args):
    return subprocess.check_output(['git', '-c', 'safe.directory=*', '-C', path, *args], text=True, timeout=10,
                                   env={'PATH': '/usr/bin:/bin', 'GIT_CONFIG_NOSYSTEM': '1',
                                        'GIT_CONFIG_GLOBAL': '/dev/null', 'GIT_ALLOW_PROTOCOL': 'file',
                                        'GIT_TERMINAL_PROMPT': '0'})


def make_receipt(root):
    checkout = root / 'source'
    checkout.mkdir()
    git(checkout, 'init', '-q', '--initial-branch=main')
    for path, content in FILES.items():
        dest = checkout / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(content)
    git(checkout, 'add', '.')
    def commit():
        git(checkout, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
            'commit', '-qm', 'Fixture')
        return git(checkout, 'rev-parse', 'HEAD').strip()
    approved = commit()
    expected = {path: git(checkout, 'show', f'{approved}:{path}') for path in FILES}
    assert expected == FILES
    (checkout / 'roles/base/tasks/main.yml').write_text('# LATER_UNAPPROVED_BYTES\n')
    git(checkout, 'add', '.')
    assert commit() != approved
    checkout.rename(root / 'removed-source')
    return json.dumps({'schema_version': 1, 'role': 'base', 'revisions': {'Config': approved},
                       'playbook': 'playbooks/base.yml', 'files': {
                           path: {'content': content, 'sha256': digest(content)}
                           for path, content in expected.items()}})



def prepare_through_console(root, binary, config, database, master):
    repo = root / 'source'
    repo.mkdir()
    git(repo, 'init', '-q', '--initial-branch=main')
    url = 'https://github.com/example/pxe-fixture.git'
    git(repo, 'remote', 'add', 'origin', url)
    for path, content in FILES.items():
        dest = repo / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(content)
    (repo / 'profile.json').write_text(json.dumps({
        'schema_version': 1, 'name': 'CI', 'presets_path': 'host_vars',
        'paths': ['host_vars', 'playbooks', 'roles', 'collections'],
        'playbooks': {'base': 'playbooks/base.yml'}, 'ansible_approval_paths': sorted(FILES),
    }))
    (repo / 'host_vars').mkdir()
    (repo / 'host_vars/fixture.json').write_text('{"ignored":"model data is outside the approval"}')
    git(repo, 'add', '.')
    def commit():
        git(repo, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
            'commit', '-qm', 'Fixture')
        return git(repo, 'rev-parse', 'HEAD').strip()
    approved = commit()

    credentials, public, sessions = (root / name for name in ('credentials', 'public', 'sessions'))
    for path in (credentials, public, sessions):
        path.mkdir(mode=0o700)
    (credentials / 'setup-code').write_text(secrets.token_hex(24) + '\n')
    generate_tls_pair(credentials, 'localhost')
    with ExitStack() as reservations:
        ports = []
        for _ in range(2):
            sock = reservations.enter_context(socket.socket())
            sock.bind(('127.0.0.1', 0))
            ports.append(sock.getsockname()[1])
    env = {
        'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8', 'PYTHONDONTWRITEBYTECODE': '1',
        'AUTH_MODE': 'local', 'CREDENTIALS_DIRECTORY': str(credentials), 'HTTP_ROOT': str(public),
        'PXE_DB_DRIVER': 'sqlite', 'PXE_DB_PATH': str(database), 'PXE_SETUP_DATA_ROOT': str(root),
        'PXE_HTTP_PORT': str(ports[0]), 'PXE_HTTPS_PORT': str(ports[1]), 'PXE_PUBLIC_HOST': 'pxe.example.test',
        'PXE_MASTER_KEY_PATH': str(master), 'PXE_ADMIN_BIND': '127.0.0.1', 'PXE_SESSION_DIR': str(sessions),
        'ANSIBLE_WORKDIR': str(repo),
    }
    client = Client(credentials, *ports)
    with subprocess.Popen([binary, '--serve-guided', config], env=env) as server:
        try:
            client.ready(server)
            authorization = setup(client, credentials, config, database)

            def request(path, **kwargs):
                return client.request(path, authorization=authorization, **kwargs)

            page = '/settings/ansible'
            with closing(sqlite3.connect(database)) as db, db:
                db.execute("UPDATE settings SET value='1' WHERE key='wizard_completed'")
                db.execute("INSERT OR REPLACE INTO settings VALUES('ansible_enabled','on',CURRENT_TIMESTAMP)")
            result = request(page, form={'section': 'git', 'repo_url': url, 'repo_branch': 'main',
                                        'repo_profile': 'profile.json', 'approved_sources': 'on'})
            assert result[0] == 303, result
            worker = PROJECT / 'app/worker.py'
            runtime_env = {**env, 'PXE_RUST_GUIDED': '1', 'PXE_ANSIBLE_MODE': 'system',
                           'GIT_ALLOW_PROTOCOL': 'file'}
            subprocess.run(['/usr/bin/python3', worker, '--rust-worker-step', 'runtime', config, database],
                           env=runtime_env, check=True, timeout=30)

            def form_for_revision(revision):
                status, _, body = request(page)
                assert status == 200 and revision.encode() in body, (status, body)
                match = re.search(rb'name="digest" value="([a-f0-9]{64})"', body)
                assert match and b'host_vars/fixture.json' not in body, body
                return {'section': 'approve-sources', 'role': 'base', 'digest': match[1].decode()}

            approval = form_for_revision(approved)
            assert client.request(page, form=approval)[0] == 401
            assert request(page, form=approval, origin='https://outside.example')[0] == 403
            with closing(sqlite3.connect(database)) as db, db:
                db.execute("INSERT INTO users(username,password_hash,permissions) SELECT 'reader',password_hash,? FROM users WHERE is_admin=1", (1 << 16,))
            assert client.request(page, form=approval, authorization='reader:fixture-password')[0] == 403
            assert request(page, form={**approval, 'digest': '0' * 64})[0] == 409
            (repo / 'host_vars/fixture.json').write_text('{"ignored":"new revision, same approved paths"}')
            git(repo, 'add', '.')
            previous, approved = approved, commit()
            assert previous != approved
            subprocess.run(['/usr/bin/python3', worker, '--rust-worker-step', 'runtime', config, database],
                           env=runtime_env, check=True, timeout=30)
            assert request(page, form=approval)[0] == 409
            with closing(sqlite3.connect(database)) as db:
                assert db.execute("SELECT value FROM settings WHERE key='ansible_approved_source:base'").fetchone() is None
            assert request(page, form=form_for_revision(approved))[0] == 303
            with closing(sqlite3.connect(database)) as db:
                raw, = db.execute("SELECT value FROM settings WHERE key='ansible_approved_source:base'").fetchone()
            receipt = json.loads(raw)
            assert receipt['revisions'] == {'Config': approved}
            assert receipt['files'] == {path: {'content': content, 'sha256': digest(content)}
                                       for path, content in FILES.items()}

            debian_boot_fixture(public, '13.7.0', 'amd64')
            extra = json.dumps({'approved_hashes': {path: digest(content) for path, content in FILES.items()}})
            mac = '02:00:00:00:08:01'
            hardware = {'inventory': {'boot_mode': 'BIOS'}, 'boot_mac': mac,
                        'interfaces': [{'mac': mac}], 'disks': [
                            {'name': 'vda', 'serial': 'CI-ONLY', 'size_bytes': 12000000000}]}
            with closing(sqlite3.connect(database)) as db, db:
                db.execute("UPDATE settings SET value='on' WHERE key='pxe_enabled'")
                db.execute("INSERT INTO machines(id,mac,hostname,status,boot_arch,inventory_json) VALUES(1,?,'fixture-1','discovered','amd64',?)",
                           (mac, json.dumps(hardware)))
                db.execute("""INSERT INTO presets(id,name,distro,variant,codename,partition_mode,network_mode,root_login_mode,
                             admin_user_login,admin_user_pwhash,ansible_role,ansible_extra_vars)
                             VALUES(1,'CI','debian','debian','trixie','default','dhcp','disabled','fixture',?,'base',?)""",
                           ('$6$fixture$' + 'a' * 86, extra))
                db.execute("""INSERT INTO os_images(id,distro,version,arch,codename,version_full,enabled,status)
                             VALUES(1,'debian','13.7.0','amd64','trixie','13.7.0',1,'downloaded')""")
            install = {'hostname': 'fixture-1', 'image': 1, 'preset': 1, 'disk': '/dev/vda:CI-ONLY'}
            result = request('/admin/inventaire/1/install-preview', form=install)
            assert result[0] == 409 and 'Variables Ansible non approuvées'.encode() in result[2], result
            status, _, body = request(page)
            match = re.search(rb'value="approve-variables"><input type="hidden" name="digest" value="([a-f0-9]{64})"', body)
            assert status == 200 and match, (status, body)
            approval = {'section': 'approve-variables', 'digest': match[1].decode()}
            assert client.request(page, form=approval, authorization='reader:fixture-password')[0] == 403
            assert request(page, form={**approval, 'digest': '0' * 64})[0] == 409
            assert request(page, form=approval)[0] == 303
            result = request('/admin/inventaire/1/install-preview', form=install)
            assert result[0] == 200 and digest(raw).encode() in result[2], result
            confirmation = {**ConfirmationInputs(result[2]).values, 'confirm': 'yes'}
            result = request('/admin/inventaire/1/install/advanced', form=confirmation)
            assert result[0] == 303 and result[1] == '/tasks/1', result
            with closing(sqlite3.connect(database)) as db, db:
                assert db.execute('SELECT action_id,machine_id,receipt,digest FROM ansible_action_sources').fetchone() == (1, 1, raw, digest(raw))
                db.execute("UPDATE settings SET value='off' WHERE key='pxe_enabled'")
                db.execute("UPDATE actions SET status='running' WHERE id=1")
                db.execute("UPDATE machines SET status='installed' WHERE id=1")
                # Simulate the OS handoff only. The approval and action above come from HTTP.
                db.execute('DELETE FROM init_jobs')
            print('PASS HTTPS console : droits, origine, révision du formulaire obsolète, approbation explicite et confirmation Debian.', flush=True)
        finally:
            server.terminate()

    (repo / 'roles/base/tasks/main.yml').write_text('# LATER_UNAPPROVED_BYTES\n')
    git(repo, 'add', '.')
    changed = commit()
    assert changed != approved
    repo.rename(root / 'removed-source')
    print(f'Révision approuvée {approved}, branche avancée à {changed}, checkout retiré.', flush=True)


def exercise(root, binary, fault):
    config, database = root / 'db.conf', root / 'db.sqlite'
    master = root / 'master.key'
    master.write_bytes(secrets.token_bytes(32))
    master.chmod(0o600)
    if not fault:
        prepare_through_console(root, binary, config, database, master)
    else:
        config.write_text(json.dumps({'driver': 'sqlite', 'path': str(database)}))
    sql = sqlite3.connect(database)
    try:
        if fault:
            raw = make_receipt(root)
            plan = {'ansible_role': 'base', '_pending_action_id': 1}
            if fault != 'local':
                plan['_approved_ansible_source'] = digest(raw)
            sql.executescript((PROJECT / 'app/db/schema.sqlite.sql').read_text())
            sql.executescript('CREATE TABLE ansible_action_sources(action_id INTEGER PRIMARY KEY,machine_id INTEGER,receipt TEXT,digest TEXT);')
            sql.executemany('INSERT OR REPLACE INTO settings(key,value) VALUES (?,?)', [
                ('ansible_enabled', 'on'), ('pxe_enabled', 'off'), ('catalog_auto_refresh_enabled', 'off'),
                ('ansible_approved_sources', 'off' if fault in ('local', 'disabled') else 'on'),
            ])
            sql.execute("INSERT INTO machines(id,mac,hostname,status,install_config_json) VALUES(1,'02:00:00:00:08:01','fixture-1','installed',?)", (json.dumps(plan),))
            sql.execute("INSERT INTO actions(id,machine_id,type,status,token) VALUES(1,1,'install_only','running','fixture-only')")
            if fault not in ('local', 'absent'):
                sql.execute('INSERT INTO ansible_action_sources VALUES(1,?,?,?)', (
                    2 if fault == 'target' else 1, '{}' if fault == 'altered' else raw, digest(raw)))
        for checkpoint in ('os_first_boot_expected', 'os_first_boot'):
            sql.execute("INSERT INTO machine_events(machine_id,action_id,checkpoint,level,message) VALUES(1,1,?,'info','synthetic')", (checkpoint,))
        sql.execute("INSERT INTO installations(id,machine_id,action_id,install_status,ansible_status) VALUES(1,1,1,'success','pending')")
        sql.commit()
        database.chmod(0o600)
        tftp = root / 'tftp'
        tftp.mkdir()
        for name in ('grubx64.efi', 'lpxelinux.0'):
            (tftp / name).touch()  # Avoid queuing unrelated bootstrap jobs.
        vault = root / 'vault'
        vault.mkdir(mode=0o700)
        # Readable to the unprivileged Ansible runtime, which cannot read SQLite.
        inventory = root / 'inventory'
        inventory.write_text('fixture-1 ansible_connection=local ansible_python_interpreter=/usr/bin/python3\n')
        inventory.chmod(0o644)
        checkout = root / 'local'
        if fault == 'local':
            (checkout / 'playbooks').mkdir(parents=True)
            (checkout / 'playbooks/base.yml').write_text(
                '- hosts: all\n  gather_facts: false\n  tasks:\n'
                '    - ansible.builtin.debug:\n        msg: LOCAL_WORKSPACE_BYTES\n'
                # A run that only debugs counts as having done nothing on the machine.
                '    - ansible.builtin.command: /bin/true\n')
        env = {
            'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8', 'PYTHONDONTWRITEBYTECODE': '1',
            'PXE_DB_PATH': str(database), 'PXE_RUST_GUIDED': '1', 'PXE_ANSIBLE_MODE': 'system',
            'PXE_MASTER_KEY_PATH': str(master), 'PXE_VAULT_UNLOCK_DIR': str(vault),
            'ANSIBLE_WORKDIR': str(checkout), 'ANSIBLE_INVENTORY': str(inventory),
            'TFTP_ROOT': str(tftp), 'WORKER_POLL_S': '1',
        }
        log = root / 'worker.log'
        with log.open('wb') as output:
            worker = subprocess.Popen([binary, '--work-guided', config, PROJECT / 'app/worker.py'],
                                      env=env, stdout=output, stderr=subprocess.STDOUT,
                                      start_new_session=True)
            try:
                deadline = time.monotonic() + 35
                unlocked = False
                while time.monotonic() < deadline:
                    status, transcript = sql.execute('SELECT ansible_status,ansible_log FROM installations WHERE id=1').fetchone()
                    if status in ('success', 'failed'):
                        break
                    if worker.poll() is not None:
                        raise AssertionError(log.read_text())
                    if not unlocked and 'Boucle Rust active' in log.read_text():
                        unlock = vault / 'unlock'
                        unlock.write_text('synthetic-only\n')
                        unlock.chmod(0o600)
                        unlocked = True
                    time.sleep(.15)
                else:
                    raise AssertionError(log.read_text())
            finally:
                os.killpg(worker.pid, signal.SIGTERM)
                worker.wait(timeout=10)
        transcript = transcript or ''
        if fault in ('', 'local'):
            assert status == 'success', (transcript, log.read_text())
            if fault == 'local':
                assert 'LOCAL_WORKSPACE_BYTES' in transcript
            else:
                assert 'Confirm every checksum' in transcript
                assert 'Effective account is pxe-tools-ansible' in transcript
                print('Compte effectif vérifié par le playbook : pxe-tools-ansible')
                assert transcript.count('Approved file checksum matched') == len(FILES), transcript
                print('SHA-256 vérifiés par le playbook :', json.dumps(
                    {path: digest(content) for path, content in FILES.items()}, sort_keys=True))
                assert 'PINNED_APPROVED_BYTES' in transcript and 'PINNED_APPROVED_DEPENDENCY' in transcript
                assert 'LATER_UNAPPROVED_BYTES' not in transcript
            assert 'ansible-playbook exit code = 0' in transcript
        else:
            assert status == 'failed' and 'Reçu des sources Ansible refusé' in transcript
            assert 'ansible-playbook' not in transcript
            assert (vault / 'unlock').is_file(), 'Refusal consumed the launch credential'
        print(f'PASS --work-guided, Ansible réel et inventaire local jetable ({fault or "pinned"})', flush=True)
    finally:
        sql.close()


def main():
    if (os.environ.get('GITHUB_ACTIONS') != 'true' or not Path('/.dockerenv').exists()
            or sys.platform != 'linux' or os.geteuid() != 0
            or {item.name for item in Path('/sys/class/net').iterdir()} != {'lo'}
            or os.path.lexists('/etc/pxe-tools/db.conf')):
        raise SystemExit('Requires a disposable GitHub Actions Linux container without appliance configuration, with --network none.')
    account = pwd.getpwnam('pxe-tools-ansible')
    assert account.pw_uid != 0 and account.pw_gid == grp.getgrnam('pxe-tools-ansible').gr_gid
    assert Path('/usr/bin/ansible-playbook').is_file()
    binary = Path(sys.argv[1]).resolve(strict=True)
    for fault in ('', 'altered', 'absent', 'target', 'disabled', 'local'):
        with tempfile.TemporaryDirectory(prefix='pxe-ansible-real-ci-') as tmp:
            root = Path(tmp)
            root.chmod(0o755)
            exercise(root, binary, fault)


if __name__ == '__main__':
    main()
