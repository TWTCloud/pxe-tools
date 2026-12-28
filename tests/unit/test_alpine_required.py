#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""The boot network stays inert until the Alpine files match their recorded digests."""
from contextlib import closing
import importlib.util
import json
import os
from pathlib import Path
import shlex
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT/'docker/worker/scripts'
RENDERER = ROOT/'docker/pxe-tools/init/render-dnsmasq-conf.sh'
RELEASE = json.loads((ROOT/'server/assets/pxe/alpine-release.json').read_text())
VERSION = RELEASE['version']
OLD = '3.19.7'
LIVE = 'enable-tftp\n'


class AlpineRequired(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(dir=os.path.realpath(tempfile.gettempdir()))
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.http = self.root/'http'
        self.http.mkdir()
        # Packages place the release metadata beside the worker scripts.
        self.scripts = self.root/'scripts'
        shutil.copytree(SCRIPTS, self.scripts, ignore=shutil.ignore_patterns('__pycache__'))
        shutil.copy(ROOT/'server/assets/pxe/alpine-release.json', self.scripts)
        sys.path.insert(0, str(self.scripts))
        self.addCleanup(sys.path.remove, str(self.scripts))
        self.alpine = self.load('alpine_service')

    def load(self, name):
        path = self.scripts/f'{name}.py'
        spec = importlib.util.spec_from_file_location(name.replace('-', '_'), path)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def directory(self, arch, version=VERSION):
        return self.http/'netboot/alpine-service'/version/arch

    def image(self, version=VERSION, recorded=True, arches=('amd64', 'arm64')):
        for arch in arches:
            directory = self.directory(arch, version)
            directory.mkdir(parents=True)
            for name in self.alpine.FILES:
                (directory/name).write_text(f'{version} {arch} {name}')
            marker = self.alpine.marker(directory, version) if recorded else f'{version}\n'.encode()
            (directory/'.alpine-ready').write_bytes(marker)

    def problem(self, **options):
        return self.alpine.problem(self.http, **options)

    def test_missing_or_partial_image_is_refused(self):
        self.assertIn('téléchargez', self.problem().lower())
        self.image(arches=('amd64',))
        self.assertIn('arm64', self.problem())

    def test_recorded_image_is_accepted(self):
        self.image()
        self.assertIsNone(self.problem())

    def test_altered_or_truncated_file_is_refused(self):
        self.image()
        modloop = self.directory('arm64')/'modloop'
        original = modloop.read_bytes()
        for content in (b'X' + original[1:], original[:-1]):
            with self.subTest(size=len(content)):
                modloop.write_bytes(content)
                self.assertIn('arm64/modloop', self.problem())
        modloop.write_bytes(original)
        self.assertIsNone(self.problem())

    def test_image_without_digests_only_keeps_a_running_server(self):
        self.image(recorded=False)
        self.assertIsNotNone(self.problem())
        self.assertIsNone(self.problem(running=True))

    def test_previous_version_serves_until_the_new_one_is_complete(self):
        self.image(OLD)
        self.image(arches=('amd64',))
        path, repository = self.alpine.media(self.http, 'amd64')
        self.assertEqual(path, f'alpine-service/{OLD}/amd64')
        self.assertTrue(repository.endswith('/alpine/v3.19/main'), repository)
        self.assertIsNone(self.problem())
        (self.directory('amd64', OLD)/'linux').write_text('altered')
        self.assertIn('amd64/linux', self.problem())
        self.image(arches=('arm64',))
        self.assertEqual(self.alpine.media(self.http, 'amd64')[0], f'alpine-service/{VERSION}/amd64')
        self.assertIsNone(self.problem())

    def test_newest_previous_version_is_compared_numerically(self):
        self.image('3.9.6')
        self.image('3.19.7')
        self.image('3.19.10')
        self.assertEqual(self.alpine.media(self.http, 'arm64')[0], 'alpine-service/3.19.10/arm64')

    def prepare(self, download):
        prepare = self.load('prepare-alpine-service')
        source = RELEASE['images']['amd64']
        with mock.patch.dict(os.environ, {'PXE_SERVICE_MANAGER': ''}), \
                mock.patch.object(prepare, 'fetch', side_effect=download):
            prepare.prepare(self.http, 'amd64', source)

    def test_preparation_keeps_a_matching_image(self):
        self.image()
        self.prepare(AssertionError('unexpected download'))

    def test_preparation_signs_again_after_a_key_renewal(self):
        (self.http/'MOK.der').write_bytes(b'certificat renouvele')
        self.image()
        with self.assertRaises(ConnectionError):
            self.prepare(ConnectionError('download expected'))
        # Clients without Secure Boot keep the service until the new kernel is published.
        self.assertIsNone(self.problem())

    def test_preparation_keeps_an_image_signed_with_the_current_key(self):
        (self.http/'MOK.der').write_bytes(b'certificat courant')
        self.image()
        kernel = self.directory('amd64')/'linux'
        kernel.write_bytes(b'noyau certificat courant')
        marker = self.alpine.marker(kernel.parent, VERSION)
        (kernel.parent/'.alpine-ready').write_bytes(marker)
        self.prepare(AssertionError('unexpected download'))

    def test_failed_download_does_not_leave_an_altered_image_marked_ready(self):
        self.image()
        (self.directory('amd64')/'linux').write_text('altered')
        with self.assertRaises(ConnectionError):
            self.prepare(ConnectionError('interrupted'))
        self.assertFalse((self.directory('amd64')/'.alpine-ready').exists())

    def test_failed_download_keeps_a_running_image_without_digests(self):
        self.image(recorded=False)
        with self.assertRaises(ConnectionError):
            self.prepare(ConnectionError('interrupted'))
        self.assertIsNone(self.problem(running=True))

    def test_interrupted_download_is_discarded_before_the_next_one(self):
        prepare = self.load('prepare-alpine-service')
        stages = self.root/'stages'
        destination = self.directory('amd64')
        outside = self.root/'outside'
        for path in (stages/'pxe-image.alpine-stopped', stages/'pxe-image.other',
                     destination/'.pxe-image-stopped', outside):
            path.mkdir(parents=True)
            (path/'data').write_text('partial')
        (stages/'pxe-image.alpine-link').symlink_to(outside)
        (destination/'linux').write_text('partial')
        with mock.patch.object(prepare, 'STAGES', stages):
            prepare.discard_interrupted(destination)
        self.assertEqual(sorted(path.name for path in stages.iterdir()),
                         ['pxe-image.alpine-link', 'pxe-image.other'])
        self.assertTrue((outside/'data').exists())
        self.assertEqual([path.name for path in destination.iterdir()], ['linux'])
        self.assertIsNotNone(self.problem())

    def fetch(self, script):
        """Run fetch() with a stand-in for curl, which reads its options from "$@"."""
        prepare = self.load('prepare-alpine-service')
        tools = self.root/'tools'
        tools.mkdir(exist_ok=True)
        curl = tools/'curl'
        curl.write_text('#!/bin/sh\nwhile [ $# -gt 1 ]; do case "$1" in\n'
                        '--dump-header) headers=$2 ;; --output) output=$2 ;; esac; shift; done\n' + script)
        curl.chmod(0o755)
        seen = []
        with mock.patch.dict(os.environ, {'PATH': f'{tools}:{os.environ["PATH"]}'}):
            try:
                prepare.fetch('https://example.test/a', self.root/'archive', 1000,
                              lambda received, total: seen.append((received, total)))
            except prepare.DownloadError as error:
                return seen, prepare.reason(error)
        return seen, None

    def test_download_reports_its_size_after_a_redirection(self):
        seen, failure = self.fetch(
            "printf 'HTTP/1.1 302\\r\\nContent-Length: 7\\r\\n\\r\\nHTTP/2 200\\r\\ncontent-length: 40\\r\\n' >\"$headers\"\n"
            "printf 0123456789 >\"$output\"\nsleep 3\n")
        self.assertIsNone(failure)
        self.assertEqual(seen[0], (10, 40))

    def test_failure_tells_the_operator_what_to_do(self):
        for code, expected in ((6, 'Internet'), (56, 'Internet'), (22, 'refusé'), (23, 'place')):
            with self.subTest(code=code):
                self.assertIn(expected, self.fetch(f'exit {code}\n')[1])
        prepare = self.load('prepare-alpine-service')
        self.assertIn('place', prepare.reason(OSError(28, 'No space left on device')))
        self.assertIn('signature', prepare.reason(subprocess.CalledProcessError(1, ['gpgv'])))

    def test_script_ends_with_the_reason_read_by_the_worker(self):
        env = dict(os.environ, HTTP_ROOT='relative', PYTHONDONTWRITEBYTECODE='1')
        result = subprocess.run([sys.executable, str(self.scripts/'prepare-alpine-service.py')],
                                env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        source = (ROOT/'server/src/alpine.rs').read_text()
        prefix = source.split('const FAILURE: &str = "', 1)[1].split('"', 1)[0]
        self.assertTrue(result.stdout.splitlines()[-1].startswith(prefix), result.stdout)

    def render(self, *, strict, enabled='on', live=None):
        config = self.root/'rendered/pxe.conf'
        config.parent.mkdir(exist_ok=True)
        if live is not None:
            config.write_text(live)
        database = self.root/'settings.sqlite'
        with closing(sqlite3.connect(database)) as db, db:
            db.execute('CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT)')
            db.executemany('INSERT OR REPLACE INTO settings VALUES (?,?)',
                           [('pxe_enabled', enabled), ('pxe_interface', '')])
        self.env = dict(os.environ, PXE_APP_DIR=str(ROOT/'app'), PXE_DB_PATH=str(database),
                        PXE_DNSMASQ_CONFIG=str(config), PXE_DNSMASQ_STRICT='1' if strict else '0',
                        BOOTSTRAP_SCRIPTS_DIR=str(self.scripts), HTTP_ROOT=str(self.http),
                        PXE_RUST_DIRECT_HTTP='1', PYTHONDONTWRITEBYTECODE='1')
        result = subprocess.run(['/bin/sh', str(RENDERER)], env=self.env, capture_output=True, text=True)
        self.assertNotIn('enable-tftp', config.read_text())
        return result, (config.parent/'.alpine-required').exists()

    # Without an interface the renderer stops after the Alpine check, before dnsmasq is needed.
    ACCEPTED = 'Interface absente'

    @unittest.skipUnless(shutil.which('sqlite3'), 'requires the sqlite3 command')
    def test_renderer_refuses_then_accepts_activation(self):
        for strict in (True, False):
            with self.subTest(strict=strict):
                result, waiting = self.render(strict=strict, live=LIVE)
                self.assertEqual(result.returncode, int(strict))
                self.assertIn('Images PXE', result.stderr)
                self.assertTrue(waiting)
        self.image()
        result, waiting = self.render(strict=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(self.ACCEPTED, result.stdout)
        self.assertFalse(waiting)

    @unittest.skipUnless(shutil.which('sqlite3'), 'requires the sqlite3 command')
    def test_console_only_mode_needs_no_image_and_forgets_the_pending_activation(self):
        self.assertTrue(self.render(strict=True)[1])
        result, waiting = self.render(strict=True, enabled='off')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(waiting)

    @unittest.skipUnless(shutil.which('sqlite3'), 'requires the sqlite3 command')
    def test_upgrade_keeps_an_active_server_but_not_a_new_activation(self):
        self.image(recorded=False)
        self.assertIn(self.ACCEPTED, self.render(strict=False)[0].stdout)
        self.assertIn(self.ACCEPTED, self.render(strict=True, live=LIVE)[0].stdout)
        result, waiting = self.render(strict=True, live='port=0\n')
        self.assertEqual((result.returncode, waiting), (1, True))
        # A restart must not turn the refused activation into a running service.
        result, waiting = self.render(strict=False)
        self.assertNotIn(self.ACCEPTED, result.stdout)
        self.assertTrue(waiting)

    def service_commands(self, manager):
        """What the supervisor runs at every start, including after dnsmasq dies."""
        if manager == 's6':
            return [['/bin/sh', str(ROOT/'docker/pxe-tools/s6-rc/dnsmasq/run')]]
        unit = (ROOT/'packaging/native/pxe-tools-dnsmasq.service').read_text().splitlines()
        return [shlex.split(line.partition('=')[2]) for key in ('ExecStartPre=', 'ExecStart=')
                for line in unit if line.startswith(key)]

    def start_service(self, manager, renderer=RENDERER):
        """Start dnsmasq as its service does; return what the daemon was given to read."""
        config = self.root/'rendered/pxe.conf'
        seen = self.root/'seen'
        seen.unlink(missing_ok=True)
        daemon = self.root/'dnsmasq'
        daemon.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$SEEN"\n'
                          'case "$*" in *"$PXE_DNSMASQ_CONFIG"*|*"${PXE_DNSMASQ_CONFIG%/*}"*)'
                          ' cat "$PXE_DNSMASQ_CONFIG" >> "$SEEN" ;; esac\n')
        daemon.chmod(0o755)
        paths = {'/opt/pxe-tools/init/render-dnsmasq-conf.sh': str(renderer),
                 '/usr/sbin/dnsmasq': str(daemon), '/etc/dnsmasq.d': str(config.parent),
                 '/var/lib/pxe-tools-native/rendered/dnsmasq.conf': str(config)}

        def local(text):
            for path, replacement in paths.items():
                text = text.replace(path, replacement)
            return text

        env = dict(self.env, SEEN=str(seen))
        env.pop('PXE_DNSMASQ_STRICT', None)
        for command in self.service_commands(manager):
            if command[-1].endswith('/run'):
                script = self.root/'run'
                script.write_text(local(Path(command[-1]).read_text()))
                command[-1] = str(script)
            subprocess.run([local(part) for part in command], check=True, capture_output=True, env=env)
        return seen.read_text()

    @unittest.skipUnless(shutil.which('sqlite3'), 'requires the sqlite3 command')
    def test_every_service_start_checks_the_image(self):
        for manager in ('s6', 'systemd'):
            with self.subTest(manager=manager):
                shutil.rmtree(self.http)
                self.http.mkdir()
                self.image()
                self.assertFalse(self.render(strict=True)[1])
                config = self.root/'rendered/pxe.conf'
                waiting = config.with_name('.alpine-required')
                config.write_text(LIVE)
                (self.directory('amd64')/'modloop').write_text('altered')
                # The first start is a restart, the second a respawn: neither may reopen the network.
                for _ in range(2):
                    given = self.start_service(manager)
                    self.assertNotIn('enable-tftp', given)
                    self.assertIn('no-dhcp-interface=*', given)
                    self.assertTrue(waiting.exists())

    def test_s6_never_reuses_the_previous_configuration_when_rendering_breaks(self):
        self.env = dict(os.environ, PXE_DNSMASQ_CONFIG=str(self.root/'rendered/pxe.conf'))
        (self.root/'rendered').mkdir()
        (self.root/'rendered/pxe.conf').write_text(LIVE)
        broken = self.root/'broken.sh'
        broken.write_text('#!/bin/sh\nexit 1\n')
        broken.chmod(0o755)
        given = self.start_service('s6', broken)
        self.assertNotIn('enable-tftp', given)
        self.assertIn('--no-dhcp-interface=*', given)

    def test_staged_s6_services_only_depend_on_existing_services(self):
        path = ROOT/'server/packaging/stage-runtime.py'
        spec = importlib.util.spec_from_file_location('stage_runtime', path)
        stage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(stage)
        services = self.root/'s6'
        stage.stage_s6(ROOT, services)
        for dependency in services.glob('*/dependencies.d/*'):
            self.assertTrue((services/dependency.name).is_dir(), dependency)
        # The interface to wait for is read from the database.
        self.assertTrue((services/'wait-for-net/dependencies.d/sqlite-init').exists())


if __name__ == '__main__':
    unittest.main()
