"""One temporary HTTP server, Git data and SQLite only. No installation executor.
Run: python3 -B tests/support/reviewed_export/test_installation_source_console.py /absolute/binary
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from test_entrypoints import QUALIFICATION, console, exercise_console, project_git
from test_selection import Fixture
from selection import DEPS

KEY = '_installation_source_fixture'
MODEL = {'name': 'Recette fictive', 'distro': 'debian', 'codename': 'trixie',
         'variant': 'debian', 'network_mode': 'dhcp', 'partition_mode': 'default',
         'admin_user_login': 'fixture', 'root_login_mode': 'disabled', 'ansible_role': 'base'}


def check(root, binary, origin, database, env, client, request, rows, change):
    config = Fixture(root / 'config.git', 'Infra')
    config.write('presets/fixture.json', MODEL)
    config.commit()
    infra = Fixture(root / 'infra.git', 'dependencies')
    change('INSERT INTO settings(key,value) VALUES (?,\'on\')', (QUALIFICATION,))
    for key, value in [('selection_config_fixture', str(config.bare)),
                       ('selection_infra_fixture', str(infra.bare)),
                       ('pxe_enabled', 'on'), ('ansible_enabled', 'on')]:
        change('INSERT OR REPLACE INTO settings(key,value) VALUES (?,?)', (key, value))
    console['debian_boot_fixture'](root / 'public', '13.7.0', 'amd64')
    image = change("INSERT INTO os_images(distro,version,arch,codename,version_full,enabled,status) "
                   "VALUES('debian','fixture-only','amd64','trixie','13.7.0',1,'downloaded')")
    # Synthetic hash, never exposed in source review; no credential is read.
    fake_hash = '$6$fixture$' + 'a' * 86
    preset = change("INSERT INTO presets(name,distro,variant,codename,partition_mode,network_mode,"
                    "root_login_mode,admin_user_login,admin_user_pwhash,ansible_role) "
                    "VALUES('Recette fictive','debian','debian','trixie','default','dhcp','disabled','fixture',?,'base')",
                    (fake_hash,))

    def machine(index):
        mac = f'02:00:00:00:07:{index:02d}'
        inventory = {'inventory': {'boot_mode': 'BIOS'}, 'boot_mac': mac,
                     'interfaces': [{'mac': mac}], 'disks': [
                         {'name': 'vda', 'serial': f'FIXTURE-{index}', 'size_bytes': 12000000000}]}
        device = change("INSERT INTO machines(mac,hostname,status,boot_arch,inventory_json) "
                        "VALUES(?,?,'discovered','amd64',?)", (mac, f'fixture-{index}', json.dumps(inventory)))
        form = {'hostname': f'fixture-{index}', 'image': image, 'preset': preset,
                'disk': f'/dev/vda:FIXTURE-{index}'}
        return device, f'/admin/inventaire/{device}/install-preview', f'/admin/inventaire/{device}/install/advanced', form

    def preview(path, form):
        response = request(path, form=form)
        assert response[0] == 200, response
        page = response[2]
        assert fake_hash.encode() not in page
        assert b'Sources de qualification' in page and b'synthetic-only' not in page
        assert b'playbooks/base.yml' in page and b'roles/smartd/tasks/main.yml' in page
        assert b'collections/requirements.yml' in page
        return {**console['ConfirmationInputs'](page).values, 'confirm': 'yes'}, page

    def confirm(path, approval):
        response = request(path, form=approval)
        assert response[0] == 303 and response[1].startswith('/tasks/'), response
        return int(response[1].rsplit('/', 1)[1])

    def install(device, action):
        change("INSERT INTO machine_events(machine_id,action_id,checkpoint,level,message) "
               "VALUES(?,?,'os_first_boot_expected','info','fixture-only')", (device, action))
        change("INSERT INTO machine_events(machine_id,action_id,checkpoint,level,message) "
               "VALUES(?,?,'os_first_boot','info','fixture-only')", (device, action))
        return change("INSERT INTO installations(machine_id,action_id,install_status,ansible_status,ended_at) "
                      "VALUES(?,?,'success','pending',CURRENT_TIMESTAMP)", (device, action))

    def worker(installation, override=None, success=True, reason=None):
        result = subprocess.run([binary, '--run-reviewed-installation-fixture', database, str(installation)],
                                env=env if override is None else override, capture_output=True)
        assert (result.returncode == 0) == success, result.stderr
        assert b'Real executor forbidden' not in result.stderr, result.stderr
        if reason is not None:
            assert reason.encode() in result.stderr, result.stderr
        return result

    device, path, target, form = machine(1)
    initial = request(target)
    assert initial[0] == 200 and infra.head.encode() in initial[2]
    assert fake_hash.encode() not in initial[2]
    assert client.request(path, form=form)[0] == 401
    assert request(path, form=form, origin='https://outside.example')[0] == 403
    change('UPDATE presets SET pre_wipe_mode_json=? WHERE id=?', (json.dumps({'/dev/vda': 'partial'}), preset))
    assert request(path, form=form)[0] == 409
    assert rows('SELECT COUNT(*) FROM actions') == [(0,)]
    assert rows('SELECT COUNT(*) FROM wipes') == [(0,)]
    change('UPDATE presets SET pre_wipe_mode_json=NULL WHERE id=?', (preset,))
    approval, page = preview(path, form)
    assert infra.head.encode() in page
    infra.write(DEPS[2], {'marker': 'base-B'})
    pinned_infra = infra.commit()
    refreshed = request(target)
    assert refreshed[0] == 200 and pinned_infra.encode() in refreshed[2]
    assert request(target, form=approval)[0] == 409
    assert rows('SELECT COUNT(*) FROM actions') == [(0,)]
    approval, page = preview(path, form)
    assert pinned_infra.encode() in page
    offline_config = root / 'offline-config.git'
    config.bare.rename(offline_config)
    assert request(target)[0] == 409
    assert request(target, form=approval)[0] == 409
    assert rows('SELECT COUNT(*) FROM actions') == [(0,)]
    offline_config.rename(config.bare)
    approval, page = preview(path, form)
    action = confirm(target, approval)
    saved, hash_ = rows('SELECT receipt,digest FROM action_fixture_sources WHERE action_id=?', (action,))[0]
    receipt = json.loads(saved)
    assert receipt['source']['revisions']['Infra']['commit'] == pinned_infra
    assert rows('SELECT machine_id,preset_id FROM action_fixture_sources WHERE action_id=?', (action,)) == [(device, preset)]
    planned = json.loads(rows('SELECT install_config_json FROM machines WHERE id=?', (device,))[0][0])
    assert planned[KEY] == receipt and planned['_pending_action_id'] == action
    assert rows('SELECT job_type,status FROM init_jobs ORDER BY id') == [
        (f'action:render_postboot:{action}', 'pending'), ('bootstrap:render_templates', 'pending')]
    # No worker loop, template renderer, PXE route, playbook or disk operation is run.
    installation = install(device, action)
    infra.write(DEPS[2], {'marker': 'base-A'})
    infra.commit()
    offline_infra = root / 'offline-infra.git'
    config.bare.rename(offline_config)
    infra.bare.rename(offline_infra)
    worker(installation)
    raw_effect, = rows('SELECT effect FROM installation_fixture_effects WHERE installation_id=?', (installation,))[0]
    effect = json.loads(raw_effect)
    assert effect['kind'] == 'synthetic-only' and effect['source'] == receipt['source']
    assert json.loads(effect['source']['files']['Infra/' + DEPS[2]]['content']) == {'marker': 'base-B'}
    assert effect['action'] == action and effect['machine'] == device
    assert rows('SELECT ansible_status FROM installations WHERE id=?', (installation,)) == [('success',)]
    worker(installation, success=False)
    assert rows('SELECT COUNT(*) FROM installation_fixture_effects') == [(1,)]
    offline_config.rename(config.bare)
    offline_infra.rename(infra.bare)
    print('PASS vrai HTTP GET sélecteur + POST aperçu/confirmation → advanced::submit → record_plan : dérive/panne refusées sans action, reçu lié atomiquement à cible/modèle/action.\n'
          'PASS dispatcher installation : branche modifiée et origines retirées, octets Infra approuvés consommés une seule fois, exécuteur réel inaccessible.')

    device2, path2, target2, form2 = machine(2)
    approval2, _ = preview(path2, form2)
    action2 = confirm(target2, approval2)
    installation2 = install(device2, action2)
    saved2 = rows('SELECT receipt,digest FROM action_fixture_sources WHERE action_id=?', (action2,))[0]
    change('DELETE FROM action_fixture_sources WHERE action_id=?', (action2,))
    worker(installation2, success=False, reason='No action source receipt')
    assert rows('SELECT COUNT(*) FROM installation_fixture_effects') == [(1,)]
    change('INSERT INTO action_fixture_sources(action_id,machine_id,preset_id,receipt,digest) VALUES (?,?,?,?,?)',
           (action2, device2, preset, *saved2))
    change("UPDATE action_fixture_sources SET receipt='{}' WHERE action_id=?", (action2,))
    worker(installation2, success=False, reason='Changed action source receipt')
    change('UPDATE action_fixture_sources SET receipt=? WHERE action_id=?', (saved2[0], action2))
    raw_plan = rows('SELECT install_config_json FROM machines WHERE id=?', (device2,))[0][0]
    wrong = json.loads(raw_plan)
    wrong['_pending_action_id'] = action  # Cross-target replay of A's action on B.
    change('UPDATE machines SET install_config_json=? WHERE id=?', (json.dumps(wrong), device2))
    worker(installation2, success=False, reason='Wrong installation target')
    change('UPDATE machines SET install_config_json=? WHERE id=?', (raw_plan, device2))
    worker(installation2, override={k: v for k, v in env.items() if k != 'PXE_INSTALLATION_SOURCE_FIXTURE'}, success=False)
    assert rows('SELECT COUNT(*) FROM installation_fixture_effects') == [(1,)]
    assert rows('SELECT ansible_status FROM installations WHERE id=?', (installation2,)) == [('pending',)]
    worker(installation2)
    assert rows('SELECT COUNT(*) FROM installation_fixture_effects') == [(2,)]
    assert all(status == 'pending' for status, in rows('SELECT status FROM init_jobs'))
    assert rows('SELECT COUNT(*) FROM wipes') == [(0,)]
    assert rows('SELECT COUNT(*) FROM disk_tests') == [(0,)]
    print('PASS gardes : preuve absente/corrompue, rejeu cible A vers B et garde désactivée refusés ; reprise après réparation, aucun job opérationnel exécuté.')


if __name__ == '__main__':
    os.environ.update(GIT_ALLOW_PROTOCOL='file', GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1')
    with tempfile.TemporaryDirectory(prefix='pxe-installation-source-') as directory:
        root = Path(directory).resolve()
        os.environ['PXE_SELECTION_FIXTURE_ROOT'] = str(root)
        os.environ['PXE_INSTALLATION_SOURCE_FIXTURE'] = 'on'
        exercise_console(root, Path(sys.argv[1]).resolve(strict=True), project_git(root), check)
