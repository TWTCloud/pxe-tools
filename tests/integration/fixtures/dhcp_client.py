#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""DHCPv4 client used only on an isolated veth in the packaged-service test."""

import argparse
import fcntl
import ipaddress
import secrets
import socket
import struct
import time


ZERO = b'\x00' * 4
COOKIE = b'\x63\x82\x53\x63'
BOOTP = struct.Struct('!4BI2H4s4s4s4s16s64s128s')
IPV4 = struct.Struct('!BBHHHBBH4s4s')
UDP = struct.Struct('!HHHH')
IP_PROTOCOL = 0x0800


def option(code, value):
    return bytes((code, len(value))) + value


def reply_options(data):
    cursor = BOOTP.size + len(COOKIE)
    if data[BOOTP.size:cursor] != COOKIE:
        return {}
    found = {}
    while cursor < len(data):
        key = data[cursor]
        cursor += 1
        if key == 255:
            break
        if key == 0:
            continue
        length = data[cursor]
        cursor += 1
        found[key] = data[cursor:cursor + length]
        cursor += length
    return found


def ethernet_frame(mac, payload):
    datagram = UDP.pack(68, 67, UDP.size + len(payload), 0) + payload
    header = IPV4.pack(0x45, 0, IPV4.size + len(datagram), 0, 0, 64, 17, 0, ZERO, b'\xff' * 4)
    checksum = sum(struct.unpack('!10H', header))
    while checksum > 0xffff:
        checksum = (checksum & 0xffff) + (checksum >> 16)
    header = header[:10] + struct.pack('!H', checksum ^ 0xffff) + header[12:]
    return b'\xff' * 6 + mac + struct.pack('!H', IP_PROTOCOL) + header + datagram


def dhcp_datagram(frame):
    if len(frame) < 14 + IPV4.size + UDP.size or frame[12:14] != b'\x08\x00':
        return None
    ip = IPV4.unpack_from(frame, 14)
    header_size = (ip[0] & 15) * 4
    if ip[0] >> 4 != 4 or header_size < IPV4.size or ip[6] != 17:
        return None
    start = 14 + header_size
    if len(frame) < start + UDP.size:
        return None
    source, destination, length, _ = UDP.unpack_from(frame, start)
    if (source, destination) != (67, 68):
        return None
    return frame[start + UDP.size:start + length], socket.inet_ntoa(ip[-2])


def interface_mac(name):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as control:
        interface = struct.pack('16s24x', name.encode())
        # SIOCGIFHWADDR uses the current network namespace.
        return fcntl.ioctl(control.fileno(), 0x8927, interface)[18:24]


def pxe_options(arch):
    vendor = f'PXEClient:Arch:{arch:05d}:UNDI:003016'.encode('ascii')
    return option(60, vendor) + option(93, struct.pack('!H', arch))


def negotiate(args):
    mac = interface_mac(args.interface)
    xid = secrets.randbits(32)
    header = BOOTP.pack(1, 1, len(mac), 0, xid, 0, 0x8000, ZERO, ZERO, ZERO, ZERO, mac, b'', b'')
    common = option(61, bytes((args.client_id,)) + mac) + option(55, bytes((1, 3, 6, 66, 67)))
    if args.arch is not None:
        common += pxe_options(args.arch)
    # Firmware can receive the offer before Linux has installed an IPv4
    # address and its broadcast route on this interface.
    with socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.htons(IP_PROTOCOL)) as client:
        client.bind((args.interface, 0))

        def exchange(request, response, requested=b''):
            packet = header + COOKIE + option(53, bytes((request,))) + common + requested + b'\xff'
            client.sendall(ethernet_frame(mac, packet.ljust(300, b'\x00')))
            deadline = time.monotonic() + 6
            while time.monotonic() < deadline:
                client.settimeout(max(0.01, deadline - time.monotonic()))
                try:
                    frame = client.recv(4096)
                except TimeoutError:
                    return None
                datagram = dhcp_datagram(frame)
                if datagram is None:
                    continue
                data, host = datagram
                if len(data) < BOOTP.size + len(COOKIE):
                    continue
                bootp = BOOTP.unpack_from(data)
                options = reply_options(data)
                if bootp[0] == 2 and bootp[4] == xid and options.get(53) == bytes((response,)):
                    assert host == args.server, host
                    assert options.get(54) == socket.inet_aton(args.server), options
                    return bootp, options
            return None

        def check_loader(bootp, options):
            # shim only reads the BOOTP field, even though firmware requests and accepts option 67.
            assert 67 not in options, options
            filename = bootp[-1].split(b'\x00', 1)[0].decode('ascii')
            assert filename == args.bootfile, filename
            if args.bootfile:
                assert bootp[9] == socket.inet_aton(args.server), bootp

        offer = exchange(1, 2)
        if args.no_offer:
            assert offer is None, 'DHCP offered a lease outside the selected interface'
            return
        assert offer is not None, f'No DHCP offer on {args.interface}, architecture {args.arch}'
        bootp, options = offer
        check_loader(bootp, options)
        offered = ipaddress.IPv4Address(bootp[8])
        request = option(50, offered.packed) + option(54, options[54])
        ack = exchange(3, 5, request)
        assert ack is not None, 'No DHCP acknowledgement'
        bootp, options = ack
        assert ipaddress.IPv4Address(bootp[8]) == offered
        assert ipaddress.IPv4Address(args.first) <= offered <= ipaddress.IPv4Address(args.last), offered
        assert options.get(3) == socket.inet_aton(args.gateway), options
        assert options.get(6) == socket.inet_aton(args.dns), options
        check_loader(bootp, options)
        print(offered)


def probe_proxy(args):
    mac = interface_mac(args.interface)
    lease = ipaddress.IPv4Interface(args.lease)
    proxy = ipaddress.IPv4Address(args.proxy)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
        client.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, args.interface.encode() + b'\x00')
        client.bind(('', 68))

        def exchange(request, response, destination, address=ZERO, flags=0):
            xid = secrets.randbits(32)
            header = BOOTP.pack(1, 1, len(mac), 0, xid, 0, flags, address, ZERO, ZERO, ZERO, mac, b'', b'')
            packet = header + COOKIE + option(53, bytes((request,))) + pxe_options(args.arch) + b'\xff'
            client.sendto(packet.ljust(300, b'\x00'), destination)
            deadline = time.monotonic() + 6
            while time.monotonic() < deadline:
                client.settimeout(max(0.01, deadline - time.monotonic()))
                try:
                    data, (host, _) = client.recvfrom(4096)
                except TimeoutError:
                    break
                if host != str(proxy) or len(data) < BOOTP.size + len(COOKIE):
                    continue
                bootp = BOOTP.unpack_from(data)
                if bootp[0] == 2 and bootp[4] == xid:
                    options = reply_options(data)
                    assert options.get(53) == bytes((response,)), options
                    assert bootp[8] == ZERO, 'ProxyDHCP offered a lease'
                    assert bootp[9] == proxy.packed, bootp
                    return bootp
            raise RuntimeError(f'No ProxyDHCP reply from {proxy} on UDP {destination[1]}')

        exchange(1, 2, (str(lease.network.broadcast_address), 67), flags=0x8000)
        reply = exchange(3, 5, (str(proxy), 4011), address=lease.ip.packed)
        filename = reply[-1].split(b'\x00', 1)[0].decode('ascii')
        assert filename == args.bootfile, filename
        print(filename)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('interface')
    parser.add_argument('--server', default='192.0.2.1')
    parser.add_argument('--first', default='192.0.2.100')
    parser.add_argument('--last', default='192.0.2.120')
    parser.add_argument('--gateway', default='192.0.2.254')
    parser.add_argument('--dns', default='192.0.2.253')
    parser.add_argument('--arch', type=int)
    parser.add_argument('--client-id', type=int, default=1)
    parser.add_argument('--bootfile', default='')
    parser.add_argument('--no-offer', action='store_true')
    parser.add_argument('--proxy', help='Probe PXE boot parameters from this DHCP proxy')
    parser.add_argument('--lease', help='Installed IPv4 address and prefix from the independent DHCP server')
    args = parser.parse_args()
    if args.proxy:
        if not (args.lease and args.arch is not None and args.bootfile):
            parser.error('--proxy requires --lease, --arch and --bootfile')
        probe_proxy(args)
    else:
        negotiate(args)
