#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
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


def negotiate(args):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as control:
        interface = struct.pack('16s24x', args.interface.encode())
        # SIOCGIFHWADDR uses the current network namespace.
        mac = fcntl.ioctl(control.fileno(), 0x8927, interface)[18:24]
    xid = secrets.randbits(32)
    header = BOOTP.pack(1, 1, len(mac), 0, xid, 0, 0x8000, ZERO, ZERO, ZERO, ZERO, mac, b'', b'')
    common = option(61, bytes((args.client_id,)) + mac) + option(55, bytes((1, 3, 6, 66, 67)))
    if args.arch is not None:
        common += option(60, f'PXEClient:Arch:{args.arch:05d}:UNDI:003016'.encode('ascii'))
        common += option(93, struct.pack('!H', args.arch))
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, args.interface.encode() + b'\x00')
        client.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
        client.bind(('0.0.0.0', 68))

        def exchange(request, response, requested=b''):
            packet = header + COOKIE + option(53, bytes((request,))) + common + requested + b'\xff'
            client.sendto(packet.ljust(300, b'\x00'), ('255.255.255.255', 67))
            deadline = time.monotonic() + 6
            while time.monotonic() < deadline:
                client.settimeout(max(0.01, deadline - time.monotonic()))
                try:
                    data, (host, _) = client.recvfrom(4096)
                except TimeoutError:
                    return None
                if len(data) < BOOTP.size + len(COOKIE):
                    continue
                bootp = BOOTP.unpack_from(data)
                options = reply_options(data)
                if bootp[0] == 2 and bootp[4] == xid and options.get(53) == bytes((response,)):
                    assert host == args.server, host
                    assert options.get(54) == socket.inet_aton(args.server), options
                    return bootp, options
            return None

        offer = exchange(1, 2)
        if args.no_offer:
            assert offer is None, 'DHCP offered a lease outside the selected interface'
            return
        assert offer is not None, 'No DHCP offer'
        bootp, options = offer
        offered = ipaddress.IPv4Address(bootp[8])
        request = option(50, offered.packed) + option(54, options[54])
        ack = exchange(3, 5, request)
        assert ack is not None, 'No DHCP acknowledgement'
        bootp, options = ack
        assert ipaddress.IPv4Address(bootp[8]) == offered
        assert ipaddress.IPv4Address(args.first) <= offered <= ipaddress.IPv4Address(args.last), offered
        assert options.get(3) == socket.inet_aton(args.gateway), options
        assert options.get(6) == socket.inet_aton(args.dns), options
        filename = options.get(67, bootp[-1]).strip(b'\x00').decode('ascii')
        assert filename == args.bootfile, filename
        if args.bootfile:
            assert bootp[9] == socket.inet_aton(args.server), bootp
        print(offered)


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
    negotiate(parser.parse_args())
