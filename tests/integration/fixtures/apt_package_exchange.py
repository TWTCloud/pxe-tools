"""Run only inside the disposable systemd container created by the exchange test."""
import base64
from contextlib import contextmanager
import http.server
import json
import os
from pathlib import Path
import platform
import runpy
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

FIXTURE = Path('/fixture')
REPO = Path('/var/tmp/exchange-repo')
SOURCE = Path('/etc/apt/sources.list.d/pxe-tools.sources')
KEYRING = Path('/etc/apt/keyrings/pxe-tools-archive-keyring.gpg')
FAULT = Path('/var/tmp/exchange-fault')
HOME = Path('/var/lib/pxe-tools-native/upgrade')
DB = Path('/var/lib/pxe-tools/pxe-tools.sqlite')
CORE = 'twt-deploy'
OLD = 'pxe-tools'
WORKER = 'pxe-tools-worker.service'
HTTP = 'pxe-tools-pxe-http.service'
CHECKS = Path('/var/tmp/exchange-checks')
PROGRAM = Path('/usr/lib/pxe-tools/pxe-tools-server')
OLD_DEB, = (FIXTURE/'old').glob('pxe-tools_*.deb')
MODULE = sys.argv[3] == 'with'
UBUNTU = platform.freedesktop_os_release()['ID'] == 'ubuntu'


def invoke(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def installed(package):
    result = subprocess.run(['dpkg-query', '-W', '-f=${db:Status-Status}\t${Version}', package],
                            text=True, capture_output=True)
    state, _, version = result.stdout.partition('\t')
    return version if result.returncode == 0 and state == 'installed' else None


def wait_ready(*, configured=True):
    for _ in range(90):
        ready = subprocess.run(['curl', '-kfsS', '--max-time', '2', 'https://127.0.0.1/healthz'],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if ready.returncode == 0:
            if not configured:
                return
            with sqlite3.connect(DB) as db:
                if not db.execute("SELECT EXISTS(SELECT 1 FROM init_jobs WHERE status IN ('pending','running'))").fetchone()[0]:
                    return
        time.sleep(1)
    raise RuntimeError('The fixture did not finish starting')


def wait_idle():
    """Wait for the startup jobs and the update check, which block a package operation."""
    settled = 0
    for _ in range(120):
        properties = dict(line.split('=', 1) for line in output(
            'systemctl', 'show', '-p', 'MainPID', '-p', 'ControlGroup', WORKER).splitlines())
        group = Path('/sys/fs/cgroup' + properties['ControlGroup'], 'cgroup.procs')
        updater = output('systemctl', 'show', '-p', 'ActiveState', '--value', 'pxe-tools-apt-update.service')
        with sqlite3.connect(DB) as db:
            busy = db.execute("SELECT EXISTS(SELECT 1 FROM init_jobs WHERE status IN ('pending','running'))").fetchone()[0]
            row = db.execute("SELECT json_extract(value,'$.phase') FROM settings WHERE key='apt_console_update'").fetchone()
        idle = (properties['ControlGroup'] and group.is_file() and group.read_text().split() == [properties['MainPID']]
                and not busy and updater in ('inactive', 'failed')
                and row and row[0] in ('available', 'up_to_date', 'unavailable', 'failed', 'installed'))
        settled = settled + 1 if idle else 0
        if settled == 5:
            return
        time.sleep(1)
    raise RuntimeError('The fixture did not become idle')


def verify_data():
    invoke('sha256sum', '-c', CHECKS)
    with sqlite3.connect(DB) as db:
        assert db.execute('SELECT username FROM users').fetchall() == [('fixture-admin',)]
        assert db.execute('SELECT hostname FROM machines').fetchall() == [('exchange-device',)]
        assert db.execute('PRAGMA integrity_check').fetchall() == [('ok',)]
    for service in (HTTP, WORKER, 'pxe-tools-dnsmasq.service'):
        invoke('systemctl', 'is-active', '--quiet', service)
    assert PROGRAM.is_file()


def archive(*, retried=False):
    complete = []
    for path in HOME.glob('*/manifest.json'):
        backup = json.loads(path.read_text())
        if backup['automatic'] is False:
            state = json.loads(path.with_name('result.json').read_text())
            assert state['phase'] == 'complete'
            complete.append(path.parent)
    # Configuring the old package again completes the first attempt, so a retry keeps both backups.
    assert len(complete) in ((1, 2) if retried else (1,)), complete
    assert not (HOME/'state.json').exists()
    return complete[0]


def index(repo=REPO):
    arch = output('dpkg', '--print-architecture')
    release = repo/'dists/stable'
    binary = release/'main'/f'binary-{arch}'
    binary.mkdir(parents=True, exist_ok=True)
    with (binary/'Packages').open('wb') as stream:
        invoke('apt-ftparchive', 'packages', 'pool', cwd=repo, stdout=stream)
    with (release/'Release').open('wb') as stream:
        invoke('apt-ftparchive', '-o', 'APT::FTPArchive::Release::Suite=stable',
               '-o', 'APT::FTPArchive::Release::Codename=stable',
               '-o', f'APT::FTPArchive::Release::Architectures={arch}',
               '-o', 'APT::FTPArchive::Release::Components=main', 'release', 'dists/stable', cwd=repo, stdout=stream)
    invoke('gpg', '--homedir', '/var/tmp/exchange-key', '--batch', '--yes',
           '--clearsign', '-o', release/'InRelease', release/'Release')


def source(uri):
    SOURCE.write_text(f'Types: deb\nURIs: {uri}\nSuites: stable\nComponents: main\nSigned-By: {KEYRING}\n')
    invoke('apt-get', '-qq', 'update')


def prepare(scenario):
    if scenario != 'fresh':
        packages = [OLD_DEB]
        if MODULE:
            packages += list((FIXTURE/'old').glob('pxe-tools-ansible_*.deb'))
        invoke('apt-get', '-q', '-y', 'install', '--no-install-recommends', *packages)
        wait_ready(configured=False)
        with open('/usr/lib/pxe-tools/app/db/schema.sqlite.sql') as schema:
            invoke('runuser', '-u', 'www-data', '--', 'sqlite3', DB, stdin=schema, umask=0o077)
        configuration = Path('/etc/pxe-tools/db.conf')
        configuration.write_text(json.dumps({'driver': 'sqlite', 'path': str(DB)}) + '\n')
        shutil.chown(configuration, 'root', 'www-data')
        configuration.chmod(0o640)
        with sqlite3.connect(DB) as db:
            db.executescript("""
                INSERT OR REPLACE INTO settings(key,value) VALUES
                ('db_init_done','1'),('admin_created','1'),('wizard_completed','1'),
                ('pxe_enabled','off'),('dhcp_proxy_enabled','off');
                INSERT INTO users(username,password_hash,is_admin)
                VALUES('fixture-admin','$2y$12$zGZhsSwt3AHDHVbliUPl5eMV46SsqfpLUsIOAcZiq1frkQPqxaEcK',1);
                INSERT INTO machines(mac,hostname) VALUES('02:00:00:00:00:71','exchange-device');
            """)
        wait_ready()
        wait_idle()
        invoke('systemctl', 'start', 'pxe-tools-dnsmasq.service')
        with CHECKS.open('w') as stream:
            invoke('sha256sum', '/etc/pxe-tools/master.key', '/var/lib/pxe-tools-native/tls/cert.pem',
                   stdout=stream)
        verify_data()
    (REPO/'pool').mkdir(parents=True)
    for deb in (FIXTURE/'repo').glob('*.deb'):
        shutil.copyfile(deb, REPO/'pool'/deb.name)
    key = Path('/var/tmp/exchange-key')
    key.mkdir(mode=0o700)
    invoke('gpg', '--homedir', key, '--batch', '--pinentry-mode', 'loopback', '--passphrase', '',
           '--quick-gen-key', 'Exchange Fixture <fixture@example.invalid>', 'ed25519', 'sign', '1d')
    KEYRING.parent.mkdir(exist_ok=True)
    invoke('gpg', '--homedir', key, '--batch', '-o', KEYRING, '--export')
    index()
    source(f'file:{REPO}')


@contextmanager
def watchdog():
    watcher = subprocess.Popen([sys.executable, '-B', '-c', """
from pathlib import Path
from time import sleep
while True:
    if not Path('/usr/lib/pxe-tools/pxe-tools-server').is_file():
        Path('/run/exchange-missing').touch()
    sleep(.002)
"""])
    try:
        yield
    finally:
        watcher.terminate()
        watcher.wait()
    assert not Path('/run/exchange-missing').exists()


def apt_exchange(*args, env=None):
    with watchdog():
        invoke('apt-get', '-y', '--no-remove', '--no-install-recommends', *args, env=env)


def assert_exchange(version, *, mixed=False, retried=False):
    for package in (OLD, CORE, 'twt-deploy-archive-keyring'):
        assert installed(package) == version
    if MODULE:
        assert installed(OLD+'-ansible') == (OLD_VERSION if mixed else version)
        assert installed(CORE+'-ansible') == (None if mixed else version)
        assert output('dpkg-query', '-S', '/usr/lib/systemd/system/pxe-tools-worker.service.d/50-ansible.conf').startswith(
            (OLD if mixed else CORE) + '-ansible: ')
        assert 'PXE_ANSIBLE_MODE=system' in output('systemctl', 'show', '-p', 'Environment', '--value', WORKER)
    else:
        assert installed(CORE+'-ansible') is None
    verify_data()
    assert subprocess.check_output(['dpkg', '--audit']) == b''
    return archive(retried=retried)


def button(version):
    launcher = Path('/var/tmp/exchange-button.py')
    launcher.write_text(f"""
from pathlib import Path
import runpy
main = runpy.run_path('/usr/lib/pxe-tools/native/apt-console-update.py')['main']
main.__globals__.update(SOURCE=Path({str(SOURCE)!r}), KEYRING=Path({str(KEYRING)!r}), REPOSITORY='file:{REPO}')
main()
""")
    dropin = Path('/etc/systemd/system/pxe-tools-apt-update.service.d')
    dropin.mkdir()
    (dropin/'fixture.conf').write_text(f'[Service]\nExecStart=\nExecStart=/usr/bin/python3 {launcher}\n')
    invoke('systemctl', 'daemon-reload')
    console = runpy.run_path('/fixture/console.py')
    auth = 'Basic ' + base64.b64encode(b'fixture-admin:fixture-login-password').decode()
    request = console['request']

    def status(phase):
        body = b''
        for _ in range(150):
            try:
                code, body = request('/settings/updates/status', authorization=auth)
                if code == 200 and json.loads(body)['phase'] == phase:
                    return json.loads(body)
            except OSError:
                pass
            time.sleep(1)
        raise AssertionError(f'Update did not reach phase {phase}: {body.decode()}')

    assert request('/settings/updates', {'action': 'check'}, authorization=auth)[0] == 303
    offered = status('available')
    assert offered['candidates'] == {package: version for package in (
        (OLD, OLD+'-ansible') if MODULE else (OLD,))}
    with watchdog():
        assert request('/settings/updates', {'action': 'install', 'plan': offered['plan']}, authorization=auth)[0] == 303
        status('installed')
    assert 'Mise à jour terminée'.encode() in request('/settings/updates', authorization=auth)[1]


def fault(scenario):
    FAULT.mkdir(exist_ok=True)
    (FAULT/'sitecustomize.py').write_text("""
import os
from pathlib import Path
import shutil
import signal
import sys

def pause():
    Path('/run/exchange-cut').touch()
    signal.pause()

mode = os.environ.get('EXCHANGE_FAULT')
if sys.argv[0] == '-' and mode:
    if mode == 'space':
        shutil.disk_usage = lambda _: shutil._ntuple_diskusage(1024, 1024, 0)
    if mode == 'snapshot':
        def copy_part(source, destination, *args):
            destination.write(source.read(32))
            destination.flush()
            pause()
        shutil.copyfileobj = copy_part
    if mode == 'corrupt':
        read_text = Path.read_text
        def inspect(path, *args, **kwargs):
            result = read_text(path, *args, **kwargs)
            if path.name == '.manifest.json':
                saved = next(file for file in (path.parent/'files').rglob('*') if file.is_file())
                saved.write_bytes(b'damaged fixture')
            return result
        Path.read_text = inspect
    if mode == 'prepared':
        replace = os.replace
        def commit(source, dest, *args, **kwargs):
            replace(source, dest, *args, **kwargs)
            if mode == 'prepared' and Path(dest).name == 'state.json' and '"phase": "prepared"' in Path(dest).read_text():
                pause()
        os.replace = commit
if mode == 'configure' and Path(sys.argv[0]).name == 'upgrade-lifecycle.py' and sys.argv[1:] == ['configure']:
    import json
    dump = json.dump
    def write_state(state, file, *args, **kwargs):
        if state.get('phase') == 'complete' and str(file.name).endswith('/result.json'):
            pause()
        return dump(state, file, *args, **kwargs)
    json.dump = write_state
""")
    env = dict(os.environ, PYTHONPATH=str(FAULT), EXCHANGE_FAULT=scenario)
    if scenario == 'unpack':
        code = FAULT/'unpack.c'
        code.write_text(r'''
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <signal.h>
#include <string.h>
#include <unistd.h>
int rename(const char *old, const char *new) {
    int (*real)(const char *,const char *) = dlsym(RTLD_NEXT, "rename");
    if (strstr(old, "usr/lib/pxe-tools/") && strstr(old, ".dpkg-new")) {
        int fd = open("/run/exchange-cut", O_CREAT | O_WRONLY, 0600);
        close(fd);
        pause();
    }
    return real(old,new);
}
''')
        invoke('gcc', '-shared', '-fPIC', '-o', FAULT/'unpack.so', code, '-ldl')
        env['LD_PRELOAD'] = str(FAULT/'unpack.so')
    return env


def run(scenario, version):
    if scenario == 'fresh':
        args = [CORE, *([CORE+'-ansible'] if MODULE else [])]
        invoke('apt-get', '-y', 'install', '--no-install-recommends', *args)
        wait_ready(configured=False)
        pid = output('systemctl', 'show', '-p', 'InvocationID', '--value', HTTP)
        apt_exchange('install', OLD, *([OLD+'-ansible'] if MODULE else []))
        assert output('systemctl', 'show', '-p', 'InvocationID', '--value', HTTP) == pid
        assert output('readlink', '/usr/bin/twt-deploy') == 'pxe-tools'
        assert installed(CORE) == installed(OLD) == version
        assert not list(HOME.glob('*/manifest.json'))
        return
    if scenario == 'button':
        button(version)
    elif scenario == 'upgrade':
        with watchdog():
            invoke('apt', '-y', 'upgrade')
    elif scenario == 'direct':
        apt_exchange('install', CORE)
        assert_exchange(version, mixed=True)
        return
    elif scenario == 'apt-get':
        apt_exchange('upgrade')
        assert installed(OLD) == OLD_VERSION and installed(CORE) is None
        verify_data()
        return
    elif scenario == 'hold':
        held = OLD + ('-ansible' if MODULE else '')
        invoke('apt-mark', 'hold', held)
        with watchdog():
            invoke('apt', '-y', 'upgrade')
        assert installed(held) == OLD_VERSION
        assert installed(OLD) in (OLD_VERSION, version)
        verify_data()
        return
    elif scenario == 'download':
        class PausedDownload(http.server.SimpleHTTPRequestHandler):
            def copyfile(self, source_file, output_file):
                if self.path.endswith('.deb'):
                    output_file.write(source_file.read(8192))
                    output_file.flush()
                    Path('/run/exchange-cut').touch()
                    signal.pause()
                else:
                    super().copyfile(source_file, output_file)

        os.chdir(REPO)
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 8971), PausedDownload)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        source('http://127.0.0.1:8971')
        apt_exchange('full-upgrade')
        raise AssertionError('The download was not interrupted')
    elif scenario == 'transition':
        # dpkg reports the deconfigured old package as an error until its transition package arrives.
        for name in ('keyring', 'core', *(['module'] if MODULE else [])):
            subprocess.run(['dpkg', '--auto-deconfigure', '--install', FIXTURE/f'repo/{name}.deb'], check=False)
        assert installed(CORE) == version
        verify_data()
        Path('/run/exchange-cut').touch()
        signal.pause()
    elif scenario in ('snapshot', 'prepared', 'unpack', 'configure'):
        apt_exchange('full-upgrade', env=fault(scenario))
        raise AssertionError(f'Fault did not interrupt {scenario}')
    elif scenario in ('space', 'corrupt'):
        with watchdog():
            result = subprocess.run(['apt-get', '-y', '--no-remove', 'full-upgrade'], env=fault(scenario),
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        print(result.stdout)
        assert result.returncode != 0
        assert ('La place disponible est insuffisante' if scenario == 'space' else 'Une empreinte de la sauvegarde') in result.stdout
        assert installed(CORE) is None and not (HOME/'state.json').exists()
        assert not any(path.is_dir() for path in HOME.iterdir())
        verify_data()
        apt_exchange('full-upgrade')
    else:
        apt_exchange('full-upgrade')
    backup = assert_exchange(version)
    if scenario == 'autoremove':
        invoke('apt-mark', 'auto', CORE, *([CORE+'-ansible'] if MODULE else []))
        invoke('apt-get', '-y', 'purge', OLD)
        invoke('apt-get', '-y', 'autoremove')
        assert installed(CORE) == version
        if MODULE:
            invoke('apt-get', '-y', 'purge', OLD+'-ansible')
            invoke('apt-get', '-y', 'autoremove')
            assert installed(CORE+'-ansible') == version
        verify_data()
    elif scenario == 'retention':
        for count in range(1, 5):
            upgraded = version + f'+trial{count}'
            for deb in (FIXTURE/'repo').glob('*.deb'):
                if not MODULE and 'module' in deb.name:
                    continue
                with tempfile.TemporaryDirectory() as work:
                    invoke('dpkg-deb', '-R', deb, work)
                    for name in ('DEBIAN/control', 'DEBIAN/preinst', 'usr/lib/pxe-tools/native/default.env'):
                        path = Path(work)/name
                        if path.is_file():
                            path.write_text(''.join(line if line.startswith(('Breaks:', 'Replaces:'))
                                                    else line.replace(version, upgraded)
                                                    for line in path.read_text().splitlines(keepends=True)))
                    destination = REPO/'pool'/f'{count}-{deb.name}'
                    invoke('dpkg-deb', '--root-owner-group', '-b', work, destination)
            index()
            invoke('apt-get', '-qq', 'update')
            apt_exchange('full-upgrade')
            assert assert_exchange(upgraded) == backup
        assert len(list(HOME.glob('*/result.json'))) == 4
    elif scenario == 'purge':
        wait_idle()
        SOURCE.rename('/var/tmp/exchange-fixture.sources')
        KEYRING.rename('/var/tmp/exchange-fixture.gpg')
        args = ['--allow-legacy', '--purge-residuals']
        plan = output(sys.executable, '/fixture/uninstall.py', '--dry-run', *args)
        for label, option in [('Residual', '--residual-plan-sha256'), ('Legacy', '--legacy-plan-sha256')]:
            for line in plan.splitlines():
                if line.startswith(f'{label} plan SHA256: '):
                    args.extend((option, line.split()[-1]))
        invoke(sys.executable, '/fixture/uninstall.py', '--yes', *args)
        assert not HOME.exists() and not DB.exists()
        assert all(installed(name) is None for name in (OLD, CORE, OLD+'-ansible', CORE+'-ansible'))
        assert not Path('/etc/apt/apt.conf.d/01twt-deploy').exists()
        assert not Path('/etc/apt/apt.conf.d/01twt-deploy-ansible').exists()


def recover(scenario, version):
    if scenario == 'download':
        source(f'file:{REPO}')
    # A real server starts its enabled services before anyone can repair the packages.
    subprocess.run(['systemctl', 'start', 'pxe-tools-admin.target', 'pxe-tools-dnsmasq.service'],
                   check=scenario != 'unpack')
    if scenario != 'unpack':
        wait_idle()
    if scenario == 'transition':
        invocations = [output('systemctl', 'show', '-p', 'InvocationID', '--value', unit) for unit in (HTTP, WORKER)]
        assert all(invocations)
    if scenario == 'unpack':
        result = subprocess.run([sys.executable, '/fixture/uninstall.py', '--yes', '--allow-legacy'],
                                capture_output=True, text=True)
        assert result.returncode != 0 and DB.is_file()
        assert 'removal stopped' in result.stderr, result.stderr
    if scenario == 'configure':
        assert json.loads((HOME/'state.json').read_text())['phase'] == 'configuring'
    configured = subprocess.run(['dpkg', '--configure', '-a'], check=False)
    if configured.returncode:
        assert scenario != 'download' and output('dpkg', '--audit')
    # On Ubuntu the old package cannot be configured again, so the documented
    # repair upgrades it together with the new package, and with both names of the
    # Ansible add-on where it is installed.
    names = [CORE, OLD, *([CORE+'-ansible', OLD+'-ansible'] if MODULE else [])] if UBUNTU else []
    apt_exchange('--fix-broken', 'install', *names)
    apt_exchange('full-upgrade')
    if scenario == 'transition':
        assert invocations == [output('systemctl', 'show', '-p', 'InvocationID', '--value', unit)
                               for unit in (HTTP, WORKER)]
    assert_exchange(version, retried=scenario in ('prepared', 'unpack'))


if __name__ == '__main__':
    os.umask(0o022)
    assert os.geteuid() == 0 and Path('/.dockerenv').is_file()
    action, scenario = sys.argv[1:3]
    OLD_VERSION = output('dpkg-deb', '-f', OLD_DEB, 'Version')
    version = output('dpkg-deb', '-f', FIXTURE/'repo/core.deb', 'Version')
    if action == 'prepare':
        prepare(scenario)
    elif action == 'recover':
        recover(scenario, version)
    elif scenario in ('download', 'snapshot', 'prepared', 'unpack', 'configure', 'transition'):
        with open('/var/tmp/exchange-case.log', 'w') as stream:
            os.dup2(stream.fileno(), sys.stdout.fileno())
            os.dup2(stream.fileno(), sys.stderr.fileno())
            run(scenario, version)
    else:
        run(scenario, version)
