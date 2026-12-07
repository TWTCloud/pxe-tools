"""One-shot Rust test binary → Python worker → simulated process launch."""
from hashlib import sha256
import io
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from unittest.mock import patch


def launch_fixture(root, args):
    assert args[:2] == ['--rust-worker-step', 'playbook']
    assert args[2:] == [str(root / 'db.conf'), str(root / 'db.sqlite'), '1']
    (root / 'python-started').write_text('playbook 1')
    sys.path.insert(0, str(root / 'app'))
    import worker

    forbidden = AssertionError('Unexpected transport, checkout or execution')
    fingerprints = []

    def launch(cmd, **kwargs):
        assert cmd == ['/dev/null', 'playbooks/base.yml', '--limit', 'fixture-1', '-u', 'ansible']
        cwd = Path(kwargs['cwd'])
        assert cwd.parent == root and cwd.name.startswith('python-pinned-')
        assert kwargs['pass_fds'] == ()
        assert not kwargs.get('shell', False)
        materialized = {
            str(path.relative_to(cwd)): path.read_bytes()
            for path in cwd.rglob('*') if path.is_file()
        }
        expected = json.loads((root / 'expected.json').read_text())
        assert materialized == {name: content.encode() for name, content in expected.items()}
        fingerprints.append({name: sha256(content).hexdigest() for name, content in materialized.items()})

        class InertProcess:
            stdout = io.StringIO('simulated executor\n')

            def wait(self):
                return 0

        return InertProcess()

    with (
        patch.object(worker, 'unlock_pending', return_value=True),
        patch.object(worker, 'ensure_ansible_repository_current', side_effect=forbidden),
        patch.object(worker, '_repository_playbook', side_effect=forbidden),
        patch.object(worker, 'resolve_ansible_runtime', side_effect=forbidden),
        patch.object(worker, 'ansible_vault_password_fd', side_effect=forbidden),
        patch.object(worker, 'send_checkpoint', side_effect=forbidden),
        patch.object(worker, 'render_postboot_for_action', side_effect=forbidden),
        patch.object(worker, 'trigger_recompute_action', side_effect=forbidden),
        patch.object(worker.urllib.request, 'urlopen', side_effect=forbidden),
        patch.object(worker.subprocess, 'run', side_effect=forbidden),
        patch.object(worker.subprocess, 'Popen', side_effect=launch),
    ):
        worker.rust_worker_step(*args[1:])
    assert len(fingerprints) == 1
    assert not list(root.glob('python-pinned-*'))
    (root / 'launch.json').write_text(json.dumps(fingerprints[0], sort_keys=True))


def exercise(root, binary, fault):
    from selection import Selection, DEPS
    from test_selection import Fixture
    from test_installation_source_console import MODEL

    project = Path(__file__).resolve().parents[3]
    app = root / 'app'
    shutil.copytree(project / 'app', app, ignore=shutil.ignore_patterns('__pycache__', '.DS_Store'))
    shutil.copyfile(__file__, root / 'launch_fixture.py')

    config = Fixture(root / 'config.git', 'Infra')
    config.write('presets/fixture.json', MODEL)
    config.commit()
    infra = Fixture(root / 'infra.git', 'dependencies')
    snapshot = Selection(root / 'review.sqlite', root, config.bare, infra.bare).capture()
    scope = {'Config': str(config.bare), 'Infra': str(infra.bare)}
    def encode(obj):
        return json.dumps(obj, ensure_ascii=False, separators=(',', ':'), sort_keys=True)

    def digest(data):
        return sha256(data.encode()).hexdigest()

    receipt = {'scope': scope, 'digest': digest(encode(snapshot)), 'source': snapshot}
    approved = snapshot['revisions']['Infra']['commit']
    (root / 'expected.json').write_text(json.dumps({
        path.removeprefix('Infra/'): entry['content']
        for path, entry in snapshot['files'].items() if path.startswith('Infra/')
    }))
    checkout = root / 'checkout'
    checkout.mkdir()
    (checkout / 'unapproved').write_text('mutable workspace')
    infra.write(DEPS[2], {'marker': 'base-B'})
    changed = infra.commit()
    assert changed != approved
    for path in (config.bare, infra.bare, checkout):
        path.rename(path.with_name('removed-' + path.name))

    database = root / 'db.sqlite'
    (root / 'db.conf').write_text(json.dumps({'driver': 'sqlite', 'path': str(database)}))
    plan = {**MODEL, '_pending_action_id': 9 if fault == 'target' else 1,
            '_installation_source_fixture': receipt}
    with sqlite3.connect(database) as db:
        db.executescript((app / 'db/schema.sqlite.sql').read_text())
        db.executescript('CREATE TABLE action_fixture_sources(action_id INTEGER PRIMARY KEY,machine_id INTEGER,preset_id INTEGER,receipt TEXT,digest TEXT);')
        db.executemany('INSERT INTO settings(key,value) VALUES (?,?)', [
            ('preset_reviewed_export_qualification', 'on'), ('ansible_enabled', 'on'),
            ('selection_config_fixture', scope['Config']), ('selection_infra_fixture', scope['Infra']),
        ])
        db.execute("INSERT INTO presets(id,name,distro,admin_user_login) VALUES(1,'Recette fictive','debian','fixture')")
        db.execute("INSERT INTO machines(id,mac,hostname,status,install_config_json) VALUES(1,'02:00:00:00:08:01','fixture-1','installed',?)", (encode(plan),))
        db.execute("INSERT INTO actions(id,machine_id,type,status,token) VALUES(1,1,'install_only','running','fixture-only')")
        if fault != 'absent':
            raw = encode(receipt)
            db.execute('INSERT INTO action_fixture_sources VALUES (1,1,1,?,?)',
                       ('{}' if fault == 'altered' else raw, digest(raw)))
        for checkpoint in ('os_first_boot_expected', 'os_first_boot'):
            db.execute("INSERT INTO machine_events(machine_id,action_id,checkpoint,level,message) VALUES (1,1,?,'info','synthetic')", (checkpoint,))
        db.execute("INSERT INTO installations(id,machine_id,action_id,install_status,ansible_status) VALUES(1,1,1,'success','pending')")

    errors = {'': '', 'altered': 'Changed action source receipt', 'target': 'Wrong installation target',
              'absent': 'No action source receipt', 'disabled': 'Installation fixture disabled'}
    env = {
        'TMPDIR': str(root.parent), 'PATH': '/usr/bin:/bin', 'PYTHONDONTWRITEBYTECODE': '1', 'PXE_RUST_GUIDED': '1',
        'PXE_TEST_PYTHON': str(Path(sys.executable).absolute()), 'PXE_TEST_DISPATCH_REFUSAL': errors[fault],
        'PXE_INSTALLATION_SOURCE_FIXTURE': 'off' if fault == 'disabled' else 'on',
        'PXE_SELECTION_FIXTURE_ROOT': str(root),
        'PXE_REVIEWED_EXPORT_FIXTURE_ROOT': str(root), 'ANSIBLE_WORKDIR': str(checkout),
    }
    subprocess.run([binary, '--exact',
                    'worker::service::installation_dispatch_tests::dispatches_installation_to_python',
                    '--ignored', '--nocapture'], env=env, check=True, timeout=15)
    with sqlite3.connect(database) as db:
        assert db.execute('SELECT ansible_status FROM installations').fetchone() == (
            'pending' if fault else 'success',)
    if fault:
        assert not (root / 'python-started').exists() and not (root / 'launch.json').exists()
        print(f'PASS refus Rust avant démarrage Python ({errors[fault]}).', flush=True)
    else:
        assert (root / 'python-started').read_text() == 'playbook 1'
        files = json.loads((root / 'launch.json').read_text())
        assert len(files) == 5
        print(json.dumps({'approved': approved, 'later_branch': changed, 'launch_sha256': files}, sort_keys=True))
        print('PASS dispatcher Rust → processus Python → Popen simulé, cinq fichiers approuvés après retrait.', flush=True)


if __name__ == '__main__':
    if sys.argv[1:2] == ['--rust-worker-step']:
        launch_fixture(Path(__file__).parent, sys.argv[1:])
    else:
        binary = Path(sys.argv[1]).resolve(strict=True)
        for fault in ('', 'altered', 'target', 'absent', 'disabled'):
            with tempfile.TemporaryDirectory(prefix='pxe-dispatch-proof-') as directory:
                exercise(Path(directory).resolve(), binary, fault)
