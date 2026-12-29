#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Enterprise Linux package: staged payload, setup hint and BIOS menu."""
from contextlib import redirect_stdout
import importlib.util
from io import StringIO
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, ROOT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class RpmPackage(unittest.TestCase):
    def test_payload_is_the_guided_one_without_the_apt_pieces(self):
        builder = load('rpm_builder', 'packaging/rpm/build-package.py')
        seen = {}

        def rpmbuild(command, **_):
            self.assertEqual(command[0], 'rpmbuild')
            spec = Path(command[-1]).read_text()
            payload = Path(re.search(r'^cp -a "(.+)/\." "%\{buildroot\}/"$', spec, re.M)[1])
            seen['spec'] = spec
            seen['environment'] = (payload / 'usr/lib/pxe-tools/native/default.env').read_text()
            seen['accounts'] = (payload / 'usr/lib/sysusers.d/pxe-tools.conf').read_text()
            seen['files'] = {path.relative_to(payload).as_posix() for path in payload.rglob('*')}
            built = Path(command[command.index('--define') + 1].split(' ', 1)[1]) / 'RPMS/x86_64'
            built.mkdir(parents=True)
            (built / 'fixture.rpm').write_bytes(b'rpm fixture')

        with tempfile.TemporaryDirectory(prefix='pxe-rpm-fixture-') as temporary:
            binary = Path(temporary) / 'server'
            binary.write_bytes(b'\x7fELF\x02\x01\x01' + bytes(11) + (62).to_bytes(2, 'little') + bytes(44))
            package = Path(temporary) / 'fixture.rpm'
            previous = os.umask(0o022)
            try:
                with patch.object(builder.native.source_inventory, 'tracked_files', return_value=set()), \
                        patch.object(builder.native.source_inventory, 'checked_file',
                                     side_effect=lambda root, path, tracked: path), \
                        patch.object(builder.native.source_inventory, 'source_commit', return_value='c' * 40), \
                        patch.object(builder.subprocess, 'run', side_effect=rpmbuild):
                    builder.native.build(package, '0.1.0~fixture', package_name='twt-deploy', rust_binary=binary,
                                         rust_guided=True, pack=builder.rpm_packer('0.1.0~fixture', 'amd64'))
            finally:
                os.umask(previous)
            self.assertEqual(package.read_bytes(), b'rpm fixture')

        spec = seen['spec']
        self.assertNotIn('@@', spec)
        self.assertIn('Version:        0.1.0~fixture\n', spec)
        self.assertIn('ExclusiveArch:  x86_64\n', spec)
        self.assertNotIn('wimtools', spec)
        # rpm expands macros in scriptlets: every percent of the embedded script is escaped.
        upgrade = spec.split("<<'PXE_UPGRADE_LIFECYCLE'\n", 1)[1].split('\nPXE_UPGRADE_LIFECYCLE\n', 1)[0]
        self.assertNotIn('%', upgrade.replace('%%', ''))
        self.assertEqual(upgrade.replace('%%', '%'),
                         (ROOT / 'packaging/native/upgrade-lifecycle.py').read_text())
        self.assertIn('PXE_PACKAGE_MANAGER=dnf\nPXE_PACKAGE_VERSION=0.1.0~fixture\n', seen['environment'])
        self.assertIn('PXE_SOURCE_COMMIT=' + 'c' * 40 + '\n', seen['environment'])
        self.assertNotIn('PXE_APT_', seen['environment'])
        self.assertIn('u pxe-tools-remote - "PXE Tools remote SSH" /nonexistent /usr/sbin/nologin\n',
                      seen['accounts'])
        uninstall = spec.split('\n%preun\n', 1)[1].split('\n%postun\n', 1)[0]
        self.assertLess(uninstall.index('systemctl stop "$unit"'),
                        uninstall.index('/usr/lib/pxe-tools/app/remote_hosts.py purge'))
        for name in builder.APT_ONLY:
            self.assertNotIn(name, seen['files'])
        self.assertNotIn('DEBIAN', seen['files'])
        listed = spec.split('\n%files\n', 1)[1].split()
        for name in ('usr/lib/sysusers.d/pxe-tools.conf', 'usr/lib/firewalld/services/pxe-tools.xml',
                     'usr/lib/firewalld/services/pxe-tools-nfs.xml', 'usr/lib/systemd/system/pxe-tools-nfs.service',
                     'usr/share/selinux/packages/targeted/pxe-tools.cil',
                     'usr/lib/systemd/system/pxe-tools-pxe-http.service'):
            self.assertIn(name, seen['files'])
            self.assertIn('/' + name, listed)


class FirewallHint(unittest.TestCase):
    def hint(self, ports, *, command='/usr/bin/firewall-cmd', status=1):
        cli = load('pxe_tools_cli', 'packaging/native/pxe-tools.py')
        output = StringIO()
        with patch.object(cli.shutil, 'which', return_value=command), redirect_stdout(output), \
                patch.object(cli.subprocess, 'run', return_value=subprocess.CompletedProcess([], status)):
            cli.firewall_hint(ports)
        return output.getvalue()

    def test_closed_firewall_names_the_commands_and_a_custom_port(self):
        text = self.hint({80, 8443})
        self.assertIn('--add-service=pxe-tools\n', text)
        self.assertIn('--add-port=8443/tcp\n', text)
        self.assertNotIn('--add-port=80/tcp', text)

    def test_silent_when_open_stopped_or_absent(self):
        self.assertEqual(self.hint({80, 443}, status=0), '')
        self.assertEqual(self.hint({80, 443}, status=252), '')
        self.assertEqual(self.hint({80, 443}, command=None), '')


@unittest.skipUnless(importlib.util.find_spec('jinja2'), 'jinja2 is not installed')
class BiosIpxeEntry(unittest.TestCase):
    def test_hidden_on_an_rpm_host_without_the_bios_ipxe(self):
        with tempfile.TemporaryDirectory() as temporary:
            database = Path(temporary) / 'db.sqlite'
            connection = sqlite3.connect(database)
            connection.execute('CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT)')
            connection.execute("INSERT INTO settings VALUES ('ipxe_enabled', 'on')")
            connection.commit()
            connection.close()
            tftp = Path(temporary) / 'tftp'
            tftp.mkdir()
            for manager, shipped, expected in (('', False, True), ('dnf', False, False), ('dnf', True, True)):
                if shipped:
                    (tftp / 'ipxe.lkrn').write_bytes(b'ipxe fixture')
                output = Path(temporary) / 'menu'
                environment = dict(os.environ, PXE_DB_DRIVER='sqlite', PXE_DB_PATH=str(database),
                                   PXE_PACKAGE_MANAGER=manager, TFTP_ROOT=str(tftp),
                                   PYTHONDONTWRITEBYTECODE='1')
                subprocess.run([sys.executable, ROOT / 'docker/worker/scripts/render_template.py',
                                ROOT / 'docker/worker/templates/pxelinux-default.j2', output],
                               env=environment, check=True, stdout=subprocess.DEVNULL)
                with self.subTest(manager=manager, shipped=shipped):
                    self.assertEqual('KERNEL ipxe.lkrn' in output.read_text(), expected)


if __name__ == '__main__':
    unittest.main()
