#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Apply a confirmed package operation from the signed PXE Tools APT source."""

from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import shlex
import sqlite3
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
from urllib.request import urlopen

KEY = 'apt_console_update'
CORE = 'pxe-tools'
MODULE = 'pxe-tools-ansible'
RENAMED = {CORE: 'twt-deploy', MODULE: 'twt-deploy-ansible'}
SOURCE = Path('/etc/apt/sources.list.d/pxe-tools.sources')
KEYRING = Path('/etc/apt/keyrings/pxe-tools-archive-keyring.gpg')
# The installer's one-line source and the older private layout share this path;
# their keyrings tell them apart.
LIST_SOURCE = Path('/etc/apt/sources.list.d/pxe-tools.list')
LEGACY_KEYRING = Path('/usr/share/keyrings/pxe-tools-archive-keyring.gpg')
RUNTIME = Path('/run/pxe-tools-apt-update')
REBOOT_REQUIRED = Path('/run/reboot-required')
BOOT_ID = Path('/proc/sys/kernel/random/boot_id')
REPOSITORY = 'https://packages.pxetools.com/apt'
CHANNELS = ('stable', 'test')
CHANNEL_KEYRINGS = {suite: Path(f'/usr/share/keyrings/twt-deploy-{suite}-archive-keyring.gpg')
                    for suite in CHANNELS}
KEYRING_PACKAGE = 'twt-deploy-archive-keyring'
APPLICATIONS = Path('/usr/share/pxe-tools/applications')
CATALOGUE_FILE = re.compile(
    r'catalogue/([a-z][a-z0-9-]{0,30})/(?:application\.json|adapter\.py|support/[A-Za-z0-9_-][A-Za-z0-9._-]{0,80})')
CATALOGUE_IMAGE = re.compile(r'[a-z0-9./_-]+:[A-Za-z0-9_.-]+@sha256:[a-f0-9]{64}')
CATALOGUE_LIMIT = 8 * 1024 * 1024
VERSION = re.compile(r'[0-9][A-Za-z0-9.+:~\-]{0,127}')
ENVIRONMENT = {
    **os.environ, 'PATH': '/usr/sbin:/usr/bin:/sbin:/bin', 'LC_ALL': 'C',
    'DEBIAN_FRONTEND': 'noninteractive', 'NEEDRESTART_MODE': 'l',
}
APT_SECURITY = [
    '-o', 'APT::Get::AllowUnauthenticated=false',
    '-o', 'APT::Get::allow-downgrades=false',
    '-o', 'Acquire::AllowInsecureRepositories=false',
    '-o', 'Acquire::AllowDowngradeToInsecureRepositories=false',
    '-o', 'Acquire::https::Verify-Peer=true', '-o', 'Acquire::https::Verify-Host=true',
    '-o', 'Acquire::Retries=1', '-o', 'Acquire::https::Timeout=20',
]


def trusted_file(path):
    info = path.lstat()
    return stat.S_ISREG(info.st_mode) and info.st_uid == 0 and not info.st_mode & 0o022


def official_source():
    try:
        if not trusted_file(SOURCE):
            return None
        text = SOURCE.read_text()
    except FileNotFoundError:
        return None
    fields = {}
    for line in text.splitlines():
        if not line or line.startswith('#'):
            continue
        match = re.fullmatch(r'([A-Za-z-]+):[ \t]+([^\s].*)', line)
        if not match or match[1].lower() in fields:
            return None
        fields[match[1].lower()] = match[2].strip()
    uri = fields.pop('uris', '').rstrip('/')
    enabled = fields.pop('enabled', 'yes').lower()
    arches = set(fields.pop('architectures', '').split())
    suite = fields.pop('suites', '')
    signed_by = fields.pop('signed-by', '')
    keyring = CHANNEL_KEYRINGS.get(suite)
    if signed_by == str(KEYRING):
        keyring = KEYRING
    if (keyring is not None and signed_by == str(keyring) and trusted_file(keyring)
            and arches <= {'amd64', 'arm64'} and uri == REPOSITORY and enabled == 'yes'
            and suite in CHANNELS and fields == {
                'types': 'deb', 'components': 'main',
            }):
        return suite, tuple(sorted(arches)), keyring
    return None


def one_line_source():
    try:
        if not trusted_file(LIST_SOURCE):
            return None
        text = LIST_SOURCE.read_text()
    except FileNotFoundError:
        return None
    line = (rf'deb \[arch=(amd64|arm64) signed-by=([^\s\]]+)\] '
            rf'{re.escape(REPOSITORY)}/? ({"|".join(CHANNELS)}) main\n')
    match = re.fullmatch(line, text)
    if match:
        arch, path, suite = match.groups()
        keyring = KEYRING if path == str(KEYRING) and arch == 'amd64' else CHANNEL_KEYRINGS[suite]
        if path == str(keyring) and trusted_file(keyring):
            return suite, (arch,), keyring
    return None


def legacy_source():
    try:
        if not (trusted_file(LIST_SOURCE) and trusted_file(LEGACY_KEYRING)):
            return None
        lines = [line.strip() for line in LIST_SOURCE.read_text().splitlines()]
    except FileNotFoundError:
        return None
    entries = [line for line in lines if line and not line.startswith('#')]
    prefix = f'deb [signed-by={LEGACY_KEYRING}] {REPOSITORY}'
    for suite in CHANNELS:
        if entries in ([f'{prefix} {suite} main'], [f'{prefix}/ {suite} main']):
            return suite, ()
    return None


def recognized_source():
    """Return the suite, architectures and keyring of the server's own PXE Tools source."""
    if source := official_source() or one_line_source():
        return source
    if source := legacy_source():
        return *source, LEGACY_KEYRING
    return None


def source_channel():
    source = recognized_source()
    return source[0] if source else None


def configured_apt(channel, work, *, standalone=False):
    if channel not in CHANNELS:
        raise ValueError('Unknown PXE Tools APT channel')
    recognized = recognized_source()
    if recognized is None:
        return None
    suite, architectures, keyring = recognized
    if keyring == CHANNEL_KEYRINGS[suite]:
        keyring = CHANNEL_KEYRINGS[channel]
        if not trusted_file(keyring):
            return None
    # Keep the system file (including any installer ownership proof) intact.
    # The per-operation lists directory cannot contain entries from another suite.
    source = work / 'pxe-tools.sources'
    architecture_field = f"Architectures: {' '.join(architectures)}\n" if architectures else ''
    source.write_text(f'Types: deb\nURIs: {REPOSITORY}\nSuites: {channel}\n'
                      f'Components: main\n{architecture_field}Signed-By: {keyring}\n', encoding='ascii')
    return Apt(source, work / 'lists', standalone=standalone)



def system_release():
    values = {}
    for line in Path('/etc/os-release').read_text(encoding='utf-8').splitlines():
        key, separator, value = line.partition('=')
        if separator and key in ('ID', 'PRETTY_NAME', 'VERSION_ID'):
            parsed = shlex.split(value)
            if len(parsed) == 1:
                values[key] = parsed[0]
    return values


def debian_stable_version():
    # Download only the signed release metadata. Its fields are consumed
    # after verification with the Debian archive keys installed on the server.
    with urlopen('https://deb.debian.org/debian/dists/stable/InRelease', timeout=8) as response:
        data = response.read(256 * 1024 + 1)
    if len(data) > 256 * 1024:
        raise ValueError('Debian InRelease is too large')
    verified = subprocess.run(
        ['/usr/bin/gpgv', '--keyring', '/usr/share/keyrings/debian-archive-keyring.gpg',
         '--output', '-', '-'],
        input=data, capture_output=True, check=True, timeout=5,
    ).stdout.decode('utf-8')
    fields = {}
    for line in verified.splitlines():
        field, _, value = line.partition(': ')
        if field in ('Origin', 'Suite', 'Version'):
            fields[field] = value
    version = fields.get('Version', '')
    if fields.get('Origin') != 'Debian' or fields.get('Suite') != 'stable' or not re.fullmatch(r'[0-9]+(?:\.[0-9]+){0,2}', version):
        raise ValueError('Invalid Debian stable release metadata')
    return version


def system_packages():
    # Use the host's cached APT indexes and simulate a non-removing upgrade.
    # This does not run dpkg, refresh the system's indexes or change its sources.
    lists = Path('/var/lib/apt/lists')
    if not any(lists.glob('*_Packages*')):
        return None
    output = subprocess.check_output(
        ['/usr/bin/apt-get', '-o', 'Dir::Cache::pkgcache=', '-o', 'Dir::Cache::srcpkgcache=',
         '--simulate', '--with-new-pkgs', 'upgrade'],
        env=ENVIRONMENT, text=True, timeout=25,
    )
    packages = []
    for line in output.splitlines():
        match = re.match(r'^Inst ([a-z0-9][a-z0-9+.:\-]*) \[([^ ]+)\] \(([^ )]+)', line)
        if not match:
            continue  # Newly pulled dependencies have no installed version.
        name, installed, candidate = match.groups()
        if name.split(':', 1)[0] not in (*RENAMED, *RENAMED.values(), KEYRING_PACKAGE) and all(
                VERSION.fullmatch(version) for version in (installed, candidate)):
            packages.append({'name': name, 'installed': installed, 'candidate': candidate})
    return sorted(packages, key=lambda package: package['name'])


def system_updates():
    result = {}
    try:
        release = system_release()
        result['name'] = release.get('PRETTY_NAME', '')[:120]
        if release.get('ID') == 'debian':
            installed = release.get('VERSION_ID', '')
            debian_version = Path('/etc/debian_version').read_text(encoding='ascii').strip()
            if re.fullmatch(r'[0-9]+(?:\.[0-9]+){0,2}', debian_version):
                installed = debian_version
                result['name'] = f'Debian {installed}'
            stable = debian_stable_version()
            if VERSION.fullmatch(installed) and subprocess.run(
                    ['/usr/bin/dpkg', '--compare-versions', stable, 'gt', installed],
                    env=ENVIRONMENT, check=False, timeout=5).returncode == 0:
                result['debian_available'] = stable
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'PXE Tools system release check: {error}', file=sys.stderr)
    try:
        result['packages'] = system_packages()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'PXE Tools system packages check: {error}', file=sys.stderr)
    return result


def apt_progress(command, event, report, **options):
    """Read the APT progress protocol without mixing it with the service journal."""
    reader, writer = os.pipe()
    with os.fdopen(reader, 'r', encoding='utf-8', errors='replace') as status:
        try:
            child = subprocess.Popen(
                [command[0], '-o', f'APT::Status-Fd={writer}', *command[1:]],
                pass_fds=(writer,), env=ENVIRONMENT, **options,
            )
        finally:
            os.close(writer)
        with child:
            for line in status:
                fields = line.split(':', 3)
                if len(fields) != 4 or fields[0] != event:
                    continue
                try:
                    number = float(fields[2])
                except ValueError:
                    continue
                if 0 <= number <= 100:
                    report(int(number))
            code = child.wait()
            if code:
                raise subprocess.CalledProcessError(code, command)


class Apt:
    def __init__(self, source, lists, *, standalone=False):
        lists.mkdir(parents=True, exist_ok=True)
        self.work = lists.parent
        self.standalone = standalone
        self.environment = ENVIRONMENT
        self.options = [
            *APT_SECURITY,
            '-o', f'Dir::Etc::sourcelist={source}', '-o', 'Dir::Etc::sourceparts=-',
            '-o', f'Dir::State::lists={lists}',
            '-o', 'Dir::Cache::pkgcache=', '-o', 'Dir::Cache::srcpkgcache=',
        ]
        if standalone:
            # APT loads this file before reading any host configuration or hooks.
            config = self.work / 'apt.conf'
            config.write_text('Dir::Etc::parts "-";\nDir::Etc::main "/dev/null";\n')
            self.environment = {**ENVIRONMENT, 'APT_CONFIG': str(config)}

    @staticmethod
    def installed(*, include_transitions=False):
        versions = {}
        for package in (*RENAMED, *RENAMED.values(), KEYRING_PACKAGE):
            query = subprocess.run(
                ['/usr/bin/dpkg-query', '-W', '-f=${db:Status-Status}\t${Version}', package],
                env=ENVIRONMENT, text=True, capture_output=True, check=False,
            )
            status, _, version = query.stdout.strip().partition('\t')
            if query.returncode == 0 and status == 'installed' and VERSION.fullmatch(version):
                versions[package] = version
        if not include_transitions:
            for old, new in RENAMED.items():
                if new in versions:
                    versions.pop(old, None)
        return versions

    def refresh(self, *, timeout=None):
        subprocess.run(
            ['/usr/bin/apt-get', *self.options, '-o', 'APT::Update::Error-Mode=any', 'update'],
            env=self.environment, check=True, timeout=timeout,
            stdout=subprocess.DEVNULL if self.standalone else None,
        )
        return set(subprocess.check_output(
            ['/usr/bin/apt-mark', 'showhold'], env=self.environment, text=True, timeout=timeout,
        ).splitlines())

    def candidate(self, package):
        policy = subprocess.check_output(
            ['/usr/bin/apt-cache', *self.options, 'policy', package],
            env=self.environment, text=True,
        )
        return next((line.split(':', 1)[1].strip() for line in policy.splitlines()
                     if line.startswith('  Candidate:')), '')

    def module_candidate(self, package=MODULE):
        if package in self.refresh():
            return None
        version = self.candidate(package)
        return version if VERSION.fullmatch(version) else None

    def candidates(self, installed, *, timeout=None):
        held = self.refresh(timeout=timeout)
        result = {}
        for package, current in installed.items():
            if package in held:
                continue
            candidate = self.candidate(package)
            if VERSION.fullmatch(candidate) and subprocess.run(
                ['/usr/bin/dpkg', '--compare-versions', candidate, 'gt', current],
                env=ENVIRONMENT, check=False,
            ).returncode == 0:
                result[package] = candidate
        return result

    def download(self, candidates, directory, report):
        apt_progress(
            ['/usr/bin/apt-get', *self.options, 'download',
             *(f'{package}={version}' for package, version in candidates.items())],
            'dlstatus', report, cwd=directory,
        )
        packages = sorted(Path(directory).glob('*.deb'))
        downloaded = {}
        for path in packages:
            package, version = subprocess.check_output(
                ['/usr/bin/dpkg-deb', '-W', '--showformat=${Package}\t${Version}', path],
                env=ENVIRONMENT, text=True,
            ).strip().split('\t', 1)
            downloaded[package] = version
        if downloaded != candidates or len(packages) != len(candidates):
            raise RuntimeError('Downloaded packages do not match the approved update')
        return packages

    def catalogue(self, package, version):
        # APT verifies the archive signature, then the package digest. Nothing is installed.
        with tempfile.TemporaryDirectory(prefix='catalogue-', dir=self.work) as directory:
            archive, = self.download({package: version}, directory, lambda _: None)
            return read_catalogue(archive)

    def install(self, candidates, report, *, module_core_version=None, module_core_package=CORE):
        # Authenticate the selected PXE Tools packages against the dedicated
        # signed repository, then resolve system dependencies with normal APT sources.
        with tempfile.TemporaryDirectory(prefix='packages-', dir=self.work) as directory:
            packages = self.download(candidates, directory, lambda value: report('download', value))
            report('prepare', None)
            subprocess.run(['/usr/bin/apt-get', *APT_SECURITY, 'update'], env=ENVIRONMENT, check=True)
            report('apply', None)
            if module_core_version is None:
                policy = ['--only-upgrade']
                pins = []
            else:
                module = RENAMED[MODULE] if module_core_package == RENAMED[CORE] else MODULE
                if (module_core_package not in (CORE, RENAMED[CORE])
                        or set(candidates) != {module} or not VERSION.fullmatch(module_core_version)):
                    raise RuntimeError('Invalid optional module installation plan')
                policy = []
                pins = [f'{module_core_package}={module_core_version}']
            apt_progress(
                ['/usr/bin/apt-get', *APT_SECURITY, '-o', 'DPkg::Lock::Timeout=60',
                 '-o', 'DPkg::Options::=--force-confdef', '-o', 'DPkg::Options::=--force-confold',
                 '--no-remove', '--no-install-recommends', *policy, '--assume-yes',
                 'install', *packages, *pins],
                'pmstatus', lambda value: report('apply', value),
            )


def read_catalogue(archive):
    """Return the catalogue files of a module package, or None when they need a newer engine."""
    files, size = {}, 0
    prefix = f'{APPLICATIONS.relative_to("/")}/'
    with subprocess.Popen(['/usr/bin/dpkg-deb', '--fsys-tarfile', archive],
                          stdout=subprocess.PIPE, env=ENVIRONMENT) as content:
        with tarfile.open(fileobj=content.stdout, mode='r|') as entries:
            for entry in entries:
                name = entry.name.removeprefix('./')
                if entry.isdir() or not name.startswith(prefix):
                    continue
                name = name.removeprefix(prefix)
                if name != 'application.schema.json' and not name.startswith('catalogue/'):
                    continue
                size += entry.size
                if (not entry.isreg() or size > CATALOGUE_LIMIT or name in files
                        or name.startswith('catalogue/') and not CATALOGUE_FILE.fullmatch(name)):
                    raise ValueError(f'Unexpected catalogue entry: {name}')
                files[name] = entries.extractfile(entry).read().decode('utf-8')
    if content.returncode:
        raise ValueError('Unreadable module package')
    contract = json.loads(files.pop('application.schema.json', '{}')).get('x-contract')
    installed = json.loads((APPLICATIONS / 'application.schema.json').read_text(encoding='utf-8'))
    if contract is None or contract != installed.get('x-contract'):
        return None
    check_catalogue(files)
    return files


def check_catalogue(files):
    applications = {CATALOGUE_FILE.fullmatch(name)[1] for name in files}
    if not applications:
        raise ValueError('Empty application catalogue')
    for application in applications:
        manifest = json.loads(files.get(f'catalogue/{application}/application.json', 'null'))
        adapter = files.get(f'catalogue/{application}/adapter.py')
        if not isinstance(manifest, dict) or manifest.get('id') != application or adapter is None:
            raise ValueError(f'Incomplete catalogue application: {application}')
        compile(adapter, f'{application}/adapter.py', 'exec')
        images = dict(manifest['images'])
        versions = images.pop('web')
        if manifest.get('version') not in versions or not all(
                isinstance(image, str) and CATALOGUE_IMAGE.fullmatch(image)
                for image in (*versions.values(), *images.values())):
            raise ValueError(f'Invalid catalogue application: {application}')


def refresh_catalogue(db, apt, installed, candidates):
    """Keep the catalogue of a newer module, without installing that module."""
    module = RENAMED[MODULE]
    if module not in installed:
        return
    version = candidates.get(module)
    try:
        if db.execute('SELECT version FROM application_catalogue').fetchone() != (version,):
            files = apt.catalogue(module, version) if version is not None else None
            text = json.dumps(files, ensure_ascii=False, sort_keys=True) if files else None
            digest = hashlib.sha256(text.encode()).hexdigest() if text else None
            db.execute(
                'INSERT INTO application_catalogue(id,version,digest,files_json) VALUES(1,?,?,?) '
                'ON CONFLICT(id) DO UPDATE SET version=excluded.version,digest=excluded.digest,'
                'files_json=excluded.files_json', (version, digest, text))
        db.execute('UPDATE application_catalogue SET read_at=CURRENT_TIMESTAMP,refused_at=NULL')
    except (OSError, ValueError, KeyError, TypeError, AttributeError, SyntaxError, RuntimeError, tarfile.TarError,
            subprocess.SubprocessError, sqlite3.Error) as error:
        db.rollback()
        print(f'PXE Tools application catalogue refused: {error}', file=sys.stderr)
        db.execute('UPDATE application_catalogue SET refused_at=CURRENT_TIMESTAMP')
    db.commit()


def get_state(db):
    row = db.execute('SELECT value FROM settings WHERE key=?', (KEY,)).fetchone()
    return json.loads(row[0]) if row else {}


def set_state(db, state, **values):
    state.update(values)
    db.execute('UPDATE settings SET value=? WHERE key=?', (json.dumps(state), KEY))
    db.commit()


def follow_source(db, state):
    """Return the channel to use: the latest decision, in the source or in the console.

    The console never rewrites the source, so a suite that differs from the last
    one seen was written by the installer or by hand after the saved choice. A
    server never checked before counts as last seen on Stable, the default.
    """
    suite = source_channel()
    if suite is not None and suite != state.get('source_channel', 'stable'):
        set_state(db, state, channel=suite, source_channel=suite)
    return state.get('channel', 'stable')


def installation_complete(db, state, installed, **values):
    if (state.get('install_module') is True and state.get('activate_module') is True
            and (MODULE in installed or RENAMED[MODULE] in installed)):
        db.execute(
            "INSERT INTO settings(key,value) VALUES('ansible_enabled','on') "
            "ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=CURRENT_TIMESTAMP"
        )
    set_state(db, state, phase='installed', installed=installed, candidates={},
              step=None, progress=None, **values)


def reboot(db, state, blockers):
    active = []
    try:
        current = BOOT_ID.read_text(encoding='ascii').strip()
        if not REBOOT_REQUIRED.is_file() or current != state.get('reboot_boot_id'):
            phase = 'installed'
        elif not 0 <= time.time() - state.get('reboot_requested_at', 0) < 90:
            phase = 'reboot_failed'
        elif (active := blockers(db)):
            phase = 'reboot_busy'
        else:
            subprocess.run(
                ['/usr/bin/systemctl', '--no-block', 'reboot'],
                env=ENVIRONMENT, check=True, timeout=10,
            )
            phase = 'rebooting'
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        print(f'PXE Tools reboot: {error}', file=sys.stderr)
        phase = 'reboot_failed'
    set_state(db, state, phase=phase, blockers=active)


def process(db, select_apt, blockers, *, recover=False):
    db.execute('BEGIN IMMEDIATE')
    state = get_state(db)
    phase = state.get('phase')
    if phase == 'reboot_queued' and not recover:
        reboot(db, state, blockers)
        return
    if phase in ('checking', 'installing'):
        installed = Apt.installed(include_transitions=True)
        candidates = state.get('candidates', {})
        finished = phase == 'installing' and candidates and all(
            installed.get(package) == version for package, version in candidates.items()
        )
        if finished:
            installation_complete(db, state, installed, checked_at=int(time.time()))
        else:
            set_state(db, state, phase='failed', installed=installed, progress=None,
                      checked_at=int(time.time()))
        return
    if recover or phase not in ('queued', 'install_queued'):
        db.rollback()
        return
    installing = phase == 'install_queued'
    initial_setup = state.get('initial_setup') is True
    install_module = installing and state.get('install_module') is True
    approved = state.get('candidates', {})
    set_state(db, state, phase='installing' if installing else 'checking',
              step='verify', progress=None, blockers=[])
    try:
        channel = follow_source(db, state)
        if channel not in CHANNELS:
            raise ValueError('Unknown PXE Tools APT channel')
        if initial_setup:
            flags = dict(db.execute(
                "SELECT key,value FROM settings WHERE key IN "
                "('rust_setup_pending','admin_created','wizard_completed','pxe_enabled')"))
            if (not installing or install_module or len(approved) != 1
                    or not set(approved) <= {CORE, RENAMED[CORE]}
                    or channel != state.get('source_channel', 'stable')
                    or flags != {'rust_setup_pending': '1', 'admin_created': '0',
                                 'wizard_completed': '0', 'pxe_enabled': 'off'}
                    or db.execute('SELECT EXISTS(SELECT 1 FROM users)').fetchone()[0]):
                raise RuntimeError('The initial setup package operation is no longer authorized')
        if installing and not install_module and state.get('candidate_channel', 'stable') != channel:
            set_state(db, state, phase='changed', candidates={}, progress=None)
            return
        apt = select_apt(channel)
        if not installing:
            set_state(db, state, system=system_updates())
        installed = apt.installed() if apt else Apt.installed()
        core = RENAMED[CORE] if RENAMED[CORE] in installed else CORE
        if core not in installed or apt is None:
            set_state(db, state, phase='unavailable', installed=installed, candidates={},
                      checked_at=int(time.time()))
            return
        core_version = installed[core]
        if install_module:
            if MODULE in installed or RENAMED[MODULE] in installed:
                installation_complete(db, state, installed, checked_at=int(time.time()))
                return
            module = RENAMED[MODULE] if core == RENAMED[CORE] else MODULE
            version = apt.module_candidate(module)
            if version is None:
                set_state(db, state, phase='unavailable', installed=installed, candidates={},
                          checked_at=int(time.time()))
                return
            candidates = {module: version}
        else:
            candidates = apt.candidates({core: core_version} if initial_setup else installed)
        set_state(db, state, installed=installed, candidates=candidates, candidate_channel=channel,
                  checked_at=int(time.time()))
        if not installing:
            refresh_catalogue(db, apt, installed, candidates)
            set_state(db, state, phase='available' if candidates else 'up_to_date')
            return
        if not install_module and (candidates != approved or not candidates):
            set_state(db, state, phase='changed' if candidates else 'up_to_date')
            return
        active = blockers(db)
        if active:
            labels = ', '.join(f"{entry['source']} id={entry['id']}" for entry in active)
            print(f'Active PXE operations: {labels}', file=sys.stderr)
            set_state(db, state, phase='busy', blockers=active)
            return
        set_state(db, state, step='download', progress=None)

        def report(step, value):
            previous = state.get('progress')
            if step == state.get('step') and previous is not None and value is not None and value <= previous:
                return
            try:
                set_state(db, state, step=step, progress=value)
            except sqlite3.OperationalError as error:
                db.rollback()
                print(f'PXE Tools APT progress: {error}', file=sys.stderr)

        apt.install(candidates, report, module_core_version=core_version if install_module else None,
                    module_core_package=core)
        installed = apt.installed(include_transitions=True)
        if any(installed.get(package) != version for package, version in candidates.items()):
            raise RuntimeError('APT did not configure the requested package versions')
        if install_module:
            if installed.get(core) != core_version:
                raise RuntimeError('PXE Tools changed version while installing the optional module')
            subprocess.run(
                ['/usr/bin/systemctl', 'try-restart', '--no-block', 'pxe-tools-worker.service'],
                env=ENVIRONMENT, check=True,
            )
        installation_complete(db, state, installed)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f'PXE Tools APT update: {error}', file=sys.stderr)
        set_state(db, state, phase='failed', checked_at=int(time.time()))


def probe_available():
    versions = Apt.installed()
    core = RENAMED[CORE] if RENAMED[CORE] in versions else CORE
    installed = versions.get(core)
    if installed is None:
        raise ValueError('Source APT officielle indisponible')
    with tempfile.TemporaryDirectory(prefix='pxe-apt-startup-') as work:
        channel = source_channel()
        apt = configured_apt(channel, Path(work), standalone=True) if channel else None
        if apt is None:
            raise ValueError('Source APT officielle indisponible')
        candidate = apt.candidates({core: installed}, timeout=18).get(core)
    result = {'installed': installed, 'candidate': candidate, 'channel': channel}
    if core != CORE:
        result['package'] = core
    print(json.dumps(result))


def main():
    _, *arguments = sys.argv
    if arguments == ['--probe-available']:
        try:
            probe_available()
        except (OSError, ValueError, subprocess.SubprocessError):
            raise SystemExit('Vérification APT indisponible')
        return
    if arguments not in ([], ['--recover']):
        raise SystemExit('Invalid APT update service invocation')
    lifecycle_class = runpy.run_path(str(Path(__file__).with_name('upgrade-lifecycle.py')))['Lifecycle']
    database = lifecycle_class().database()
    if database is None:
        return
    with closing(sqlite3.connect(database.as_uri() + '?mode=rw', timeout=5, uri=True)) as db:
        db.execute('PRAGMA trusted_schema=OFF')
        if arguments:
            process(db, None, lifecycle_class.blockers, recover=True)
        else:
            with tempfile.TemporaryDirectory(prefix='operation-', dir=RUNTIME) as directory:
                work = Path(directory)
                work.chmod(0o755)  # Allow APT's sandboxed downloader to traverse this directory.
                process(db, lambda channel: configured_apt(channel, work), lifecycle_class.blockers)


if __name__ == '__main__':
    main()
