#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""NFS share of the retained ISOs: what is exported, to whom, and what is left after a stop.

The mounts, the NFS server and the firewalls are simulated: no share is ever opened.
"""
from contextlib import redirect_stdout
import importlib.util
from io import StringIO
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / 'docker/worker/scripts'
sys.path.insert(0, str(SCRIPTS))
spec = importlib.util.spec_from_file_location('iso_share', SCRIPTS / 'iso-share.py')
iso_share = importlib.util.module_from_spec(spec)
spec.loader.exec_module(iso_share)

DEBIAN = ('debian', '12.5.0', 'amd64')
UBUNTU = ('ubuntu', '24.04.3', 'arm64')
RULE = 'rule family="ipv4" source address="{}" service name="pxe-tools-nfs" accept'


class Host:
    """Records the commands and keeps the state that the next ones read."""

    def __init__(self, tools=('exportfs', 'firewall-cmd', 'ufw')):
        self.tools = tools
        self.commands = []
        self.table = [(Path('/'), 'ext4')]
        self.zones = {(): {'public': [], 'dmz': []}, ('--permanent',): {'public': [], 'dmz': []}}
        self.ufw = ['ufw allow 22/tcp', "ufw allow from 192.0.2.9 to any port 2049 proto tcp comment 'Autre partage'"]
        self.failing = None

    def which(self, name):
        return name if name in self.tools else None

    def run(self, command, check, **_options):
        self.commands.append(command)
        if self.failing and self.failing(command):
            raise subprocess.CalledProcessError(1, command)
        name, *words = command
        output = ''
        if name == 'mount' and words[0] == '--bind':
            self.table.append((Path(words[2]), 'ext4'))
        elif name == 'umount':
            index = max(i for i, (target, _) in enumerate(self.table) if str(target) == words[-1])
            del self.table[index]
        elif name == 'firewall-cmd':
            output = self.firewalld(words)
        elif command == ('ufw', 'show', 'added'):
            output = "Added user rules (see 'ufw status' for running firewall):\n" + '\n'.join(self.ufw) + '\n'
        elif command[:2] == ('ufw', 'delete'):
            self.ufw = [rule for rule in self.ufw if not rule.startswith(f'ufw {" ".join(words[1:])} comment \'PXE')]
        elif name == 'ufw':
            self.ufw.append(f'ufw {" ".join(words[:-1])} \'{words[-1]}\'')
        return subprocess.CompletedProcess(command, 0, output)

    def firewalld(self, words):
        if words[0] == '--get-default-zone':
            return 'public\n'
        scope = ('--permanent',) if words[0] == '--permanent' else ()
        words = words[len(scope):]
        zones = self.zones[scope]
        if words[0] == '--list-all-zones':
            return '\n'.join(f'{zone} (active)\n  services: ssh\n  rich rules: \n' + ''.join(
                f'\t{rule}\n' for rule in rules) for zone, rules in zones.items())
        if words[0].startswith('--zone='):
            action, rule = words[1].split('=', 1)
            rules = zones[words[0].removeprefix('--zone=')]
            (rules.append if action == '--add-rich-rule' else rules.remove)(rule)
        return ''


class IsoShare(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix='pxe-iso-share-')
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        self.http = self.root / 'http'
        self.tree = self.root / 'share'
        self.exports = self.root / 'exports.d/pxe-tools.exports'
        self.host = Host()
        self.share = iso_share.Share(
            self.http, share=self.tree, exports=self.exports, run=self.host.run, which=self.host.which,
            mounts=lambda: list(self.host.table), owner=os.getuid(),
            open_directory=lambda path: os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW))

    def image(self, parts, root=None):
        directory = (root or self.http / 'netboot').joinpath(*parts)
        directory.mkdir(parents=True, exist_ok=True)
        (directory / 'source.iso').write_bytes(b'iso fixture')
        (directory / 'source.iso').chmod(0o644)
        return directory

    def volume(self, parts):
        volume = self.root / 'volume'
        self.image(parts, volume / 'pxe-netboot-iso')
        for path, content in ((volume / iso_share.VOLUME_MARKER, 'pxe-iso-storage-v1\n'),
                              (self.http.joinpath('netboot', *parts, iso_share.RETAINED), f'{volume}\n')):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content)
            path.chmod(0o644)
        return volume

    def start(self, clients=('192.0.2.0/24',), images=(DEBIAN,)):
        output = StringIO()
        with redirect_stdout(output):
            self.share.start(list(clients), list(images))
        return output.getvalue()

    def isos(self):
        return sorted(path.name for path in (self.tree / 'template/iso').iterdir())

    def assert_nothing_shared(self):
        self.assertFalse(self.exports.exists())
        self.assertEqual(self.host.table, [(Path('/'), 'ext4')])
        for scope in self.host.zones.values():
            self.assertEqual(scope, {'public': [], 'dmz': []})
        self.assertFalse(any('PXE Tools' in rule for rule in self.host.ufw))
        if self.tree.exists():
            self.assertEqual((self.isos(), list((self.tree / 'sources').iterdir())), ([], []))

    def test_images_are_exported_read_only_to_the_listed_clients(self):
        self.image(DEBIAN)
        self.start(('192.0.2.0/24', '198.51.100.7'))

        self.assertEqual(self.isos(), ['debian-12.5.0-amd64.iso'])
        link = self.tree / 'template/iso/debian-12.5.0-amd64.iso'
        self.assertEqual(os.readlink(link), '../../sources/debian-12.5.0-amd64/source.iso')
        target = str(self.tree / 'sources/debian-12.5.0-amd64')
        self.assertIn(('mount', '-o', 'remount,bind,ro', target), self.host.commands)

        lines = self.exports.read_text().splitlines()
        self.assertEqual([line.split('"')[1] for line in lines], [str(self.tree), target])
        identifiers = set()
        for line in lines:
            clients = line.split('" ')[1].split()
            self.assertEqual([client.split('(')[0] for client in clients], ['192.0.2.0/24', '198.51.100.7'])
            for client in clients:
                options = client.split('(')[1].rstrip(')').split(',')
                self.assertLessEqual({'ro', 'all_squash', 'subtree_check'}, set(options))
                self.assertNotIn('rw', options)
                identifiers.add(next(option for option in options if option.startswith('fsid=')))
        self.assertEqual(len(identifiers), 2)
        # test_iso_share_nfs.py shows why: that option hides a bind mount of the same file system.
        self.assertNotIn('mountpoint', self.exports.read_text())
        for scope in self.host.zones.values():
            self.assertEqual(scope['public'], [RULE.format('192.0.2.0/24'), RULE.format('198.51.100.7')])
        self.assertIn("ufw allow from 198.51.100.7 to any port 2049 proto tcp comment 'PXE Tools NFS'", self.host.ufw)

    def test_a_stop_withdraws_everything_and_keeps_the_rest(self):
        image = self.image(DEBIAN)
        self.start()
        self.share.stop()
        self.assert_nothing_shared()
        self.assertEqual(len(self.host.ufw), 2)
        self.assertEqual((image / 'source.iso').read_bytes(), b'iso fixture')
        self.share.stop()

    def test_an_empty_list_shares_nothing(self):
        self.image(DEBIAN)
        self.start(clients=())
        self.assert_nothing_shared()
        self.start()
        self.start(clients=())
        self.assert_nothing_shared()

    def test_a_refresh_only_changes_what_changed(self):
        self.image(DEBIAN)
        self.start()
        self.image(UBUNTU)
        self.host.commands.clear()
        self.start(('198.51.100.7',), (DEBIAN, UBUNTU))
        self.assertEqual(self.isos(), ['debian-12.5.0-amd64.iso', 'ubuntu-24.04.3-arm64.iso'])
        for scope in self.host.zones.values():
            self.assertEqual(scope['public'], [RULE.format('198.51.100.7')])
        self.assertNotIn('192.0.2.0/24', self.exports.read_text() + ''.join(self.host.ufw))

        self.start(('198.51.100.7',), (UBUNTU,))
        self.assertEqual(self.isos(), ['ubuntu-24.04.3-arm64.iso'])
        self.assertNotIn('debian', self.exports.read_text())
        self.assertFalse((self.tree / 'sources/debian-12.5.0-amd64').exists())

    def test_a_mounted_image_is_kept_and_a_replaced_one_is_mounted_again(self):
        image = self.image(DEBIAN)
        self.start()
        target = self.tree / 'sources/debian-12.5.0-amd64'
        # The simulated mount shows its source, as the kernel does.
        target.rmdir()
        image.rename(target)
        self.http.joinpath('netboot/debian/12.5.0/amd64').symlink_to(target)
        self.share.open_directory = lambda path: os.open(path, os.O_RDONLY | os.O_DIRECTORY)
        self.host.commands.clear()
        self.start()
        self.assertFalse(any(command[0] in ('mount', 'umount') for command in self.host.commands))

        self.http.joinpath('netboot/debian/12.5.0/amd64').unlink()
        self.image(DEBIAN)
        self.start()
        self.assertIn(('umount', '--lazy', str(target)), self.host.commands)
        self.assertEqual([path for path, _ in self.host.table].count(target), 1)

    def test_an_iso_kept_on_a_volume_is_shared_from_it(self):
        self.volume(UBUNTU)
        self.assertIn('Image partagée : ubuntu-24.04.3-arm64.iso', self.start(images=(UBUNTU,)))

    def test_unusable_images_do_not_stop_the_others(self):
        self.image(DEBIAN)
        writable = ('debian', '11.9.0', 'amd64')
        (self.image(writable) / 'source.iso').chmod(0o666)
        absent = ('debian', '13.0.0', 'amd64')
        (self.http.joinpath('netboot', *absent)).mkdir(parents=True)
        volume = self.volume(UBUNTU)
        self.host.table.append((volume, 'nfs4'))
        output = self.start(images=(writable, absent, UBUNTU, DEBIAN))
        self.assertEqual(self.isos(), ['debian-12.5.0-amd64.iso'])
        self.assertIn('debian-11.9.0-amd64, fichier non protégé', output)
        self.assertIn('debian-13.0.0-amd64, son ISO n’est pas conservée', output)
        self.assertIn('ubuntu-24.04.3-arm64, volume réseau', output)

    def test_a_failure_withdraws_the_share(self):
        self.image(DEBIAN)
        for name in ('exportfs', 'firewall-cmd'):
            with self.subTest(command=name):
                self.start()
                failed = []

                def fail_once(command, name=name, failed=failed):
                    if command[0] == name and not failed:
                        failed.append(command)
                        return True
                    return False
                self.host.failing = fail_once
                with self.assertRaises(subprocess.CalledProcessError):
                    self.start(('198.51.100.7',))
                self.host.failing = None
                self.assert_nothing_shared()

    def test_a_host_without_firewall_or_nfs_server(self):
        self.host.tools = ('exportfs',)
        self.image(DEBIAN)
        self.start()
        self.assertFalse(any(command[0] in ('ufw', 'firewall-cmd') for command in self.host.commands))
        self.host.tools = ()
        self.share.stop()
        self.assertFalse(self.exports.exists())


class Settings(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(':memory:')
        self.addCleanup(self.db.close)
        self.db.executescript((ROOT / 'app/db/schema.sqlite.sql').read_text())

    def save(self, enabled, clients):
        self.db.execute('DELETE FROM settings')
        self.db.executemany('INSERT INTO settings(key,value) VALUES(?,?)',
                            [('iso_share_enabled', enabled), ('iso_share_clients', clients)])

    def test_only_an_explicit_choice_opens_the_share(self):
        self.assertEqual(iso_share.wanted(self.db), [])
        for enabled, clients, expected in (('off', '["192.0.2.1"]', []), ('on', '[]', []), ('on', '', []),
                                           ('on', '["192.0.2.0/24"]', ['192.0.2.0/24'])):
            self.save(enabled, clients)
            self.assertEqual(iso_share.wanted(self.db), expected)
        for clients in ('"192.0.2.1"', '["*"]', '["0.0.0.0/0"]', '["192.0.2.1(rw)"]', '["192.0.2.1/24"]', '[1]'):
            self.save('on', clients)
            with self.subTest(clients=clients), self.assertRaises(ValueError):
                iso_share.wanted(self.db)

    def test_only_original_downloaded_isos_are_offered(self):
        self.db.executemany(
            'INSERT INTO os_images(distro,version,version_full,arch,status,enabled) VALUES(?,?,?,?,?,?)',
            [('debian', '12', '12.5.0', 'amd64', 'downloaded', 1), ('ubuntu', '24.04', '24.04.3', 'arm64', 'downloaded', 1),
             ('proxmox', '9', '9.1', 'amd64', 'downloaded', 1), ('debian', '11', '11.9.0', 'amd64', 'failed', 1),
             ('debian', '10', '10.13.0', 'amd64', 'downloaded', 0), ('debian', '..', '..', 'amd64', 'downloaded', 1)])
        self.assertEqual(list(iso_share.images(self.db)), [DEBIAN, UBUNTU])

    def test_only_completed_imports_are_offered(self):
        self.db.executemany('INSERT INTO init_jobs(id,job_type,status) VALUES(?,?,?)',
                            [(1, iso_share.IMPORT_JOB, 'success'), (2, iso_share.IMPORT_JOB, 'failed'),
                             (3, iso_share.IMPORT_JOB, 'running')])
        self.db.executemany('INSERT INTO settings(key,value) VALUES(?,?)',
                            [(f'{iso_share.IMAGE_KEY}{i}', '{"name":"alpine.iso"}') for i in range(1, 4)])
        self.assertEqual(list(iso_share.images(self.db)), [('iso', '1', 'alpine')])

    def test_mount_points_are_decoded(self):
        text = ('22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n'
                '40 22 0:35 / /mnt/images\\040iso rw,relatime shared:9 master:2 - nfs4 192.0.2.5:/iso rw\n')
        self.assertEqual(iso_share.parse_mounts(text),
                         [(Path('/'), 'ext4'), (Path('/mnt/images iso'), 'nfs4')])


class ApplyJob(unittest.TestCase):
    """The job, with a systemctl that only records its calls."""

    def run_job(self, wanted, *, manager='systemd', exportfs=True, failing=''):
        with tempfile.TemporaryDirectory(prefix='pxe-iso-share-job-') as folder:
            work = Path(folder)
            tools = work / 'bin'
            tools.mkdir()
            script = work / 'bootstrap-apply-iso-share.sh'
            script.write_bytes((SCRIPTS / script.name).read_bytes())
            (work / 'iso-share.py').write_text(f'print({wanted!r})\n')
            stubs = {'systemctl': f'echo "$*" >> "{work}/calls"\n[ -z "{failing}" ] || [ "$1" != "{failing}" ]\n'
                                  'case "$1" in is-*) exit 1 ;; esac\n',
                     'journalctl': 'echo "ERREUR : motif du service"\n'}
            if exportfs:
                stubs['exportfs'] = ''
            for name, body in stubs.items():
                (tools / name).write_text('#!/bin/sh\nset -e\n' + body)
                (tools / name).chmod(0o755)
            for name in ('dirname', 'date'):
                (tools / name).symlink_to(next(Path(d) / name for d in ('/usr/bin', '/bin') if (Path(d) / name).exists()))
            (tools / 'python3').symlink_to(sys.executable)
            result = subprocess.run(['/bin/bash', str(script)], text=True, capture_output=True, timeout=30,
                                    env={'PATH': str(tools), 'PXE_SERVICE_MANAGER': manager})
            calls = work / 'calls'
            return result, calls.read_text().splitlines() if calls.exists() else []

    def test_the_service_follows_the_settings(self):
        result, calls = self.run_job('on')
        self.assertEqual((result.returncode, calls), (0, ['enable pxe-tools-nfs.service',
                                                          'reload-or-restart pxe-tools-nfs.service']), result.stderr)
        result, calls = self.run_job('off')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls[0], 'disable --now pxe-tools-nfs.service')

    def test_a_refusal_names_its_reason(self):
        result, _ = self.run_job('on', failing='reload-or-restart')
        self.assertEqual(result.returncode, 1)
        self.assertIn('ERREUR : motif du service', result.stdout)
        result, calls = self.run_job('on', exportfs=False)
        self.assertEqual((result.returncode, calls), (1, []))
        self.assertIn('nfs-kernel-server', result.stderr)

    def test_docker_has_no_share(self):
        self.assertEqual(self.run_job('on', manager='s6')[0].returncode, 1)
        result, calls = self.run_job('off', manager='s6')
        self.assertEqual((result.returncode, calls), (0, []))


if __name__ == '__main__':
    unittest.main()
