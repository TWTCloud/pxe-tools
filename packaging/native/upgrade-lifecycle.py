#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Quiesce a native instance before unpack; resume its previous roles after configure.

This file is embedded in preinst/postrm: the incoming /usr/lib payload is not
available before unpack, including when upgrading beta 5/6. Snapshots are local
root-only recovery material, not an automatic database/schema rollback.
"""
from contextlib import closing
import datetime
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import shlex
import signal
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
import uuid


RPM = Path('/etc/redhat-release').exists()
RETRY = ('sudo dnf reinstall twt-deploy' if RPM
         else 'sudo dpkg --configure -a, puis sudo apt-get --fix-broken install')
RETRY_EN = RETRY.replace(', puis ', ', then ')
MONITOR_UNIT = 'pxe-tools-monitor.service'
LEGACY_MONITOR_UNIT = 'pxe-tools-rust-monitor.service'
MONITOR_UNITS = {MONITOR_UNIT, LEGACY_MONITOR_UNIT}
ABSENT_UNIT = {'active': False, 'enabled': 'not-found'}
UNITS = (
    'pxe-tools.target', 'pxe-tools-admin.target', 'pxe-tools-worker.service',
    'pxe-tools-dnsmasq-tail.service', 'pxe-tools-nginx.service',
    'pxe-tools-pxe-http.service', MONITOR_UNIT, LEGACY_MONITOR_UNIT, 'pxe-tools-php.service',
    'pxe-tools-dnsmasq.service', 'pxe-tools-init.service',
)
LEGACY_WEB_UNITS = {'pxe-tools-php.service', 'pxe-tools-nginx.service'}
NETWORK = {'pxe-tools.target', 'pxe-tools-dnsmasq-tail.service',
           'pxe-tools-pxe-http.service', 'pxe-tools-dnsmasq.service'}
START_ORDER = ('pxe-tools-init.service', 'pxe-tools-php.service', 'pxe-tools-nginx.service',
               MONITOR_UNIT, LEGACY_MONITOR_UNIT, 'pxe-tools-pxe-http.service', 'pxe-tools-dnsmasq.service',
               'pxe-tools-dnsmasq-tail.service', 'pxe-tools-admin.target',
               'pxe-tools.target', 'pxe-tools-worker.service')
STOP_ORDER = UNITS[:2] + UNITS[2:]
# Undelivered local queue entries can resume with the next worker. Operations
# involving a booted client are deliberately conservative, including pending.
# task_phases is left out on purpose: a step is what the client managed to report,
# the operation it belongs to is read from its own table.
BUSY = (
    ('init_jobs', "status='running'"),
    ('os_images', "status='downloading'"),
    ('actions', "status IN ('pending','running')"),
    ('installations', "install_status='in_progress' OR ansible_status='running'"),
    ('wipes', "wipe_status IN ('pending','running')"),
    ('disk_tests', "job_status IN ('pending','running')"),
    ('discoveries', "discovery_status='running'"),
    ('machines', "status IN ('installing','wiping','testing','inventorying')"),
)


class Lifecycle:
    def __init__(self, root=Path('/'), *, runner=subprocess.run, owner=0, signaler=os.kill):
        self.root = Path(root)
        self.runner = runner
        self.owner = owner
        self.signaler = signaler
        self.paused_worker = None
        self.frozen_worker = None
        self.home = self.path('/var/lib/pxe-tools-native/upgrade')
        self.state_file = self.home / 'state.json'

    def path(self, path):
        return self.root / str(path).lstrip('/')

    def systemctl(self, *args, check=True):
        result = self.runner(['systemctl', *args], check=False, text=True,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=90)
        if check and result.returncode:
            # Do not reproduce arbitrary service output (which can contain secrets).
            raise RuntimeError('systemctl ' + args[0] + ' failed; inspect systemd status')
        return result

    def private_home(self):
        # Never place secrets through a symlink or in an administrator-writable
        # runtime ancestor. Existing directory permissions are never weakened.
        for name in ('/var', '/var/lib', '/var/lib/pxe-tools-native',
                     '/var/lib/pxe-tools-native/upgrade'):
            directory = self.path(name)
            if not directory.exists() and not directory.is_symlink():
                directory.mkdir(mode=0o700 if name.endswith('/upgrade') else 0o755)
            info = directory.lstat()
            if (not stat.S_ISDIR(info.st_mode) or info.st_uid != self.owner
                    or stat.S_IMODE(info.st_mode) & 0o022):
                raise RuntimeError('untrusted native upgrade directory; inspect ownership and permissions')
        if stat.S_IMODE(self.home.stat().st_mode) != 0o700:
            raise RuntimeError('native upgrade directory must have mode 0700')

    def save(self, state):
        with tempfile.NamedTemporaryFile(mode='w', dir=self.home, delete=False) as output:
            temporary = Path(output.name)
            json.dump(state, output, indent=2)
            output.write('\n')
            output.flush()
            os.fsync(output.fileno())
        os.replace(temporary, self.state_file)
        self.sync_directory(self.home)

    @staticmethod
    def sync_directory(path):
        descriptor = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)

    @staticmethod
    def digest(path):
        value = hashlib.sha256()
        with path.open('rb') as stream:
            for block in iter(lambda: stream.read(1024 * 1024), b''):
                value.update(block)
        return value.hexdigest()

    def load(self):
        try:
            info = self.state_file.lstat()
        except FileNotFoundError:
            return None
        if (not stat.S_ISREG(info.st_mode) or info.st_uid != self.owner
                or stat.S_IMODE(info.st_mode) != 0o600 or info.st_nlink != 1):
            raise RuntimeError('untrusted native upgrade journal')
        state = json.loads(self.state_file.read_text())
        recorded = set(state.get('units', {}))
        if (state.get('format') != 1 or recorded not in (set(UNITS), set(UNITS) - MONITOR_UNITS)
                or not re.fullmatch(r'[a-f0-9]{32}', state.get('id', ''))):
            raise RuntimeError('invalid native upgrade journal')
        return state

    def environments(self):
        values = {}
        for name in ('/usr/lib/pxe-tools/native/default.env',
                     '/var/lib/pxe-tools-native/network.env',
                     '/var/lib/pxe-tools-native/runtime.env'):
            path = self.path(name)
            if not path.exists() and not path.is_symlink():
                continue
            if not path.is_file() or path.is_symlink():
                raise RuntimeError('invalid native environment file')
            for line in path.read_text().splitlines():
                line = line.strip()
                if not line or line.startswith('#'):
                    continue
                # The generated native environment files use literal assignments.
                # Refuse other syntax rather than interpret shell or guess values.
                match = re.fullmatch(r'([A-Za-z_][A-Za-z0-9_]*)=([^\r\n]*)', line)
                if not match:
                    raise RuntimeError('unsupported native environment syntax')
                value = match[2]
                if value.startswith(('"', "'")):
                    if len(value) < 2 or value[-1] != value[0] or '\\' in value:
                        raise RuntimeError('unsupported native environment quoting')
                    value = value[1:-1]
                values[match[1]] = value
        return values

    def database(self):
        environ = self.environments()
        config = self.path('/etc/pxe-tools/db.conf')
        if config.exists() or config.is_symlink():
            if config.is_symlink() or not config.is_file():
                raise RuntimeError('invalid database configuration')
            def unique(pairs):
                result = {}
                for key, value in pairs:
                    if key in result:
                        raise ValueError('duplicate configuration key')
                    result[key] = value
                return result
            data = json.loads(config.read_text(), object_pairs_hook=unique)
            if not isinstance(data, dict) or str(data.get('driver', '')).lower() != 'sqlite':
                raise RuntimeError('only SQLite native upgrades are supported; configuration preserved')
            value = data.get('path', '/var/lib/pxe-tools/pxe-tools.sqlite')
            required = True
        else:
            driver = environ.get('PXE_DB_DRIVER', '').lower()
            if driver not in ('', 'sqlite'):
                raise RuntimeError('only SQLite native upgrades are supported')
            value = (environ.get('PXE_DB_PATH') or ('/var/lib/pxe-tools/pxe-tools.sqlite' if driver == 'sqlite' else '') or environ.get('ORCHESTRATOR_DB')
                     or ('/var/lib/pxe-tools/orchestrator.sqlite'
                         if self.path('/var/lib/pxe-tools/orchestrator.sqlite').is_file()
                         else '/var/lib/pxe-tools/pxe-tools.sqlite'))
            required = driver == 'sqlite'
        if (not isinstance(value, str) or not value.startswith('/')
                or any(ord(c) < 32 for c in value) or '..' in Path(value).parts):
            raise RuntimeError('invalid SQLite path')
        path = self.path(value)
        for parent in (path, *path.parents):
            if parent == self.root:
                break
            if parent.is_symlink():
                raise RuntimeError('SQLite path must not traverse symbolic links')
        if not path.exists() and not path.is_symlink() and not required:
            return None
        info = path.lstat()
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise RuntimeError('SQLite database must be a regular file')
        return path

    def capture(self, version):
        self.check_effective_configuration()
        units = {}
        for unit in UNITS:
            if self.optional_unit_state(unit) == 'not-found':
                units[unit] = ABSENT_UNIT
                continue
            active = self.systemctl('show', '--property=ActiveState', '--value', unit).stdout.strip()
            if active not in ('active', 'inactive', 'failed'):
                raise RuntimeError('PXE Tools services are transitioning; retry the upgrade shortly')
            units[unit] = {'active': active == 'active',
                           'enabled': self.systemctl('is-enabled', unit, check=False).stdout.strip()}
        state = {'format': 1, 'id': uuid.uuid4().hex, 'version': version,
                 'started': datetime.datetime.now(datetime.timezone.utc).isoformat(),
                 'phase': 'captured', 'units': units}
        if os.path.lexists(self.home / state['id']):
            raise RuntimeError('Le dossier de sauvegarde existe déjà. / The backup directory already exists.')
        self.save(state)
        return state

    def optional_unit_state(self, unit):
        if unit in LEGACY_WEB_UNITS or unit in MONITOR_UNITS:
            return self.systemctl('show', '--property=LoadState', '--value', unit).stdout.strip()
        return None

    def check_effective_configuration(self):
        for unit in ('pxe-tools-worker.service', 'pxe-tools-php.service', 'pxe-tools-init.service'):
            if self.optional_unit_state(unit) in ('not-found', 'masked'):
                continue
            files = self.systemctl('show', '--property=EnvironmentFiles', '--value', unit).stdout.strip()
            expected = ['/usr/lib/pxe-tools/native/default.env']
            if unit != 'pxe-tools-init.service':
                expected.append('/var/lib/pxe-tools-native/network.env')
            expected.append('/var/lib/pxe-tools-native/runtime.env')
            parsed = re.findall(r'(/[^ ]+) \(ignore_errors=(?:yes|no)\)', files)
            supported = [expected]
            if unit == 'pxe-tools-php.service':
                # beta 5 did not load network.env in PHP yet; the worker's
                # authoritative database environment already had the same list.
                supported.append([expected[0], expected[-1]])
            if parsed not in supported:
                raise RuntimeError('unsupported service EnvironmentFile override; restore the packaged environment-file list before upgrading')
            environment = self.systemctl('show', '--property=Environment', '--value', unit).stdout.strip()
            for assignment in shlex.split(environment):
                key = assignment.partition('=')[0]
                if key in ('PXE_DB_PATH', 'ORCHESTRATOR_DB', 'PXE_DB_DRIVER', 'PXE_MASTER_KEY_PATH'):
                    raise RuntimeError('unsupported service database/key Environment override; use native runtime.env before upgrading')
        command = self.systemctl('show', '--property=ExecStart', '--value', 'pxe-tools-worker.service').stdout
        if not re.search(r'argv\[\]=/usr/bin/python3 /usr/lib/pxe-tools/native/start-worker\.py\s*;', command):
            raise RuntimeError('unsupported worker command override; restore the packaged worker before upgrading')
        restart = self.systemctl('show', '--property=Restart', '--value', 'pxe-tools-worker.service').stdout.strip()
        if restart not in ('no', 'on-failure'):
            raise RuntimeError('unsupported worker Restart policy; use no or on-failure before upgrading')
        kill_signal = self.systemctl('show', '--property=KillSignal', '--value', 'pxe-tools-worker.service').stdout.strip()
        if kill_signal not in ('15', 'SIGTERM'):
            raise RuntimeError('unsupported worker KillSignal; restore SIGTERM before upgrading')

    def worker_status(self):
        unit = 'pxe-tools-worker.service'
        return {key: self.systemctl('show', '--property=' + key, '--value', unit).stdout.strip()
                for key in ('ActiveState', 'FreezerState', 'ControlGroup', 'MainPID')}

    def worker_kernel_thawed(self, status):
        group = status['ControlGroup']
        if not group:
            return status['ActiveState'] in ('inactive', 'failed') and status['MainPID'] == '0'
        if not group.startswith('/') or '..' in Path(group).parts:
            raise RuntimeError('cannot inspect the worker cgroup during thaw')
        directory = self.path('/sys/fs/cgroup' + group)
        try:
            frozen = (directory / 'cgroup.freeze').read_text().strip()
            events = (directory / 'cgroup.events').read_text().splitlines()
        except FileNotFoundError:
            return status['ActiveState'] in ('inactive', 'failed') and status['MainPID'] == '0'
        return frozen == '0' and 'frozen 0' in events

    def thaw_worker(self):
        # A fatal signal can remove the cgroup before a later thaw command.
        # systemd 252 rejects thaw for inactive units. Do not mistake that
        # normal lifetime transition for failure, or trust a stale manager cache.
        deadline = time.monotonic() + 10
        while True:
            status = self.worker_status()
            if status['FreezerState'] == 'running' and self.worker_kernel_thawed(status):
                return
            self.systemctl('thaw', 'pxe-tools-worker.service', check=False)
            status = self.worker_status()
            if status['FreezerState'] == 'running' and self.worker_kernel_thawed(status):
                return
            if time.monotonic() >= deadline:
                raise RuntimeError('worker thaw did not reach matching systemd/kernel state; journal kept, inspect its freezer status before retrying')
            time.sleep(0.1)

    def paused_identity_matches(self):
        if self.paused_worker is None:
            return False
        pid, started, group = self.paused_worker
        try:
            current = (self.path('/proc/' + pid) / 'stat').read_text().rpartition(')')[2].split()
        except FileNotFoundError:
            return False
        status = self.worker_status()
        return (current[19] == started and status['MainPID'] == pid
                and status['ControlGroup'] == group)

    def release_worker(self):
        self.thaw_worker()
        if self.paused_identity_matches():
            # Only undo our own SIGSTOP on the same process, after both freezer
            # authorities say running. Never signal a reused or replacement PID.
            self.signaler(int(self.paused_worker[0]), signal.SIGCONT)
        self.paused_worker = None
        self.frozen_worker = None

    def freeze_worker(self, state):
        unit = 'pxe-tools-worker.service'
        if self.systemctl('is-active', '--quiet', unit, check=False).returncode:
            group = self.systemctl('show', '--property=ControlGroup', '--value', unit).stdout.strip()
            if group:
                if not group.startswith('/') or '..' in Path(group).parts:
                    raise RuntimeError('cannot inspect the inactive worker cgroup')
                directory = self.path('/sys/fs/cgroup' + group)
                for item in directory.rglob('cgroup.procs'):
                    if item.read_text().strip():
                        raise RuntimeError('inactive worker still has subprocesses; inspect its systemd status before upgrading')
            return False
        self.systemctl('freeze', unit)
        # Freeze completes before returning. Verify the kernel freezer and all
        # sub-cgroups; a git/bootstrap child without a DB job is still busy.
        group = self.systemctl('show', '--property=ControlGroup', '--value', unit).stdout.strip()
        if not group.startswith('/') or '..' in Path(group).parts:
            raise RuntimeError('cannot inspect the worker cgroup')
        directory = self.path('/sys/fs/cgroup' + group)
        if 'frozen 1' not in (directory / 'cgroup.events').read_text().splitlines():
            raise RuntimeError('worker did not reach a frozen state')
        pid = self.systemctl('show', '--property=MainPID', '--value', unit).stdout.strip()
        processes = set()
        for item in (directory / 'cgroup.procs', *directory.rglob('cgroup.procs')):
            processes.update(item.read_text().split())
        if not pid.isdigit() or pid == '0' or processes != {pid}:
            raise RuntimeError('PXE Tools worker has an active subprocess; wait for it to finish and retry')
        process = self.path('/proc/' + pid)
        before = (process / 'stat').read_text().rpartition(')')[2].split()[19]
        environment = {}
        for value in (process / 'environ').read_bytes().split(b'\0'):
            if b'=' in value:
                key, value = value.split(b'=', 1)
                environment[key.decode()] = value.decode()
        declared = self.environments()
        for key in ('PXE_DB_PATH', 'ORCHESTRATOR_DB', 'PXE_DB_DRIVER', 'PXE_MASTER_KEY_PATH', 'MOK_DIR'):
            if environment.get(key) != declared.get(key):
                raise RuntimeError('running worker database/key environment differs from native files; reconcile its configuration before upgrading')
        after = (process / 'stat').read_text().rpartition(')')[2].split()[19]
        if before != after or self.systemctl('show', '--property=MainPID', '--value', unit).stdout.strip() != pid:
            raise RuntimeError('worker identity changed during quiescence; retry the upgrade')
        self.frozen_worker = (pid, before, group)
        return True

    @staticmethod
    def blockers(connection, limit=10):
        tables = {row[0] for row in connection.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        if not tables:
            return []  # Deliberately unconfigured empty SQLite fixture.
        result = []
        # Older installations acquire this table during the next schema migration.
        optional = (('application_installs', "status='running'"),) if 'application_installs' in tables else ()
        for table, predicate in (*BUSY, *optional):
            # Existing supported schemas have these tables/columns. An unknown
            # schema is not silently interpreted as an idle instance.
            if table not in tables:
                raise RuntimeError('cannot establish quiescence with this database schema')
            rows = connection.execute(
                f'SELECT id FROM {table} WHERE {predicate} ORDER BY id LIMIT ?', (limit,),
            )
            result.extend({'source': table, 'id': ident} for ident, in rows)
        return result

    @classmethod
    def busy(cls, connection):
        return [f"{entry['source']} id={entry['id']}" for entry in cls.blockers(connection, limit=1)]

    def stop(self, state, frozen):
        if frozen:
            status = self.worker_status()
            pid = status['MainPID']
            group = status['ControlGroup']
            if not pid.isdigit() or pid == '0' or not group.startswith('/'):
                raise RuntimeError('worker identity disappeared before controlled stop')
            directory = self.path('/sys/fs/cgroup' + group)
            process = self.path('/proc/' + pid)
            started = (process / 'stat').read_text().rpartition(')')[2].split()[19]
            if self.frozen_worker != (pid, started, group):
                raise RuntimeError('worker identity changed before controlled stop')
            if ('frozen 1' not in (directory / 'cgroup.events').read_text().splitlines()
                    or (directory / 'cgroup.freeze').read_text().strip() != '1'):
                raise RuntimeError('worker is no longer frozen before controlled stop')
            # Keep the main process alive across thaw. Fatal SIGTERM while the
            # cgroup is frozen can leave systemd 252's inactive unit cache frozen,
            # and that version cannot thaw an inactive unit. SIGSTOP prevents
            # userspace from advancing while we synchronize both freezer states.
            self.signaler(int(pid), signal.SIGSTOP)
            self.paused_worker = (pid, started, group)
            self.thaw_worker()
            deadline = time.monotonic() + 10
            while self.paused_identity_matches():
                process_state = (process / 'stat').read_text().rpartition(')')[2].split()[0]
                if process_state == 'T':
                    break
                if time.monotonic() >= deadline:
                    raise RuntimeError('worker did not reach a stopped process state after thaw')
                time.sleep(0.1)
            else:
                raise RuntimeError('worker identity changed during controlled stop')
            # The packaged KillSignal=SIGTERM and systemd's following SIGCONT
            # terminate the stopped worker before it can spawn a new child.
        self.systemctl('stop', 'pxe-tools-worker.service')
        self.paused_worker = None
        self.thaw_worker()
        self.systemctl('stop', *(unit for unit in STOP_ORDER if self.optional_unit_state(unit) != 'not-found'))
        for unit in UNITS:
            if self.systemctl('is-active', '--quiet', unit, check=False).returncode == 0:
                raise RuntimeError('PXE Tools service remained active after stop')
        if state['phase'] == 'captured':
            state['phase'] = 'stopped'
        self.save(state)

    def snapshot(self, state, database, *, exchange=False):
        destination = self.home / state['id'] if state is not None else None
        if destination is not None:
            destination.mkdir(mode=0o700)
        manifest = {'format': 1, 'automatic': not exchange, 'id': state['id'] if state else None,
                    'database': None, 'files': [],
                    'scope': 'SQLite, configuration, native TLS and environment; boot payloads excluded'}

        def metadata(path, relative):
            info = path.lstat()
            if not (stat.S_ISREG(info.st_mode) or stat.S_ISDIR(info.st_mode)):
                raise RuntimeError('unsupported entry in configuration snapshot; inspect configuration links')
            manifest['files'].append({'path': str(path.relative_to(self.root)),
                                      'snapshot': str(relative), 'uid': info.st_uid,
                                      'gid': info.st_gid, 'mode': stat.S_IMODE(info.st_mode)})
            return info

        environment = self.environments()
        names = {'/etc/pxe-tools', '/var/lib/pxe-tools-native/tls',
                 '/var/lib/pxe-tools-native/network.env', '/var/lib/pxe-tools-native/runtime.env',
                 '/var/lib/pxe-tools-native/acme.env',
                 environment.get('PXE_MASTER_KEY_PATH', '/etc/pxe-tools/master.key'),
                 environment.get('MOK_DIR', '/etc/pxe-tools/mok')}
        for unit in UNITS:
            names.add('/etc/systemd/system/' + unit + '.d')
        copied = set()
        block = os.statvfs(self.home).f_frsize
        needed = 0
        for name in sorted(names):
            if not name.startswith('/') or '..' in Path(name).parts:
                raise RuntimeError('invalid configuration snapshot path')
            source = self.path(name)
            if source.is_relative_to(self.home) or self.home.is_relative_to(source):
                raise RuntimeError('Le chemin de la sauvegarde recouvre un fichier ou un dossier à sauvegarder. '
                                   '/ The backup location overlaps a file or directory to back up.')
            for parent in (source, *source.parents):
                if parent == self.root:
                    break
                if parent.is_symlink():
                    raise RuntimeError('configuration snapshot path must not traverse symbolic links')
            if not source.exists() and not source.is_symlink():
                continue
            entries = (source, *sorted(source.rglob('*'))) if source.is_dir() and not source.is_symlink() else (source,)
            for path in entries:
                if path in copied:
                    continue
                copied.add(path)
                relative = Path('files') / path.relative_to(self.root)
                info = metadata(path, relative)
                if destination is None:
                    needed += max(block, (info.st_size + block - 1) // block * block)
                    continue
                target = destination / relative
                if stat.S_ISDIR(info.st_mode):
                    target.mkdir(parents=True, mode=0o700, exist_ok=True)
                else:
                    expected = self.digest(path) if exchange else None
                    target.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
                    with path.open('rb') as incoming, target.open('xb') as outgoing:
                        os.chmod(target, 0o600)
                        shutil.copyfileobj(incoming, outgoing)
                        outgoing.flush()
                        os.fsync(outgoing.fileno())
                    manifest['files'][-1]['sha256'] = expected if exchange else self.digest(target)
        if destination is None:
            if database is not None:
                with closing(sqlite3.connect(database.as_uri() + '?mode=ro', uri=True)) as source:
                    pages, = source.execute('PRAGMA page_count').fetchone()
                    page_size, = source.execute('PRAGMA page_size').fetchone()
                needed += (pages * page_size + block - 1) // block * block
            needed += max(16 * 1024 * 1024, needed // 10)
            missing = needed - shutil.disk_usage(self.home).free
            if missing > 0:
                raise RuntimeError(f'La place disponible est insuffisante pour la sauvegarde. Il manque {missing} octets. '
                                   f'/ There is not enough space for the backup. {missing} more bytes are needed.')
            return
        if database is not None:
            target = destination / 'database.sqlite'
            with closing(sqlite3.connect(database.as_uri() + '?mode=ro', uri=True)) as source:
                target.touch(mode=0o600, exist_ok=False)
                with closing(sqlite3.connect(target)) as backup:
                    source.backup(backup)
                    if backup.execute('PRAGMA integrity_check').fetchall() != [('ok',)]:
                        raise RuntimeError('SQLite snapshot integrity check failed')
            metadata(database, Path('database.sqlite'))
            manifest['database'] = str(database.relative_to(self.root))
            with target.open('rb') as stream:
                os.fsync(stream.fileno())
            manifest['files'][-1]['sha256'] = self.digest(target)
        manifest_file = destination / '.manifest.json'
        with manifest_file.open('x') as output:
            os.chmod(manifest_file, 0o600)
            json.dump(manifest, output, indent=2)
            output.write('\n')
            output.flush()
            os.fsync(output.fileno())
        for directory in sorted((item for item in destination.rglob('*') if item.is_dir()),
                                key=lambda item: len(item.parts), reverse=True):
            self.sync_directory(directory)
        if exchange:
            reread = json.loads(manifest_file.read_text())
            if reread != manifest or any(
                    self.digest(destination / entry['snapshot']) != entry['sha256']
                    for entry in manifest['files'] if 'sha256' in entry):
                raise RuntimeError('Une empreinte de la sauvegarde est incorrecte. / A backup checksum does not match.')
        # A published manifest protects the archive even if the journal write fails.
        manifest_file.rename(destination / 'manifest.json')
        self.sync_directory(destination)
        state['phase'] = 'prepared'
        state['snapshot'] = str(destination.relative_to(self.root))
        self.save(state)
        if exchange:
            print(f'Sauvegarde vérifiée et conservée dans /{state["snapshot"]}. '
                  f'/ Verified backup retained in /{state["snapshot"]}.', flush=True)
        print('PXE Tools: stopped previous roles; private recovery snapshot prepared (boot payloads excluded).')

    def restore(self, state, *, old=False):
        # The guided package serves both HTTP roles through one Rust service.
        # Preserve the previous operator choices when restoring or aborting.
        active = {unit for unit, previous in state['units'].items() if previous['active']}
        if not old:
            active.discard(LEGACY_MONITOR_UNIT)
        network = NETWORK
        guided = not old and self.environments().get('PXE_RUST_GUIDED') == '1'
        if guided:
            frontend = 'pxe-tools-pxe-http.service'
            if 'pxe-tools-nginx.service' in active:
                active.add(frontend)
            active -= LEGACY_WEB_UNITS
            network = NETWORK - {frontend}
        # The recorded dependency closure is represented by the active roles.
        # Ignore Wants/Requires to avoid starting roles stopped by the operator.
        skipped = set()
        failures = []
        for unit in START_ORDER:
            if unit == 'pxe-tools-worker.service':
                continue
            if unit not in active:
                continue
            if unit in network and not old and skipped:
                continue
            result = self.systemctl('start', '--job-mode=ignore-dependencies', unit, check=False)
            if result.returncode:
                if unit in network and not old:
                    skipped.update(network)
                    self.systemctl('stop', *sorted(network), check=False)
                    print('PXE Tools: boot network stayed stopped; verify its configured interface/IP and systemd status.', file=sys.stderr)
                else:
                    failures.append(unit)
                    break
        for unit in UNITS:
            previous = state['units'].get(unit, ABSENT_UNIT)
            if unit == LEGACY_MONITOR_UNIT and not old:
                continue  # The maintainer script retired this unit.
            if unit in MONITOR_UNITS and previous == ABSENT_UNIT:
                continue  # This is the first package with the replacement unit.
            if guided and self.optional_unit_state(unit) == 'not-found':
                continue  # dpkg removed these vendor units as part of the Rust upgrade.
            enabled = self.systemctl('is-enabled', unit, check=False).stdout.strip()
            if enabled != previous['enabled']:
                failures.append(unit + ' enablement changed')
            if unit in active and unit not in skipped and unit != 'pxe-tools-worker.service':
                if self.systemctl('is-active', '--quiet', unit, check=False).returncode:
                    failures.append(unit + ' not active')
            if unit not in active:
                if self.systemctl('is-active', '--quiet', unit, check=False).returncode == 0:
                    failures.append(unit + ' unexpectedly active')
        if failures:
            raise RuntimeError(f'Les services précédents de PXE Tools n’ont pas tous redémarré. '
                               f'Vérifiez leur état dans systemd, puis exécutez {RETRY}.')
        worker = 'pxe-tools-worker.service'
        if worker in active:
            self.systemctl('start', '--job-mode=ignore-dependencies', worker)
            if self.systemctl('is-active', '--quiet', worker, check=False).returncode:
                raise RuntimeError(f'Le service de traitement n’a pas redémarré. '
                                   f'Vérifiez son état dans systemd, puis exécutez {RETRY}.')
        return sorted(skipped)

    def refuse_unfinished_uninstall(self):
        # A removal receipt must outlive the runtime it can remove. Treat any
        # object at its reserved location as an unfinished transaction; never
        # follow a symlink to decide that a receipt is absent.
        directory = os.open(self.root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            for part in ('var', 'lib'):
                info = os.fstat(directory)
                if info.st_uid != self.owner or info.st_mode & 0o022:
                    raise RuntimeError('untrusted uninstall journal ancestor')
                try:
                    child = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=directory)
                except FileNotFoundError:
                    break
                os.close(directory)
                directory = child
            else:
                info = os.fstat(directory)
                if info.st_uid != self.owner or info.st_mode & 0o022:
                    raise RuntimeError('untrusted uninstall journal ancestor')
                for name in ('pxe-tools-uninstall', 'pxe-tools-uninstall-complete', 'pxe-tools-uninstall-aborted'):
                    try:
                        os.stat(name, dir_fd=directory, follow_symlinks=False)
                    except FileNotFoundError:
                        continue
                    raise RuntimeError('an interrupted PXE Tools uninstall requires inspection before upgrade or configuration')
        finally:
            os.close(directory)
        marker = self.home / 'uninstall-state.json'
        if marker.exists() or marker.is_symlink():
            raise RuntimeError('an interrupted PXE Tools uninstall requires inspection before upgrade or configuration')

    def check_configure_version(self, prior, version):
        if prior['phase'] != 'configuring' or prior['version'] == version:
            return
        # Beta 74 marked configuration as started before disabling the old
        # monitor. Later versions can continue the same migrations on Ubuntu.
        if prior['version'] == '0.1.0~beta74':
            os_release = self.path('/etc/os-release')
            if (prior.get('snapshot') and (self.home / prior['id'] / 'manifest.json').is_file()
                    and os_release.is_file()
                    and re.search(r"""^ID=(?:ubuntu|"ubuntu"|'ubuntu')$""", os_release.read_text(), re.MULTILINE)):
                return
        previous = prior.get('package', 'twt-deploy' if 'unpack_paths' in prior else 'pxe-tools')
        exact = (shlex.join(['sudo', 'dnf', 'reinstall', f'{previous}-{prior["version"]}']) if RPM else
                 shlex.join(['sudo', 'apt-get', 'install', f'{previous}={prior["version"]}']))
        raise RuntimeError(f'La configuration de la version {prior["version"]} a commencé. Exécutez {RETRY}. '
                           f'Si le paquet doit être redéballé, exécutez {exact}. '
                           f'/ Configuration of version {prior["version"]} has started. Run {RETRY_EN}. '
                           f'If the package must be unpacked again, run {exact}.')

    def prepare(self, version, *, exchange=False, package=None, unpack_paths=None):
        self.refuse_unfinished_uninstall()
        prior = self.load()
        if prior is not None and prior['phase'] in ('captured', 'stopped') and 'snapshot' not in prior:
            # Only a persisted prepared state allows preinst to return to dpkg.
            archived = self.home / f'interrupted-{prior["id"]}.json'
            if archived.exists() or archived.is_symlink():
                raise RuntimeError('Le journal de la tentative interrompue existe déjà. Vérifiez son contenu.')
            self.check_effective_configuration()
            self.restore(prior, old=True)
            self.prune_complete(incomplete=prior)
            self.state_file.rename(archived)
            self.sync_directory(self.home)
            prior = None
        if prior is not None:
            self.check_configure_version(prior, version)
            if prior['phase'] in ('prepared', 'configuring'):
                # A configure retry may have started services before failing.
                # Do not overwrite the pre-migration snapshot with changed DB.
                try:
                    self.quiesce(prior, snapshot=False)
                except Exception:
                    self.release_worker()
                    print('PXE Tools: retry preparation failed; some previous roles may remain stopped. Original snapshot and journal were kept; correct the service/configuration error and retry the package operation.', file=sys.stderr)
                    raise
                prior['version'] = version
                if package is not None:
                    prior['package'] = package
                if unpack_paths is not None:
                    prior['unpack_paths'] = unpack_paths
                self.save(prior)
                return
            raise RuntimeError('an interrupted PXE Tools preparation requires inspection; journal preserved')
        self.snapshot(None, self.database())
        state = self.capture(version)
        if package is not None:
            state['package'] = package
        if unpack_paths is not None:
            state['unpack_paths'] = unpack_paths
        try:
            self.quiesce(state, snapshot=True, exchange=exchange)
        except Exception:
            cleaned = False
            try:
                self.prune_complete(incomplete=state)
                cleaned = True
            except OSError:
                print('Vérifiez le dossier partiel de la sauvegarde. / Check the partial backup directory.',
                      file=sys.stderr)
            try:
                self.release_worker()
                self.restore(state, old=True)
            except Exception:
                print('PXE Tools: upgrade preparation failed and previous roles could not all resume; inspect systemd and the private upgrade journal.', file=sys.stderr)
            else:
                if not cleaned:
                    raise
                self.state_file.unlink()
                self.sync_directory(self.home)
            raise

    def quiesce(self, state, *, snapshot, exchange=False):
        self.check_effective_configuration()
        database = self.database()
        connection = None
        try:
            if database is not None:
                connection = sqlite3.connect(database.as_uri() + '?mode=rw', uri=True, timeout=15)
                connection.execute('BEGIN IMMEDIATE')
            frozen = self.freeze_worker(state)
            active = self.busy(connection) if connection is not None else []
            if active:
                raise RuntimeError('PXE Tools operations are still active or require reconciliation (' + ', '.join(active)
                                   + '); let them finish or inspect/cancel them in the application, then retry the upgrade')
            self.stop(state, frozen)
        finally:
            try:
                self.release_worker()
            finally:
                if connection is not None:
                    connection.rollback()
                    connection.close()
        if self.database() != database:
            raise RuntimeError('database selection changed during upgrade preparation')
        if snapshot:
            self.snapshot(state, database, exchange=exchange)
        elif state['phase'] == 'stopped':
            state['phase'] = 'prepared'
            self.save(state)

    def configure(self, *, begin=False):
        self.refuse_unfinished_uninstall()
        state = self.load()
        if state is None:
            return
        if state['phase'] not in ('prepared', 'configuring'):
            raise RuntimeError('La préparation de la mise à jour est incomplète. Consultez le journal privé.')
        if state['phase'] == 'prepared':
            state['phase'] = 'configuring'
            self.save(state)
        if begin:
            return
        # A previous configure can have restored administration while keeping an
        # invalid network stopped. Re-enter the same barrier before retrying.
        self.quiesce(state, snapshot=False)
        self.runner([sys.executable, '-I', str(self.path('/usr/lib/pxe-tools/app/remote_hosts.py')), 'purge'],
                    check=True, timeout=30)
        try:
            skipped = self.restore(state)
        except Exception:
            # A migration can already have committed. Preserve both the original
            # snapshot and journal; subsequent configure retries use new code.
            try:
                self.quiesce(state, snapshot=False)
            except Exception:
                print('PXE Tools: recovery journal retained; running operations prevented a second quiescence, so services were left for inspection.', file=sys.stderr)
            raise
        if skipped:
            state['network_stayed_stopped'] = skipped
            self.save(state)
            raise RuntimeError(f'Le démarrage réseau n’a pas repris. La console reste accessible. '
                               f'Corrigez la configuration réseau ou le service en erreur, puis exécutez {RETRY}.')
        if (state['units'].get(MONITOR_UNIT, ABSENT_UNIT) == ABSENT_UNIT
                and self.optional_unit_state(MONITOR_UNIT) != 'not-found'):
            self.systemctl('enable', '--now', MONITOR_UNIT)
        state['phase'] = 'complete'
        state['network_stayed_stopped'] = skipped
        completion = self.home / state['id'] / 'result.json'
        with completion.open('w') as output:
            os.chmod(completion, 0o600)
            json.dump(state, output, indent=2)
            output.flush()
            os.fsync(output.fileno())
        self.state_file.unlink()
        self.sync_directory(self.home)
        self.prune_complete()
        print('PXE Tools: upgrade configured; previously active roles resumed, enablement preserved.')

    def prune_complete(self, *, incomplete=None):
        if incomplete is not None:
            directory = self.home / incomplete['id']
            if (not directory.is_symlink() and directory.is_dir() and not directory.is_mount()
                    and directory.stat().st_uid == self.owner
                    and stat.S_IMODE(directory.stat().st_mode) == 0o700
                    and not os.path.lexists(directory / 'manifest.json')):
                shutil.rmtree(directory)
                self.sync_directory(self.home)
            return
        # Retain three completed automatic snapshots; never remove a pending or
        # manual archive, or anything whose provenance is not our own format.
        for record in self.completed(automatic=True)[3:]:
            shutil.rmtree(self.home / record['id'])

    def completed(self, *, automatic):
        if self.home.is_symlink() or not self.home.is_dir():
            return []
        completed = []
        for directory in self.home.iterdir():
            if (not re.fullmatch(r'[a-f0-9]{32}', directory.name) or directory.is_symlink()
                    or not directory.is_dir() or directory.stat().st_uid != self.owner
                    or stat.S_IMODE(directory.stat().st_mode) != 0o700):
                continue
            result = directory / 'result.json'
            if not result.is_file() or result.is_symlink():
                continue
            try:
                for record_file in (result, directory / 'manifest.json'):
                    info = record_file.lstat()
                    if (not stat.S_ISREG(info.st_mode) or info.st_uid != self.owner
                            or stat.S_IMODE(info.st_mode) != 0o600 or info.st_nlink != 1):
                        raise ValueError('untrusted automatic snapshot record')
                record = json.loads(result.read_text())
                manifest = json.loads((directory / 'manifest.json').read_text())
                if (record.get('format') == 1 and record.get('id') == directory.name
                        and record.get('phase') == 'complete' and manifest.get('format') == 1
                        and manifest.get('automatic') is automatic and manifest.get('id') == directory.name):
                    completed.append((record['started'], record['id'], record))
            except (OSError, ValueError, KeyError):
                continue
        return [record for *_, record in sorted(completed, key=lambda entry: entry[:2], reverse=True)]

    def unpack_evidence(self, version):
        state = self.load()
        if state is None:
            # Configuring the old package again completes the journal of an interrupted exchange.
            state = next(iter(self.completed(automatic=False)), {})
            if state.get('version') != version:
                return {}
        elif state['phase'] not in ('prepared', 'configuring'):
            return {}
        paths = state.get('unpack_paths', {})
        return dict.fromkeys(paths, ()) if isinstance(paths, list) else paths



def check_package(root, package, legacy, version, payload, retry_paths=None):
    refused = ('Les propriétaires des fichiers du paquet sont incertains. Vérifiez dpkg. '
               'Aucun fichier n’a été supprimé. / Package file ownership is uncertain. Check dpkg. No files were removed.')
    query = ['dpkg-query', '--root=' + str(root)]
    states = subprocess.check_output(query + ['-W', '-f=${Package}\t${db:Status-Status}\t'
                                              '${db:Status-Eflag}\t${Section}\t${Version}\n'], text=True)
    records = {}
    for row in states.splitlines():
        name, *record = row.split('\t')
        if name in (package, legacy):
            if name in records or len(record) != 4:
                raise RuntimeError(refused)
            records[name] = record
    status, flag, _, _ = records.get(package, ('not-installed', 'ok', '', ''))
    # dpkg marks the package half-installed and reinstreq before it runs any preinst.
    if flag != 'ok' and (status, flag) != ('half-installed', 'reinstreq'):
        raise RuntimeError(refused)
    allowed = {package} if status != 'not-installed' else set()
    old_paths = []
    status, flag, section, old_version = records.get(legacy, ('not-installed', 'ok', '', ''))
    if status not in ('not-installed', 'config-files') and section != 'oldlibs':
        if (status not in ('installed', 'half-configured', 'unpacked') or flag != 'ok'
                or subprocess.run(['dpkg', '--compare-versions', old_version, 'lt', version]).returncode):
            raise RuntimeError(refused)
        allowed.add(legacy)
        old_paths = subprocess.check_output(query + ['-L', legacy], text=True).splitlines()
    existing = set()
    unpack_paths = {}
    incoming = dict(payload)
    for path in set(incoming) | set(old_paths):
        relative = Path(path)
        if not relative.is_absolute() or '..' in relative.parts or any(char in path for char in '*?[]'):
            raise RuntimeError(refused + ' ' + path)
        file = root / relative.relative_to('/')
        if any(parent.is_symlink() for parent in file.parents if parent.is_relative_to(root)):
            raise RuntimeError(refused + ' ' + path)
        if file.is_dir() and not file.is_symlink():
            if path in incoming and incoming[path] is not None:
                raise RuntimeError(refused + ' ' + path)
        elif file.exists() or file.is_symlink():
            if ((path in incoming and incoming[path] is None)
                    or (not file.is_file() and not file.is_symlink())):
                raise RuntimeError(refused + ' ' + path)
            if file.is_symlink() and path in incoming and incoming[path] != 'link:' + os.readlink(file):
                raise RuntimeError(refused + ' ' + path)
            existing.add(path)
        elif incoming.get(path) is not None:
            unpack_paths[path] = [incoming[path]]
    if existing:
        owners = subprocess.run(query + ['-S', *sorted(existing)], text=True, capture_output=True)
        found = set()
        for line in owners.stdout.splitlines():
            owner, _, path = line.partition(': ')
            if owner.partition(':')[0] not in allowed or path not in existing or path in found:
                raise RuntimeError(refused + ' ' + line)
            found.add(path)
        # A partial unpack can have written new files before committing its file list.
        # Require proof of absence and bytes from a package already accepted for unpack.
        for path in (existing - found) & (retry_paths or {}).keys() & incoming.keys():
            file = root / path.lstrip('/')
            info = file.lstat()
            if info.st_uid != 0 or info.st_nlink != 1:
                continue
            if file.is_symlink():
                fingerprint = 'link:' + os.readlink(file)
            else:
                if info.st_mode & 0o022:
                    continue
                fingerprint = Lifecycle.digest(file)
            expected = set(retry_paths[path]) | {incoming[path]}
            if fingerprint in expected:
                found.add(path)
                unpack_paths[path] = sorted({fingerprint, incoming[path]})
        if owners.returncode not in (0, 1) or found != existing:
            raise RuntimeError(refused + ' ' + ', '.join(sorted(existing - found)))
    return legacy in allowed, unpack_paths


def main(payload=None):
    os.umask(0o077)
    lifecycle = Lifecycle()
    lifecycle.refuse_unfinished_uninstall()
    if len(sys.argv) == 2 and sys.argv[1] == 'check-removal':
        return
    install = False
    if sys.argv[1] == 'check-package':
        package, legacy, version, option = sys.argv[2:]
        install = package != 'twt-deploy-ansible'
        root = Path(os.environ.get('DPKG_ROOT') or '/')
        prior = lifecycle.load() if install else None
        if prior is not None:
            lifecycle.check_configure_version(prior, version)
        retry_paths = lifecycle.unpack_evidence(version) if install else {}
        exchange, unpack_paths = check_package(root, package, legacy, version, json.loads(payload), retry_paths)
        if not install:
            if exchange and option != 'yes':
                raise RuntimeError('La configuration du module a changé. Vérifiez le fichier avant de relancer. '
                                   '/ The module configuration has changed. Check the file before retrying.')
            return
        if exchange and not Path('/run/systemd/system').is_dir():
            raise RuntimeError('Démarrez systemd pour sauvegarder le serveur avant l’échange. '
                               '/ Start systemd to back up the server before the exchange.')
        if not exchange and option != 'upgrade' and prior is None:
            return
    if not Path('/run/systemd/system').is_dir():
        return
    if sys.argv[1] in ('begin-configure', 'configure', 'abort') and not (
            lifecycle.state_file.exists() or lifecycle.state_file.is_symlink()):
        # Fresh postinst must not create the native runtime: its first-install
        # provisioning deliberately refuses any pre-existing runtime tree.
        return
    lifecycle.private_home()
    lock = os.open(lifecycle.home / 'lock', os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if install:
            lifecycle.prepare(version, exchange=exchange, package=package, unpack_paths=unpack_paths)
        elif sys.argv[1] == 'prepare':
            if sys.argv[3:] not in ([], ['--exchange']):
                raise ValueError('Option inconnue pour la préparation de la mise à jour.')
            lifecycle.prepare(sys.argv[2], exchange=sys.argv[3:] == ['--exchange'])
        elif sys.argv[1] in ('begin-configure', 'configure'):
            lifecycle.configure(begin=sys.argv[1] == 'begin-configure')
        elif sys.argv[1] == 'abort':
            # dpkg can invoke this after partial unpack. Preparation compensates
            # its own errors, but an unpack error cannot safely replay old code.
            if lifecycle.load() is not None:
                print(f'PXE Tools — Le journal et toute sauvegarde achevée ont été conservés. '
                      f'Certains services peuvent être arrêtés. Corrigez l’erreur, puis exécutez {RETRY}.',
                      file=sys.stderr)
        else:
            raise ValueError('invalid upgrade lifecycle action')
    finally:
        os.close(lock)


if __name__ == '__main__':
    try:
        main(globals().get('PACKAGE_PAYLOAD'))
    except (OSError, ValueError, RuntimeError, sqlite3.Error, subprocess.SubprocessError) as error:
        print('PXE Tools upgrade: ' + str(error), file=sys.stderr)
        if Lifecycle().state_file.is_file():
            print(f'Certains services peuvent être arrêtés. Après correction, exécutez {RETRY}. '
                  f'/ Some services may be stopped. After correcting the error, run {RETRY_EN}.', file=sys.stderr)
        sys.exit(1)
