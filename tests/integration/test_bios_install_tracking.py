#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Follow a network installation through the real server: BIOS steps once and in order, UEFI unchanged.

The PC is played over a Unix socket on a disposable SQLite database: no network, disk or PXE server.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
from pathlib import Path
import re
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / 'server/target/debug/pxe-tools-server'
A, B, SECOND_CARD = '02:00:00:00:00:0a', '02:00:00:00:00:0b', '02:00:00:00:00:0c'
IP_A, IP_B, OUTSIDE = '192.0.2.10', '192.0.2.11', '198.51.100.9'
MACHINES = {A: 1, B: 2}
TOKENS = {A: 'a' * 64, B: 'b' * 64}
DHCP, MENU, REBOOT, FIRST_BOOT = ('dhcp_request_install', 'grub_config_served_install',
                                  'install_reboot_done', 'os_first_boot')


class UnixConnection(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__('localhost', timeout=20)
        self.path = path

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(20)
        self.sock.connect(self.path)


class Server:
    """A fresh server with PCs A and B; the listed ones wait for a Debian installation."""

    def __init__(self, kind='install_only', waiting=(A,)):
        # A Unix socket path is short: the macOS temporary directory would not fit.
        self.directory = tempfile.TemporaryDirectory(prefix='pxe-bios-', dir='/tmp')
        self.database = f'{self.directory.name}/db.sqlite'
        self.socket = f'{self.directory.name}/http.sock'
        self.actions = {}
        with sqlite3.connect(self.database) as db:
            db.executescript((ROOT / 'app/db/schema.sqlite.sql').read_text())
            db.execute("INSERT INTO settings(key,value) VALUES('pxe_ip','192.0.2.1'),('pxe_subnet','192.0.2.0/24')")
            for mac, machine in MACHINES.items():
                db.execute("INSERT INTO machines(id,mac,hostname,status,local_boot_source) VALUES(?,?,?,'configured','none')",
                           (machine, mac, f'pc-{machine}'))
        db.close()
        for mac in waiting:
            self.prepare(mac, kind)

    def __enter__(self):
        self.log = open(f'{self.directory.name}/log', 'w+')
        self.process = subprocess.Popen([str(BINARY), self.database, self.socket], stdout=self.log, stderr=self.log)
        deadline = time.monotonic() + 20
        while True:
            try:
                self.request('GET', '/pxe/bios.cfg', OUTSIDE)
                return self
            except OSError:
                if self.process.poll() is not None or time.monotonic() > deadline:
                    self.__exit__()
                    raise
                time.sleep(.02)

    def __exit__(self, *_):
        self.process.kill()
        self.process.wait()
        self.log.close()
        self.directory.cleanup()

    def sql(self, query, *values):
        db = sqlite3.connect(self.database, timeout=10)
        try:
            with db:
                return db.execute(query, values).fetchall()
        finally:
            db.close()

    def prepare(self, mac, kind):
        machine = MACHINES[mac]
        self.sql("INSERT INTO actions(machine_id,type,status,token) VALUES(?,?,'pending',?)", machine, kind, TOKENS[mac])
        action, = self.sql('SELECT max(id) FROM actions')[0]
        plan = {'_pending_action_id': action, 'distro': 'debian', 'codename': 'trixie', 'version_full': '13.4.0',
                'system_disk_path': '/dev/sda',
                'system_disk_identity': {'kind': 'serial', 'value': f'DEMO-{machine}', 'status': 'valid'}}
        self.sql('UPDATE machines SET install_config_json=? WHERE id=?', json.dumps(plan), machine)
        if kind == 'reinstall':
            self.sql("UPDATE actions SET status='running' WHERE id=?", action)
            self.sql("INSERT INTO machine_events(machine_id,level,message,checkpoint,action_id) "
                     "VALUES(?,'info','checkpoint:wipe_reboot_signaled','wipe_reboot_signaled',?)", machine, action)
        self.actions[mac] = action

    def inventory(self, mac, inventory):
        self.sql('UPDATE machines SET inventory_json=? WHERE id=?', json.dumps(inventory), MACHINES[mac])

    # What a PC and dnsmasq send.
    def request(self, method, path, ip, token=None):
        headers = {'X-Pxe-Client-Ip': ip}
        if token:
            headers['Authorization'] = f'Bearer {token}'
        connection = UnixConnection(self.socket)
        try:
            connection.request(method, path, headers=headers)
            response = connection.getresponse()
            return response.status, response.read().decode()
        finally:
            connection.close()

    def bios_menu(self, mac=A, ip=IP_A):
        return self.request('GET', f'/pxe/bios.cfg?mac={mac}', ip)

    def select(self, menu, ip=IP_A):
        return self.request('GET', re.search(r'CONFIG http://[^/]+(/pxe/bios\.cfg\?\S*boot_id=\S+)', menu)[1], ip)

    def boot_installer(self, mac=A, ip=IP_A):
        status, installer = self.select(self.bios_menu(mac, ip)[1], ip)
        assert status == 200 and 'preseed.cfg' in installer, (status, installer)

    def boot_grub(self, entry):
        menu = self.request('GET', f'/pxe/grub.cfg?mac={A}&arch=amd64', IP_A)[1]
        selected = re.search(rf'(/api/boot-selected\?boot_id=\d+&token=[0-9a-f]+&menu={entry})', menu)
        assert selected, menu
        assert self.request('GET', selected[1], IP_A)[0] == 200

    def dhcp_lease(self, mac=A, ip=IP_A):
        self.request('POST', f'/api/internal/dhcp-event?mac={mac}&ip={ip}', '127.0.0.1')

    def dhcp_proxy(self, mac=A):
        self.request('POST', f'/api/internal/dnsmasq-event?type=dhcp_proxy&mac={mac}&ip=', '127.0.0.1')

    def tftp(self, file='lpxelinux.0', ip=IP_A):
        self.request('POST', f'/api/internal/dnsmasq-event?type=tftp_serve&ip={ip}&file={file}', '127.0.0.1')

    def start_install(self):
        status, body = self.request('GET', f'/api/install-start?mac={A}', '127.0.0.1')
        assert status == 200, (status, body)

    def end_install(self, result='success'):
        status, body = self.request('POST', f'/api/install-end?mac={A}&status={result}', IP_A, TOKENS[A])
        assert status == 200, (status, body)
        if result == 'success':
            # The first boot is still expected: the operation stays open.
            self.sql("UPDATE actions SET status='running' WHERE id=?", self.actions[A])

    def install(self, result='success'):
        self.start_install()
        self.end_install(result)

    def first_boot(self):
        return self.request('POST', f'/api/internal/checkpoint?mac={A}&code={FIRST_BOOT}&ack=1', IP_A, TOKENS[A])

    def wait(self, seconds):
        self.sql('UPDATE machine_events SET created_at=datetime(created_at,?)', f'-{seconds} seconds')

    # What was recorded.
    def events(self):
        return self.sql(f'SELECT machine_id,action_id,checkpoint FROM machine_events '
                        f"WHERE checkpoint IN ('{DHCP}','{MENU}','{REBOOT}','{FIRST_BOOT}') "
                        "OR checkpoint LIKE '%_wipe' ORDER BY id")

    def steps(self, mac=A):
        """Every step of the installation; one recorded for anything else is a failure."""
        owner = (MACHINES[mac], self.actions[mac])
        others = [event for event in self.events() if event[:2] not in
                  [(MACHINES[item], action) for item, action in self.actions.items()]]
        assert not others, others
        return [step for *event, step in self.events() if tuple(event) == owner]


class BiosTracking(unittest.TestCase):
    def test_the_menu_alone_proves_the_connection_and_the_preparation(self):
        for kind in ('install_only', 'reinstall'):
            with self.subTest(kind), Server(kind) as server:
                server.boot_installer()
                self.assertEqual(server.steps(), [DHCP, MENU])

    def test_dnsmasq_events_before_the_menu_are_not_repeated(self):
        for event in (Server.dhcp_proxy, Server.dhcp_lease):
            with self.subTest(event.__name__), Server() as server:
                event(server)
                server.tftp()
                server.wait(20)
                server.boot_installer()
                self.assertEqual(server.steps(), [DHCP, MENU])

    def test_an_interrupted_menu_and_a_replayed_selection_count_once(self):
        with Server() as server:
            server.bios_menu()
            server.wait(40)
            menu = server.bios_menu()[1]
            self.assertIn('preseed.cfg', server.select(menu)[1])
            server.select(menu)
            server.bios_menu()
            self.assertEqual(server.steps(), [DHCP, MENU])

    def test_a_menu_that_is_not_followed_leaves_the_operation_cancellable(self):
        with Server() as server:
            server.bios_menu()
            self.assertEqual(server.sql('SELECT a.status,m.status FROM actions a JOIN machines m ON m.id=a.machine_id'),
                             [('pending', 'configured')])

    def test_the_address_stays_readable_by_the_power_commands(self):
        with Server() as server:
            server.boot_installer()
            (level, message), = server.sql('SELECT level,message FROM machine_events WHERE checkpoint=?', DHCP)
            self.assertEqual(level, 'info')
            self.assertEqual(json.loads(message[message.index('{'):])['dhcp_ip'], IP_A)

    def test_a_refused_request_records_nothing(self):
        with Server() as server:
            self.assertEqual(server.bios_menu(ip=OUTSIDE)[0], 403)
            self.assertEqual(server.request('GET', f'/pxe/bios.cfg?mac={A}&boot_id=1&token={"0" * 32}', IP_A)[0], 404)
            self.assertNotIn('LABEL install', server.bios_menu(B, IP_B)[1])
            server.sql("UPDATE machines SET install_config_json=json_remove(install_config_json,'$.system_disk_identity') WHERE id=1")
            self.assertNotIn('LABEL install', server.bios_menu()[1])
            self.assertEqual(server.events(), [])
        with Server() as server:
            for mac in (A, B):
                server.inventory(mac, {'interfaces': [{'mac': SECOND_CARD}]})
            self.assertNotIn('LABEL install', server.bios_menu(SECOND_CARD)[1])
            self.assertEqual(server.events(), [])
        with Server() as server:
            menu = server.bios_menu()[1]
            self.assertEqual(server.select(menu, ip=IP_B)[0], 404)
            self.assertEqual(server.steps(), [DHCP])

    def test_the_network_boot_after_the_installation_is_the_reboot(self):
        # The worker then replaces the menu read over TFTP: PXELINUX no longer asks for bios.cfg.
        for name, boot in (('bios.cfg', lambda server: self.assertIn('LOCALBOOT 0', server.bios_menu()[1])),
                           ('TFTP menu', lambda server: server.tftp('01-02-00-00-00-00-0a'))):
            with self.subTest(name), Server() as server:
                server.boot_installer()
                server.tftp('01-02-00-00-00-00-0a')
                server.wait(600)
                server.install()
                server.tftp('01-02-00-00-00-00-0b')
                self.assertEqual(server.steps(), [DHCP, MENU])
                for _ in range(2):
                    boot(server)
                    self.assertEqual(server.steps(), [DHCP, MENU, REBOOT])
                server.first_boot()
                self.assertEqual(server.steps(), [DHCP, MENU, REBOOT, FIRST_BOOT])

    def test_a_first_boot_from_the_disk_proves_the_reboot(self):
        with Server() as server:
            server.boot_installer()
            server.wait(600)
            server.install()
            for _ in range(2):
                self.assertEqual(server.first_boot(), (200, 'accepted\n'))
                self.assertEqual(server.steps(), [DHCP, MENU, REBOOT, FIRST_BOOT])

    def test_an_unfinished_or_failed_installation_has_not_rebooted(self):
        for result in (None, 'failed'):
            with self.subTest(result), Server() as server:
                server.sql("UPDATE machines SET local_boot_source='pxe' WHERE id=1")
                server.boot_installer()
                server.start_install()
                if result:
                    server.end_install(result)
                server.bios_menu()
                server.tftp('01-02-00-00-00-00-0a')
                self.assertEqual(server.steps(), [DHCP, MENU])

    def test_a_fast_installation_with_dnsmasq_keeps_one_step_of_each(self):
        for event in (Server.dhcp_proxy, Server.dhcp_lease):
            with self.subTest(event.__name__), Server() as server:
                event(server)
                server.tftp()
                server.boot_installer()
                event(server)
                server.wait(120)
                server.install()
                event(server)
                server.tftp()
                server.bios_menu()
                event(server)
                server.first_boot()
                self.assertEqual(server.steps(), [DHCP, MENU, REBOOT, FIRST_BOOT])

    def test_a_closed_operation_receives_nothing_more(self):
        with Server() as server:
            server.boot_installer()
            server.wait(600)
            server.install()
            server.sql("UPDATE actions SET status='success'")
            server.bios_menu()
            server.dhcp_lease()
            server.tftp()
            server.tftp('01-02-00-00-00-00-0a')
            self.assertEqual(server.steps(), [DHCP, MENU])

    def test_a_known_second_card_reports_to_its_own_device(self):
        with Server(waiting=(B, A)) as server:
            server.inventory(A, {'interfaces': [{'mac': SECOND_CARD}]})
            server.boot_installer(SECOND_CARD)
            self.assertEqual(server.steps(A), [DHCP, MENU])
            self.assertEqual(server.steps(B), [])

    def test_two_devices_booting_together_do_not_mix(self):
        with Server(waiting=(A, B)) as server, ThreadPoolExecutor(12) as pool:
            clients = [(A, IP_A), (B, IP_B)] * 6
            menus = list(pool.map(lambda client: server.bios_menu(*client)[1], clients))
            list(pool.map(lambda pair: server.select(pair[0], pair[1][1]), zip(menus, clients)))
            for mac in (A, B):
                self.assertEqual(server.steps(mac), [DHCP, MENU])


class UefiTracking(unittest.TestCase):
    def test_steps_do_not_depend_on_what_the_inventory_says(self):
        # GRUB asks for an address again: the repeated step has always been recorded.
        for inventory in (None, {'inventory': {'boot_mode': 'UEFI'}}, {'inventory': {'boot_mode': 'BIOS'}}):
            with self.subTest(inventory), Server() as server:
                if inventory:
                    server.inventory(A, inventory)
                server.dhcp_lease()
                server.dhcp_lease()
                server.boot_grub('install')
                server.dhcp_lease()
                self.assertEqual(server.steps(), [DHCP, DHCP, MENU, DHCP])
                server.wait(600)
                server.install()
                server.dhcp_lease()
                server.boot_grub('local')
                server.first_boot()
                self.assertEqual(server.steps(), [DHCP, DHCP, MENU, DHCP, DHCP, REBOOT, FIRST_BOOT])

    def test_a_first_boot_from_the_disk_adds_no_reboot(self):
        with Server() as server:
            server.boot_grub('install')
            server.wait(600)
            server.install()
            server.first_boot()
            self.assertEqual(server.steps(), [MENU, FIRST_BOOT])

    def test_a_card_shared_by_two_devices_still_reports_its_address(self):
        with Server() as server:
            server.inventory(B, {'interfaces': [{'mac': A}]})
            server.dhcp_lease()
            server.dhcp_lease()
            self.assertEqual(server.steps(), [DHCP, DHCP])


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', type=Path, default=BINARY)
    arguments, remaining = parser.parse_known_args()
    BINARY = arguments.binary.resolve()
    unittest.main(argv=[sys.argv[0], *remaining])
