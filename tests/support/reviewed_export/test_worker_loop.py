"""Run the real Rust queue consumer against the local qualification fixture."""

from contextlib import contextmanager
from html import unescape
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

from test_entrypoints import QUALIFICATION, ROOT, candidate, exercise_console, git, project_git

JOB = 'preset:qualification_export'


def review_check(root, binary, origin, database, env, client, request, rows, change):
    # Isolate native service startup from PXE assets and legacy synchronization.
    # These are inert markers in a dedicated temporary directory.
    tftp = root / 'tftp'
    tftp.mkdir()
    for name in ('grubx64.efi', 'lpxelinux.0'):
        (tftp / name).touch()
    workspace = root / 'worker-scratch'
    workspace.mkdir()
    env = {**env, 'PXE_RUST_GUIDED': '1', 'PXE_RUST_DIRECT_HTTP': '0',
           'PXE_APT_CONSOLE_UPDATES': '0', 'PXE_SERVICE_MANAGER': 'none',
           'PXE_ANSIBLE_RUNTIME': '', 'PXE_ANSIBLE_MODE': 'volume',
           'PYTHONDONTWRITEBYTECODE': '1', 'WORKER_POLL_S': '1',
           'TFTP_ROOT': str(tftp), 'BOOTSTRAP_SCRIPTS_DIR': str(workspace),
           'BOOTSTRAP_TEMPLATES_DIR': str(workspace), 'POSTBOOT_OUTPUT_DIR': str(workspace)}
    for key in ('preset_git_enabled', 'ansible_enabled', 'pxe_enabled', 'catalog_auto_refresh_enabled'):
        change("INSERT OR REPLACE INTO settings(key,value) VALUES (?,'off')", (key,))
    # The native service invokes /usr/bin/python3 for its unrelated runtime probe.
    # On macOS, forward to the interpreter running this test and to the real helper.
    helper = workspace / 'worker-python.py'
    real_helper = ROOT / 'app/worker.py'
    helper.write_text('import os, sys\n'
                      f'os.execv({sys.executable!r}, [{sys.executable!r}, {str(real_helper)!r}, *sys.argv[1:]])\n')
    config = root / 'conf/db.conf'
    assert database.is_file() and config.is_file()

    def wait_for(process, log, condition):
        until = time.monotonic() + 15
        while time.monotonic() < until:
            if process.poll() is not None:
                raise AssertionError(f'La boucle du worker est sortie : {log.read_text()}')
            if condition():
                return
            time.sleep(0.1)
        raise AssertionError(f'État attendu absent : {log.read_text()}')

    @contextmanager
    def worker(label):
        log = workspace / (label + '.log')
        with log.open('wb') as output:
            process = subprocess.Popen([binary, '--work-guided', config, helper], env=env,
                                       stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT)
            try:
                wait_for(process, log, lambda: 'Boucle Rust active' in log.read_text())
                yield process, log
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
                print(f'--- Journal du worker — {label} ---')
                print(log.read_text().rstrip())

    def jobs():
        return rows('SELECT id,status FROM init_jobs WHERE job_type=? ORDER BY id', (JOB,))

    preset = change("INSERT INTO presets(name,distro,codename,admin_user_login,ansible_role) "
                    "VALUES('Fixture','debian','trixie','fixture','base')")
    detail = f'/presets/{preset}'
    review = detail + '/review-git'
    initial = candidate.head(origin)

    def preview():
        response = request(review)
        assert response[0] == 200
        page = response[2].decode()
        fingerprint = re.search(r'name="fingerprint" value="([a-f0-9]{64})"', page)[1]
        document = unescape(re.search(r'<pre>(.*?)</pre>', page, re.S)[1])
        return {'fingerprint': fingerprint}, document.encode()

    with worker('option-absente') as (process, log):
        wait_for(process, log, lambda: bool(rows(
            "SELECT value FROM settings WHERE key='ansible_runtime_status'")))
        assert request(review)[0] == 404
        assert request(review, form={'fingerprint': '0' * 64})[0] == 404
        assert jobs() == [] and candidate.head(origin) == initial
    print('PASS option absente : aucune tâche, aucun changement de référence.')

    change("INSERT INTO settings(key,value) VALUES (?,'on')", (QUALIFICATION,))
    first, _ = preview()
    assert request(review, form=first)[:2] == (303, review)
    pending, = jobs()
    assert pending[1] == 'pending' and candidate.head(origin) == initial
    change("UPDATE settings SET value='off' WHERE key=?", (QUALIFICATION,))

    with worker('refus-puis-export') as (process, log):
        wait_for(process, log, lambda: jobs() == [(pending[0], 'failed')])
        assert f'Tâche #{pending[0]} ({JOB})' in log.read_text()
        assert candidate.head(origin) == initial and request(review)[0] == 404
        print(f'PASS tâche #{pending[0]} consommée et refusée après désactivation ; référence intacte.')

        # A fresh parent gives the next review a distinct approval identity.
        seed = root / 'seed'
        git(seed, 'pull', '--ff-only', str(origin), 'main')
        git(seed, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
            'commit', '--allow-empty', '-qm', 'Nouvelle revue locale')
        git(seed, 'push', '-q', str(origin), 'HEAD:main')
        parent = candidate.head(origin)
        change("UPDATE settings SET value='on' WHERE key=?", (QUALIFICATION,))
        approval, document = preview()
        assert request(review, form=approval)[:2] == (303, review)
        assert request(review, form=approval)[:2] == (303, review)
        assert len(jobs()) == 2
        live = jobs()[-1][0]
        wait_for(process, log, lambda: jobs()[-1] == (live, 'success'))
        revision = candidate.head(origin)
        assert revision != parent and f'Tâche #{live} ({JOB})' in log.read_text()
        assert candidate.git(origin, 'show', revision + ':' + candidate.PATH) == document
        assert rows('SELECT saved_sha FROM preset_qualification_exports WHERE job_id=?', (live,)) == [(revision,)]
        assert ('Sauvegardé dans Git au SHA <code>' + revision).encode() in request(detail)[2]
        print(f'PASS tâche #{live} confirmée pendant la boucle, consommée une fois et sauvegardée au SHA {revision}.')

    assert log.read_text().count(f'Tâche #{pending[0]} ({JOB})') == 1
    assert log.read_text().count(f'Tâche #{live} ({JOB})') == 1

    change("DELETE FROM settings WHERE key='ansible_runtime_status'")
    with worker('redemarrage') as (process, log):
        wait_for(process, log, lambda: bool(rows(
            "SELECT value FROM settings WHERE key='ansible_runtime_status'")))
        assert request(review, form=approval)[:2] == (303, review)
        assert jobs() == [(pending[0], 'failed'), (live, 'success')]
        assert candidate.head(origin) == revision
        assert 'Tâche #' not in log.read_text()
    assert rows('SELECT job_type FROM init_jobs WHERE job_type<>?', (JOB,)) == []
    for table in ('machines', 'actions', 'installations'):
        assert rows(f'SELECT COUNT(*) FROM {table}') == [(0,)]
    print('PASS redémarrage : statut et SHA conservés, aucune tâche supplémentaire ni action PXE.')


if __name__ == '__main__':
    os.environ.update(GIT_ALLOW_PROTOCOL='file', GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1')
    with tempfile.TemporaryDirectory(prefix='pxe-reviewed-worker-loop-') as directory:
        root = Path(directory).resolve()
        exercise_console(root, Path(sys.argv[1]).resolve(strict=True), project_git(root), review_check)
