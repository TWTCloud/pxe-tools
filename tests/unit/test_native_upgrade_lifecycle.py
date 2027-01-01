# SPDX-License-Identifier: AGPL-3.0-only
"""Real SQLite/filesystem lifecycle tests with a deterministic systemd boundary.

Kernel freezer and dpkg integration require the separate disposable Linux lab.
"""
import hashlib
from contextlib import closing, contextmanager
import importlib.util
import json
import os
import signal
from pathlib import Path
import runpy
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('native_upgrade', ROOT / 'packaging/native/upgrade-lifecycle.py')
lifecycle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lifecycle)
EXCHANGE_VERSION = (ROOT / 'packaging/ci/apt-exchange-version.txt').read_text().strip()
RELEASE_VERSION = (ROOT / 'packaging/ci/release-version.txt').read_text().strip()
INSTALLED_UNITS = set(lifecycle.UNITS) - {lifecycle.LEGACY_MONITOR_UNIT}


class MaintainerScripts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.scripts = runpy.run_path(str(ROOT / 'packaging/native/build-local-package.py'))

    def run_script(self, action, disable_status, *, dangling=False, unit_present=False, list_status=0,
                   fail_unlink=False, empty_list=False):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            wants = root / 'etc/systemd/system/multi-user.target.wants'
            wants.mkdir(parents=True)
            unit = lifecycle.LEGACY_MONITOR_UNIT
            link = wants / unit
            if dangling:
                link.symlink_to('../../../../lib/systemd/system/' + unit)
            unrelated = wants / 'local.service'
            unrelated.symlink_to('/usr/lib/systemd/system/local.service')
            admin = wants / 'pxe-tools-admin.target'
            admin.symlink_to('/etc/systemd/system/custom-admin.target')
            pxe = wants / 'pxe-tools.target'
            pxe.symlink_to('../../../../lib/systemd/system/pxe-tools.target')
            if fail_unlink:
                (root / 'sitecustomize.py').write_text('''import os
unlink = os.unlink

def refuse_link_removal(path, *, dir_fd=None):
    if dir_fd is not None:
        raise PermissionError(path)
    unlink(path)

os.unlink = refuse_link_removal
''')
            fake = root / 'systemctl'
            fake.write_text('''#!/bin/sh
set -eu
[ "$1" = "--root=$DPKG_ROOT" ]
case "$2 $3" in
    '--quiet disable')
        if [ "$DISABLE_STATUS" = 0 ]; then
            rm -f "$DPKG_ROOT/etc/systemd/system/multi-user.target.wants/$4"
        fi
        exit "$DISABLE_STATUS"
        ;;
    '--no-legend --no-pager')
        [ "$4" = list-unit-files ]
        # The real command fails when a pattern matches no unit file.
        [ "$#" = 4 ] || exit 1
        if [ "$EMPTY_LIST" = 1 ]; then exit 1; fi
        printf 'local.service enabled enabled\n'
        if [ "$UNIT_PRESENT" = 1 ]; then printf '%s enabled enabled\n' "$UNIT"; fi
        exit "$LIST_STATUS"
        ;;
esac
exit 2
''')
            fake.chmod(0o755)
            sysusers = root / 'systemd-sysusers'
            sysusers.write_text('#!/bin/sh\nexit 0\n')
            sysusers.chmod(0o755)
            script = self.scripts['POSTINST' if action == 'configure' else 'POSTRM']
            script = script.replace('[ -d /run/systemd/system ]', '[ -d "$DPKG_ROOT/run/systemd/system" ]')
            script = script.replace('info.st_uid != 0', 'info.st_uid != os.geteuid()')
            script = '''python3() {
    if [ "$1" = /usr/lib/pxe-tools/native/upgrade-lifecycle.py ]; then return 0; fi
    command python3 -B "$@"
}
''' + script
            result = subprocess.run(
                ['/bin/sh', '-c', script, 'maintainer-script', action, EXCHANGE_VERSION],
                env=dict(os.environ, PATH=f'{root}:{Path(sys.executable).parent}:{os.environ["PATH"]}',
                         PYTHONPATH=str(root), DPKG_ROOT=str(root), DISABLE_STATUS=str(disable_status),
                         UNIT=unit, UNIT_PRESENT=str(int(unit_present)), LIST_STATUS=str(list_status),
                         EMPTY_LIST=str(int(empty_list))),
                capture_output=True, text=True,
            )
            self.assertTrue(unrelated.is_symlink())
            self.assertEqual(os.readlink(admin), '/etc/systemd/system/custom-admin.target')
            if action == 'purge' and result.returncode == 0:
                self.assertFalse(pxe.is_symlink())
            return result, link.is_symlink()

    def test_absent_units_and_orphan_links_on_configure_remove_and_purge(self):
        for action in ('configure', 'remove', 'purge'):
            for status in (0, 1):
                for dangling in (False, True):
                    with self.subTest(action=action, status=status, dangling=dangling):
                        result, link_exists = self.run_script(action, status, dangling=dangling)
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertFalse(link_exists)

    def test_purge_removes_legacy_link_when_systemd_255_lists_no_units(self):
        result, link_exists = self.run_script('purge', 1, dangling=True, empty_list=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(link_exists)

    def test_disable_failure_with_a_present_unit_or_failed_lookup_stops_operation(self):
        for unit_present, list_status in ((True, 0), (False, 1)):
            with self.subTest(unit_present=unit_present, list_status=list_status):
                result, link_exists = self.run_script('configure', 1, dangling=True,
                                                      unit_present=unit_present, list_status=list_status)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('impossible de désactiver ' + lifecycle.LEGACY_MONITOR_UNIT, result.stderr)
                self.assertTrue(link_exists)

    def test_orphan_link_removal_failure_stops_operation(self):
        result, link_exists = self.run_script('configure', 1, dangling=True, fail_unlink=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('impossible de retirer le lien', result.stderr)
        self.assertTrue(link_exists)


class PackageOwnership(unittest.TestCase):
    def test_refuses_a_second_claim_or_a_file_belonging_to_another_package(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path = '/usr/bin/twt-deploy'
            target = root / path.lstrip('/')
            target.parent.mkdir(parents=True)
            target.write_bytes(b'local file')
            payload = [(path, lifecycle.Lifecycle.digest(target))]
            # State that dpkg reports to a preinst, on a fresh install as on an upgrade.
            states = f'twt-deploy\thalf-installed\treinstreq\tadmin\t{EXCHANGE_VERSION}\n'
            for claim in ('other: ', 'other, twt-deploy: ', 'twt-deploy: '):
                with self.subTest(claim=claim), patch.object(lifecycle.subprocess, 'check_output', return_value=states):
                    result = subprocess.CompletedProcess([], 0, stdout=claim + path + '\n')
                    with patch.object(lifecycle.subprocess, 'run', return_value=result):
                        if claim == 'twt-deploy: ':
                            self.assertEqual(lifecycle.check_package(root, 'twt-deploy', 'pxe-tools',
                                                                     EXCHANGE_VERSION, payload), (False, {}))
                        else:
                            with self.assertRaisesRegex(RuntimeError, 'propriétaires'):
                                lifecycle.check_package(root, 'twt-deploy', 'pxe-tools', EXCHANGE_VERSION, payload)
                self.assertEqual(target.read_bytes(), b'local file')

    def test_pre_exchange_core_and_module_are_recognized(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for suffix in ('', '-ansible'):
                for version in ('0.1.0~beta71', '0.1.0~beta72', '0.1.0~beta73'):
                    package, legacy = 'twt-deploy' + suffix, 'pxe-tools' + suffix
                    with self.subTest(package=legacy, version=version), \
                            patch.object(lifecycle.subprocess, 'check_output', side_effect=[
                                f'{package}\thalf-installed\treinstreq\tadmin\t{EXCHANGE_VERSION}\n'
                                f'{legacy}\thalf-configured\tok\tadmin\t{version}\n', '/.\n']), \
                            patch.object(lifecycle.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0)) as run:
                        self.assertEqual(lifecycle.check_package(root, package, legacy, EXCHANGE_VERSION, []),
                                         (True, {}))
                        run.assert_called_once_with(['dpkg', '--compare-versions', version, 'lt', EXCHANGE_VERSION])

    def test_application_files_are_checked_and_owned_by_the_ansible_module(self):
        spec = importlib.util.spec_from_file_location(
            'ansible_package', ROOT / 'packaging/native/build-local-ansible-package.py')
        builder = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(builder)
        module = ROOT / builder.APPLICATIONS
        manifest = (module / 'files.sha256').read_text().splitlines()
        expected = {name: digest for digest, name in (line.split('  ', 1) for line in manifest)}
        run = subprocess.run

        def pack(command, **options):
            if command[0] == 'dpkg':
                return
            if command[0] != 'dpkg-deb':
                return run(command, **options)
            staged, archive = map(Path, command[-2:])
            control = (staged / 'DEBIAN/control').read_text()
            payload = staged / builder.APPLICATIONS_PAYLOAD
            if control.startswith('Package: twt-deploy-ansible\n'):
                actual = {file.relative_to(payload).as_posix(): hashlib.sha256(file.read_bytes()).hexdigest()
                          for file in payload.rglob('*') if file.is_file()}
                self.assertEqual(actual, expected)
                self.assertIn('Conflicts: pxe-tools-applications\n', control)
                preinst = (staged / 'DEBIAN/preinst').read_text()
                for name, digest in expected.items():
                    self.assertIn(json.dumps([f'/{builder.APPLICATIONS_PAYLOAD}/{name}', digest]), preinst)
            else:
                self.assertFalse(payload.exists())
            archive.touch()

        with tempfile.TemporaryDirectory() as temporary, patch.object(builder.subprocess, 'run', side_effect=pack):
            root = Path(temporary)
            for package in ('twt-deploy-ansible', 'pxe-tools-ansible'):
                builder.build(root / f'{package}.deb', RELEASE_VERSION, package_name=package)
            modified = root / 'applications.yml'
            modified.write_text('# ancienne version\n')
            checked_file = builder.source_inventory.checked_file

            def input_file(root, path, tracked):
                return modified if path == module / 'applications.yml' else checked_file(root, path, tracked)

            with patch.object(builder.source_inventory, 'checked_file', side_effect=input_file):
                with self.assertRaisesRegex(ValueError, 'Application package input changed'):
                    builder.build(root / 'invalid.deb', RELEASE_VERSION, package_name='twt-deploy-ansible')


@contextmanager
def database_connection(*args, **kwargs):
    with closing(sqlite3.connect(*args, **kwargs)) as connection:
        with connection:
            yield connection


class Systemd:
    def __init__(self, root, active):
        self.root = root
        self.active = set(active)
        self.enabled = {unit: 'enabled' if unit.endswith('.target') else 'static' for unit in lifecycle.UNITS}
        self.calls = []
        self.fail_start = set()
        self.missing = set(lifecycle.UNITS) - INSTALLED_UNITS
        self.fail_stop = False
        self.on_freeze = None
        self.on_start = None
        self.environment = ''
        self.beta5_php = False
        self.restart = 'on-failure'
        self.kill_signal = '15'
        self.freezer = 'running'
        self.signals = []
        self.fail_thaw = False
        self.thaw_failures_remaining = 0
        self.fail_worker_stop = False
        self.on_worker_stop = None
        group = root / 'sys/fs/cgroup/system.slice/pxe-tools-worker.service'
        group.mkdir(parents=True)
        (group / 'cgroup.events').write_text('frozen 0\n')
        (group / 'cgroup.freeze').write_text('0\n')
        (group / 'cgroup.procs').write_text('123\n')
        self.group = group
        process = root / 'proc/123'
        process.mkdir(parents=True)
        (process / 'stat').write_text('123 (python3) ' + ' '.join(['0'] * 20))
        (process / 'environ').write_bytes(b'')

    def __call__(self, argv, **kwargs):
        args = argv[1:]
        self.calls.append(args)
        if args == ['-I', str(self.root / 'usr/lib/pxe-tools/app/remote_hosts.py'), 'purge']:
            assert 'pxe-tools-worker.service' not in self.active
            return subprocess.CompletedProcess(argv, 0)
        action = args[0]
        output = ''
        status = 0
        unit = args[-1]
        if action == 'show':
            prop = args[1].split('=', 1)[1]
            if prop == 'ActiveState':
                output = 'active' if unit in self.active else 'inactive'
            elif prop == 'LoadState':
                output = 'not-found' if unit in self.missing else 'loaded'
            elif prop == 'MainPID':
                output = '123' if unit in self.active else '0'
            elif prop == 'FreezerState':
                output = self.freezer
            elif prop == 'ControlGroup':
                output = '/system.slice/pxe-tools-worker.service' if unit in self.active else ''
            elif prop == 'EnvironmentFiles':
                names = ['/usr/lib/pxe-tools/native/default.env']
                if unit != 'pxe-tools-init.service' and not (self.beta5_php and unit == 'pxe-tools-php.service'):
                    names.append('/var/lib/pxe-tools-native/network.env')
                names.append('/var/lib/pxe-tools-native/runtime.env')
                output = ' '.join(name + ' (ignore_errors=yes)' for name in names)
            elif prop == 'Environment':
                output = self.environment
            elif prop == 'ExecStart':
                output = '{ path=/usr/bin/python3 ; argv[]=/usr/bin/python3 /usr/lib/pxe-tools/native/start-worker.py ; ignore_errors=no ; }'
            elif prop == 'Restart':
                output = self.restart
            elif prop == 'KillSignal':
                output = self.kill_signal
        elif action == 'is-active':
            status = 0 if unit in self.active else 3
        elif action == 'is-enabled':
            output = 'not-found' if unit in self.missing else self.enabled[unit]
        elif action == 'freeze':
            if unit not in self.active:
                status = 1
            else:
                (self.group / 'cgroup.events').write_text('frozen 1\n')
                (self.group / 'cgroup.freeze').write_text('1\n')
                self.freezer = 'frozen'
                environment = []
                for name in ('usr/lib/pxe-tools/native/default.env', 'var/lib/pxe-tools-native/network.env', 'var/lib/pxe-tools-native/runtime.env'):
                    if (self.root / name).exists():
                        environment.extend(line for line in (self.root / name).read_text().splitlines() if '=' in line)
                (self.root / 'proc/123/environ').write_bytes(('\0'.join(environment) + '\0').encode())
                if self.on_freeze:
                    self.on_freeze()
        elif action == 'thaw':
            if self.fail_thaw or self.thaw_failures_remaining or unit not in self.active:
                status = 1
                self.thaw_failures_remaining = max(0, self.thaw_failures_remaining - 1)
            else:
                (self.group / 'cgroup.events').write_text('frozen 0\n')
                (self.group / 'cgroup.freeze').write_text('0\n')
                self.freezer = 'running'
        elif action == 'kill':
            assert (self.group / 'cgroup.events').read_text() == 'frozen 1\n'
        elif action == 'stop':
            if args == ['stop', 'pxe-tools-worker.service'] and self.fail_worker_stop:
                self.fail_worker_stop = False
                status = 1
            else:
                if args == ['stop', 'pxe-tools-worker.service'] and self.on_worker_stop:
                    self.on_worker_stop()
                self.active.difference_update(args[1:])
            if self.fail_stop and len(args) > 2:
                self.fail_stop = False
                status = 1
        elif action == 'start':
            assert args[1] == '--job-mode=ignore-dependencies'
            if unit in self.fail_start:
                status = 1
            else:
                self.active.add(unit)
                if self.on_start:
                    self.on_start(unit)
        elif action == 'enable' and args[1] == '--now':
            self.enabled[unit] = 'enabled'
            self.active.add(unit)
        else:
            raise AssertionError(args)
        return subprocess.CompletedProcess(argv, status, stdout=output + '\n', stderr='')

    def signal(self, pid, number):
        assert pid == 123
        self.signals.append((pid, number))
        if number == signal.SIGSTOP:
            assert self.freezer == 'frozen'
            assert (self.group / 'cgroup.freeze').read_text().strip() == '1'
            state = 'T'
        elif number == signal.SIGCONT:
            assert self.freezer == 'running'
            assert (self.group / 'cgroup.freeze').read_text().strip() == '0'
            state = 'S'
        else:
            raise AssertionError(number)
        (self.root / 'proc/123/stat').write_text('123 (python3) ' + state + ' ' + ' '.join(['0'] * 19))


class NativeUpgrade(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix='pxe-native-upgrade-')
        self.root = Path(self.temporary.name)
        (self.root / 'var/lib/pxe-tools').mkdir(parents=True)
        (self.root / 'etc/pxe-tools').mkdir(parents=True)
        self.db = self.root / 'var/lib/pxe-tools/pxe-tools.sqlite'
        with database_connection(self.db) as connection:
            connection.executescript((ROOT / 'app/db/schema.sqlite.sql').read_text())
            connection.execute("INSERT INTO settings(key,value) VALUES('fixture','unchanged')")
        (self.root / 'etc/pxe-tools/db.conf').write_text(json.dumps({'driver': 'sqlite', 'path': '/var/lib/pxe-tools/pxe-tools.sqlite'}))
        (self.root / 'etc/pxe-tools/master.key').write_bytes(b'k' * 32)
        self.systemd = Systemd(self.root, INSTALLED_UNITS)
        self.subject = lifecycle.Lifecycle(self.root, runner=self.systemd, owner=os.geteuid(), signaler=self.systemd.signal)
        self.subject.private_home()

    def tearDown(self):
        self.temporary.cleanup()

    def row(self, sql):
        with database_connection(self.db) as connection:
            connection.execute(sql)

    def snapshot(self):
        return self.subject.home / self.subject.load()['id']

    def test_separate_removal_journal_blocks_upgrade_before_any_service_action(self):
        journal = self.root / 'var/lib/pxe-tools-uninstall'
        journal.mkdir()
        (journal / 'state.json').write_text('{}')
        with self.assertRaisesRegex(RuntimeError, 'uninstall'):
            self.subject.prepare('1')
        self.assertEqual(self.systemd.calls, [])
        self.assertTrue(self.db.exists())

    def test_link_at_separate_removal_journal_is_preserved_and_blocks_configuration(self):
        marker = self.root / 'var/lib/pxe-tools-uninstall'
        marker.symlink_to(self.root / 'missing')
        with self.assertRaisesRegex(RuntimeError, 'uninstall'):
            self.subject.configure()
        self.assertTrue(marker.is_symlink())

    def test_idle_active_upgrade_snapshots_key_and_database_then_restores_exact_roles(self):
        self.systemd.active -= {'pxe-tools.target', 'pxe-tools-dnsmasq.service',
                                'pxe-tools-dnsmasq-tail.service', 'pxe-tools-pxe-http.service'}
        original = set(self.systemd.active)
        enabled = dict(self.systemd.enabled)
        self.subject.prepare('1.2.3')
        self.assertEqual(self.systemd.active, set())
        snapshot = self.snapshot()
        manifest = json.loads((snapshot / 'manifest.json').read_text())
        self.assertEqual((snapshot / 'files/etc/pxe-tools/master.key').read_bytes(), b'k' * 32)
        for entry in manifest['files']:
            path = snapshot / entry['snapshot']
            if path.is_file():
                self.assertEqual(entry['sha256'], hashlib.sha256(path.read_bytes()).hexdigest())
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        self.assertEqual(snapshot.stat().st_mode & 0o777, 0o700)
        with database_connection(snapshot / 'database.sqlite') as connection:
            self.assertEqual(connection.execute("SELECT value FROM settings WHERE key='fixture'").fetchone(), ('unchanged',))
        self.subject.configure()
        self.assertEqual(self.systemd.active, original)
        self.assertEqual(self.systemd.enabled, enabled)
        self.assertIsNone(self.subject.load())
        self.assertTrue((snapshot / 'result.json').exists())
        self.assertFalse(any(call[0] in ('enable', 'disable', 'reset-failed') for call in self.systemd.calls))

    def test_upgrade_refreshes_ssh_sessions_and_preserves_remote_identity(self):
        with database_connection(self.db) as connection:
            settings = [('remote_ssh_key', 'sealed fixture'), ('remote_ssh_pubkey', 'public fixture')]
            connection.executemany('INSERT INTO settings(key,value) VALUES(?,?)', settings)
        self.subject.prepare('1.2.3')
        self.subject.configure()
        worker = ['start', '--job-mode=ignore-dependencies', 'pxe-tools-worker.service']
        cleanup = ['-I', str(self.root / 'usr/lib/pxe-tools/app/remote_hosts.py'), 'purge']
        self.assertIn(cleanup, self.systemd.calls)
        self.assertLess(self.systemd.calls.index(cleanup), self.systemd.calls.index(worker))
        with database_connection(self.db) as connection:
            self.assertEqual(connection.execute(
                "SELECT key,value FROM settings WHERE key LIKE 'remote_ssh_%' ORDER BY key").fetchall(), settings)

    def test_guided_upgrade_substitutes_the_rust_frontend_and_preserves_inactive_dhcp(self):
        self.systemd.active -= {'pxe-tools.target', 'pxe-tools-dnsmasq.service',
                                'pxe-tools-dnsmasq-tail.service', 'pxe-tools-pxe-http.service'}
        self.subject.prepare('1.2.3')
        snapshot = self.snapshot()
        environment = self.root/'usr/lib/pxe-tools/native/default.env'
        environment.parent.mkdir(parents=True)
        environment.write_text('PXE_RUST_GUIDED=1\n')
        self.systemd.fail_start.update({'pxe-tools-php.service', 'pxe-tools-nginx.service'})
        self.subject.configure()
        self.assertEqual(self.systemd.active, {'pxe-tools-init.service', 'pxe-tools-admin.target',
                                              'pxe-tools-pxe-http.service', 'pxe-tools-worker.service',
                                              lifecycle.MONITOR_UNIT})
        self.assertEqual((self.root/'etc/pxe-tools/master.key').read_bytes(), b'k'*32)
        self.assertTrue((snapshot/'result.json').exists())
        self.assertIsNone(self.subject.load())

    def test_guided_upgrade_continues_after_dpkg_removes_legacy_units(self):
        self.subject.prepare('1.2.3')
        environment = self.root/'usr/lib/pxe-tools/native/default.env'
        environment.parent.mkdir(parents=True)
        environment.write_text('PXE_RUST_GUIDED=1\n')
        self.systemd.missing.update(lifecycle.LEGACY_WEB_UNITS)
        self.systemd.calls.clear()
        self.subject.configure()
        self.assertEqual(self.systemd.active, INSTALLED_UNITS - lifecycle.LEGACY_WEB_UNITS)
        self.assertFalse(any(lifecycle.LEGACY_WEB_UNITS.intersection(call)
                             for call in self.systemd.calls if call[0] in ('stop', 'start')))
        self.subject.prepare('1.2.4')
        for unit in lifecycle.LEGACY_WEB_UNITS:
            self.assertEqual(self.subject.load()['units'][unit], {'active': False, 'enabled': 'not-found'})
        self.subject.configure()
        self.assertIsNone(self.subject.load())

    def test_monitor_rename_enables_the_replacement_and_retires_the_previous_unit(self):
        previous, current = lifecycle.LEGACY_MONITOR_UNIT, lifecycle.MONITOR_UNIT
        self.systemd.missing = {current}
        self.systemd.active.discard(current)
        self.systemd.active.add(previous)
        self.subject.prepare('1.2.3')
        self.assertNotIn(previous, self.systemd.active)
        self.systemd.missing = {previous}
        self.subject.configure()
        self.assertNotIn(previous, self.systemd.active)
        self.assertIn(current, self.systemd.active)
        self.assertEqual(self.systemd.enabled[current], 'enabled')

    def test_guided_upgrade_dhcp_failure_leaves_the_rust_frontend_active(self):
        self.subject.prepare('1.2.3')
        environment = self.root/'usr/lib/pxe-tools/native/default.env'
        environment.parent.mkdir(parents=True)
        environment.write_text('PXE_RUST_GUIDED=1\n')
        self.systemd.fail_start.add('pxe-tools-dnsmasq.service')
        with self.assertRaisesRegex(RuntimeError, 'Le démarrage réseau n’a pas repris'):
            self.subject.configure()
        self.assertIn('pxe-tools-pxe-http.service',self.systemd.active)
        self.assertNotIn('pxe-tools-nginx.service',self.systemd.active)
        self.assertTrue(self.subject.state_file.exists())
        self.systemd.fail_start.clear()
        self.subject.configure()
        self.assertEqual(self.systemd.active, INSTALLED_UNITS -
                         {'pxe-tools-php.service','pxe-tools-nginx.service'})

    def test_db_write_barrier_is_held_before_worker_freeze(self):
        def contender():
            with database_connection(self.db, timeout=0) as connection:
                with self.assertRaisesRegex(sqlite3.OperationalError, 'locked'):
                    connection.execute("UPDATE settings SET value='race' WHERE key='fixture'")
        self.systemd.on_freeze = contender
        self.subject.prepare('1')

    def test_pending_local_queue_survives_while_real_running_job_refuses_before_stop(self):
        self.row("INSERT INTO init_jobs(job_type,status) VALUES('catalog_refresh','pending')")
        self.subject.prepare('1')
        self.subject.configure()
        self.row("UPDATE init_jobs SET status='running'")
        self.systemd.calls.clear()
        original = set(self.systemd.active)
        with self.assertRaisesRegex(RuntimeError, 'operations are still active'):
            self.subject.prepare('2')
        self.assertEqual(self.systemd.active, original)
        self.assertFalse(any(call[0] in ('kill', 'stop') for call in self.systemd.calls))
        self.assertIsNone(self.subject.load())
        self.assertEqual((self.systemd.group / 'cgroup.events').read_text(), 'frozen 0\n')

    def test_external_client_pending_refuses(self):
        self.row("INSERT INTO machines(id,mac) VALUES(1,'02:00:00:00:00:01')")
        self.row("INSERT INTO actions(machine_id,type,status,token) VALUES(1,'install','pending','fixture-token')")
        with self.assertRaisesRegex(RuntimeError, 'actions'):
            self.subject.prepare('1')
        self.assertFalse(any(call[0] == 'stop' for call in self.systemd.calls))

    def test_step_left_open_by_a_finished_installation_does_not_block(self):
        self.row("INSERT INTO machines(id,mac,status) VALUES(1,'02:00:00:00:00:01','installed')")
        self.row("INSERT INTO installations(id,machine_id,install_status,ansible_status) VALUES(1,1,'success','success')")
        self.row("INSERT INTO machine_events(machine_id,level,message,checkpoint) VALUES(1,'info','x','os_first_boot')")
        self.row("INSERT INTO task_phases(task_type,task_id,phase_key,status) VALUES('install',1,'late-command','running')")
        self.subject.prepare('1')

    def test_installation_still_running_refuses(self):
        self.row("INSERT INTO machines(id,mac,status) VALUES(1,'02:00:00:00:00:01','installed')")
        self.row("INSERT INTO installations(id,machine_id,install_status) VALUES(1,1,'in_progress')")
        with self.assertRaisesRegex(RuntimeError, 'installations id=1'):
            self.subject.prepare('1')
        self.assertFalse(any(call[0] == 'stop' for call in self.systemd.calls))

    def test_beta5_php_environment_list_is_supported(self):
        self.systemd.beta5_php = True
        self.subject.prepare('1')
        self.systemd.beta5_php = False  # Incoming beta 7 carries the newer unit.
        self.subject.configure()
        self.assertEqual(self.systemd.active, INSTALLED_UNITS)

    def test_untracked_worker_child_refuses_and_thaws_without_stopping(self):
        subgroup = self.systemd.group / 'child'
        subgroup.mkdir()
        (subgroup / 'cgroup.procs').write_text('456\n')
        with self.assertRaisesRegex(RuntimeError, 'active subprocess'):
            self.subject.prepare('1')
        self.assertFalse(any(call[0] == 'kill' for call in self.systemd.calls))
        self.assertEqual((self.systemd.group / 'cgroup.events').read_text(), 'frozen 0\n')

    def test_snapshot_failure_compensates_without_modifying_database(self):
        (self.root / 'etc/pxe-tools/unsupported-link').symlink_to('master.key')
        original = set(self.systemd.active)
        with self.assertRaisesRegex(RuntimeError, 'configuration links'):
            self.subject.prepare('1')
        self.assertEqual(self.systemd.active, original)
        self.assertIsNone(self.subject.load())
        with database_connection(self.db) as connection:
            self.assertEqual(connection.execute("SELECT value FROM settings WHERE key='fixture'").fetchone(), ('unchanged',))

    def test_configure_failure_and_retry_keep_original_snapshot_and_do_not_rollback_database(self):
        self.subject.prepare('1')
        snapshot = self.snapshot()
        self.row("UPDATE settings SET value='migration-committed' WHERE key='fixture'")
        self.systemd.fail_start.add('pxe-tools-init.service')
        with self.assertRaisesRegex(RuntimeError, 'n’ont pas tous redémarré'):
            self.subject.configure()
        self.assertEqual(self.subject.load()['phase'], 'configuring')
        self.assertEqual(self.systemd.active, set())
        self.systemd.fail_start.clear()
        self.subject.configure()
        with database_connection(snapshot / 'database.sqlite') as connection:
            self.assertEqual(connection.execute("SELECT value FROM settings WHERE key='fixture'").fetchone(), ('unchanged',))
        with database_connection(self.db) as connection:
            self.assertEqual(connection.execute("SELECT value FROM settings WHERE key='fixture'").fetchone(), ('migration-committed',))

    def test_network_failure_keeps_administration_and_retry_journal(self):
        self.subject.prepare('1')
        snapshot = self.snapshot()
        self.systemd.fail_start.add('pxe-tools-pxe-http.service')
        with self.assertRaisesRegex(RuntimeError, 'Le démarrage réseau n’a pas repris'):
            self.subject.configure()
        self.assertIn('pxe-tools-nginx.service', self.systemd.active)
        self.assertIn('pxe-tools-worker.service', self.systemd.active)
        self.assertFalse(self.systemd.active & lifecycle.NETWORK)
        self.assertTrue(self.subject.state_file.exists())
        self.systemd.fail_start.clear()
        self.subject.configure()
        self.assertEqual(self.systemd.active, INSTALLED_UNITS)
        self.assertTrue((snapshot / 'result.json').exists())

    def test_repeated_preinst_after_unpack_failure_preserves_snapshot(self):
        self.subject.prepare('1')
        original = self.subject.load()
        self.subject.prepare('1')
        self.assertEqual(self.subject.load()['id'], original['id'])
        self.assertEqual(self.subject.load()['units'], original['units'])
        self.subject.configure()
        self.assertEqual(self.systemd.active, INSTALLED_UNITS)

    def test_newer_package_reuses_prepared_snapshot_units_and_updates_expected_payload(self):
        self.subject.prepare(EXCHANGE_VERSION, exchange=True, package='twt-deploy',
                             unpack_paths={'/old': ['digest']})
        original = self.subject.load()
        newer = EXCHANGE_VERSION + '+newer'
        expected = {'/new': ['new-digest']}
        self.subject.prepare(newer, package='twt-deploy', unpack_paths=expected)
        self.assertEqual(self.subject.load(), dict(original, version=newer, unpack_paths=expected))
        self.subject.configure()
        self.assertEqual(self.systemd.active, INSTALLED_UNITS)
        self.assertEqual(len(list(self.subject.home.glob('*/manifest.json'))), 1)

    def test_unpack_evidence_survives_the_old_package_being_configured_again(self):
        self.assertEqual(self.subject.unpack_evidence(EXCHANGE_VERSION), {})
        expected = {'/new': ['digest']}
        self.subject.prepare(EXCHANGE_VERSION, exchange=True, package='twt-deploy', unpack_paths=expected)
        self.assertEqual(self.subject.unpack_evidence(EXCHANGE_VERSION), expected)
        self.subject.configure()
        self.assertIsNone(self.subject.load())
        self.assertEqual(self.subject.unpack_evidence(EXCHANGE_VERSION), expected)
        self.assertEqual(self.subject.unpack_evidence(EXCHANGE_VERSION + '+newer'), {})

    def test_newer_package_refused_after_configuration_starts_even_after_retry(self):
        self.subject.prepare(EXCHANGE_VERSION, exchange=True, package='twt-deploy')
        self.subject.configure(begin=True)
        self.subject.prepare(EXCHANGE_VERSION, package='twt-deploy')
        original = self.subject.load()
        self.assertEqual(original['phase'], 'configuring')
        command = f"sudo apt-get install 'twt-deploy={EXCHANGE_VERSION}'"
        with self.assertRaises(RuntimeError) as error:
            self.subject.prepare(EXCHANGE_VERSION + '+newer', package='twt-deploy')
        self.assertIn(command, str(error.exception))
        self.assertEqual(self.subject.load(), original)

    def test_candidate_preinst_resumes_blocked_ubuntu_upgrade_without_replacing_the_snapshot(self):
        os_release = self.root / 'etc/os-release'
        for version, option in (('0.1.0~beta73', 'install'), ('0.1.0~beta74', 'upgrade')):
            with self.subTest(version=version):
                self.subject.prepare(version, package='twt-deploy' if option == 'upgrade' else None)
                if option == 'upgrade':
                    self.subject.configure(begin=True)
                    os_release.write_text('ID=debian\n')
                    with self.assertRaisesRegex(RuntimeError, 'La configuration .* a commencé'):
                        self.subject.prepare(RELEASE_VERSION)
                os_release.write_text('ID=ubuntu\n')
                original = self.subject.load()
                snapshot = self.snapshot()
                backup = {file: file.read_bytes() for file in
                          (snapshot / 'manifest.json', snapshot / 'database.sqlite')}
                self.assertFalse(self.systemd.active)
                self.row("UPDATE settings SET value='live-data' WHERE key='fixture'")
                args = ['-', 'check-package', 'twt-deploy', 'pxe-tools', RELEASE_VERSION, option]
                is_dir = Path.is_dir
                with patch.object(lifecycle, 'Lifecycle', return_value=self.subject), \
                        patch.object(lifecycle.sys, 'argv', args), \
                        patch.object(lifecycle, 'check_package', return_value=(option == 'install', {})), \
                        patch.object(lifecycle.os, 'umask'), \
                        patch.object(Path, 'is_dir', lambda path: path == Path('/run/systemd/system') or is_dir(path)):
                    lifecycle.main('[]')
                self.assertEqual(self.snapshot(), snapshot)
                self.assertEqual(self.subject.load()['units'], original['units'])
                self.subject.configure()
                self.assertEqual(self.systemd.active, INSTALLED_UNITS)
                self.assertIsNone(self.subject.load())
                completion = json.loads((snapshot / 'result.json').read_text())
                self.assertEqual(completion['version'], RELEASE_VERSION)
                self.assertEqual(completion['phase'], 'complete')
                self.assertEqual({file: file.read_bytes() for file in backup}, backup)
                with database_connection(self.db) as connection:
                    self.assertEqual(connection.execute("SELECT value FROM settings WHERE key='fixture'").fetchone(),
                                     ('live-data',))

    def test_retry_preinst_busy_does_not_leave_previous_worker_frozen(self):
        self.subject.prepare('1')
        original = self.subject.load()
        self.systemd.fail_start.add('pxe-tools-pxe-http.service')
        with self.assertRaises(RuntimeError):
            self.subject.configure()
        self.row("INSERT INTO init_jobs(job_type,status) VALUES('fixture','running')")
        with self.assertRaisesRegex(RuntimeError, 'operations are still active'):
            self.subject.prepare('1')
        self.assertEqual((self.systemd.group / 'cgroup.events').read_text(), 'frozen 0\n')
        self.assertEqual(self.subject.load()['id'], original['id'])
        self.assertEqual(self.subject.load()['units'], original['units'])

    def test_retry_partial_stop_failure_keeps_original_snapshot_and_retryable_journal(self):
        self.subject.prepare('1')
        original = self.subject.load()
        self.systemd.fail_start.add('pxe-tools-pxe-http.service')
        with self.assertRaises(RuntimeError):
            self.subject.configure()
        self.systemd.fail_start.clear()
        self.systemd.fail_stop = True
        with self.assertRaisesRegex(RuntimeError, 'stop failed'):
            self.subject.prepare('1')
        self.assertEqual(self.subject.load()['id'], original['id'])
        self.assertEqual(self.subject.load()['units'], original['units'])
        self.assertEqual(self.subject.load()['phase'], 'configuring')
        self.assertEqual((self.systemd.group / 'cgroup.events').read_text(), 'frozen 0\n')
        self.subject.prepare('1')
        self.subject.configure()
        self.assertEqual(self.systemd.active, INSTALLED_UNITS)

    def test_ambiguous_running_job_without_worker_still_refuses(self):
        self.systemd.active.clear()
        self.row("INSERT INTO init_jobs(job_type,status) VALUES('fixture','running')")
        with self.assertRaisesRegex(RuntimeError, 'operations are still active'):
            self.subject.prepare('1')

    def test_all_inactive_stay_inactive(self):
        self.systemd.active.clear()
        self.subject.prepare('1')
        self.subject.configure()
        self.assertEqual(self.systemd.active, set())
        self.assertFalse(any(call[0] == 'start' for call in self.systemd.calls))

    def test_fresh_configure_does_not_create_runtime_before_first_install_guard(self):
        fresh = self.root / 'fresh'
        fresh.mkdir()
        subject = lifecycle.Lifecycle(fresh, runner=self.systemd, owner=os.geteuid())
        with patch.object(lifecycle, 'Lifecycle', return_value=subject), patch.object(lifecycle, 'Path') as path, patch.object(lifecycle.sys, 'argv', ['helper', 'configure']):
            path.return_value.is_dir.return_value = True
            lifecycle.main()
        self.assertFalse((fresh / 'var/lib/pxe-tools-native').exists())

    def test_dangerous_effective_environment_override_refuses_before_stop(self):
        self.systemd.environment = 'PXE_DB_PATH=/alternate/instance.sqlite'
        with self.assertRaisesRegex(RuntimeError, 'Environment override'):
            self.subject.prepare('1')
        self.assertFalse(any(call[0] in ('freeze', 'stop') for call in self.systemd.calls))

    def test_restart_always_override_refuses_before_freeze_or_stop(self):
        self.systemd.restart = 'always'
        with self.assertRaisesRegex(RuntimeError, 'unsupported worker Restart policy'):
            self.subject.prepare('1')
        self.assertFalse(any(call[0] in ('freeze', 'stop', 'kill') for call in self.systemd.calls))
        self.assertIsNone(self.subject.load())

    def test_custom_kill_signal_refuses_before_freeze_or_stop(self):
        self.systemd.kill_signal = '9'
        with self.assertRaisesRegex(RuntimeError, 'unsupported worker KillSignal'):
            self.subject.prepare('1')
        self.assertFalse(any(call[0] in ('freeze', 'stop', 'kill') for call in self.systemd.calls))
        self.assertEqual(self.systemd.signals, [])

    def test_bridge_keeps_process_stopped_until_manager_and_kernel_are_thawed(self):
        def stopped_boundary():
            self.assertEqual(self.systemd.freezer, 'running')
            self.assertEqual((self.systemd.group / 'cgroup.freeze').read_text().strip(), '0')
            self.assertEqual((self.root / 'proc/123/stat').read_text().rpartition(')')[2].split()[0], 'T')
        self.systemd.on_worker_stop = stopped_boundary
        self.subject.prepare('1')
        self.assertEqual(self.systemd.signals, [(123, signal.SIGSTOP)])
        self.assertFalse(any(call[0] == 'kill' for call in self.systemd.calls))

    def test_inactive_worker_with_absent_cgroup_does_not_receive_invalid_thaw(self):
        self.systemd.active.clear()
        self.subject.thaw_worker()
        self.assertFalse(any(call[0] == 'thaw' for call in self.systemd.calls))

    def test_transient_thaw_failure_is_retried_until_both_states_match(self):
        self.systemd.thaw_failures_remaining = 2
        with patch.object(lifecycle.time, 'sleep'):
            self.subject.prepare('1')
        self.assertEqual(sum(call[0] == 'thaw' for call in self.systemd.calls), 3)
        self.assertEqual(self.systemd.freezer, 'running')
        self.assertEqual(self.systemd.signals, [(123, signal.SIGSTOP)])

    def test_persistent_thaw_failure_keeps_journal_and_never_sends_cont_or_restarts(self):
        self.systemd.fail_thaw = True
        with patch.object(lifecycle.time, 'monotonic', side_effect=range(0, 1000, 11)), patch.object(lifecycle.time, 'sleep'):
            with self.assertRaisesRegex(RuntimeError, 'matching systemd/kernel state'):
                self.subject.prepare('1')
        self.assertIsNotNone(self.subject.load())
        self.assertEqual(self.systemd.signals, [(123, signal.SIGSTOP)])
        self.assertFalse(any(call[0] == 'start' for call in self.systemd.calls))

    def test_stop_failure_resumes_only_our_same_stopped_process_after_verified_thaw(self):
        self.systemd.fail_worker_stop = True
        with self.assertRaisesRegex(RuntimeError, 'stop failed'):
            self.subject.prepare('1')
        self.assertEqual(self.systemd.signals, [(123, signal.SIGSTOP), (123, signal.SIGCONT)])
        self.assertEqual(self.systemd.active, INSTALLED_UNITS)
        self.assertIsNone(self.subject.load())

    def test_compensation_does_not_signal_a_reused_pid(self):
        self.subject.paused_worker = ('123', 'previous-start-time', '/system.slice/pxe-tools-worker.service')
        self.subject.release_worker()
        self.assertEqual(self.systemd.signals, [])

    def test_compensation_does_not_signal_a_dead_pid(self):
        self.subject.paused_worker = ('123', '0', '/system.slice/pxe-tools-worker.service')
        self.systemd.active.clear()
        self.subject.release_worker()
        self.assertEqual(self.systemd.signals, [])

    def test_override_added_during_retry_refuses_before_freeze(self):
        self.subject.prepare('1')
        self.systemd.environment = 'PXE_MASTER_KEY_PATH=/wrong/key'
        self.systemd.calls.clear()
        with self.assertRaisesRegex(RuntimeError, 'Environment override'):
            self.subject.prepare('1')
        self.assertFalse(any(call[0] in ('freeze', 'stop') for call in self.systemd.calls))

    def test_stop_failure_compensates_on_original_code(self):
        self.systemd.fail_stop = True
        original = set(self.systemd.active)
        with self.assertRaisesRegex(RuntimeError, 'stop failed'):
            self.subject.prepare('1')
        self.assertEqual(self.systemd.active, original)
        self.assertIsNone(self.subject.load())

    def test_failed_compensation_preserves_journal(self):
        self.systemd.fail_stop = True
        self.systemd.fail_start.add('pxe-tools-init.service')
        with self.assertRaisesRegex(RuntimeError, 'stop failed'):
            self.subject.prepare('1')
        self.assertIsNotNone(self.subject.load())

    def test_target_failure_happens_before_worker_can_take_new_job(self):
        self.subject.prepare('1')
        self.systemd.fail_start.add('pxe-tools-admin.target')
        self.systemd.calls.clear()
        with self.assertRaisesRegex(RuntimeError, 'n’ont pas tous redémarré'):
            self.subject.configure()
        starts = [call[-1] for call in self.systemd.calls if call[0] == 'start']
        self.assertNotIn('pxe-tools-worker.service', starts)
        self.assertIsNotNone(self.subject.load())

    def test_interrupted_capture_prunes_only_its_partial_snapshot_and_starts_again(self):
        for phase in ('captured', 'stopped'):
            with self.subTest(phase=phase):
                interrupted = self.subject.capture('1')
                interrupted['phase'] = phase
                self.subject.save(interrupted)
                partial = self.subject.home / interrupted['id']
                partial.mkdir(mode=0o700)
                (partial / 'partial').write_text('incomplete')
                if phase == 'stopped':
                    self.systemd.active.clear()
                self.subject.prepare('2')
                self.assertNotEqual(self.snapshot(), partial)
                self.assertEqual(self.subject.load()['units'], interrupted['units'])
                self.assertFalse(partial.exists())
                self.assertEqual(json.loads((self.subject.home / f"interrupted-{interrupted['id']}.json").read_text()), interrupted)
                self.subject.configure()

    def test_interrupted_journal_write_preserves_the_published_snapshot(self):
        self.subject.prepare('1', exchange=True)
        published = self.snapshot()
        state = self.subject.load()
        del state['snapshot']
        self.subject.save(dict(state, phase='stopped'))
        self.subject.prepare('2', exchange=True)
        self.assertNotEqual(self.snapshot(), published)
        self.assertTrue((published / 'manifest.json').is_file())
        self.assertTrue((published / 'database.sqlite').is_file())

    def test_exchange_snapshot_is_announced_verified_and_retained(self):
        with patch('builtins.print') as output:
            self.subject.prepare('1', exchange=True)
        snapshot = self.snapshot()
        self.assertIn(str(snapshot.relative_to(self.root)), str(output.call_args_list))
        manifest = json.loads((snapshot / 'manifest.json').read_text())
        self.assertIs(manifest['automatic'], False)
        for entry in manifest['files']:
            if 'sha256' in entry:
                self.assertEqual(hashlib.sha256((snapshot / entry['snapshot']).read_bytes()).hexdigest(), entry['sha256'])
        self.subject.configure()
        for version in ('2', '3', '4', '5'):
            self.subject.prepare(version)
            self.subject.configure()
        self.assertTrue(snapshot.is_dir())

    def test_exchange_snapshot_failure_restores_services_and_keeps_source_data(self):
        original = self.db.read_bytes()
        active = set(self.systemd.active)
        digest = self.subject.digest
        def damaged(path):
            if path.name == 'master.key' and 'upgrade' in path.parts:
                path.write_bytes(b'damaged')
            return digest(path)
        for fault, message in (
                (patch.object(lifecycle.shutil, 'disk_usage', return_value=type('Space', (), {'free': 0})()),
                 r'Il manque [0-9]+ octets'),
                (patch.object(lifecycle.shutil, 'copyfileobj', side_effect=OSError('disk full')),
                 'disk full'),
                (patch.object(self.subject, 'digest', side_effect=damaged), 'empreinte')):
            with self.subTest(message=message), fault:
                self.systemd.calls.clear()
                with self.assertRaisesRegex((RuntimeError, OSError), message):
                    self.subject.prepare('1', exchange=True)
                if message.startswith('Il manque'):
                    self.assertFalse(any(call[0] in ('freeze', 'stop') for call in self.systemd.calls))
            self.assertEqual(self.systemd.active, active)
            self.assertEqual(self.db.read_bytes(), original)
            self.assertIsNone(self.subject.load())
            self.assertFalse(any(path.is_dir() for path in self.subject.home.iterdir()))

    def test_apt_recovery_commands_cover_both_package_names(self):
        self.assertEqual(lifecycle.RETRY, 'sudo dpkg --configure -a, puis sudo apt-get --fix-broken install')

    def test_snapshot_uses_effective_key_outside_etc_and_records_original_metadata(self):
        native = self.root / 'var/lib/pxe-tools-native'
        (native / 'runtime.env').write_text('PXE_MASTER_KEY_PATH=/private/key\n')
        (self.root / 'private').mkdir()
        key = self.root / 'private/key'
        key.write_bytes(b'z' * 32)
        key.chmod(0o440)
        self.subject.prepare('1')
        snapshot = self.snapshot()
        self.assertEqual((snapshot / 'files/private/key').read_bytes(), b'z' * 32)
        entries = json.loads((snapshot / 'manifest.json').read_text())['files']
        recorded = next(entry for entry in entries if entry['path'] == 'private/key')
        self.assertEqual(recorded['mode'], 0o440)

    def test_retention_only_removes_older_completed_automatic_snapshots(self):
        manual = self.subject.home / 'manual'
        manual.mkdir()
        failed = self.subject.home / ('a' * 32)
        failed.mkdir(mode=0o700)
        identifiers = []
        for version in ('1', '2', '3', '4'):
            self.subject.prepare(version)
            identifiers.append(self.subject.load()['id'])
            self.subject.configure()
        self.assertFalse((self.subject.home / identifiers[0]).exists())
        self.assertTrue(all((self.subject.home / item).is_dir() for item in identifiers[1:]))
        self.assertTrue(manual.is_dir())
        self.assertTrue(failed.is_dir())


if __name__ == '__main__':
    unittest.main()
