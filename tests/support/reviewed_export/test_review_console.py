"""Exercise the qualification review through HTTPS and the native job handler."""

from concurrent.futures import ThreadPoolExecutor
from html import unescape
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from threading import Barrier

from test_entrypoints import PASSWORD, QUALIFICATION, candidate, exercise_console, git, project_git

JOB = 'preset:qualification_export'


def review_check(root, binary, origin, database, env, client, request, rows, change):
    preset = change("INSERT INTO presets(name,distro,codename,admin_user_login,ansible_role) "
                    "VALUES('Fixture','debian','trixie','fixture','base')")
    detail = f'/presets/{preset}'
    path = detail + '/review-git'
    assert b'/review-git' not in request(detail)[2]
    assert request(path)[0] == 404
    assert request(path, form={'fingerprint': '0' * 64})[0] == 404
    assert rows("SELECT name FROM sqlite_master WHERE name='preset_qualification_exports'") == []
    change('INSERT INTO settings(key,value) VALUES (?,\'on\')', (QUALIFICATION,))
    assert path.encode() in request(detail)[2]
    assert 'Enregistré localement'.encode() in request(detail)[2]
    assert client.request(path)[0] == 401
    for username, permission in [('reader', 12), ('editor', 13)]:
        change("INSERT INTO users(username,password_hash,managed_password_hash,permissions) "
               "SELECT ?,password_hash,managed_password_hash,? FROM users WHERE username='operator'",
               (username, 1 << permission))

    def editor(**kwargs):
        return client.request(path, authorization='editor:' + PASSWORD, **kwargs)

    def json_preview():
        headers = {}
        status, _, page = editor(response_headers=headers)
        assert status == 200 and headers['cache-control'] == 'no-store'
        page = page.decode()
        document = unescape(re.search(r'<pre>(.*?)</pre>', page, re.S)[1])
        approval = re.search(r'name="fingerprint" value="([a-f0-9]{64})"', page)[1]
        assert set(json.loads(document)) == set(candidate.FIELDS)
        assert not any(key in page for key in ('admin_user_pwhash', 'admin_user_pubkeys', 'ansible_extra_vars'))
        return page, document, {'fingerprint': approval}

    def move_parent():
        seed = root / 'seed'
        git(seed, 'pull', '--ff-only', str(origin), 'main')
        git(seed, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
            'commit', '--allow-empty', '-qm', 'Dérive Git synthétique')
        git(seed, 'push', '-q', str(origin), 'HEAD:main')
        return candidate.head(origin)

    def jobs():
        return rows('SELECT id,status FROM init_jobs WHERE job_type=? ORDER BY id', (JOB,))

    def process(job):
        subprocess.run([binary, '--run-reviewed-preset-export', database, str(job)],
                       check=True, env=env)

    assert client.request(path, authorization='reader:' + PASSWORD)[0] == 403
    original = candidate.head(origin)
    page, _, approval = json_preview()
    assert original in page and jobs() == []
    assert client.request(path, authorization='reader:' + PASSWORD, form=approval)[0] == 403
    assert editor(form=approval, origin='https://outside.example')[0] == 403
    assert editor(raw_body='fingerprint=' + approval['fingerprint'],
                  extra_headers={'Content-Type': 'application/x-www-form-urlencoded'})[0] == 403
    assert editor(form={**approval, 'document': 'valeur-non-approuvée'})[0] == 422
    assert jobs() == []

    change("UPDATE presets SET admin_user_pubkeys='CANARY-SYNTHETIQUE' WHERE id=?", (preset,))
    leaked = editor()[2]
    assert b'CANARY-SYNTHETIQUE' not in leaked and b'<pre>' not in leaked
    assert editor(form=approval)[0] == 409 and jobs() == []
    change('UPDATE presets SET admin_user_pubkeys=NULL WHERE id=?', (preset,))

    change("UPDATE settings SET value='https://outside.example/repo.git' WHERE key='ansible_repo_url'")
    assert b'<pre>' not in editor()[2] and editor(form=approval)[0] == 409
    change("UPDATE settings SET value=? WHERE key='ansible_repo_url'", (str(origin),))

    moved = move_parent()
    assert moved != original and editor(form=approval)[0] == 409 and jobs() == []
    _, _, approval = json_preview()
    assert editor(form=approval)[0] == 303
    first, = jobs()
    moved_again = move_parent()
    process(first[0])
    assert jobs() == [(first[0], 'failed')] and candidate.head(origin) == moved_again
    assert candidate.blob(origin, moved_again, candidate.PATH) is None
    retry = f'/api/init-retry-job/{first[0]}'
    assert retry.encode() not in request(f'/jobs/{first[0]}')[2]
    assert request(retry, form={})[0] == 303
    assert jobs() == [(first[0], 'failed')]
    print('PASS console : mode désactivé, droits, CSRF, aperçu limité, URL extérieure et dérives Git refusées.')

    _, _, approval = json_preview()
    assert editor(form=approval)[0] == 303
    changed_locally = jobs()[-1][0]
    change("UPDATE presets SET description='dérive locale fictive' WHERE id=?", (preset,))
    process(changed_locally)
    assert jobs()[-1] == (changed_locally, 'failed') and candidate.head(origin) == moved_again
    change('UPDATE presets SET description=NULL WHERE id=?', (preset,))

    move_parent()
    _, _, approval = json_preview()
    assert editor(form=approval)[0] == 303
    disabled_job = jobs()[-1][0]
    change('UPDATE settings SET value=\'off\' WHERE key=?', (QUALIFICATION,))
    process(disabled_job)
    assert jobs()[-1] == (disabled_job, 'failed')
    assert request(path)[0] == 404
    change('UPDATE settings SET value=\'on\' WHERE key=?', (QUALIFICATION,))

    parent = move_parent()
    _, document, approval = json_preview()
    barrier = Barrier(2)

    def confirm(_):
        barrier.wait(timeout=5)
        return editor(form=approval)[:2]

    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(confirm, range(2)))
    assert results == [(303, path), (303, path)]
    assert len(jobs()) == 4 and jobs()[-1][1] == 'pending'
    assert b'Export en file' in request(detail)[2] and candidate.head(origin) == parent
    job = jobs()[-1][0]
    process(job)
    sha = candidate.head(origin)
    assert sha != parent and jobs()[-1] == (job, 'success')
    assert candidate.git(origin, 'show', sha + ':' + candidate.PATH) == document.encode()
    assert candidate.git(origin, 'diff-tree', '--no-commit-id', '--name-only', '-r',
                         parent, sha).splitlines() == [candidate.PATH.encode()]
    assert ('Sauvegardé dans Git au SHA <code>' + sha).encode() in request(detail)[2]
    assert editor(form=approval)[0] == 303 and len(jobs()) == 4
    assert b'Confirmer cet export' not in editor()[2]
    process(job)
    assert candidate.head(origin) == sha

    # Simulate the durable Git ref already advanced while SQLite still shows pending.
    change("UPDATE init_jobs SET status='pending' WHERE id=?", (job,))
    change("UPDATE preset_qualification_exports SET saved_sha=NULL WHERE job_id=?", (job,))
    process(job)
    assert jobs()[-1] == (job, 'success') and candidate.head(origin) == sha
    assert rows("SELECT saved_sha FROM preset_qualification_exports WHERE job_id=?", (job,)) == [(sha,)]
    assert rows('SELECT COUNT(*) FROM actions') == [(0,)]
    assert rows('SELECT COUNT(*) FROM presets') == [(1,)]
    print('PASS handler : dérive locale et désactivation refusées, confirmations concurrentes dédupliquées, SHA et octets vérifiés, reprise après mise à jour de la référence.')


if __name__ == '__main__':
    os.environ.update(GIT_ALLOW_PROTOCOL='file', GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1')
    with tempfile.TemporaryDirectory(prefix='pxe-reviewed-console-') as directory:
        root = Path(directory).resolve()
        exercise_console(root, Path(sys.argv[1]).resolve(strict=True), project_git(root), review_check)
