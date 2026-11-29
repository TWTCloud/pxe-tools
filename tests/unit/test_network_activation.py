#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Network activation on fresh, legacy, explicitly stopped and invalid instances."""
from contextlib import closing
import importlib.util
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('network_activation', ROOT/'app/network_activation.py')
activation = importlib.util.module_from_spec(spec)
spec.loader.exec_module(activation)

class NetworkActivationTests(unittest.TestCase):
    def test_native_readers_share_environment_precedence(self):
        expected = ['EnvironmentFile=/usr/lib/pxe-tools/native/default.env',
                    'EnvironmentFile=-/var/lib/pxe-tools-native/network.env',
                    'EnvironmentFile=-/var/lib/pxe-tools-native/runtime.env']
        for name in ('php', 'worker', 'dnsmasq', 'pxe-http'):
            with self.subTest(service=name):
                unit = (ROOT/'packaging/native'/f'pxe-tools-{name}.service').read_text()
                files = [line for line in unit.splitlines() if line.startswith('EnvironmentFile=')]
                self.assertEqual(files, expected)

    def test_fresh_database_is_not_created(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)/'missing.sqlite'
            self.assertFalse(activation.enabled(path))
            self.assertFalse(path.exists())

    def test_legacy_activation_and_explicit_choices(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)/'settings.sqlite'
            with closing(sqlite3.connect(path)) as db, db:
                db.execute('CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT)')
            self.assertTrue(activation.enabled(path))
            for value, expected in [('off',False), ('on',True)]:
                with closing(sqlite3.connect(path)) as db, db:
                    db.execute('INSERT OR REPLACE INTO settings VALUES (?,?)', ('pxe_enabled',value))
                self.assertEqual(activation.enabled(path), expected)
            with closing(sqlite3.connect(path)) as db, db:
                db.execute("UPDATE settings SET value='unexpected'")
            with self.assertRaises(ValueError): activation.enabled(path)

    def test_unreadable_schema_is_not_a_legacy_activation(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)/'empty.sqlite'
            path.touch()
            with self.assertRaises(sqlite3.Error): activation.enabled(path)

    def test_apply_network_stops_on_failure_and_respects_console_only(self):
        source = ROOT/'docker/worker/scripts/bootstrap-apply-network.sh'
        with tempfile.TemporaryDirectory() as folder:
            work = Path(folder)
            script = work/source.name
            shutil.copyfile(source, script)
            (work/'network_activation.py').write_text("import os\nprint(os.environ['FIXTURE_ACTIVATION'])\n")
            for stage, name in [('loader', 'build-grub'), ('menus', 'render-templates'), ('services', 'restart-dnsmasq')]:
                (work/f'bootstrap-{name}.sh').write_text(
                    f'printf "%s\\n" "{stage}" >> "$FIXTURE_TRACE"\n'
                    f'test "$FIXTURE_FAILURE" != "{stage}"\n'
                )
            for mode, failure, expected in [
                ('on', '', ['loader', 'menus', 'services']),
                ('off', '', ['services']),
                ('on', 'menus', ['loader', 'menus']),
            ]:
                with self.subTest(mode=mode, failure=failure):
                    trace = work/'trace'
                    trace.write_text('')
                    env = dict(os.environ, PXE_APP_DIR=folder, FIXTURE_TRACE=str(trace),
                               FIXTURE_ACTIVATION=mode, FIXTURE_FAILURE=failure)
                    result = subprocess.run(['bash', str(script)], env=env, capture_output=True, text=True)
                    self.assertEqual(result.returncode, int(bool(failure)))
                    self.assertEqual(trace.read_text().splitlines(), expected)
                    if failure:
                        self.assertIn('Échec de l’application du réseau PXE · Génération des menus', result.stderr)
                    else:
                        self.assertIn('Configuration réseau appliquée.', result.stdout)

if __name__ == '__main__': unittest.main()
