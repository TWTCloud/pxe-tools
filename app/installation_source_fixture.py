"""Temporary synthetic receipt bridge; never selects an executable playbook runtime."""
from contextlib import contextmanager
from hashlib import sha256
import json
import os
from pathlib import Path
import tempfile

KEY = '_installation_source_fixture'
FILES = ('playbooks/base.yml', 'roles/base/meta/main.yml', 'roles/base/tasks/main.yml',
         'roles/smartd/tasks/main.yml', 'collections/requirements.yml')


def encoded(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'))


def digest(value):
    return sha256(value.encode()).hexdigest()


@contextmanager
def workspace(job, database, connect):
    requested = os.environ.get('PXE_INSTALLATION_SOURCE_FIXTURE') == 'on'
    try:
        plan = json.loads(job.get('install_config_json') or '{}')
    except (ValueError, TypeError):
        if requested:
            raise ValueError('Malformed fixture plan')
        plan = {}
    if not isinstance(plan, dict):
        if requested:
            raise ValueError('Malformed fixture plan')
        plan = {}
    receipt = plan.get(KEY)
    if receipt is None:
        if requested:
            raise ValueError('Missing installation fixture receipt')
        yield None
        return
    if not requested:
        raise ValueError('Installation fixture disabled')
    roots = [Path(os.environ.get(key, '')).resolve(strict=True) for key in (
        'PXE_SELECTION_FIXTURE_ROOT', 'PXE_REVIEWED_EXPORT_FIXTURE_ROOT')]
    root = roots[0]
    temp = Path(tempfile.gettempdir()).resolve()
    if (root == temp or temp not in root.parents or roots[1] != root
            or root not in Path(database).resolve(strict=True).parents):
        raise ValueError('Outside temporary fixture')
    with connect() as db:
        settings = dict(db.execute('SELECT key,value FROM settings'))
        if settings.get('preset_reviewed_export_qualification') != 'on':
            raise ValueError('Qualification disabled')
        sources = {}
        for label, key, name in [('Config', 'selection_config_fixture', 'config.git'),
                                 ('Infra', 'selection_infra_fixture', 'infra.git')]:
            value = settings.get(key, '')
            if value:
                if value != str(root / name):
                    raise ValueError('Source outside fixture')
                sources[label] = value
        row = db.execute('SELECT r.receipt,r.digest,r.preset_id FROM action_fixture_sources r '
                         'JOIN actions a ON a.id=r.action_id JOIN machines m ON m.id=r.machine_id '
                         'JOIN installations i ON i.action_id=a.id AND i.machine_id=m.id '
                         "WHERE i.id=? AND r.action_id=? AND r.machine_id=? AND a.type='install_only' "
                         "AND a.status IN ('pending','running') AND i.ansible_status='pending' "
                         'AND m.hostname=? AND m.mac=? AND a.token=?',
                         (job['install_id'], job['action_id'], job['machine_id'], job['hostname'],
                          job['mac'], job['action_token'])).fetchone()
        if row is None:
            raise ValueError('Wrong target or missing source receipt')
        raw, hash_, preset = row
        if digest(raw) != hash_ or json.loads(raw) != receipt:
            raise ValueError('Changed action source receipt')
        if not db.execute("SELECT 1 FROM presets WHERE id=? AND name='Recette fictive'", (preset,)).fetchone():
            raise ValueError('Wrong fixture model')
    source = receipt['source']
    if (not sources.get('Config') or receipt['scope'] != sources
            or receipt['digest'] != digest(encoded(source))
            or plan.get('_pending_action_id') != job['action_id']
            or plan.get('ansible_role') != 'base' or job.get('ansible_role') != 'base'
            or plan.get('ansible_extra_vars') or job.get('ansible_extra_vars')
            or source['model']['name'] != 'Recette fictive'):
        raise ValueError('Changed source or target')
    active = 'Infra' if 'Infra' in sources else 'Config'
    expected_paths = {'Config/presets/fixture.json', 'Config/profile.json'} | {
        active + '/' + name for name in FILES}
    if source.get('playbook_source') != active or set(source['files']) != expected_paths:
        raise ValueError('Unexpected fixture closure')
    expected = ({'roles': ['base']}, {'dependencies': ['smartd']}, None,
                {'marker': 'smartd-A'}, {'ansible.posix': '2.2.0'})
    for key, entry in source['files'].items():
        if not isinstance(entry['content'], str) or len(entry['content'].encode()) > 65536 or digest(entry['content']) != entry['sha256']:
            raise ValueError('Changed source bytes')
    for name, value in zip(FILES, expected):
        parsed = json.loads(source['files'][active + '/' + name]['content'])
        if (value is not None and parsed != value) or (value is None and parsed not in ({'marker': 'base-A'}, {'marker': 'base-B'})):
            raise ValueError('Non synthetic dependency')
    # No checkout, branch lookup, remote, extraction or script evaluation.
    with tempfile.TemporaryDirectory(prefix='python-pinned-', dir=root) as directory:
        destination = Path(directory)
        for name in FILES:
            path = destination / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(source['files'][active + '/' + name]['content'].encode())
        yield {'cwd': str(destination), 'playbook': FILES[0]}
