"""Native Rust HTTP selection + inert worker; only generated local Git and SQLite.
Run: python3 -B tests/support/reviewed_export/test_selection_console.py /absolute/binary
"""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from threading import Barrier

from test_entrypoints import PASSWORD, QUALIFICATION, exercise_console, project_git
from test_selection import Fixture
from selection import DEPS

JOB = 'preset:qualification_selection'


def check(root, binary, origin, database, env, client, request, rows, change):
    preset = change("INSERT INTO presets(name,distro,codename,admin_user_login,ansible_role) "
                    "VALUES('Fixture','debian','trixie','fixture','base')")
    path = f'/presets/{preset}/review-selection'
    assert request(path)[0] == 404
    change('INSERT INTO settings(key,value) VALUES (?,\'on\')', (QUALIFICATION,))
    assert path.encode() in request(f'/presets/{preset}')[2]
    assert client.request(path)[0] == 401
    for username, permission in [('reader', 12), ('editor', 13)]:
        change("INSERT INTO users(username,password_hash,managed_password_hash,permissions) "
               "SELECT ?,password_hash,managed_password_hash,? FROM users WHERE username='operator'",
               (username, 1 << permission))
    assert client.request(path, authorization='reader:' + PASSWORD)[0] == 403

    def editor(**kwargs):
        return client.request(path, authorization='editor:' + PASSWORD, **kwargs)

    def preview():
        headers = {}
        status, _, page = editor(response_headers=headers)
        assert status == 200 and headers['cache-control'] == 'no-store', (status, page[:200])
        page = page.decode()
        assert 'courant' in page
        return page, {'review': re.search('name="review" value="([0-9]+)"', page)[1]}

    def jobs():
        return rows('SELECT id,status FROM init_jobs WHERE job_type=? ORDER BY id', (JOB,))

    def process(job):
        subprocess.run([binary, '--run-reviewed-selection', database, str(job)], check=True, env=env)
        return json.loads(rows('SELECT effect FROM selection_effects WHERE job=?', (job,))[0][0])

    # No Git configured: explicit local mode remains usable, with no external reads.
    page, approval = preview()
    assert 'Modèle local fictif' in page
    assert client.request(path, authorization='reader:' + PASSWORD, form=approval)[0] == 403
    assert editor(form=approval, origin='https://outside.example')[0] == 403
    assert editor(raw_body='review=' + approval['review'],
                  extra_headers={'Content-Type': 'application/x-www-form-urlencoded'})[0] == 403
    assert editor(form={**approval, 'target': 'real'})[0] == 422
    assert jobs() == []
    assert editor(form=approval)[0] == 303
    assert process(jobs()[-1][0])['effect'] == 'synthetic-only'

    config = Fixture(root / 'config.git', 'Config')
    change("INSERT INTO settings(key,value) VALUES('selection_config_fixture',?)", (str(config.bare),))
    page, approval = preview()
    assert config.head in page and 'Recette fictive' in page
    assert all(('Config/' + dep) in page for dep in DEPS)
    assert 'admin_user_pwhash' not in page and 'admin_user_pubkeys' not in page
    config.write(DEPS[2], {'marker': 'base-B'})
    moved = config.commit()
    assert editor(form=approval)[0] == 409 and len(jobs()) == 1
    assert rows('SELECT invalid FROM selection_reviews WHERE id=?', (approval['review'],)) == [(1,)]
    page, approval = preview()
    assert moved in page

    # Origin outage: dated escaped copy displayed, stale approval cannot launch.
    missing = config.bare.with_name('offline-config.git')
    config.bare.rename(missing)
    status, _, page = editor()
    assert status == 200 and 'copie datée'.encode() in page and b'<button disabled>' in page
    assert editor(form=approval)[0] == 409 and len(jobs()) == 1
    missing.rename(config.bare)

    barrier = Barrier(2)
    def confirm(_):
        barrier.wait(timeout=5)
        return editor(form=approval)[:2]
    with ThreadPoolExecutor(max_workers=2) as pool:
        confirmed = list(pool.map(confirm, range(2)))
    assert confirmed[0] == confirmed[1] and confirmed[0][0] == 303
    assert len(jobs()) == 2
    job = jobs()[-1][0]
    # Change and remove origin AFTER confirmation: worker must use approved bytes only.
    config.write(DEPS[2], {'marker': 'base-A'})
    config.commit()
    config.bare.rename(missing)
    effect = process(job)
    assert effect['revisions']['Config']['commit'] == moved
    assert json.loads(effect['files']['Config/' + DEPS[2]]['content']) == {'marker': 'base-B'}
    assert process(job) == effect
    assert rows('SELECT COUNT(*) FROM selection_effects WHERE job=?', (job,)) == [(1,)]
    missing.rename(config.bare)
    print('PASS HTTP/worker : droits, CSRF, local sans Git, lecture au chargement/confirmation, dérive, panne/copie datée, concurrence, instantané épinglé hors ligne et déduplication.')

    # Separate repositories: a change in Infra invalidates the Config + Infra review.
    config.write('profile.json', {'playbooks': {'base': 'playbooks/base.yml'}, 'source': 'Infra'})
    config.commit()
    infra = Fixture(root / 'infra.git', 'dependencies')
    change("INSERT INTO settings(key,value) VALUES('selection_infra_fixture',?)", (str(infra.bare),))
    page, approval = preview()
    assert config.command('rev-parse', 'HEAD') in page and infra.head in page
    infra.write(DEPS[2], {'marker': 'base-B'})
    moved_infra = infra.commit()
    assert editor(form=approval)[0] == 409 and len(jobs()) == 2
    _, approval = preview()
    assert editor(form=approval)[0] == 303
    job = jobs()[-1][0]
    effect = process(job)
    assert set(effect['revisions']) == {'Config', 'Infra'}
    assert effect['revisions']['Infra']['commit'] == moved_infra
    assert json.loads(effect['files']['Infra/' + DEPS[2]]['content']) == {'marker': 'base-B'}

    # Tampered persisted approval is refused and produces no effect.
    _, approval = preview()
    assert editor(form=approval)[0] == 303
    job = jobs()[-1][0]
    change("UPDATE selection_reviews SET snapshot='{}' WHERE job=?", (job,))
    subprocess.run([binary, '--run-reviewed-selection', database, str(job)], check=True, env=env)
    assert jobs()[-1] == (job, 'failed')
    assert rows('SELECT effect FROM selection_effects WHERE job=?', (job,)) == []
    assert b'/api/init-retry-job/' not in request(f'/jobs/{job}')[2]
    assert request(f'/api/init-retry-job/{job}', form={})[0] == 303
    assert jobs()[-1] == (job, 'failed')
    assert rows('SELECT COUNT(*) FROM actions') == [(0,)]
    assert rows('SELECT COUNT(*) FROM machines') == [(0,)]
    assert rows("SELECT job_type FROM init_jobs WHERE job_type != ?", (JOB,)) == []
    print('PASS deux sources : Config/Infra relus, dérive Infra refusée, fermeture sauvegardée ; corruption refusée, aucune action, machine ou autre job.')

    # Source settings cannot opt into another path or a network protocol.
    count = len(jobs())
    for forbidden in ('https://outside.example/repo.git', 'ssh://outside.example/repo.git',
                      str(root / 'origin.git')):
        change("UPDATE settings SET value=? WHERE key='selection_config_fixture'", (forbidden,))
        status, _, page = editor()
        assert status == 503 and b'outside.example' not in page
        assert editor(form=approval)[0] == 409 and len(jobs()) == count
    change("UPDATE settings SET value=? WHERE key='selection_config_fixture'", (str(config.bare),))

    # Fixture closure is data only: an executable-looking payload cannot be approved.
    sentinel = root / 'must-not-exist'
    infra.write(DEPS[2], {'shell': 'touch ' + str(sentinel)})
    infra.commit()
    status, _, page = editor()
    assert status == 200 and 'copie datée'.encode() in page
    assert editor(form=approval)[0] == 409 and len(jobs()) == count
    assert not sentinel.exists()
    print('PASS gardes : protocoles HTTPS/SSH et autre chemin refusés ; contenu script hors schéma non approuvable, aucun effet.')

    # The dispatcher entry point must reject a different product job, never execute it.
    unrelated = change("INSERT INTO init_jobs(job_type,status) VALUES('machine:shutdown:123','pending')")
    refused = subprocess.run([binary, '--run-reviewed-selection', database, str(unrelated)],
                             env=env, capture_output=True)
    assert refused.returncode != 0
    assert rows('SELECT status FROM init_jobs WHERE id=?', (unrelated,)) == [('pending',)]
    assert rows('SELECT COUNT(*) FROM actions') == [(0,)]
    change('DELETE FROM init_jobs WHERE id=?', (unrelated,))
    print('PASS isolation : entrée dispatcher limitée au job synthétique ; ordre d’alimentation factice refusé sans action.')


if __name__ == '__main__':
    os.environ.update(GIT_ALLOW_PROTOCOL='file', GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1')
    with tempfile.TemporaryDirectory(prefix='pxe-selection-console-') as directory:
        root = Path(directory).resolve()
        os.environ['PXE_SELECTION_FIXTURE_ROOT'] = str(root)
        exercise_console(root, Path(sys.argv[1]).resolve(strict=True), project_git(root), check)
