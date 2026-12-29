# SPDX-License-Identifier: AGPL-3.0-only
"""Service settings and the signing key are kept in directories reserved for root."""
import importlib.util
import os
from pathlib import Path
import pwd
import re
import shutil
import sqlite3
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / 'docker/worker/scripts'
RUNTIME = '/var/lib/pxe-tools-native'
SHARED = '/etc/pxe-tools'

spec = importlib.util.spec_from_file_location('native_runtime', SCRIPTS / 'validate-native-runtime.py')
runtime = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runtime)


class Directories(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='pxe-root-files-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.root.chmod(0o755)
        self.shared = self.root / 'shared'
        self.shared.mkdir()


class ServiceEnvironment(Directories):
    def setUp(self):
        super().setUp()
        self.native = self.root / 'native'
        self.native.mkdir()
        self.previous = self.shared / 'acme.env'
        self.current = self.native / 'acme.env'

    def migrate(self):
        directory = os.open(self.native, os.O_RDONLY | os.O_DIRECTORY)
        try:
            runtime.migrate_acme(directory, self.previous)
        finally:
            os.close(directory)

    def test_units_only_load_files_from_protected_directories(self):
        units = [*(ROOT / 'packaging').rglob('*.service'), *(ROOT / 'server/packaging').rglob('*.service')]
        loaded = [path for unit in units
                  for path in re.findall(r'(?m)^EnvironmentFile=-?(\S+)', unit.read_text())]
        self.assertIn(RUNTIME + '/acme.env', loaded)
        self.assertEqual([path for path in loaded if path.startswith(SHARED + '/')], [])

    def test_init_takes_over_the_previous_settings(self):
        self.assertIn(f'validate-native-runtime.py acme {RUNTIME} {SHARED}/acme.env',
                      (ROOT / 'packaging/native/init.sh').read_text())

    def test_known_settings_are_kept_and_others_left_aside(self):
        content = ('# ACME\nPXE_ACME=custom\nPXE_PUBLIC_HOST="pxe.example.test"\n'
                   'PXE_ACME_CA_FILE=/etc/ssl/ca.pem\nPATH=/tmp\nOTHER=value\n'
                   'PXE_ACME_EMAIL="a\nPXE_ACME_DIRECTORY_URL=b\\\n')
        self.previous.write_text(content)
        self.migrate()
        self.assertEqual(self.current.read_text(),
                         'PXE_ACME=custom\nPXE_PUBLIC_HOST="pxe.example.test"\n'
                         'PXE_ACME_CA_FILE=/etc/ssl/ca.pem\n')
        self.assertEqual(stat.S_IMODE(self.current.stat().st_mode), 0o600)
        self.assertEqual(self.previous.read_text(), content)

    def test_current_settings_are_never_replaced(self):
        self.current.write_text('PXE_ACME=off\n')
        self.previous.write_text('PXE_ACME=custom\n')
        self.migrate()
        self.assertEqual(self.current.read_text(), 'PXE_ACME=off\n')

    def test_settings_of_another_account_are_not_taken_over(self):
        self.previous.write_text('PXE_ACME=custom\n')
        self.previous.chmod(0o664)
        self.migrate()
        self.assertFalse(self.current.exists())
        self.previous.chmod(0o600)
        with patch.object(runtime.os, 'geteuid', return_value=os.geteuid() + 1):
            self.migrate()
        self.assertFalse(self.current.exists())

    def test_absent_or_linked_settings_are_not_taken_over(self):
        self.migrate()
        self.assertFalse(self.current.exists())
        other = self.root / 'other'
        other.write_text('PXE_ACME=custom\n')
        self.previous.symlink_to(other)
        self.migrate()
        self.assertFalse(self.current.exists())


@unittest.skipUnless(shutil.which('openssl'), 'openssl required')
class SigningKey(Directories):
    def setUp(self):
        super().setUp()
        self.keys = self.shared / 'mok'
        self.http = self.root / 'http'
        self.http.mkdir()

    def generate(self, **values):
        environment = dict(os.environ, MOK_DIR=str(self.keys), HTTP_ROOT=str(self.http), **values)
        environment.pop('PXE_SERVICE_MANAGER', None)
        return subprocess.run(['bash', str(SCRIPTS / 'bootstrap-generate-mok.sh')], env=environment,
                              text=True, capture_output=True, timeout=60)

    def test_key_is_created_then_renewed(self):
        result = self.generate()
        self.assertEqual(result.returncode, 0, result.stderr)
        first = (self.keys / 'MOK.key').read_bytes()
        self.assertEqual(stat.S_IMODE(self.keys.stat().st_mode), 0o700)
        self.assertEqual(stat.S_IMODE((self.keys / 'MOK.key').stat().st_mode), 0o600)
        self.assertEqual((self.http / 'MOK.der').read_bytes(), (self.keys / 'MOK.der').read_bytes())
        result = self.generate(REGEN='1')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotEqual((self.keys / 'MOK.key').read_bytes(), first)
        backup, = self.keys.glob('backup-*')
        self.assertEqual((backup / 'MOK.key').read_bytes(), first)

    def test_linked_directory_is_refused_untouched(self):
        other = self.root / 'other'
        other.mkdir(mode=0o750)
        for name in ('MOK.key', 'MOK.pem', 'MOK.der'):
            (other / name).write_text(name)
            (other / name).chmod(0o640)
        self.keys.symlink_to(other)
        for values in ({}, {'REGEN': '1'}):
            with self.subTest(values=values):
                self.assertNotEqual(self.generate(**values).returncode, 0)
                self.assertEqual(stat.S_IMODE(other.stat().st_mode), 0o750)
                self.assertEqual({path.name: (path.read_text(), stat.S_IMODE(path.stat().st_mode))
                                  for path in other.iterdir()},
                                 {name: (name, 0o640) for name in ('MOK.key', 'MOK.pem', 'MOK.der')})

    def test_unexpected_entries_are_refused_untouched(self):
        other = self.root / 'other'
        for name in ('MOK.pem', 'grub-sbat.csv'):
            for link in (Path.symlink_to, Path.hardlink_to):
                with self.subTest(name=name, link=link.__name__):
                    other.write_text('kept')
                    other.chmod(0o600)
                    self.keys.mkdir(mode=0o700)
                    (self.keys / 'MOK.key').write_text('key')
                    (self.keys / 'MOK.der').write_text('der')
                    link(self.keys / name, other)
                    for values in ({}, {'REGEN': '1'}):
                        self.assertNotEqual(self.generate(**values).returncode, 0)
                    self.assertEqual((other.read_text(), stat.S_IMODE(other.stat().st_mode)), ('kept', 0o600))
                    shutil.rmtree(self.keys)
                    other.unlink()

    def test_boot_loader_is_not_prepared_through_a_link(self):
        """Its working files stand beside the key."""
        other = self.root / 'other'
        other.mkdir()
        kept = other / 'grub-sbat.csv'
        kept.write_text('kept')
        self.keys.symlink_to(other)
        tools = self.root / 'bin'
        tools.mkdir()
        for name, body in {'dpkg': 'echo amd64', 'grub-mkimage': 'exit 0', 'sbsign': 'exit 0', 'sbverify': 'exit 0',
                           'python3': 'case "$1" in *render_template.py) : > "$3";; *) echo generated;; esac'}.items():
            (tools / name).write_text(f'#!/bin/sh\n{body}\n')
            (tools / name).chmod(0o755)
        modules = self.root / 'modules'
        modules.mkdir()
        script = self.root / 'build.sh'
        script.write_text((SCRIPTS / 'bootstrap-build-grub.sh').read_text()
                          .replace('/usr/lib/grub/x86_64-efi', str(modules)))
        environment = {'PATH': f'{tools}:{os.environ["PATH"]}', 'MOK_DIR': str(self.keys),
                       'TFTP_ROOT': str(self.root / 'tftp'), 'PXE_IP': '192.0.2.1',
                       'BOOTSTRAP_SCRIPTS_DIR': str(SCRIPTS), 'REBUILD': '1'}
        result = subprocess.run(['bash', str(script)], env=environment, text=True, capture_output=True, timeout=30)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual({path.name for path in other.iterdir()}, {'grub-sbat.csv'})
        self.assertEqual(kept.read_text(), 'kept')

    @unittest.skipUnless(os.geteuid() == 0, 'root required')
    def test_directory_of_another_account_is_refused(self):
        self.keys.mkdir()
        os.chown(self.keys, pwd.getpwnam('www-data').pw_uid, -1)
        self.assertNotEqual(self.generate().returncode, 0)
        self.assertEqual(list(self.keys.iterdir()), [])


@unittest.skipUnless(os.geteuid() == 0 and sys.platform == 'linux', 'root on Linux required')
class ExistingDatabase(Directories):
    def test_configuration_is_written_by_the_web_account(self):
        data = self.root / 'data'
        # As left by a restoration: only root enters it.
        data.mkdir(mode=0o700)
        with sqlite3.connect(data / 'pxe-tools.sqlite') as connection:
            connection.execute('CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT)')
        (self.shared / 'master.key').write_bytes(bytes(32))
        binary = self.root / 'server'
        binary.write_text('#!/bin/sh\n[ "$1" = --adopt-existing-sqlite ] || exit 0\n'
                          'printf \'{"driver":"sqlite","path":"%s"}\\n\' "$3" > "$2"\n')
        binary.chmod(0o755)
        source = (ROOT / 'server/packaging/init/sqlite-init.sh').read_text().replace(
            '. "${0%/*}/database-init.sh"', (ROOT / 'docker/pxe-tools/init/database-init.sh').read_text())
        # The web account owns the configuration from its creation.
        calls = self.root / 'calls'
        chown = self.root / 'bin/chown'
        chown.parent.mkdir()
        chown.write_text(f'#!/bin/sh\necho "$@" >> {calls}\nexec /usr/bin/chown "$@"\n')
        chown.chmod(0o755)
        for original, replacement in (('/usr/lib/pxe-tools/pxe-tools-server', binary),
                                      (SHARED, self.shared), ('/var/lib/pxe-tools', data)):
            source = source.replace(original, str(replacement))
        script = self.root / 'init.sh'
        script.write_text(source)
        environment = {'PATH': f'{chown.parent}:/usr/sbin:/usr/bin:/sbin:/bin', 'PXE_SERVICE_MANAGER': 'systemd'}
        result = subprocess.run(['/bin/sh', str(script)], env=environment, text=True,
                                capture_output=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        configuration = self.shared / 'db.conf'
        self.assertEqual(configuration.stat().st_uid, pwd.getpwnam('www-data').pw_uid)
        self.assertNotIn(str(configuration), calls.read_text())


if __name__ == '__main__':
    unittest.main()
