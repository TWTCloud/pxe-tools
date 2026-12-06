"""Small file-only Git/SQLite qualification with the real local Rust console."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import runpy
import secrets
import socket
import sqlite3
import subprocess
import sys
import tempfile
from threading import Barrier
from unittest.mock import patch

import candidate

ROOT = Path(__file__).resolve().parents[3]
console = runpy.run_path(str(ROOT / 'tests/integration/test_rust_initial_setup.py'))
fixture = runpy.run_path(str(ROOT / 'tests/integration/test_preset_git_name_collision.py'))
git, worker = fixture['git'], fixture['worker']
QUALIFICATION = 'preset_reviewed_export_qualification'
PASSWORD = 'fixture-only-valid-password'
WRITE = "job_type LIKE 'preset:push_github:%' OR job_type LIKE 'preset:delete_github:%'"


def project_git(root):
    origin = fixture['make_origin'](root)
    seed = root / 'seed'
    for name in ('Legacy deletion', 'Incoming only'):
        path = seed / 'presets' / (name.lower().replace(' ', '-') + '.json')
        path.parent.mkdir(exist_ok=True)
        path.write_text(json.dumps({
            'name': name, 'distro': 'debian', 'codename': 'trixie',
            'admin_user_login': 'fixture', 'admin_user_pwhash': '$6$fixture$' + 'a' * 86,
        }))
    for path in candidate.CLOSURE[2:]:
        item = seed / path
        item.parent.mkdir(parents=True, exist_ok=True)
        item.write_text('[]\n')
    git(seed, 'add', '.')
    git(seed, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
        'commit', '-qm', 'Entrées synthétiques')
    git(seed, 'push', '-q', str(origin), 'HEAD:main')
    return origin


def exercise_console(root, binary, origin, review_check=None):
    credentials, conf, data, public, sessions, checkout = (
        root / name for name in ('credentials', 'conf', 'data', 'public', 'sessions', 'checkout')
    )
    for path in (credentials, conf, data, public, sessions):
        path.mkdir(mode=0o700)
    git(root, 'clone', '-q', str(origin), str(checkout))
    config, database, master = conf / 'db.conf', data / 'db.sqlite', conf / 'master.key'
    master.write_bytes(secrets.token_bytes(32))
    master.chmod(0o600)
    code = secrets.token_hex(24)
    (credentials / 'setup-code').write_text(code + '\n')
    console['generate_tls_pair'](credentials, 'localhost')
    with ExitStack() as reservations:
        ports = []
        for _ in range(2):
            sock = reservations.enter_context(socket.socket())
            sock.bind(('127.0.0.1', 0))
            ports.append(sock.getsockname()[1])
    client = console['Client'](credentials, *ports)
    env = {**os.environ, 'AUTH_MODE': 'local', 'CREDENTIALS_DIRECTORY': str(credentials),
           'HTTP_ROOT': str(public), 'PXE_DB_DRIVER': 'sqlite', 'PXE_DB_PATH': str(database),
           'PXE_SETUP_DATA_ROOT': str(data), 'PXE_HTTP_PORT': str(ports[0]),
           'PXE_HTTPS_PORT': str(ports[1]), 'PXE_PUBLIC_HOST': 'pxe.example.test',
           'PXE_ADMIN_BIND': '127.0.0.1', 'PXE_SESSION_DIR': str(sessions),
           'PXE_MASTER_KEY_PATH': str(master), 'ANSIBLE_WORKDIR': str(checkout),
           'PXE_VAULT_UNLOCK_DIR': str(root / 'vault'), 'PXE_ANSIBLE_HOME': str(root / 'ansible-home')}
    if review_check:
        env['PXE_REVIEWED_EXPORT_FIXTURE_ROOT'] = str(root)
    server = subprocess.Popen([binary, '--serve-guided', config], env=env)
    try:
        client.ready(server)
        assert client.request('/init/admin', form={
            'code': code, 'username': 'operator', 'password': PASSWORD, 'password_confirm': PASSWORD,
        })[0] == 303
        with closing(sqlite3.connect(database)) as db, db:
            db.executemany('INSERT OR REPLACE INTO settings(key,value) VALUES (?,?)', [
                ('wizard_completed', '1'), ('ansible_repo_url', str(origin)),
                ('ansible_repo_branch', 'main'), ('ansible_repo_profile', 'profile.json'),
                ('preset_git_enabled', 'on'),
            ])

        def request(path, **kwargs):
            return client.request(path, authorization='operator:' + PASSWORD, **kwargs)

        def rows(query, args=()):
            with closing(sqlite3.connect(database)) as db:
                return db.execute(query, args).fetchall()

        def change(query, args=()):
            with closing(sqlite3.connect(database)) as db, db:
                return db.execute(query, args).lastrowid

        def schedule():
            subprocess.run([binary, '--schedule-worker-jobs', database, 'presets', checkout],
                           check=True, env=env)

        def dispatch(job):
            real_run = subprocess.run

            def execute(command, **kwargs):
                if command[:2] == ['/usr/lib/pxe-tools/pxe-tools-rust', '--import-preset']:
                    assert command[2:] == ['/etc/pxe-tools/db.conf']
                    command = [binary, '--import-preset', config]
                return real_run(command, **kwargs)

            with patch.dict(os.environ, {'PXE_RUST_GUIDED': '1'}), \
                    patch.object(worker, 'DB_PATH', str(database)), \
                    patch.object(worker, 'WORKDIR', str(checkout)), \
                    patch.object(worker.subprocess, 'run', execute):
                worker.rust_worker_step('job', str(config), str(database), str(job))
            return rows('SELECT status, message FROM init_jobs WHERE id=?', (job,))[0]

        def enqueue(kind, status='pending'):
            return change("INSERT INTO init_jobs(job_type,status,ended_at) "
                          "VALUES(?,?,datetime('now','-6 minutes'))", (kind, status))

        def edit(path, name, description=''):
            return request(path, form={'_method': 'PUT', 'name': name, 'login': 'fixture',
                                       'description': description})[0]

        def model(name, qualification):
            before = len(rows('SELECT id FROM init_jobs WHERE ' + WRITE))
            assert request('/presets', form={'name': name, 'login': 'fixture',
                           'password': PASSWORD, 'confirm': PASSWORD})[0] == 303
            model_id, = rows('SELECT id FROM presets WHERE name=?', (name,))[0]
            path = f'/presets/{model_id}'
            pushes = f'preset:push_github:{model_id}'
            after = len(rows('SELECT id FROM init_jobs WHERE ' + WRITE))
            assert after - before == (0 if qualification else 1)
            if not qualification:
                change('DELETE FROM init_jobs WHERE job_type=?', (pushes,))
            assert edit(path, name, 'Fictif') == 303
            assert rows('SELECT description FROM presets WHERE id=?', (model_id,)) == [('Fictif',)]
            assert rows('SELECT job_type FROM init_jobs WHERE job_type=?', (pushes,)) == (
                [] if qualification else [(pushes,)])
            if not qualification:
                change('DELETE FROM init_jobs WHERE job_type=?', (pushes,))
            assert request(path+'/options', form={'network_mode': 'dhcp'})[0] == 303
            assert rows('SELECT job_type FROM init_jobs WHERE job_type=?', (pushes,)) == (
                [] if qualification else [(pushes,)])
            if not qualification:
                change('DELETE FROM init_jobs WHERE job_type=?', (pushes,))
            assert (b'Publier le mod' in request(path)[2]) is not qualification
            barrier = Barrier(2)

            def confirm(_):
                barrier.wait(timeout=5)
                return request(path+'/push-github', form={})[:2]

            with ThreadPoolExecutor(max_workers=2) as pool:
                results = list(pool.map(confirm, range(2)))
            assert results[0] == results[1]
            assert results[0][0] == (409 if qualification else 303)
            assert rows('SELECT job_type FROM init_jobs WHERE job_type=?', (pushes,)) == (
                [] if qualification else [(pushes,)])
            if not qualification:
                confirmed, = rows("SELECT id FROM init_jobs WHERE job_type=?", (pushes,))[0]
                before_dispatch = candidate.head(origin)
                status, message = dispatch(confirmed)
                assert status == 'failed' and 'Export du modèle refusé' in message
                change("UPDATE init_jobs SET ended_at=datetime('now','-6 minutes') WHERE id=?", (confirmed,))
                schedule()
                retry, = rows("SELECT id FROM init_jobs WHERE job_type=? AND status='pending'", (pushes,))[0]
                assert retry != confirmed and dispatch(retry)[0] == 'failed'
                assert candidate.head(origin) == before_dispatch
                change('DELETE FROM init_jobs WHERE job_type=?', (pushes,))
            assert edit(path, name + ' Renamed') == 303
            assert request(path, form={'_method': 'DELETE'})[:2] == (303, '/presets')
            assert rows('SELECT job_type FROM init_jobs WHERE ' + WRITE + ' ORDER BY id') == (
                [] if qualification else [
                    (f'preset:delete_github:{name.lower()}',),
                    (pushes,),
                    (f'preset:delete_github:{name.lower()}-renamed',),
                ])

        if review_check:
            return review_check(root, binary, origin, database, env, client, request, rows, change)

        model('Legacy', False)
        change('DELETE FROM init_jobs')
        kind = 'preset:delete_github:legacy-deletion'
        enqueue(kind, 'failed')
        schedule()
        retry, = rows('SELECT id FROM init_jobs WHERE job_type=? AND status=\'pending\'', (kind,))[0]
        prior = candidate.head(origin)
        assert dispatch(retry)[0] == 'success'
        assert candidate.head(origin) != prior
        assert 'presets/legacy-deletion.json' not in git(origin, 'ls-tree', '-r', '--name-only', 'HEAD').decode()
        print('PASS hors mode : console création/édition/options/publication double/renommage/suppression ; reprises réelles, push refusé par la garde existante et retrait Git exécuté.')

        change('DELETE FROM init_jobs')
        change('INSERT INTO settings(key,value) VALUES (?,\'on\')', (QUALIFICATION,))
        model('Reviewed', True)
        assert b'Synchroniser depuis Git' in request('/presets')[2]
        queued_pull = request('/presets/pull-github', form={})
        assert queued_pull[0] == 303 and queued_pull[1].startswith('/jobs/'), queued_pull
        change('DELETE FROM init_jobs')
        prior = candidate.head(origin)
        enqueue('preset:delete_github:missing', 'failed')
        pending_delete = enqueue('preset:delete_github:incoming-only')
        pending_push = enqueue('preset:push_github:900')
        schedule()
        pull, = rows("SELECT id FROM init_jobs WHERE job_type='preset:pull_github'")[0]
        assert dispatch(pull)[0] == 'success'
        assert rows("SELECT name FROM presets WHERE name='Incoming only'") == [('Incoming only',)]
        for job in (pending_delete, pending_push):
            status, message = dispatch(job)
            assert status == 'failed' and 'mode qualification' in message, (status, message)
        assert candidate.head(origin) == prior and git(checkout, 'status', '--porcelain') == b''
        assert rows('SELECT COUNT(*) FROM actions') == [(0,)]
        print('PASS qualification : zéro tâche sortante via console, reprise historique inhibée, worker refuse push/retrait, import entrant effectif.')
    finally:
        server.terminate()
        server.wait(timeout=10)


def exercise_confirmation(root, origin):
    database = root / 'review.sqlite'
    parent = candidate.head(origin)
    deps = {path: candidate.blob(origin, parent, path) for path in candidate.CLOSURE}
    row = dict(zip(candidate.FIELDS, ('Fixture', 'debian', 'trixie', 'debian', 'dhcp',
                                    'default', 'fixture', 'disabled', 'base'), strict=True))
    with closing(sqlite3.connect(database)) as db, db:
        db.executescript(candidate.SCHEMA)
        db.execute('UPDATE export_option SET enabled=1')
    barrier = Barrier(2)

    def confirm(_):
        with closing(sqlite3.connect(database)) as db:
            barrier.wait(timeout=5)
            return candidate.validate(db, origin, row, worker, True, parent, None, deps)

    with patch.object(worker, '_REVIEWED_PRESET_EXPORTS', (row,)):
        with ThreadPoolExecutor(max_workers=2) as pool:
            jobs = list(pool.map(confirm, range(2)))
    assert jobs[0] == jobs[1]
    seed = root / 'seed'
    git(seed, 'pull', '--ff-only', str(origin), 'main')
    git(seed, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
        'commit', '--allow-empty', '-qm', 'Dérive entre validation et traitement')
    git(seed, 'push', '-q', str(origin), 'HEAD:main')
    changed = candidate.head(origin)
    with closing(sqlite3.connect(database)) as db:
        assert db.execute('SELECT COUNT(*) FROM reviewed_exports').fetchone() == (1,)
        try:
            candidate.publish(db, origin, jobs[0])
        except candidate.Refused:
            pass
        else:
            raise AssertionError('La révision approuvée ne correspond plus au parent courant')
        assert db.execute('SELECT state,revision FROM reviewed_exports').fetchone() == ('failed', None)
    assert candidate.head(origin) == changed
    assert candidate.blob(origin, changed, candidate.PATH) is None
    print('PASS adaptateur : deux vraies confirmations simultanées donnent la même tentative ; dérive Git avant traitement refusée.')
    with closing(sqlite3.connect(database)) as db, db:
        db.execute('CREATE TABLE local_draft(body BLOB NOT NULL)')
        db.execute('INSERT INTO local_draft VALUES (?)', (candidate.encode(row),))
        payload, = db.execute('SELECT body FROM local_draft').fetchone()
        db.commit()
        with patch.object(worker, '_REVIEWED_PRESET_EXPORTS', (row,)):
            job = candidate.validate(db, origin, json.loads(payload), worker, True, changed, None, deps)
        db.execute('UPDATE local_draft SET body=?',
                   (candidate.encode({**row, 'name': 'Modification locale fictive'}),))
        db.commit()
        revision = candidate.publish(db, origin, job)
    assert candidate.git(origin, 'show', revision + ':' + candidate.PATH) == payload
    print('PASS adaptateur : une édition locale après confirmation ne remplace pas les octets approuvés.')


if __name__ == '__main__':
    os.environ.update(GIT_ALLOW_PROTOCOL='file', GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1')
    with tempfile.TemporaryDirectory(prefix='pxe-reviewed-qualification-') as directory:
        root = Path(directory).resolve()
        origin = project_git(root)
        exercise_console(root, Path(sys.argv[1]).resolve(strict=True), origin)
        exercise_confirmation(root, origin)
