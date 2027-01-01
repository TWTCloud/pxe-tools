#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Inventory Stable archives and optionally remove retired Stable assets by hand."""

import argparse
from datetime import datetime
import hashlib
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tempfile

import apt_channel as channel
import apt_channel_publish as publication
from apt_stable_channel import STABLE_ARCHIVE, stable_archives


KEEP = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'native/apt_stable_retention.py'))['KEEP']
ABORTED = re.compile(r'aborted-snapshot-[1-9][0-9]*-[1-9][0-9]*\.tar\.gz')


def plan(assets):
    ids, names = set(), set()
    for asset in assets:
        name, identifier = asset.get('name'), asset.get('id')
        if (not channel.matches(r'[A-Za-z0-9.-]+', name) or not channel.integer(identifier)
                or name in names or identifier in ids or asset.get('state') != 'uploaded'
                or not channel.integer(asset.get('size'))
                or not channel.matches('sha256:' + channel.DIGEST, asset.get('digest'))
                or not channel.matches(r'\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ', asset.get('created_at'))):
            raise ValueError('Métadonnées d’archive manquantes, ambiguës ou invalides')
        datetime.fromisoformat(asset['created_at'])
        if not any(pattern.fullmatch(name) for pattern in (STABLE_ARCHIVE, publication.TEST_ARCHIVE, ABORTED)):
            raise ValueError(f'Type d’archive inconnu, intervention refusée : {name}')
        names.add(name)
        ids.add(identifier)
    stable = stable_archives(assets)
    if not stable:
        raise ValueError('Aucune archive Stable reconnue')
    return stable[:KEEP], stable[KEEP:]


def report(tag, assets, kept, retired):
    latest = kept[0]['name']
    remaining = {item['id'] for item in kept}
    removed = {item['id'] for item in retired}
    print(f'# Inventaire des archives APT · `{tag}`\n')
    print(f'{len(assets)} fichiers, {sum(asset["size"] for asset in assets) / 10**9:.3f} Go au total.')
    print(f'Après ménage proposé, {len(assets) - len(retired)} fichiers, '
          f'{sum(asset["size"] for asset in assets if asset["id"] not in removed) / 10**9:.3f} Go.')
    print(f'Archive Stable lue par la prochaine publication et protégée · `{latest}`.\n')
    print('| Fichier | Date UTC | Octets | Décision |')
    print('| --- | --- | ---: | --- |')
    for asset in sorted(assets, key=lambda a: (a['created_at'], a['id']), reverse=True):
        identifier, name = asset['id'], asset['name']
        if name == latest:
            action = 'Garder · reprise Stable'
        elif identifier in remaining:
            action = 'Garder · Stable'
        elif identifier in removed:
            action = 'Proposer le retrait · Stable'
        elif publication.TEST_ARCHIVE.fullmatch(name):
            action = 'Garder · Test'
        else:
            action = 'Garder · archive annulée'
        print(f'| `{name}` | {asset["created_at"]} | {asset["size"]} | {action} |')


def confirm_latest(asset):
    served = publication.live('stable')
    if not served:
        raise ValueError('InRelease public Stable indisponible')
    with tempfile.TemporaryDirectory(prefix='twt-prune-stable-') as temporary:
        root = publication.download_snapshot(asset, Path(temporary) / 'archive')
        if publication.signature_path(root, 'stable').read_bytes() != served:
            raise ValueError('La dernière archive Stable diffère du dépôt public')
        publication.validate_tree(root, 'stable', allow_expired=True, previous=True)
    return served


def inventory_key(assets):
    return {asset['id']: (asset['name'], asset['created_at'], asset['size'], asset['digest'], asset['state'])
            for asset in assets}


def remove_assets(tag, assets, retired, served):
    current = inventory_key(assets)
    for asset in retired:
        if (publication.snapshot_tag() != tag or inventory_key(publication.archive_assets()) != current
                or publication.live('stable') != served):
            raise ValueError('La release ou Stable a changé pendant le ménage. Refaire une simulation.')
        if not STABLE_ARCHIVE.fullmatch(asset['name']):
            raise ValueError('Refus de supprimer un fichier hors de Stable')
        identifier = asset['id']
        subprocess.run(['gh', 'api', '--method', 'DELETE',
                        f'repos/{channel.REPOSITORY}/releases/assets/{identifier}'],
                       stdout=subprocess.DEVNULL, check=True, timeout=30)
        del current[identifier]
        print(f'Archive Stable supprimée · {asset["name"]}', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--delete', action='store_true', help='supprimer après confirmation dans un terminal')
    args = parser.parse_args()
    if args.delete and not sys.stdin.isatty():
        raise ValueError('La suppression exige une confirmation dans un terminal interactif')
    tag = publication.snapshot_tag()
    assets = publication.archive_assets()
    kept, retired = plan(assets)
    report(tag, assets, kept, retired)
    served = confirm_latest(kept[0])
    if (publication.snapshot_tag() != tag or inventory_key(publication.archive_assets()) != inventory_key(assets)
            or publication.live('stable') != served):
        raise ValueError('La release ou Stable a changé pendant la vérification')
    print(f'\nDernier InRelease Stable vérifié · SHA-256 `{hashlib.sha256(served).hexdigest()}`.')
    if args.delete and retired:
        phrase = f'SUPPRIMER {len(retired)} ARCHIVES STABLE DE {tag}'
        if input(f'Saisir exactement « {phrase} » : ') != phrase:
            raise ValueError('Confirmation incorrecte, aucune suppression effectuée')
        remove_assets(tag, assets, retired, served)
    else:
        print('\nAucun fichier supprimé.')


if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, EOFError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error))
