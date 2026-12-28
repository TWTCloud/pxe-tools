#!/usr/bin/env python3
"""A card keeps its address when its client identifier changes, with a real dnsmasq.

Needs root in a private network and mount namespace with a tmpfs on /run. The client
runs in a second namespace and talks as a DHCP relay, so no broadcast is needed.
"""

import importlib.util
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time

SCRIPTS = Path(__file__).resolve().parents[2] / 'docker/worker/scripts'
SERVER = '192.0.2.1'
RELAY = '192.0.2.2'
MAC = bytes.fromhex('020000000001')
# What an initramfs sends, then what systemd-networkd sends for the same card.
FIRST = b'\x01' + MAC
SECOND = b'\xff\x00\x00\x00\x01\x00\x02\x00\x00\xab\x11' + bytes(8)


def server_directives():
    """The dnsmasq lines TWT Deploy generates for its integrated DHCP server."""
    sys.path.insert(0, str(SCRIPTS))
    spec = importlib.util.spec_from_file_location('boot_network_files', SCRIPTS / 'boot-network-files.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    captured = []
    module.read_hosts = lambda path: b''
    module.render_dnsmasq = lambda networks, tftp, log, mode, extra: captured.extend(extra)
    module.dhcp_server({
        'network': {'interface': 'pxe0', 'subnet': '192.0.2.0/24', 'address': SERVER},
        'config': {'first': '192.0.2.100', 'last': '192.0.2.150', 'gateway': '', 'dns': [SERVER]},
        'reservations': [],
    }, '/srv/tftp', '/run/dnsmasq.log')
    return captured


def exchange(identifier):
    """DISCOVER then REQUEST, and the address the server acknowledges."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.bind((RELAY, 67))
        client.settimeout(1)

        def ask(kind, options=b''):
            packet = (struct.pack('!BBBBIHH4s4s4s4s', 1, 1, 6, 1, 0x1234, 0, 0, bytes(4), bytes(4),
                                  bytes(4), socket.inet_aton(RELAY))
                      + MAC.ljust(16, b'\0') + bytes(192) + bytes((99, 130, 83, 99, 53, 1, kind))
                      + bytes((61, len(identifier))) + identifier + options + b'\xff')
            for _ in range(5):
                client.sendto(packet, (SERVER, 67))
                try:
                    return client.recv(2048)
                except (socket.timeout, ConnectionRefusedError):
                    time.sleep(0.2)
            raise AssertionError('no DHCP reply')

        offered = ask(1)[16:20]
        acknowledged = ask(3, bytes((50, 4)) + offered + bytes((54, 4)) + socket.inet_aton(SERVER))
        return socket.inet_ntoa(acknowledged[16:20])


def addresses(directives):
    with tempfile.TemporaryDirectory(dir='/run') as folder:
        config = Path(folder, 'dnsmasq.conf')
        kept = [line for line in directives
                if line.startswith(('dhcp-authoritative', 'dhcp-ignore-clid', 'dhcp-range'))]
        config.write_text('\n'.join(['port=0', 'interface=pxe0', 'bind-interfaces', 'user=root',
                                     f'dhcp-leasefile={folder}/leases', *kept]) + '\n')
        server = subprocess.Popen(['dnsmasq', '--keep-in-foreground', f'--conf-file={config}'])
        try:
            return [subprocess.check_output(
                ['ip', 'netns', 'exec', 'client', sys.executable, '-B', __file__, identifier.hex()],
                text=True, timeout=30).strip() for identifier in (FIRST, SECOND)]
        finally:
            server.terminate()
            server.wait(timeout=10)


def ip(*arguments):
    subprocess.run(['ip', *arguments], check=True)


def main():
    ip('netns', 'add', 'client')
    ip('link', 'add', 'pxe0', 'type', 'veth', 'peer', 'name', 'pxe1', 'netns', 'client')
    ip('addr', 'add', f'{SERVER}/24', 'dev', 'pxe0')
    ip('link', 'set', 'pxe0', 'up')
    ip('-n', 'client', 'addr', 'add', f'{RELAY}/24', 'dev', 'pxe1')
    ip('-n', 'client', 'link', 'set', 'pxe1', 'up')

    directives = server_directives()
    # Without the directive the bench must see the defect, or it proves nothing.
    first, second = addresses([line for line in directives if line != 'dhcp-ignore-clid'])
    assert first != second, f'the bench does not reproduce the second lease: {first}'
    first, second = addresses(directives)
    assert first == second, f'the card changed address: {first} then {second}'
    print(f'DHCP client identifier ignored: {first} kept')


if __name__ == '__main__':
    if len(sys.argv) > 1:
        print(exchange(bytes.fromhex(sys.argv[1])))
    else:
        main()
