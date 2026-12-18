#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Extract the installation image once from a verified local Windows ISO."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile


IMAGE_PATHS = {'sources/install.wim', 'sources/install.esd'}
SHA256 = re.compile(r'[0-9a-f]{64}')

class ImageFormatError(ValueError):
    """A fixed diagnostic safe for the console."""


def fingerprint(path):
    if not stat.S_ISREG(path.lstat().st_mode):
        raise ValueError('Expected a regular media file')
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def iso_listing(iso):
    # Microsoft media can expose only a README in ISO 9660. The worker's
    # temporary filenames have no extension, so 7-Zip needs the type explicitly.
    command = ['7z', 'l', '-slt', '-ba', '-sccUTF-8']
    try:
        return '-tUdf', subprocess.check_output(
            [*command, '-tUdf', iso], encoding='utf-8', stderr=subprocess.DEVNULL,
        )
    except subprocess.CalledProcessError:
        return '-tIso', subprocess.check_output(
            [*command, '-tIso', iso], encoding='utf-8', stderr=subprocess.DEVNULL,
        )


def extract(iso, expected, cache, *, listing=None):
    if not SHA256.fullmatch(expected):
        raise ValueError('Invalid approved ISO digest')
    record = cache/f'iso-{expected}.json'
    if record.exists():
        metadata = json.loads(record.read_text())
        image = metadata['install_image']
        digest = metadata['install_sha256']
        if f'sources/{image}' not in IMAGE_PATHS or not SHA256.fullmatch(digest):
            raise ValueError('Invalid installation image cache entry')
        destination = cache/digest/image
        if fingerprint(destination) != digest or destination.stat().st_size != metadata['size']:
            raise ValueError('Cached image digest differs')
        return {'install_image': image, 'install_sha256': digest,
                'size': metadata['size'], 'path': str(destination), 'iso_sha256': expected}

    if iso is None:
        raise ValueError('Provide the approved ISO for the first import')
    if fingerprint(iso) != expected:
        raise ValueError('ISO differs from the approved digest')
    cache.mkdir(mode=0o700, parents=True, exist_ok=True)
    archive_type, paths = iso_listing(iso) if listing is None else listing
    matches = []
    for block in paths.split('\n\n'):
        fields = dict(line.split(' = ', 1) for line in block.splitlines() if ' = ' in line)
        if fields.get('Path', '').lower() in IMAGE_PATHS:
            matches.append(fields)
    if len(matches) != 1:
        raise ImageFormatError("L’ISO doit contenir un seul fichier sources/install.wim ou sources/install.esd.")
    entry = matches[0]['Path']
    raw_size = matches[0].get('Size', '')
    if not raw_size.isascii() or not raw_size.isdecimal() or int(raw_size) <= 0:
        raise ImageFormatError("La taille de l’image d’installation contenue dans l’ISO est invalide.")
    install_size = int(raw_size)
    available = shutil.disk_usage(cache).free
    if install_size > available:
        required_gib = f"{install_size / 1024**3:.2f}".replace(".", ",")
        available_gib = f"{available / 1024**3:.2f}".replace(".", ",")
        raise ImageFormatError(
            f"Espace insuffisant pour extraire l’image Windows. "
            f"{required_gib} Gio nécessaires, {available_gib} Gio disponibles dans le stockage PXE."
        )
    name = Path(entry).name.lower()
    with tempfile.TemporaryDirectory(prefix='.import-', dir=cache) as staging:
        staged = Path(staging)/name
        with staged.open('xb') as destination:
            subprocess.run(
                ['7z', 'x', '-so', '-spd', archive_type, iso, entry], stdout=destination, check=True,
            )
        size = staged.stat().st_size
        with staged.open('rb') as stream:
            if size != install_size or stream.read(8) != b'MSWIM\0\0\0':
                raise ImageFormatError("Le fichier extrait de l’ISO n’est pas une image WIM ou ESD valide.")
        digest = fingerprint(staged)
        final = cache/digest/name
        final.parent.mkdir(mode=0o700, exist_ok=True)
        staged.chmod(0o444)
        try:
            os.link(staged, final)
        except FileExistsError:
            if fingerprint(final) != digest:
                raise ValueError('Existing image at the content address has a different digest')
        metadata = {'install_image': name, 'install_sha256': digest, 'size': size,
                    'path': str(final), 'iso_sha256': expected}
        pointer = Path(staging)/'record.json'
        pointer.write_text(json.dumps(metadata)+'\n')
        pointer.replace(record)
    return metadata


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--iso', type=Path, help='Local Windows ISO for the first import')
    parser.add_argument('--iso-sha256', required=True)
    parser.add_argument('--cache', type=Path, required=True)
    args = parser.parse_args()
    try:
        iso = args.iso.absolute() if args.iso else None
        print(json.dumps(extract(iso, args.iso_sha256.lower(), args.cache.absolute())))
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'Windows media import failed. {error}\n')


if __name__ == '__main__':
    main()
