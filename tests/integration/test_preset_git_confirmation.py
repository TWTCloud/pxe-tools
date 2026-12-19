#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Verify that a preset publication can replace only the Git document confirmed."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import tempfile
from unittest.mock import patch

from test_preset_git_name_collision import FIRST, RELATIVE, Instance, git, make_origin, worker


def git_edit(checkout, description):
    path = checkout / RELATIVE
    document = json.loads(path.read_bytes())
    document['description'] = description
    path.write_text(json.dumps(document, indent=2) + '\n')
    git(checkout, 'add', '--', RELATIVE)
    git(checkout, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
        'commit', '-qm', 'Modifier le modèle dans Git')
    git(checkout, 'push', '-q', 'origin', 'main')


def conflict(instance, preset_id):
    with instance.connect() as db:
        value = db.execute('SELECT value FROM settings WHERE key=?',
                           (f'preset_git_conflict:{preset_id}',)).fetchone()[0]
    return json.loads(value)


def resolve(instance, preset_id, document, *, keep=False):
    kind = f"preset:{'pull' if keep else 'push'}_github:{preset_id}"
    handler = worker.run_preset_pull_github if keep else worker.run_preset_push_github

    def run(job):
        with instance.connect() as db, db:
            db.execute('INSERT INTO settings (key,value) VALUES (?,?)',
                       (f"preset_git_decision:{job['id']}", json.dumps(document)))
        handler(job)

    return instance.run(run, kind)


def scenario(root, binary):
    origin = make_origin(root)
    instance = Instance(root, origin, 'instance', binary)
    preset_id = instance.insert(FIRST, 'initial')
    assert instance.backup(preset_id)[0] == 'success'

    # An upgraded instance only has the old snapshot hash.
    with instance.connect() as db, db:
        db.execute('DELETE FROM settings WHERE key LIKE ?', (f'preset_git_parent:{preset_id}:%',))
    instance.edit(preset_id, 'édition locale')
    assert instance.backup(preset_id)[0] == 'success'
    assert json.loads(git(origin, 'show', 'HEAD:' + RELATIVE))['description'] == 'édition locale'
    print('Distant inchangé : publication normale, y compris avec l’empreinte historique.')

    editor = root / 'editor'
    git(root, 'clone', '-q', str(origin), str(editor))
    for turn in (1, 2):
        git_edit(editor, f'édition Git {turn}')
        head = git(origin, 'rev-parse', 'HEAD')
        remote = git(origin, 'show', 'HEAD:' + RELATIVE)
        instance.edit(preset_id, f'édition locale {turn}')
        result = instance.backup(preset_id)
        assert result == ('needs_confirmation',
                          'Le modèle a été modifié dans Git depuis la dernière synchronisation'), result
        assert git(origin, 'rev-parse', 'HEAD') == head
        assert git(instance.checkout, 'rev-parse', 'HEAD') == head
        assert (instance.checkout / RELATIVE).read_bytes() == remote
        assert git(instance.checkout, 'status', '--porcelain') == b''
        document = conflict(instance, preset_id)
        assert document['relative'] == RELATIVE
        assert document['fingerprint'] == hashlib.sha256(remote).hexdigest()

        if turn == 1:
            print('Distant modifié : la version Git est conservée et aucun commit local n’est créé.')
            assert resolve(instance, preset_id, document)[0] == 'success'
            assert json.loads(git(origin, 'show', 'HEAD:' + RELATIVE))['description'] == 'édition locale 1'
            git(editor, 'pull', '--ff-only', '-q')
            print('Confirmation : la publication remplace le document Git constaté.')
        else:
            git_edit(editor, 'nouvelle édition Git')
            newer = git(origin, 'rev-parse', 'HEAD')
            assert resolve(instance, preset_id, document)[0] == 'needs_confirmation'
            assert git(origin, 'rev-parse', 'HEAD') == newer
            new_conflict = conflict(instance, preset_id)
            assert new_conflict['fingerprint'] != document['fingerprint']
            print('Distant modifié après confirmation : nouveau refus, sans push.')
            if binary:
                assert instance.restore()[0] == 'success'
                assert instance.rows() == {FIRST: 'édition locale 2'}
                assert resolve(instance, preset_id, new_conflict, keep=True)[0] == 'success'
                assert instance.rows() == {FIRST: 'nouvelle édition Git'}
                assert git(origin, 'rev-parse', 'HEAD') == newer
                print('Garder la version Git : seule la synchronisation explicitement demandée remplace le modèle local.')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--rust-binary', type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='pxe-preset-confirmation-') as name, patch.dict(os.environ, {
        'GIT_ALLOW_PROTOCOL': 'file', 'GIT_CONFIG_GLOBAL': os.devnull, 'GIT_CONFIG_NOSYSTEM': '1',
        'PXE_DB_DRIVER': 'sqlite', 'PXE_RUST_GUIDED': '1' if args.rust_binary else '0',
    }):
        scenario(Path(name).resolve(), args.rust_binary)
