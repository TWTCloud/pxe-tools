#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Extract distribution SBAT matching the installed GRUB modules."""
from __future__ import annotations

import argparse
import csv
from pathlib import Path
import platform
import struct
import subprocess
import sys

SIGNED_GRUB = Path('/usr/lib/grub/x86_64-efi-signed/grubnetx64.efi.signed')
BASE_HELPER = Path(__file__).resolve().with_name('host-base.sh')
NX_COMPAT = 0x0100


def grub_distribution(os_release):
    # Derivatives use the package base's SBAT vendor. Keep the same bounded
    # classification as native bootstrap, rather than accepting ID_LIKE alone.
    base = subprocess.check_output(
        ['/bin/sh', '-c', '. "$1"; pxe_tools_detect_base', 'sbat', str(BASE_HELPER)],
        env=os_release, text=True).strip()
    return base.partition(':')[0]


def matching_sbat(rows, distro, module_version):
    vendor = {'debian': 'grub.debian', 'ubuntu': 'grub.ubuntu'}.get(distro)
    return vendor is not None and any(
        len(row) >= 5 and row[0] == vendor and row[4] == module_version for row in rows)


def pe_header(data):
    if not 64 <= len(data) <= 16 * 1024 * 1024 or data[:2] != b'MZ':
        raise ValueError('invalid GRUB EFI image')
    pe = struct.unpack_from('<I', data, 0x3c)[0]
    if pe + 24 > len(data) or data[pe:pe + 4] != b'PE\0\0':
        raise ValueError('invalid PE header')
    return pe


def dll_characteristics_offset(data):
    pe = pe_header(data)
    size = struct.unpack_from('<H', data, pe + 20)[0]
    optional = pe + 24
    if size < 72 or optional + size > len(data) or struct.unpack_from('<H', data, optional)[0] != 0x20b:
        raise ValueError('invalid PE32+ optional header')
    return optional + 70


def match_nx_compat(unsigned_efi, signed_efi):
    image = bytearray(unsigned_efi.read_bytes())
    reference = signed_efi.read_bytes()
    offset = dll_characteristics_offset(image)
    flags = struct.unpack_from('<H', image, offset)[0]
    ref_flags = struct.unpack_from('<H', reference, dll_characteristics_offset(reference))[0]
    # The assembler can advertise NX support that the modules do not have.
    adjusted = (flags & ~NX_COMPAT) | (ref_flags & NX_COMPAT)
    if adjusted != flags:
        struct.pack_into('<H', image, offset, adjusted)
        unsigned_efi.write_bytes(image)


def main(signed_efi: Path | None = None, module_version: str | None = None) -> None:
    data = (signed_efi if signed_efi is not None else SIGNED_GRUB).read_bytes()
    pe = pe_header(data)
    count = struct.unpack_from('<H', data, pe + 6)[0]
    table = pe + 24 + struct.unpack_from('<H', data, pe + 20)[0]
    if count > 96 or table + 40 * count > len(data):
        raise ValueError('invalid PE section table')
    matches = []
    for i in range(count):
        pos = table + 40 * i
        if data[pos:pos + 8].rstrip(b'\0') != b'.sbat':
            continue
        size, offset = struct.unpack_from('<II', data, pos + 16)
        if not size or size > 65536 or offset + size > len(data):
            raise ValueError('invalid SBAT section')
        matches.append(data[offset:offset + size].rstrip(b'\0').decode('utf-8'))
    if len(matches) != 1:
        raise ValueError('signed GRUB must contain one SBAT section')
    rows = list(csv.reader(matches[0].splitlines()))
    if signed_efi is None:
        module_version = subprocess.check_output(
            ['dpkg-query', '-W', '-f=${Version}', 'grub-efi-amd64-bin'], text=True).strip()
        distro = grub_distribution(platform.freedesktop_os_release())
    else:
        # Staged x86 modules and EFI image come from the Debian archive.
        distro = 'debian'
    if not matching_sbat(rows, distro, module_version):
        raise ValueError('signed GRUB SBAT does not match the GRUB modules')
    sys.stdout.write(matches[0].rstrip('\n') + '\n')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--signed-efi', type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--module-version')
    mode.add_argument('--match-nx-compat', type=Path, metavar='UNSIGNED_EFI')
    args = parser.parse_args()
    if bool(args.signed_efi) != bool(args.module_version is not None or args.match_nx_compat):
        parser.error('--signed-efi requires --module-version or --match-nx-compat')
    try:
        if args.match_nx_compat is not None:
            match_nx_compat(args.match_nx_compat, args.signed_efi)
        else:
            main(args.signed_efi, args.module_version)
    except (OSError, ValueError, UnicodeError, struct.error, subprocess.CalledProcessError) as exc:
        if args.match_nx_compat is not None:
            raise SystemExit(f'Impossible d’aligner le chargeur GRUB sur le fichier Debian signé : {exc}')
        raise SystemExit(f'Cannot obtain matching distribution GRUB SBAT metadata: {exc}')
