#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Exercise the actual preset worker against a disposable file-only Git origin."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'app'))
import worker


FIRST = 'Recette Debian 13'
SECOND = 'Recette-Debian-13'
RENAMED = 'recette debian 13'
RENAMED_AGAIN = 'RECETTE debian 13'
RELATIVE = 'presets/recette-debian-13.json'


def git(directory, *args):
    return subprocess.check_output(['git', *args], cwd=directory)


def make_origin(root):
    seed = root / 'seed'
    seed.mkdir()
    git(seed, 'init', '-q', '-b', 'main')
    (seed / 'playbooks').mkdir()
    (seed / 'playbooks/base.yml').write_text('---\n[]\n')
    (seed / 'profile.json').write_text(json.dumps({
        'schema_version': 1, 'name': 'Fixture', 'paths': ['presets', 'playbooks'],
        'presets_path': 'presets', 'playbooks': {'base': 'playbooks/base.yml'},
    }))
    git(seed, 'add', '.')
    git(seed, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
        'commit', '-qm', 'Fixture initiale')
    origin = root / 'origin.git'
    git(root, 'clone', '-q', '--bare', str(seed), str(origin))
    return origin


class Instance:
    def __init__(self, root, origin, name, rust_binary):
        self.checkout = root / name
        git(root, 'clone', '-q', str(origin), str(self.checkout))
        self.database = root / (name + '.sqlite')
        self.config = root / (name + '.json')
        self.config.write_text(json.dumps({'driver': 'sqlite', 'path': str(self.database)}))
        self.rust_binary = rust_binary
        with self.connect() as db, db:
            db.executescript((ROOT / 'app/db/schema.sqlite.sql').read_text())
            db.executemany('INSERT INTO settings(key,value) VALUES (?,?)', [
                ('ansible_repo_url', str(origin)), ('ansible_repo_branch', 'main'),
                ('ansible_repo_profile', 'profile.json'), ('preset_git_enabled', 'on'),
            ])

    def connect(self):
        return closing(sqlite3.connect(self.database))

    def insert(self, name, description):
        with self.connect() as db, db:
            return db.execute(
                "INSERT INTO presets(name,description,distro,codename,admin_user_login,admin_user_pwhash) "
                "VALUES (?,?,'debian','trixie','fixture',?)",
                (name, description, '$6$fixture$' + 'a' * 86),
            ).lastrowid

    def rows(self):
        with self.connect() as db:
            return dict(db.execute('SELECT name,description FROM presets').fetchall())

    def edit(self, preset_id, description):
        with self.connect() as db, db:
            db.execute('UPDATE presets SET description=? WHERE id=?', (description, preset_id))

    def rename(self, old, new):
        with self.connect() as db, db:
            preset_id = db.execute('SELECT id FROM presets WHERE name=?', (old,)).fetchone()[0]
            db.execute('UPDATE presets SET name=? WHERE id=?', (new, preset_id))
        return preset_id

    def run(self, handler, kind):
        with self.connect() as db, db:
            job_id = db.execute('INSERT INTO init_jobs(job_type) VALUES (?)', (kind,)).lastrowid

        real_run = subprocess.run

        def run_command(command, **kwargs):
            if command[:2] == ['/usr/lib/pxe-tools/pxe-tools-server', '--import-preset']:
                assert command[2:] == ['/etc/pxe-tools/db.conf']
                command = [str(self.rust_binary), '--import-preset', str(self.config)]
            return real_run(command, **kwargs)

        with patch.object(worker, 'DB_PATH', str(self.database)), \
                patch.object(worker, 'WORKDIR', str(self.checkout)), \
                patch.dict(os.environ, {'PXE_DB_PATH': str(self.database)}), \
                patch.object(worker.subprocess, 'run', run_command):
            handler({'id': job_id, 'job_type': kind})

        with self.connect() as db:
            return db.execute('SELECT status, message FROM init_jobs WHERE id=?', (job_id,)).fetchone()

    def backup(self, preset_id):
        return self.run(worker.run_preset_push_github, f'preset:push_github:{preset_id}')

    def restore(self):
        result = self.run(worker.run_preset_pull_github, 'preset:pull_github')
        if result[0] != 'success':
            with self.connect() as db:
                raise AssertionError(db.execute('SELECT log FROM init_jobs ORDER BY id DESC LIMIT 1').fetchone()[0])
        return result


def scenario(root, baseline, rust_binary):
    origin = make_origin(root)
    a = Instance(root, origin, 'a', rust_binary)
    b = Instance(root, origin, 'b', rust_binary)
    first_id = a.insert(FIRST, 'original')
    second_id = b.insert(SECOND, 'colliding')
    assert a.backup(first_id)[0] == 'success'
    original = git(origin, 'show', 'HEAD:' + RELATIVE)
    original_head = git(origin, 'rev-parse', 'HEAD')
    assert json.loads(original)['name'] == FIRST
    result = b.backup(second_id)
    if baseline:
        assert result[0] == 'success', result
        overwritten = git(origin, 'show', 'HEAD:' + RELATIVE)
        assert json.loads(overwritten)['name'] == SECOND and overwritten != original
        with b.connect() as db, db:
            db.execute('DELETE FROM presets')
        assert b.restore()[0] == 'success'
        assert b.rows() == {SECOND: 'colliding'}
        assert a.rows() == {FIRST: 'original'}
        print('Baseline: Git overwrites the first model; a clean restore only sees the second.')
        return

    assert result[0] == 'failed' and 'Collision' in result[1], result
    assert git(origin, 'rev-parse', 'HEAD') == original_head
    assert git(origin, 'show', 'HEAD:' + RELATIVE) == original
    assert git(b.checkout, 'status', '--porcelain') == b''
    assert a.rows() == {FIRST: 'original'}
    assert b.rows() == {SECOND: 'colliding'}

    assert b.restore()[0] == 'success'
    assert b.rows() == {FIRST: 'original', SECOND: 'colliding'}
    retry = b.backup(second_id)
    assert retry[0] == 'failed' and 'Collision' in retry[1], retry
    assert git(origin, 'rev-parse', 'HEAD') == original_head

    a.edit(first_id, 'legitimate edit')
    assert a.backup(first_id)[0] == 'success'
    revised = git(origin, 'show', 'HEAD:' + RELATIVE)
    assert json.loads(revised)['name'] == FIRST
    assert json.loads(revised)['description'] == 'legitimate edit'
    assert b.restore()[0] == 'success'
    assert a.rows() == {FIRST: 'legitimate edit'}
    assert b.rows() == {FIRST: 'legitimate edit', SECOND: 'colliding'}
    revised_head = git(origin, 'rev-parse', 'HEAD')
    assert a.backup(first_id)[0] == 'success'
    assert git(origin, 'rev-parse', 'HEAD') == revised_head
    assert git(origin, 'show', 'HEAD:' + RELATIVE) == revised
    print('Guard: both collisions refused; import and same-model updates preserve both SQLite records.')

    # Simulate a commit made by the old worker whose local push never completed.
    outgoing = json.loads(revised)
    outgoing['name'] = SECOND
    (b.checkout / RELATIVE).write_text(json.dumps(outgoing))
    git(b.checkout, 'add', '--', RELATIVE)
    git(b.checkout, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
        'commit', '-qm', 'Commit collision non publié')
    local_head = git(b.checkout, 'rev-parse', 'HEAD')
    result = b.backup(second_id)
    assert result[0] == 'failed' and 'Collision' in result[1], result
    third_id = b.insert('Autre recette', 'unrelated')
    result = b.backup(third_id)
    assert result[0] == 'failed' and 'Collision' in result[1], result
    assert git(b.checkout, 'rev-parse', 'HEAD') == local_head
    assert git(b.checkout, 'status', '--porcelain') == b''
    assert git(origin, 'rev-parse', 'HEAD') == revised_head
    assert git(origin, 'show', 'HEAD:' + RELATIVE) == revised
    print('Guard: an unpublished legacy collision is preserved locally and never sent to the origin.')


def rename_scenario(root, rust_binary):
    """Renaming one model onto the same file name is not a collision."""
    root.mkdir()
    origin = make_origin(root)
    a = Instance(root, origin, 'a', rust_binary)
    b = Instance(root, origin, 'b', rust_binary)
    first_id = a.insert(FIRST, 'original')
    foreign_id = b.insert(SECOND, 'colliding')
    assert a.backup(first_id)[0] == 'success'

    a.rename(FIRST, RENAMED)
    assert a.backup(first_id)[0] == 'success'
    renamed = git(origin, 'show', 'HEAD:' + RELATIVE)
    assert json.loads(renamed)['name'] == RENAMED
    assert a.rows() == {RENAMED: 'original'}
    renamed_head = git(origin, 'rev-parse', 'HEAD')

    result = b.backup(foreign_id)
    assert result[0] == 'failed' and 'Collision' in result[1], result
    assert git(origin, 'rev-parse', 'HEAD') == renamed_head

    assert b.restore()[0] == 'success'
    imported_id = b.rename(RENAMED, RENAMED_AGAIN)
    assert b.backup(imported_id)[0] == 'success'
    assert json.loads(git(origin, 'show', 'HEAD:' + RELATIVE))['name'] == RENAMED_AGAIN
    assert b.rows() == {RENAMED_AGAIN: 'original', SECOND: 'colliding'}
    print('Guard: renaming one model onto its own file name is accepted; a foreign model is still refused.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--baseline', action='store_true', help='expect the original overwrite')
    parser.add_argument('--rust-binary', type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    if args.rust_binary is None and os.path.lexists('/etc/pxe-tools/db.conf'):
        parser.error('the PHP fixture requires no system database configuration; use --rust-binary')
    with tempfile.TemporaryDirectory(prefix='pxe-preset-collision-') as name, patch.dict(os.environ, {
        'GIT_ALLOW_PROTOCOL': 'file', 'GIT_CONFIG_GLOBAL': os.devnull, 'GIT_CONFIG_NOSYSTEM': '1',
        'PXE_DB_DRIVER': 'sqlite', 'PXE_RUST_GUIDED': '1' if args.rust_binary else '0',
    }):
        root = Path(name).resolve()
        scenario(root, args.baseline, args.rust_binary)
        if not args.baseline:
            rename_scenario(root / 'rename', args.rust_binary)


if __name__ == '__main__':
    main()
