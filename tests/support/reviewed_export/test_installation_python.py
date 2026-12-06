"""Lightweight real rust_worker_step/playbook function test; all transport/launch mocked.
No HTTP server, runtime, Vault, target, external playbook or Rust build.
"""
from contextlib import ExitStack, contextmanager
import io
import json
import os
from pathlib import Path
import shutil
import sqlite3
import sys
import tempfile
from unittest.mock import patch

from test_selection import Fixture
from selection import Selection, DEPS
from test_installation_source_console import MODEL

ROOT = Path(__file__).resolve().parents[3]


def main(root):
    # Exercise the actual product modules from a disposable copy.
    app = root / 'app'
    shutil.copytree(ROOT / 'app', app, ignore=shutil.ignore_patterns('__pycache__', '.DS_Store'))
    sys.path.insert(0, str(app))
    sys.modules.pop('worker', None)
    import worker
    from installation_source_fixture import encoded, digest, KEY, FILES
    assert Path(worker.__file__).parent == app
    config = Fixture(root / 'config.git', 'Infra')
    config.write('presets/fixture.json', MODEL)
    config.commit()
    infra = Fixture(root / 'infra.git', 'dependencies')
    database = root / 'db.sqlite'
    source = Selection(root / 'review.sqlite', root, config.bare, infra.bare).capture()
    receipt = {'scope': {'Config': str(config.bare), 'Infra': str(infra.bare)},
               'digest': digest(encoded(source)), 'source': source}
    db = sqlite3.connect(database)
    db.executescript((app / 'db/schema.sqlite.sql').read_text())
    db.executescript('CREATE TABLE action_fixture_sources(action_id INTEGER PRIMARY KEY,machine_id INTEGER,preset_id INTEGER,receipt TEXT,digest TEXT);')
    db.executemany('INSERT INTO settings(key,value) VALUES (?,?)', [
        ('preset_reviewed_export_qualification', 'on'), ('ansible_enabled', 'on'),
        ('selection_config_fixture', str(config.bare)), ('selection_infra_fixture', str(infra.bare)),
        ('ansible_repo_url', str(config.bare)), ('ansible_repo_profile', 'profile.json'),
    ])
    preset = db.execute("INSERT INTO presets(name,distro,admin_user_login) VALUES('Recette fictive','debian','fixture')").lastrowid
    config_file = root / 'db.conf'
    config_file.write_text(json.dumps({'driver': 'sqlite', 'path': str(database)}))
    worker.WORKDIR = str(root / 'checkout')
    checkout = Path(worker.WORKDIR)
    (checkout / 'playbooks').mkdir(parents=True)
    (checkout / 'playbooks/base.yml').write_text('UNAPPROVED CHECKOUT BYTES')
    worker.DB_PATH = str(database)

    def enqueue(index, pinned=True):
        machine = db.execute("INSERT INTO machines(mac,hostname,status) VALUES (?,?,'installed')",
                             (f'02:00:00:00:08:{index:02d}', f'fixture-{index}')).lastrowid
        action = db.execute("INSERT INTO actions(machine_id,type,status,token) VALUES (?,'install_only','running',?)", (machine, f'fixture-only-token-{index}')).lastrowid
        plan = {**MODEL, '_pending_action_id': action}
        if pinned:
            plan[KEY] = receipt
            raw = encoded(receipt)
            db.execute('INSERT INTO action_fixture_sources VALUES (?,?,?,?,?)', (action, machine, preset, raw, digest(raw)))
        db.execute('UPDATE machines SET install_config_json=? WHERE id=?', (json.dumps(plan), machine))
        for checkpoint in ('os_first_boot_expected', 'os_first_boot'):
            db.execute("INSERT INTO machine_events(machine_id,action_id,checkpoint,level,message) VALUES (?,?,?,'info','synthetic')", (machine, action, checkpoint))
        install = db.execute("INSERT INTO installations(machine_id,action_id,install_status,ansible_status) VALUES (?,?,'success','pending')", (machine, action)).lastrowid
        db.commit()
        return machine, action, install, plan

    infra.write(DEPS[2], {'marker': 'base-B'})
    moved = infra.commit()
    assert moved != source['revisions']['Infra']['commit']
    launches = []
    transports = []
    def launch(cmd, **kwargs):
        assert cmd == ['/dev/null', 'playbooks/base.yml', '--limit', expected_host[0], '-u', 'ansible']
        cwd = Path(kwargs['cwd'])
        assert kwargs['pass_fds'] == (() if expected_pinned[0] else (-1,))
        assert kwargs['env']['ANSIBLE_VAULT_PASSWORD_FILE'] == '/dev/null'
        assert not kwargs.get('shell', False)
        content = {name: (cwd / name).read_bytes() for name in FILES} if expected_pinned[0] else {'playbooks/base.yml': (cwd / 'playbooks/base.yml').read_bytes()}
        if expected_pinned[0]:
            assert cwd.parent == root and cwd != checkout
            for name in FILES:
                assert content[name] == source['files']['Infra/' + name]['content'].encode()
            assert content['roles/base/tasks/main.yml'] == b'{"marker": "base-A"}'
        else:
            assert cwd == checkout and content['playbooks/base.yml'] == b'LOCAL WORKSPACE ONLY'
        launches.append((str(cwd), content))
        class Inert:
            stdout = io.StringIO('simulated executor only\n')
            def wait(self): return 0
        return Inert()

    @contextmanager
    def no_vault(*args):
        yield '/dev/null', -1

    expected_host, expected_pinned = ['fixture-1'], [True]
    environment = {'PXE_RUST_GUIDED': '1', 'PXE_INSTALLATION_SOURCE_FIXTURE': 'on',
                   'PXE_SELECTION_FIXTURE_ROOT': str(root), 'PXE_REVIEWED_EXPORT_FIXTURE_ROOT': str(root)}
    with ExitStack() as stack:
        stack.enter_context(patch.dict(os.environ, environment))
        for name in ('_repository_profile', '_repository_playbook', 'ensure_ansible_repository_current',
                     'resolve_ansible_runtime', 'ansible_vault_password_fd'):
            stack.enter_context(patch.object(worker, name, side_effect=AssertionError('Forbidden mutable/runtime path: ' + name)))
        stack.enter_context(patch.object(worker, 'unlock_pending', return_value=True))
        stack.enter_context(patch.object(worker, 'wait_for_os_first_boot', return_value=True))
        stack.enter_context(patch.object(worker, 'send_checkpoint', side_effect=lambda *a, **k: transports.append(a) or True))
        stack.enter_context(patch.object(worker, 'trigger_recompute_action', return_value=True))
        stack.enter_context(patch.object(worker, 'render_postboot_for_action', side_effect=AssertionError('No renderer')))
        stack.enter_context(patch.object(worker.urllib.request, 'urlopen', side_effect=AssertionError('No transport')))
        stack.enter_context(patch.object(worker.subprocess, 'run', side_effect=AssertionError('No Git or subprocess')))
        stack.enter_context(patch.object(worker.subprocess, 'Popen', side_effect=launch))
        machine, action, install, plan = enqueue(1)
        # The branch moved after capture; now physically remove checkout/origins.
        checkout.rename(root / 'removed-checkout')
        config.bare.rename(root / 'removed-config.git')
        infra.bare.rename(root / 'removed-infra.git')
        worker.rust_worker_step('playbook', str(config_file), str(database), str(install))
        assert len(launches) == 1 and not Path(launches[0][0]).exists()
        assert transports == []
        assert db.execute('SELECT ansible_status FROM installations WHERE id=?', (install,)).fetchone() == ('success',)
        worker.rust_worker_step('playbook', str(config_file), str(database), str(install))
        assert len(launches) == 1
        print('PASS rust_worker_step(playbook, config, db, id) → fetch_pending_ansible → run_playbook → vrai Popen simulé : octets du reçu, checkout/origines retirés, aucune résolution Git/profil/runtime mutable.')
        print(json.dumps({'approved': source['revisions']['Infra']['commit'], 'later_branch': moved,
                          'launch_sha256': {name: digest(content.decode()) for name, content in launches[0][1].items()}}, sort_keys=True))

        for index, fault in enumerate(('altered', 'wrong-target', 'absent', 'guard-off'), 2):
            machine, action, install, plan = enqueue(index)
            if fault == 'altered':
                db.execute("UPDATE action_fixture_sources SET receipt='{}' WHERE action_id=?", (action,))
            elif fault == 'wrong-target':
                plan['_pending_action_id'] = 1
                db.execute('UPDATE machines SET install_config_json=? WHERE id=?', (json.dumps(plan), machine))
            elif fault == 'absent':
                db.execute('DELETE FROM action_fixture_sources WHERE action_id=?', (action,))
            db.commit()
            with patch.dict(os.environ, {'PXE_INSTALLATION_SOURCE_FIXTURE': 'off' if fault == 'guard-off' else 'on'}):
                worker.rust_worker_step('playbook', str(config_file), str(database), str(install))
            assert len(launches) == 1
            assert db.execute('SELECT ansible_status FROM installations WHERE id=?', (install,)).fetchone() == ('failed',)
        print('PASS refus avant lancement : reçu altéré/absent, mauvaise cible et garde désactivée ; aucun fallback ni Popen supplémentaire.')

        # Preserve the real local path when Git is not configured.
        (checkout / 'playbooks').mkdir(parents=True)
        (checkout / 'playbooks/base.yml').write_bytes(b'LOCAL WORKSPACE ONLY')
        db.execute("UPDATE settings SET value='' WHERE key IN ('ansible_repo_url','ansible_repo_profile')")
        db.commit()
        expected_host[0], expected_pinned[0] = 'fixture-6', False
        machine, action, install, _ = enqueue(6, pinned=False)
        # Restore the real resolvers: they must remain local with these settings.
        from importlib.util import module_from_spec, spec_from_file_location
        spec = spec_from_file_location('local_worker_reference', app / 'worker.py')
        reference = module_from_spec(spec)
        spec.loader.exec_module(reference)
        for name in ('_repository_profile', '_repository_playbook', 'ensure_ansible_repository_current'):
            original = getattr(reference, name)
            import types
            restored = types.FunctionType(original.__code__, worker.__dict__, name, original.__defaults__)
            stack.enter_context(patch.object(worker, name, restored))
        stack.enter_context(patch.object(worker, 'resolve_ansible_runtime', return_value=('/dev/null', os.getuid(), os.getgid(), {})))
        stack.enter_context(patch.object(worker, 'ansible_vault_password_fd', no_vault))
        with patch.dict(os.environ, {'PXE_INSTALLATION_SOURCE_FIXTURE': 'off'}):
            worker.rust_worker_step('playbook', str(config_file), str(database), str(install))
        assert len(launches) == 2
        print('PASS Git non configuré : vrais resolvers et point Popen préservés, cwd local et octets locaux, aucun Git ; transport/runtime/exécuteur toujours simulés.')
        for index, raw in enumerate(('not-json', '[]', 'null'), 7):
            machine, action, install, _ = enqueue(index, pinned=False)
            db.execute('UPDATE machines SET install_config_json=? WHERE id=?', (raw, machine))
            db.commit()
            with patch.dict(os.environ, {'PXE_INSTALLATION_SOURCE_FIXTURE': 'off'}):
                worker.rust_worker_step('playbook', str(config_file), str(database), str(install))
            assert db.execute('SELECT ansible_status FROM installations WHERE id=?', (install,)).fetchone() == ('no_role',)
        with patch.dict(os.environ, {'PXE_INSTALLATION_SOURCE_FIXTURE': 'off'}), \
                patch.object(worker, '_run_playbook', side_effect=ValueError('legacy-error')):
            try:
                worker.run_playbook({'install_id': 999, 'install_config_json': '{}'})
            except ValueError as error:
                assert str(error) == 'legacy-error'
            else:
                raise AssertionError('Legacy error must propagate')
        assert len(launches) == 2
        print('PASS compatibilité : JSON malformé/non objet reste no_role hors fixture ; exception du chemin legacy propagée sans réétiquetage.')
    db.close()


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='pxe-python-source-') as directory:
        main(Path(directory).resolve())
