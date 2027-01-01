#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the Windows and Linux installer menus in an isolated network namespace.

Run as root with an executable /run, as .github/workflows/installer-menus-ci.yml sets it up.
"""
import base64
from ctypes import CDLL, c_char_p
import gzip
from hashlib import sha256
from http.client import HTTPConnection, HTTPSConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import ssl
import subprocess
import sys
import tempfile
from threading import Thread
import time
import tomllib
from urllib.parse import urlencode
from xml.etree import ElementTree
from zipfile import ZipFile

from fixtures import secure_boot_tools
from fixtures.git_https import git_server, prepare_repositories


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT/'docker/worker/scripts'))
from retained_iso import record_content  # noqa: E402
SERVER = '192.0.2.1'
WINDOWS_CLIENT = '192.0.2.10'
OTHER_CLIENT = '192.0.2.11'
OUTSIDE_CLIENT = '198.51.100.10'
HTTP = 8088
HTTPS = 8448
SETTINGS = '/settings/windows'
BOOT = '/pxe/windows/boot.ipxe'
MEDIA = '/settings/images/media'
CDN = '93.184.216.34'
LAN = '10.77.0.1'
LAN_CLIENT = '10.77.0.2'


def media(root, profile, edition, label, index):
    directory = root/'winpe'/'amd64'/profile
    directory.mkdir(parents=True)
    for name in ('wimboot', 'BCD', 'boot.sdi', 'boot.wim', 'install.wim'):
        (directory/name).write_bytes(f'{profile}:{name}'.encode())
    (directory/'case.json').write_text(json.dumps({
        'edition': edition, 'edition_label': label, 'image_index': index,
        'install_image': 'install.wim', 'install_sha256': 'a'*64,
    }))


def request(path, *, tls=None, source=None, form=None, json_body=None, headers=None, method=None, host=None,
            response_header='Location'):
    binding = (source, 0) if source else None
    if tls:
        connection = HTTPSConnection(host or '127.0.0.1', HTTPS, context=tls, timeout=2, source_address=binding)
    else:
        connection = HTTPConnection(host or SERVER, HTTP, timeout=2, source_address=binding)
    try:
        body = json.dumps(json_body) if json_body is not None else None if form is None else urlencode(form)
        connection.request(method or ('GET' if body is None else 'POST'), path, body, headers=headers or {})
        response = connection.getresponse()
        return response.status, response.getheader(response_header), response.read()
    finally:
        connection.close()


RPM_REPOSITORIES = {
    'centos': ('10', 'https://mirror.stream.centos.org/10-stream/BaseOS/x86_64/os'),
    'fedora': ('44', 'https://dl.fedoraproject.org/pub/fedora/linux/releases/44/Server/x86_64/os'),
    'almalinux': ('9', 'https://repo.almalinux.org/almalinux/9/BaseOS/x86_64/os'),
    'rocky': ('9', 'https://download.rockylinux.org/pub/rocky/9/BaseOS/x86_64/os'),
}


def linux_media(root, db):
    volume = root.parent/'iso-volume'
    volume.mkdir()
    (volume/'.pxe-iso-storage-v1').write_text('pxe-iso-storage-v1\n')

    def retain(path, identity, data):
        retained = volume/'pxe-netboot-iso'/identity
        retained.mkdir(parents=True)
        (retained/'source.iso').write_bytes(data)
        (path/'.pxe-retained-iso-v1').write_bytes(record_content(volume, BytesIO(data)))

    db.executemany("""INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
                      VALUES('ubuntu',?,?,?,'iso_extract',?,'downloaded')""", [
        ('24.04.5', '24.04.5', 'amd64', 1),
        ('26.04.1', '26.04.1', 'arm64', 1),
        ('24.04.4', '24.04.4', 'amd64', 0),
        ('22.04.5', '22.04.5', 'amd64', 1),
    ])
    db.execute("""INSERT INTO catalog_entries(distro,version_full,arch,extract_method,iso_url)
                  VALUES ('ubuntu','24.04.5','arm64','iso_extract',
                          'https://cdimage.ubuntu.com/releases/24.04/release/ubuntu-24.04.5-live-server-arm64.iso')""")
    for version, arch in [('24.04.5', 'amd64'), ('26.04.1', 'arm64'),
                          ('24.04.4', 'amd64'), ('22.04.5', 'amd64')]:
        path = root/'netboot'/'ubuntu'/version/arch
        path.mkdir(parents=True)
        for asset in ('linux', 'initrd.gz'):
            (path/asset).write_bytes(b'fixture')
        if version == '24.04.5':
            retain(path, f'ubuntu/{version}/{arch}', b'Ubuntu fixture ISO')
        elif version != '22.04.5':
            (path/'source.iso').write_bytes(b'Ubuntu fixture ISO')
    for distro, (version, repo) in RPM_REPOSITORIES.items():
        db.execute("""INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
                      VALUES(?,?,?,'amd64','direct',1,'downloaded')""", (distro, version, version))
        path = root/'netboot'/distro/version/'amd64'
        path.mkdir(parents=True)
        for asset in ('linux', 'initrd.gz'):
            (path/asset).write_bytes(b'RPM fixture')
        (path/'.rpm-verified').write_text(repo+'\n')
    db.execute("""INSERT INTO os_images(distro,version,version_full,arch,extract_method,enabled,status)
                  VALUES('centos','9','9','amd64','direct',1,'downloaded')""")
    path = root/'netboot'/'centos'/'9'/'amd64'
    path.mkdir(parents=True)
    for asset in ('linux', 'initrd.gz'):
        (path/asset).write_bytes(b'legacy unverified fixture')
    for arch in ('amd64', 'arm64'):
        path = root/'netboot'/'proxmox'/'9.2-1'/arch
        path.mkdir(parents=True)
        for asset in ('linux', 'initrd.gz'):
            (path/asset).write_bytes(b'Proxmox fixture')
        if arch == 'amd64':
            retain(path, f'proxmox/9.2-1/{arch}', b'Proxmox fixture ISO')
            (path/'.external-answer').write_text('http\n')
        else:
            (path/'source.iso').write_bytes(b'Proxmox fixture ISO')


def check_linux(tls, auth, form_headers, root):
    menu = '/pxe/linux/amd64/grub.cfg'
    assert request(menu, source=OUTSIDE_CLIENT)[0] == 403
    assert request('/pxe/linux/i386/grub.cfg', source=WINDOWS_CLIENT)[0] == 404
    status, _, grub = request(menu, source=WINDOWS_CLIENT)
    assert status == 200 and b'Ubuntu Server 24.04.5' in grub
    assert not any(version in grub for version in (b'26.04.1', b'24.04.4', b'22.04.5'))
    assert b'root=/dev/ram0 ip=dhcp cloud-config-url=/dev/null url=http://192.0.2.1:8088/netboot/ubuntu/24.04.5/amd64/source.iso' in grub
    assert b'inst.repo=http://192.0.2.99:8090/rhel/9/' in grub
    assert b'linux (http,192.0.2.99:8090)/rhel/9/images/pxeboot/vmlinuz' in grub
    assert b'autoinstall' not in grub and b'inst.ks=' not in grub
    for _, repo in RPM_REPOSITORIES.values():
        assert f'inst.repo={repo}'.encode() in grub
    assert b'CentOS Stream 9' not in grub
    assert b'proxmox-start-auto-installer' in grub
    assert b'newc:/proxmox.iso:(http,192.0.2.1:8088)/netboot/proxmox/9.2-1/amd64/source.iso' in grub
    status, _, ipxe = request('/pxe/linux/arm64/boot.ipxe', source=WINDOWS_CLIENT)
    assert status == 200 and ipxe.startswith(b'#!ipxe') and b'Ubuntu Server 26.04.1' in ipxe
    assert b'24.04.5' not in ipxe and b'Red Hat' not in ipxe
    assert b'CentOS Stream' not in ipxe
    assert b'initrd http://192.0.2.1:8088/netboot/proxmox/9.2-1/arm64/source.iso proxmox.iso' in ipxe
    assert b'proxmox-tui-mode' in ipxe and b'proxmox-start-auto-installer' not in ipxe
    status, _, iso = request('/netboot/ubuntu/24.04.5/amd64/source.iso', source=WINDOWS_CLIENT,
                             headers={'Range': 'bytes=0-5'})
    assert status == 206 and iso == b'Ubuntu'
    proxmox = '/netboot/proxmox/9.2-1/amd64/source.iso'
    assert request(proxmox, source=WINDOWS_CLIENT, method='HEAD', response_header='Content-Length') == (200, '19', b'')
    marker = root/'iso-volume/.pxe-iso-storage-v1'
    marker.chmod(0o666)
    try:
        assert request(proxmox, source=WINDOWS_CLIENT)[0] == 404
        assert request(menu, source=WINDOWS_CLIENT)[0] == 200
        assert b'Ubuntu Server 24.04.5' not in request(menu, source=WINDOWS_CLIENT)[2]
    finally:
        marker.chmod(0o644)
    assert request(proxmox, source=WINDOWS_CLIENT)[2] == b'Proxmox fixture ISO'
    assert b'Ubuntu Server 24.04.5' in request('/settings/images/add', tls=tls, headers=auth)[2]
    assert request('/settings/images', tls=tls, form={'image': '1'}, headers=form_headers)[0] == 303
    print('Ubuntu media selection, architecture-specific menus, ISO streaming and RHEL repository verified.')


def check_catalog_selection(database, tls, auth, form_headers):
    catalogue = '/settings/images/add'
    choices = [('debian', '13.99', 'amd64'), ('debian', '13.99', 'arm64'),
               ('fedora', '45', 'amd64')]
    with sqlite3.connect(database) as db:
        ids = [db.execute(
            "INSERT INTO catalog_entries(distro,version_full,arch) VALUES (?,?,?)", choice,
        ).lastrowid for choice in choices]
    status, _, page = request(catalogue, tls=tls, headers=auth)
    assert status == 200 and 'Télécharger la sélection'.encode() in page
    assert b'role="tablist" aria-label="Distributions"' in page
    for distro in ('debian', 'ubuntu', 'windows', 'proxmox', 'rhel9', 'centos', 'fedora', 'almalinux', 'rocky'):
        assert f'role="tab" id="catalog-tab-{distro}" aria-controls="catalog-panel-{distro}"'.encode() in page
        assert f'<section id="catalog-panel-{distro}"'.encode() in page
        assert f'<table class="catalog-versions" data-catalog-versions="{distro}" aria-labelledby="catalog-heading-{distro}"'.encode() in page
    assert b'data-tab-scroll="-1"' in page and b'data-tab-scroll="1"' in page
    assert b'<th scope="col">Version</th>' in page
    assert b'Intel / AMD<br><small>amd64</small>' in page
    assert b'ARM<br><small>arm64</small>' in page
    assert 'Debian 13.99 · ARM 64 bits'.encode() in page
    assert 'Fedora Server 45 · Intel / AMD 64 bits'.encode() in page
    windows_logo = '/console-assets/windows-11.png'
    assert windows_logo.encode() in page
    response = request(windows_logo, tls=tls, response_header='Content-Type')
    assert response[:2] == (200, 'image/png') and response[2].startswith(b'\x89PNG\r\n\x1a\n')
    for asset, file in (('proxmox.svg', 'proxmox-brandmark.svg'), ('red-hat.svg', 'red-hat.svg')):
        path = '/console-assets/' + asset
        assert path.encode() in page
        assert request(path, tls=tls, response_header='Content-Type') == (
            200, 'image/svg+xml', (ROOT/'server/src/web/ui'/file).read_bytes()
        )
    for identifier in ids:
        assert f'type="checkbox" form="catalog-selection" name="image" value="{identifier}"'.encode() in page
    selection = [('image', str(identifier)) for identifier in ids]
    assert request(catalogue, tls=tls, form=selection, headers=auth)[0] == 403
    assert request(catalogue, tls=tls, form=[*selection, ('image', '9999')],
                   headers=form_headers)[0] == 422
    status, _, doc = request(catalogue, tls=tls, form=[*selection, ('image', 'rhel9:9.9-amd64')],
                             headers=form_headers)
    assert status == 422 and 'Sélectionnez les DVD RHEL séparément'.encode() in doc
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT COUNT(*) FROM os_images WHERE version_full='13.99'").fetchone() == (0,)
    assert request(catalogue, tls=tls, form=selection, headers=form_headers)[:2] == (
        303, '/settings/images?view=transfers',
    )
    with sqlite3.connect(database) as db:
        assert db.execute("""SELECT distro,version_full,arch FROM os_images WHERE status='pending'
                             AND version_full IN ('13.99','45') ORDER BY distro,arch""").fetchall() == choices
    page = request(catalogue, tls=tls, headers=auth)[2]
    for version, count in (('13.99', 2), ('45', 1)):
        row = re.search(rb'<tr><th scope="row" class="catalog-version">'
                        + re.escape(version.encode()) + rb'(?: |<).*?</tr>', page, re.S)
        assert row and row[0].count('En attente'.encode()) == count
    for identifier in ids:
        assert f'type="checkbox" form="catalog-selection" name="image" value="{identifier}"'.encode() not in page


def check_windows_evaluation_catalogue(database, tls, auth, headers):
    catalogue = '/settings/images/add'
    evaluation = MEDIA + '?kind=windows-iso&source=evaluation'
    status, _, page = request(catalogue, tls=tls, headers=auth)
    assert status == 200
    panel = page.split(b'<section id="catalog-panel-windows"', 1)[1].split(b'</section>', 1)[0]
    assert b'data-catalog-versions="windows"' in panel
    assert panel.count('Non proposée'.encode()) == 2
    assert b'Windows 10' in panel and b'11' in panel and b'fichier' in panel and b'lien' in panel
    assert b'href="/settings/images/media?kind=windows-iso"' in panel
    assert b'name="language"' not in panel
    versions = ('2025', '2022')
    for version in versions:
        choice = f'value="windows-evaluation:{version}" aria-label="Windows Server {version} · Intel / AMD 64 bits"'
        assert choice.encode() in panel
    status, location, _ = request(evaluation, tls=tls, headers=auth)
    assert status in (302, 303) and location == catalogue + '#catalog-panel-windows'

    with sqlite3.connect(database) as db:
        previous, = db.execute('SELECT COALESCE(MAX(id),0) FROM init_jobs').fetchone()
    selection = [('image', f'windows-evaluation:{version}') for version in versions]
    status, _, review = request(catalogue, tls=tls, form=selection, headers=headers)
    assert status == 200 and 'Préparer Windows Server'.encode() in review
    assert all(f'type="hidden" name="version" value="{version}"'.encode() in review for version in versions)
    assert review.count(b'name="language"') == 1 and b'<option value="fr-fr"' in review
    assert b'name="source"' not in review and b'name="sha256"' not in review
    assert b'go.microsoft.com/fwlink' not in review
    assert b'action="/settings/images/media?kind=windows-iso&amp;source=evaluation"' in review
    with sqlite3.connect(database) as db:
        assert db.execute('SELECT id FROM init_jobs WHERE id>?', (previous,)).fetchall() == []

    fields = [('kind', 'windows-iso'), ('language', 'fr-fr')]
    fields.extend(('version', version) for version in versions)
    assert request(evaluation, tls=tls, form=fields, headers=headers)[:2] == (
        303, '/settings/images?view=transfers',
    )
    with sqlite3.connect(database) as db:
        queued = db.execute(
            """SELECT j.id,j.status,s.value FROM init_jobs j
               JOIN settings s ON s.key='media_import_request_' || j.id
               WHERE j.job_type='media:prepare' AND j.id>?""", (previous,),
        ).fetchall()
    assert len(queued) == len(versions)
    for _, status, raw in queued:
        saved = json.loads(raw)
        assert status == 'pending' and saved['kind'] == 'windows-iso'
        assert saved['remote'] is True and saved['sha256'] == ''
        assert saved['source'] and 'https://' not in saved['source']
    pending = request(catalogue, tls=tls, headers=auth)[2]
    for version in versions:
        assert f'data-catalog-entry="windows-evaluation:{version}" data-catalog-state="pending"'.encode() in pending

    # Older console job records had a source type and sealed request but no catalogue identity.
    with sqlite3.connect(database) as db:
        db.executemany("UPDATE settings SET value=json_remove(value,'$.evaluation') WHERE key=?",
                       [(f'windows_media_job_{job}',) for job, _, _ in queued])
        db.execute("UPDATE init_jobs SET status='running' WHERE id=?", (queued[0][0],))
    assert request(evaluation, tls=tls, form=fields, headers=headers)[:2] == (
        303, '/settings/images?view=transfers',
    )
    with sqlite3.connect(database) as db:
        assert db.execute('SELECT COUNT(*) FROM init_jobs WHERE id>?', (previous,)).fetchone() == (len(versions),)

    status, location, _ = request(evaluation, tls=tls, headers=headers, form={
        'kind': 'windows-iso', 'version': '2022', 'language': 'en-us',
    })
    assert status == 303 and re.fullmatch(r'/jobs/\d+\?from=images', location)


def check_model_systems(database, tls, auth, form_headers):
    status, _, chooser = request('/presets/new', tls=tls, headers=auth)
    systems = {
        'debian': {'codename': 'bookworm', 'login': 'pxecheck'},
        'ubuntu': {'version': '24.04.5', 'login': 'pxecheck'},
        'fedora': {'login': 'pxecheck'},
        'centos': {'login': 'pxecheck'},
        'almalinux': {'login': 'pxecheck'},
        'rocky': {'login': 'pxecheck'},
        'rhel': {'version': '9', 'login': 'pxecheck'},
        'proxmox': {'version': '9.2-1', 'email': 'pxe@example.test'},
        'windows': {'version': 'windows11-professional'},
    }
    assert status == 200
    for system, fields in systems.items():
        route = f'/presets/new/{system}'
        assert f'href="{route}"'.encode() in chooser
        assert request(route, tls=tls, headers=auth)[0] == 200
        name = f'Qualification {system}'
        password = {} if system == 'windows' else {
            'password': 'fixture-long-password', 'confirm': 'fixture-long-password',
        }
        status, detail, _ = request('/presets', tls=tls, headers=form_headers, form={
            'system': system, 'name': name, **fields, **password,
        })
        assert status == 303, system
        with sqlite3.connect(database) as db:
            preset_id, distro, variant = db.execute(
                "SELECT id,distro,variant FROM presets WHERE name=?", (name,),
            ).fetchone()
        assert distro == system and variant == ('debian' if system == 'debian' else 'netboot')
        assert request(f'/presets/{preset_id}', tls=tls, headers=auth)[0] == 200
        status, _, config = request(f'/presets/{preset_id}.json', tls=tls, headers=auth)
        assert status == 200 and json.loads(config)['distro'] == system
        assert b'fixture-long-password' not in config
    status, _, listing = request('/presets', tls=tls, headers=auth)
    assert status == 200 and all(f'Qualification {system}'.encode() in listing for system in systems)
    print('Verified creation, persisted type, and retrieval of all nine installation model families.')


def check_windows_model(database, tls, auth, form_headers):
    status, _, page = request('/presets/new/windows', tls=tls, headers=auth)
    assert status == 200 and b'Windows 10 Famille' in page
    status, model, _ = request('/presets', tls=tls, form={
        'system': 'windows', 'name': 'Recette Windows Famille', 'version': 'windows10-core',
    }, headers=form_headers)
    assert status == 303 and model.startswith('/presets/')
    assert b'Recette Windows Famille' in request('/presets', tls=tls, headers=auth)[2]
    mac = '02:00:00:00:45:01'
    inventory = {'boot_mac': mac, 'discovery_ip': WINDOWS_CLIENT, 'inventory': {'boot_mode': 'UEFI'}}
    with sqlite3.connect(database) as db:
        device = db.execute("""INSERT INTO machines(mac,status,boot_arch,inventory_json)
                               VALUES (?,'discovered','amd64',?) RETURNING id""",
                            (mac, json.dumps(inventory))).fetchone()[0]
        assert db.execute("SELECT value FROM settings WHERE key='winpe_edition'").fetchone() == ('windows11-professional',)
    route = f'/admin/inventaire/{device}/install/windows'
    assert b'Recette Windows Famille' in request(route, tls=tls, headers=auth)[2]
    chosen = {'preset': model.rsplit('/', 1)[-1]}
    assert request(route, tls=tls, form=chosen, headers=auth)[0] == 403
    assert request(route, tls=tls, form=chosen, headers=form_headers)[:2] == (303, route)
    boot = BOOT + '?' + urlencode({'mac': mac})
    assert request(boot, source=OTHER_CLIENT)[0] == 404
    assert request(BOOT, source=WINDOWS_CLIENT)[0] == 409
    assert request(boot, source=WINDOWS_CLIENT, method='HEAD')[0] == 200
    assert b'/pxe/windows/windows10-core/' in request(boot, source=WINDOWS_CLIENT)[2]
    assert request(boot, source=WINDOWS_CLIENT)[0] == 409
    assert 'Dernière édition WinPE servie'.encode() in request(route, tls=tls, headers=auth)[2]
    assert request(SETTINGS, tls=tls, form={'edition': 'windows11-professional'}, headers=form_headers)[0] == 303
    assert b'/pxe/windows/windows11-professional/' in request(BOOT, source=WINDOWS_CLIENT)[2]


def check_windows_iso_models(public, database, tls, auth, form_headers):
    digest = '7' * 64
    folder = public / 'media' / 'windows' / digest
    folder.mkdir(parents=True)
    contents = {'wimboot': b'wimboot sample', 'boot.wim': b'Stock WinPE sample', 'install.wim': b'Installation sample'}
    for name, raw in contents.items():
        (folder / name).write_bytes(raw)
    (folder / 'media.json').write_text(json.dumps({
        'iso_sha256': digest, 'arch': 'amd64', 'install_image': 'install.wim',
        'install_sha256': sha256(contents['install.wim']).hexdigest(), 'install_size': len(contents['install.wim']),
        'boot_sha256': sha256(contents['boot.wim']).hexdigest(), 'boot_size': len(contents['boot.wim']),
        'wimboot_size': len(contents['wimboot']),
        'editions': [{'index': 1, 'id': 'Core', 'label': 'Windows 11 Famille'},
                     {'index': 6, 'id': 'Professional', 'label': 'Windows 11 Professionnel'}],
    }))
    chooser = request('/presets/new/windows', tls=tls, headers=auth)[2]
    for index, label in [(1, 'Famille'), (6, 'Professionnel')]:
        reference = f'iso:{digest}:{index}'
        assert reference.encode() in chooser
        status, location, _ = request('/presets', tls=tls, headers=form_headers, form={
            'system': 'windows', 'name': f'ISO {label}', 'version': reference,
        })
        assert status == 303
        payload = json.loads(request(location + '.json', tls=tls, headers=auth)[2])
        assert payload['version_full'] == reference
        model = int(location.rsplit('/', 1)[-1])
    mac = '02:00:00:00:45:02'
    serial = 'WINPE-TEST-01'
    inventory = {'boot_mac': mac, 'discovery_ip': WINDOWS_CLIENT, 'inventory': {'boot_mode': 'UEFI'},
                 'disks': [{'name': 'vda', 'serial': serial}]}
    with sqlite3.connect(database) as db:
        device = db.execute("""INSERT INTO machines(mac,status,boot_arch,inventory_json)
                               VALUES (?,'discovered','amd64',?) RETURNING id""",
                            (mac, json.dumps(inventory))).fetchone()[0]
    route = f'/admin/inventaire/{device}/install/windows'
    assert request(route, tls=tls, headers=form_headers, form={'preset': model})[0] == 422
    assignment = {'preset': model, 'disk': f'/dev/vda:{serial}', 'confirm': 'yes'}
    assert request(route, tls=tls, headers=form_headers, form=assignment)[0] == 303
    boot = BOOT + '?' + urlencode({'mac': mac})
    answer = request(boot, source=WINDOWS_CLIENT)[2]
    assert f'/pxe/windows/media/{digest}/'.encode() in answer and b'edition 6' in answer
    launcher = re.search(rb'(/pxe/windows/start/[a-f0-9]{32}/)', answer)[1].decode()
    assert request(launcher + 'winpeshl.ini', source=OTHER_CLIENT)[0] == 404
    assert b'pxe-start.cmd' in request(launcher + 'winpeshl.ini', source=WINDOWS_CLIENT)[2]
    status, _, script = request(launcher + 'pxe-start.cmd', source=WINDOWS_CLIENT)
    assert status == 200 and b'/Index:6' in script and serial.encode() in script
    assert script.index(b' locate ') < script.index(b'echo clean') < script.index(b'/Apply-Image')
    image = f'/pxe/windows/media/{digest}/install.wim'
    assert request(image, source=WINDOWS_CLIENT, headers={'Range': 'bytes=0-2'})[2] == b'Ins'
    assert request(image, source=OTHER_CLIENT)[0] == 404
    assert request(f'/pxe/windows/media/{digest}/media.json', source=WINDOWS_CLIENT)[0] == 404
    answer_route = launcher + 'pxe-unattend.xml'
    assert b'pxe-unattend.xml' in answer
    assert request(answer_route, source=OTHER_CLIENT)[0] == 404
    status, _, answer_file = request(answer_route, source=WINDOWS_CLIENT)
    assert status == 200 and b'<settings pass="specialize">' in answer_file
    assert b'oobeSystem' not in answer_file
    assert request(launcher + 'unattend-secure.xml', tls=tls, host=SERVER, source=WINDOWS_CLIENT)[0] == 404
    first_boot = re.search(rb'(/pxe/windows/start/[a-f0-9]{32}/first-boot)', answer_file)[1].decode()
    assert not first_boot.startswith(launcher)
    applied = launcher + 'installed'
    assert request(first_boot, source=WINDOWS_CLIENT, form={})[0] == 404
    assert request(launcher + 'first-boot', source=WINDOWS_CLIENT, form={})[0] == 404
    assert request(applied, source=WINDOWS_CLIENT)[0] == 404
    assert request(applied, source=OTHER_CLIENT, form={})[0] == 404
    assert request(applied, source=WINDOWS_CLIENT, form={})[0] == 204
    assert request(applied, source=WINDOWS_CLIENT, form={})[0] == 204
    assert request(launcher + 'pxe-start.cmd', source=WINDOWS_CLIENT)[0] == 404
    label = re.search(rb'format quick fs=fat32 label=(PXE[0-9A-F]{8})', script)[1]
    disk_script = request(boot, source=WINDOWS_CLIENT)[2]
    assert b'sanboot --drive 0 --no-describe --label ' + label in disk_script
    assert rb'--filename \EFI\Microsoft\Boot\bootmgfw.efi' in disk_script
    assert 'Image appliquée'.encode() in request(route, tls=tls, headers=auth)[2]
    assert request(answer_route, source=WINDOWS_CLIENT)[0] == 404
    assert request(first_boot, source=WINDOWS_CLIENT)[0] == 404
    assert request(first_boot, source=OTHER_CLIENT, form={})[0] == 404
    assert request(first_boot, source=WINDOWS_CLIENT, form={})[0] == 204
    assert request(first_boot, source=WINDOWS_CLIENT, form={})[0] == 204
    page = request(route, tls=tls, headers=auth)[2]
    assert 'Premier démarrage sur disque confirmé'.encode() in page
    assert b'Windows 11 Professionnel' in page
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT COUNT(*) FROM machine_events WHERE machine_id=? AND message LIKE 'Image Windows appliquée%'", (device,)).fetchone() == (1,)
        assert db.execute("SELECT COUNT(*) FROM machine_events WHERE machine_id=? AND message LIKE 'Premier démarrage de Windows sur disque%'", (device,)).fetchone() == (1,)
    check_windows_unattended(route, assignment, boot, tls, auth, form_headers, database)
    assert request(SETTINGS, tls=tls, form={'edition': 'windows11-professional'}, headers=form_headers)[0] == 303
    print('Verified Windows ISO edition selection, interactive and unattended answer files, and first-boot callback.')


def check_windows_unattended(route, assignment, boot, tls, auth, form_headers, database):
    page = request(route, tls=tls, headers=auth)[2]
    assert b'name="setup_mode" value="interactive" checked' in page
    assert b'name="setup_mode" value="unattended"' in page
    setup = {**assignment, 'setup_mode': 'unattended', 'username': 'pxe-local',
             'computer_name': 'PXE-WIN11-01', 'locale': 'fr-FR'}
    password = 'Fixture <&"\' A-é-🔑'
    assert request(route, tls=tls, headers=form_headers, form=setup)[0] == 422
    setup['password'] = password
    assert request(route, tls=tls, headers=form_headers, form={**setup, 'username': 'defaultuser0'})[0] == 422
    assert request(route, tls=tls, headers=form_headers, form={**setup, 'setup_mode': 'interactive'})[0] == 422
    assert request(route, tls=tls, headers=form_headers, form=setup)[0] == 303

    with sqlite3.connect(database) as db:
        raw = db.execute("SELECT value FROM settings WHERE key='winpe_model_target'").fetchone()[0]
        plan = json.loads(raw)['plan']
        assert plan['unattended']['sealed_password'] and password not in raw
    launcher = f"/pxe/windows/start/{plan['key']}/"
    answer_path = launcher + 'unattend-secure.xml'
    https_client = {'tls': tls, 'host': SERVER, 'source': WINDOWS_CLIENT}
    assert request(answer_path, **https_client)[0] == 404
    status, _, boot_script = request(boot, source=WINDOWS_CLIENT)
    assert status == 200 and launcher.encode() in boot_script and b'pxe-unattend.xml' not in boot_script
    status, _, script = request(launcher + 'pxe-start.cmd', source=WINDOWS_CLIENT)
    assert status == 200 and password.encode() not in script
    cert = ssl.PEM_cert_to_DER_cert((database.parent/'cert.pem').read_text())
    assert sha256(cert).hexdigest().encode() in script
    assert f'https://{SERVER}:{HTTPS}{answer_path}'.encode() in script
    assert script.index(b' answer ') < script.index(b'echo clean')
    assert request(launcher + 'pxe-unattend.xml', source=WINDOWS_CLIENT)[0] == 404
    assert request(answer_path, source=WINDOWS_CLIENT)[0] == 404
    assert request(answer_path, tls=tls, host=SERVER, source=OTHER_CLIENT)[0] == 404
    assert request(answer_path, method='HEAD', **https_client)[0] == 404
    status, cache_control, xml = request(answer_path, **https_client, response_header='Cache-Control')
    assert (status, cache_control) == (200, 'no-store')
    assert b'<AutoLogon>' not in xml and b'<SkipMachineOOBE>' not in xml
    assert plan['first_boot_key'].encode() in xml
    namespaces = {'u': 'urn:schemas-microsoft-com:unattend'}
    root = ElementTree.fromstring(xml)
    for field, value in [('Name', 'pxe-local'), ('Password/u:Value', password), ('Group', 'Administrators')]:
        assert root.findtext(f'.//u:LocalAccount/u:{field}', namespaces=namespaces) == value
    assert root.findtext('.//u:ComputerName', namespaces=namespaces) == 'PXE-WIN11-01'
    assert root.findtext('.//u:UILanguage', namespaces=namespaces) == 'fr-FR'
    assert root.findtext('.//u:HideOnlineAccountScreens', namespaces=namespaces) == 'true'
    assert request(launcher + 'installed', source=WINDOWS_CLIENT, form={})[0] == 204
    assert request(answer_path, **https_client)[0] == 404
    with sqlite3.connect(database) as db:
        raw = db.execute("SELECT value FROM settings WHERE key='winpe_model_target'").fetchone()[0]
        assert 'sealed_password' not in json.loads(raw)['plan']['unattended']
    assert 'Configuration Windows automatique'.encode() in request(route, tls=tls, headers=auth)[2]


def check_scheduled_windows(binary, config, env, database, tls, auth, form_headers):
    env = env.copy()
    del env['PXE_WINPE_CLIENT_IP']
    with subprocess.Popen([binary, '--serve-guided', config], env=env) as service:
        try:
            for _ in range(80):
                if service.poll() is not None:
                    raise RuntimeError('Dynamic Windows fixture stopped during startup')
                try:
                    if request('/healthz', tls=tls)[0] == 200:
                        break
                except OSError:
                    time.sleep(.2)
            else:
                raise RuntimeError('Dynamic Windows fixture was not ready')

            mac = '02:00:00:00:45:02'
            with sqlite3.connect(database) as db:
                target, = db.execute('SELECT id FROM machines WHERE mac=?', [mac]).fetchone()
                model, = db.execute("SELECT id FROM presets WHERE name='ISO Professionnel'").fetchone()
            route = f'/admin/inventaire/{target}/install/windows'
            boot = BOOT + '?' + urlencode({'mac': mac})
            image = '/pxe/windows/media/' + '7' * 64 + '/install.wim'
            assert request(boot, source=WINDOWS_CLIENT)[0] == 404
            assert request(image, source=WINDOWS_CLIENT)[0] == 404
            assert 'ISO Professionnel'.encode() in request(route, tls=tls, headers=auth)[2]
            assert request(route, tls=tls, headers=form_headers, form={
                'preset': model, 'disk': '/dev/vda:WINPE-TEST-01', 'confirm': 'yes',
            })[0] == 303
            assert request(boot, source=OTHER_CLIENT)[0] == 404
            assert request(image, source=WINDOWS_CLIENT)[0] == 404
            assert request(boot, source=WINDOWS_CLIENT, method='HEAD')[0] == 200
            assert request(image, source=WINDOWS_CLIENT)[0] == 404
            assert b'edition 6' in request(boot, source=WINDOWS_CLIENT)[2]
            assert request(image, source=WINDOWS_CLIENT, headers={'Range': 'bytes=0-2'})[2] == b'Ins'
            assert request(image, source=OTHER_CLIENT)[0] == 404
            assert request(route, tls=tls, headers=form_headers, form={'preset': 'clear'})[0] == 303
            assert request(image, source=WINDOWS_CLIENT)[0] == 404
        finally:
            service.terminate()
    print('Verified Windows ISO boot from a discovered target without a fixed WinPE address.')


def check_automatic_linux(database, tls, auth, form_headers, rhel_sha):
    crypt = CDLL('libcrypt.so.1').crypt
    crypt.argtypes = (c_char_p, c_char_p)
    crypt.restype = c_char_p
    selections = [('ubuntu-24.04.5', 'user-data'), ('rhel9', 'kickstart.cfg'),
                  (f'rhel9-{rhel_sha}', 'kickstart.cfg')]
    selections += [(f'{distro}-{version}', 'kickstart.cfg') for distro, (version, _) in RPM_REPOSITORIES.items()]
    status, model, _ = request('/presets', tls=tls, form={
        'system': 'ubuntu', 'name': 'Ubuntu serveurs', 'version': '24.04.5',
        'login': 'pxecheck', 'password': 'fixture-long-password', 'confirm': 'fixture-long-password',
    }, headers=form_headers)
    assert status == 303 and model.startswith('/presets/')
    model_id = model.rsplit('/', 1)[-1]
    for offset, (image, file) in enumerate(selections, 1):
        mac = f'02:00:00:00:50:{offset:02x}'
        serial = f'PXE-TEST-{offset}'
        inventory = {
            'boot_mac': mac, 'discovery_ip': WINDOWS_CLIENT, 'inventory': {'boot_mode': 'UEFI'},
            'disks': [{'name': 'vda', 'serial': serial}],
        }
        with sqlite3.connect(database) as db:
            device = db.execute("""INSERT INTO machines(mac,status,boot_arch,inventory_json)
                                   VALUES (?,'discovered','amd64',?) RETURNING id""",
                                (mac, json.dumps(inventory))).fetchone()[0]
        route = f'/admin/inventaire/{device}/install/linux'
        grub = '/grub.php?' + urlencode({'mac': mac, 'arch': 'amd64'})
        selection = {'image': image, 'disk': f'/dev/vda:{serial}', 'hostname': f'pxe-linux-{offset}',
                     'login': 'pxecheck', 'password': 'fixture-long-password',
                     'password_confirm': 'fixture-long-password', 'confirm': 'yes'}
        assert request(route, tls=tls)[0] == 401
        assert image.encode() in request(route, tls=tls, headers=auth)[2]
        assert request(route, tls=tls, form=selection, headers=auth)[0] == 403
        assert request(route, tls=tls, form={**selection, 'disk': '/dev/vda:WRONG'},
                       headers=form_headers)[0] == 409
        planned = selection
        if offset == 1:
            plan_page = request(route + '?system=ubuntu', tls=tls, headers=auth)[2]
            assert b'Ubuntu serveurs' in plan_page and b'name="preset"' in plan_page
            planned = {key: value for key, value in selection.items()
                       if key not in ('login', 'password', 'password_confirm')}
            planned.update(preset=model_id, system='ubuntu')
            assert request(route, tls=tls, form={**planned, 'system': 'rocky'}, headers=form_headers)[0] == 422
        status, task, _ = request(route, tls=tls, form=planned, headers=form_headers)
        assert status == 303 and task.startswith('/tasks/')
        action = int(task.rsplit('/', 1)[1])
        assert request(route, tls=tls, form=selection, headers=form_headers)[0] == 409
        assert request('/preseed.php?' + urlencode({'mac': mac}), source=WINDOWS_CLIENT)[0] == 404
        assert b'/pxe/linux/auto/' not in request(grub, source=OTHER_CLIENT)[2]
        menu = request(grub, source=WINDOWS_CLIENT)[2].decode()
        base = re.search(r'(/pxe/linux/auto/[0-9]+/[a-f0-9]{32}/)grub.cfg', menu)[1]
        boot, key = base.strip('/').split('/')[-2:]
        assert request(base + file, source=WINDOWS_CLIENT)[0] == 404
        selected = '/api/boot-selected?' + urlencode({'boot_id': boot, 'token': key, 'menu': 'install'})
        assert request(selected, source=WINDOWS_CLIENT)[0] == 200
        assert request(base + file, source=OTHER_CLIENT)[0] == 404
        assert request(base + file, source=OUTSIDE_CLIENT)[0] == 404
        assert request(base.replace(key, '0' * 32) + file, source=WINDOWS_CLIENT)[0] == 404
        status, _, chain = request(base + 'grub.cfg', source=WINDOWS_CLIENT)
        assert status == 200 and base.encode() in chain
        assert request(base + file, method='HEAD', source=WINDOWS_CLIENT) == (200, None, b'')
        with sqlite3.connect(database) as db:
            assert db.execute('SELECT COUNT(*) FROM installations WHERE action_id=?', (action,)).fetchone() == (0,)
        status, _, config = request(base + file, source=WINDOWS_CLIENT)
        assert status == 200 and b'fixture-long-password' not in config
        assert request(base + file, source=WINDOWS_CLIENT)[2] == config
        if image.startswith('ubuntu-'):
            assert b'autoinstall' in chain and b'ds=nocloud-net;s=' in chain
            assert request(base + 'meta-data', source=WINDOWS_CLIENT)[2] == f'instance-id: pxe-tools-{action}\n'.encode()
            settings = json.loads(config.removeprefix(b'#cloud-config\n'))['autoinstall']
            assert settings['storage']['layout']['match'] == {'path': '/dev/vda'}
            assert serial in settings['early-commands'][0][2]
            assert '/api/install-end' in settings['late-commands'][0][2]
        else:
            assert b'inst.ks=' in chain and b'inst.nosave=all_ks' in chain
            if offset == 3:
                assert f'url --url=http://{SERVER}:{HTTP}/pxe/rhel9/{rhel_sha}/'.encode() in config
            if offset > 3:
                repo = RPM_REPOSITORIES[image.rsplit('-', 1)[0]][1]
                assert f'url --url={repo}'.encode() in config and f'inst.repo={repo}'.encode() in chain
            assert b'%include /tmp/twt-deploy-storage.ks' in config
            assert b'ignoredisk --only-use=$disk1\nclearpart --all --initlabel --drives=$disk1' in config
            assert b'%pre --erroronfail' in config and serial.encode() in config
            environment = b'custom' if image.startswith('fedora-') else b'minimal'
            assert b'%packages\n@^' + environment + b'-environment\ncurl\n%end' in config
            assert b'%onerror' in config and b'%post --erroronfail' in config and b'/api/install-end' in config
        with sqlite3.connect(database) as db:
            assert db.execute('SELECT install_status FROM installations WHERE action_id=?', (action,)).fetchall() == [('in_progress',)]
            assert db.execute('SELECT status FROM actions WHERE id=?', (action,)).fetchone() == ('running',)
            token = db.execute('SELECT token FROM actions WHERE id=?', (action,)).fetchone()[0]
            snapshot = json.loads(db.execute('SELECT install_config_json FROM machines WHERE id=?', (device,)).fetchone()[0])
        password_hash = snapshot['linux_deployment']['password_hash'].encode()
        assert crypt(selection['password'].encode(), password_hash) == password_hash
        bearer = {'Authorization': 'Bearer ' + token, 'Content-Type': 'application/x-www-form-urlencoded'}
        complete = '/api/install-end?' + urlencode({'mac': mac, 'status': 'success'})
        assert request(complete, form={'first_boot': '1'}, source=WINDOWS_CLIENT, headers=bearer)[0] == 200
        assert request(base + file, source=WINDOWS_CLIENT)[0] == 404
        first_boot = '/api/internal/checkpoint?' + urlencode({'mac': mac, 'code': 'os_first_boot', 'ack': '1'})
        assert request(first_boot, form={}, source=WINDOWS_CLIENT, headers=bearer)[2] == b'accepted\n'
        assert request(first_boot, form={}, source=WINDOWS_CLIENT, headers=bearer)[2] == b'accepted\n'
        with sqlite3.connect(database) as db:
            assert db.execute('SELECT status,local_boot_source FROM machines WHERE id=?', (device,)).fetchone() == ('installed', 'pxe')
            assert db.execute("""SELECT COUNT(*) FROM machine_events
                                 WHERE action_id=? AND checkpoint='os_first_boot'""", (action,)).fetchone() == (1,)
    print('Ubuntu Autoinstall and RPM Kickstart console actions, private seeds and first-boot callbacks verified.')


def proxmox_panel(tls, auth):
    status, _, page = request('/settings/images/add', tls=tls, headers=auth)
    assert status == 200
    return page.split(b'<section id="catalog-panel-proxmox"', 1)[1].split(b'</section>', 1)[0]


def check_proxmox_catalogue(binary, root, database, tls, auth, env):
    never_refreshed = proxmox_panel(tls, auth)
    assert '« Actualiser le catalogue »'.encode() in never_refreshed
    assert b'data-catalog-entry=' not in never_refreshed

    fixture = root/'proxmox-catalogue'
    fixture.mkdir()
    for tool in ('curl', 'gpgv'):
        shutil.copyfile(ROOT/'tests/integration/fixtures/proxmox_catalog_tool.py', fixture/tool)
        (fixture/tool).chmod(0o755)
    key = ROOT/'docker/pxe-tools/keyrings/pxe-proxmox-release.gpg'
    shutil.copyfile(key, fixture/key.name)
    db_path, config = fixture/'catalogue.sqlite', fixture/'catalogue.json'
    config.write_text(json.dumps({'driver': 'sqlite', 'path': str(db_path)}))
    with sqlite3.connect(db_path) as db:
        db.executescript((ROOT/'app/db/schema.sqlite.sql').read_text())

    def refresh(rows, valid=True):
        digest_index = ''.join(f'{digest * 64}  {name}\n' for digest, name in rows)
        (fixture/'SHA256SUMS').write_text(digest_index)
        (fixture/'SHA256SUMS.asc').write_text(sha256(digest_index.encode()).hexdigest() if valid else 'invalid')
        fixture_env = {**env, 'PATH': f"{fixture}:{env['PATH']}",
                       'PXE_TEST_PROXMOX_CATALOG': str(fixture), 'TMPDIR': str(fixture)}
        assert subprocess.check_output(
            [fixture/'curl', 'https://download.proxmox.com/iso/SHA256SUMS'],
            env=fixture_env, timeout=5).decode() == digest_index
        signature = subprocess.run(
            [fixture/'gpgv', '--homedir', fixture, '--keyring', fixture/key.name,
             fixture/'SHA256SUMS.asc', fixture/'SHA256SUMS'], env=fixture_env, timeout=5)
        assert signature.returncode == (0 if valid else 1)
        subprocess.run([binary, '--refresh-catalog', config], check=True, timeout=30, env=fixture_env)
        with sqlite3.connect(db_path) as db:
            data, = db.execute("SELECT value FROM settings WHERE key='proxmox_iso_catalog'").fetchone()
        return data, json.loads(data)

    available = [('a', 'proxmox-ve_9.2-1-arm64.iso'), ('c', 'proxmox-ve_9.3-1.iso'),
                 ('d', 'proxmox-ve_9.3-1-arm64.iso'), ('9', 'proxmox-ve_9.1-1.iso'),
                 ('8', 'proxmox-ve_8.4-1.iso')]
    other = [('b', 'proxmox-backup-server_4.2-1.iso')]
    _, first = refresh(available + other + [('e', 'proxmox-ve_9.10-1.iso')])
    assert [image['version'] for image in first['images']] == [
        '9.10-1', '9.3-1', '9.3-1', '9.2-1', '9.1-1', '8.4-1', '4.2-1',
    ], first
    _, untrusted = refresh(other, valid=False)
    assert untrusted['unavailable'] and untrusted['images'] == first['images']
    _, ambiguous = refresh(available + [('f', 'proxmox-ve_9.3-1.iso')])
    assert ambiguous['unavailable'] and ambiguous['images'] == first['images']
    _, empty = refresh(other)
    assert empty['checked'] and not empty['unavailable'] and empty['images'] == [
        {'product': 'backup', 'version': '4.2-1', 'arch': 'amd64', 'sha256': 'b' * 64},
    ]
    _, refreshed = refresh(available + other)
    assert [image['version'] for image in refreshed['images']] == [
        '9.3-1', '9.3-1', '9.2-1', '9.1-1', '8.4-1', '4.2-1',
    ]
    data, offline = refresh(other, valid=False)
    assert offline['unavailable'] and offline['images'] == refreshed['images']
    with sqlite3.connect(database) as db:
        db.execute("INSERT INTO settings(key,value) VALUES('proxmox_iso_catalog',?)", (data,))
    print('Proxmox signed catalogue refresh, numeric sorting, removal and cache preservation verified with fixtures.')


def check_proxmox(binary, root, public, database, tls, auth, headers, env):
    pin = sha256(ssl.PEM_cert_to_DER_cert((root/'cert.pem').read_text())).hexdigest()
    address = f'{SERVER}:{HTTPS}'
    media = public/'netboot/proxmox/9.2-1/amd64'
    (media/'.managed-answer').write_text(json.dumps({'authority': address, 'pin': pin}))
    endpoint = '/settings/images/proxmox'
    catalogue = '/settings/images/add'
    panel = proxmox_panel(tls, auth)
    assert b'data-catalog-versions="proxmox"' in panel
    assert b'<select name="image"' not in panel and b'9.10-1' not in panel
    assert 'La source Proxmox VE est indisponible'.encode() in panel
    assert b'8 Gio' in panel and b'6 Gio' in panel
    assert b'href="https://download.proxmox.com/iso/"' in panel
    for series in (b'9', b'8'):
        assert b'<th scope="rowgroup" colspan="3">Proxmox VE ' + series in panel
    assert (panel.index(b'class="catalog-version">9.3-1') < panel.index(b'class="catalog-version">9.2-1')
            < panel.index(b'class="catalog-version">8.4-1'))
    assert 'Dernière version'.encode() in panel
    assert b'data-catalog-entry="proxmox:8.4-1/amd64" data-catalog-state="unsupported"' in panel
    assert b'value="proxmox:8.4-1/amd64"' not in panel
    assert b'value="proxmox:9.2-1/amd64"' not in panel

    def cell(arch):
        body = proxmox_panel(tls, auth)
        return body.split(f'data-catalog-entry="proxmox:9.3-1/{arch}"'.encode(), 1)[1].split(b'</td>', 1)[0]

    for arch, name in (('amd64', 'Intel / AMD 64 bits'), ('arm64', 'ARM 64 bits')):
        choice = cell(arch)
        assert f'type="checkbox" form="catalog-selection" name="image" value="proxmox:9.3-1/{arch}"'.encode() in choice
        assert f'aria-label="Proxmox VE 9.3-1 · {name}"'.encode() in choice

    for unavailable in ('8.4-1/amd64', '9.1-1/amd64', '9.10-1/amd64', '9.2-1/amd64'):
        assert request(endpoint, tls=tls, form={'image': unavailable}, headers=headers)[0] == 409
    assert request(endpoint, tls=tls, form=[('image','9.3-1/amd64'), ('image','9.2-1/arm64')],
                   headers=headers)[0] == 422
    assert request(MEDIA, tls=tls, headers=headers, form={
        'kind': 'proxmox', 'source': 'amd64', 'profile': f'{address}:{pin}', 'sha256': 'c' * 64,
    })[0] == 422
    status, job, _ = request(endpoint, tls=tls, form={'arch':'arm64'}, headers=headers)
    assert status == 303 and job.startswith('/jobs/')
    with sqlite3.connect(database) as db:
        row = db.execute('SELECT value FROM settings WHERE key=?',
                         ('media_import_request_'+job.rsplit('/', 1)[1],)).fetchone()
        queued = json.loads(row[0])
        assert queued['source'] == 'arm64' and queued['profile'] == f'{address}:{pin}'
        assert queued['proxmox_version'] == '9.2-1' and queued['sha256'] == 'a' * 64

    with sqlite3.connect(database) as db:
        debian = db.execute(
            "INSERT INTO catalog_entries(distro,version_full,arch) VALUES ('debian','13.98','amd64')",
        ).lastrowid
    selection = [('image', str(debian)), ('image', 'proxmox:9.3-1/amd64'),
                 ('image', 'proxmox:9.3-1/arm64')]

    def queued_proxmox(db):
        requests = ((key.removeprefix('media_import_request_'), json.loads(value))
                    for key, value in db.execute(
                        "SELECT key,value FROM settings WHERE key GLOB 'media_import_request_*'",
                    ))
        return {entry['source']: (job, entry) for job, entry in requests
                if entry['kind'] == 'proxmox' and entry.get('proxmox_version') == '9.3-1'}

    assert request(catalogue, tls=tls, form=[*selection, ('image', 'proxmox:9.10-1/amd64')],
                   headers=headers)[0] == 409
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT id FROM os_images WHERE version_full='13.98'").fetchone() is None
        assert queued_proxmox(db) == {}
    assert request(catalogue, tls=tls, form=selection, headers=headers)[:2] == (
        303, '/settings/images?view=transfers',
    )
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT status FROM os_images WHERE version_full='13.98'").fetchone() == ('pending',)
        queued = queued_proxmox(db)
        assert queued.keys() == {'amd64', 'arm64'}
        for arch, digest in (('amd64', 'c'), ('arm64', 'd')):
            job, entry = queued[arch]
            assert db.execute("SELECT status FROM init_jobs WHERE id=?", (job,)).fetchone() == ('pending',)
            assert entry['sha256'] == digest * 64 and entry['profile'] == f'{address}:{pin}'
    assert b'data-catalog-state="pending"' in cell('amd64')
    assert b'data-catalog-state="pending"' in cell('arm64')
    job = queued['amd64'][0]
    location = f'/jobs/{job}'
    fixture = root/'proxmox-scripts'
    fixture.mkdir()
    shutil.copyfile(ROOT/'tests/integration/fixtures/proxmox_media_worker.py', fixture/'prepare-pxe-media.py')
    subprocess.run([binary, '--run-media-import', database, job, fixture], check=True, timeout=30, env={
        **env, 'PXE_TEST_PROXMOX_SCRIPTS': str(ROOT/'docker/worker/scripts'),
        'PXE_TEST_PROXMOX_DB': str(database), 'PXE_TEST_PROXMOX_JOB': job,
    })
    progress = [(int(percent), message) for percent, message in (
        line.split(' ', 1) for line in (root/'proxmox-progress').read_text().splitlines())]
    assert progress == [
        *((percent, 'Téléchargement de l’ISO Proxmox VE') for percent in (15, 35, 55, 80)),
        (85, 'Vérification de l’empreinte SHA-256 de l’ISO'),
        (88, 'Téléchargement et vérification de l’assistant Proxmox VE'),
        (90, 'Préparation de l’ISO et des fichiers de démarrage PXE'),
        (95, 'Enregistrement du média dans le stockage PXE'),
    ]
    assert 'Proxmox VE 9.3-1 amd64 prêt'.encode() in request(location, tls=tls, headers=auth)[2]
    prepared = public/'netboot/proxmox/9.3-1/amd64'
    assert (prepared/'source.iso').read_bytes() == b'fixture Proxmox 9.3-1'
    assert json.loads((prepared/'.managed-answer').read_text()) == {
        'authority': address, 'pin': pin, 'source_sha256': 'c' * 64,
    }
    assert b'data-catalog-state="downloaded"' in cell('amd64')
    with sqlite3.connect(database) as db:
        db.execute("UPDATE init_jobs SET status='failed' WHERE id=?", (queued['arm64'][0],))
    failed = cell('arm64')
    assert b'data-catalog-state="failed"' in failed
    assert b'value="proxmox:9.3-1/arm64"' in failed
    with sqlite3.connect(database) as db:
        mac = '02:00:00:00:73:01'
        inventory = {'boot_mac': mac, 'discovery_ip': WINDOWS_CLIENT,
                     'inventory': {'boot_mode': 'UEFI'}, 'disks': [{'name': 'vda', 'serial': 'PVE-PXE'}]}
        device = db.execute("""INSERT INTO machines(mac,status,boot_arch,inventory_json)
                               VALUES (?,'discovered','amd64',?) RETURNING id""", (mac,json.dumps(inventory))).fetchone()[0]
    route = f'/admin/inventaire/{device}/install/linux'
    page = request(route, tls=tls, headers=auth)[2]
    assert b'Proxmox VE 9.2-1' in page and b'Proxmox VE 9.3-1' in page
    form = {'image': 'proxmox-9.3-1', 'disk': '/dev/vda:PVE-PXE', 'hostname': 'pve01.example.test',
            'login': '', 'proxmox_email': 'admin@example.test', 'password': 'fixture-proxmox-password',
            'password_confirm': 'fixture-proxmox-password', 'confirm': 'yes'}
    assert request(route, tls=tls, form={**form, 'disk': '/dev/vda:WRONG'}, headers=headers)[0] == 409
    status, task, _ = request(route, tls=tls, form=form, headers=headers)
    assert status == 303
    action = int(task.rsplit('/',1)[1])
    public_request = {'source': WINDOWS_CLIENT}
    secure = {**public_request, 'host': SERVER, 'tls': tls}
    grub = '/grub.php?'+urlencode({'mac': mac, 'arch': 'amd64'})
    answer = '/pxe/proxmox/answer'
    identity = {'network_interfaces': [{'link': 'eth0', 'mac': mac}]}
    assert request(answer, json_body=identity, **secure)[0] == 404
    menu = request(grub, **public_request)[2].decode()
    base = re.search(r'(/pxe/linux/auto/[0-9]+/[a-f0-9]{32}/)grub.cfg', menu)[1]
    boot, key = base.strip('/').split('/')[-2:]
    selected = '/api/boot-selected?'+urlencode({'boot_id':boot,'token':key,'menu':'install'})
    assert request(selected, **public_request)[0] == 200
    boot_config = request(base+'grub.cfg', **public_request)[2]
    assert b'proxmox-start-auto-installer' in boot_config
    assert b'/netboot/proxmox/9.3-1/amd64/source.iso' in boot_config
    assert request(answer, json_body=identity, **public_request)[0] == 404
    assert request(answer, json_body={'network_interfaces':[]}, **secure)[0] == 404
    assert request(answer, json_body=identity, **{**secure,'source':OTHER_CLIENT})[0] == 404
    status, cache, body = request(answer, json_body=identity, response_header='Cache-Control', **secure)
    assert status == 200 and cache == 'no-store' and b'fixture-proxmox-password' not in body
    parsed = tomllib.loads(body.decode())
    assert parsed['global']['fqdn'] == 'pve01.example.test'
    serial = '[Pp][Vv][Ee]-[Pp][Xx][Ee]'
    assert parsed['disk-setup']['filter'] == {
        'ID_SERIAL_SHORT': serial, 'ID_SCSI_SERIAL': serial, 'ID_SERIAL': serial}
    assert parsed['disk-setup']['filter-match'] == 'any'
    hook = f'/pxe/proxmox/hook/{boot}/{key}'
    assert parsed['first-boot']['url'] == f'https://{address}{hook}'
    assert parsed['first-boot']['cert-fingerprint'] == pin
    assert request(hook, **{**secure, 'source':OTHER_CLIENT})[0] == 404
    assert b'pveproxy.service' in request(hook, **secure)[2]
    complete = f'/pxe/proxmox/complete/{action}'
    assert request(complete, json_body={'token':'wrong'}, **secure)[0] == 404
    token = parsed['post-installation-webhook']['auth-token']
    assert request(complete, json_body={'token':token}, **secure)[0] == 200
    assert request(answer, json_body=identity, **secure)[0] == 404
    checkpoint = '/api/internal/checkpoint?'+urlencode({'mac': mac,'code':'os_first_boot','ack':'1'})
    assert request(checkpoint, form={}, headers={'Authorization':'Bearer '+token}, **public_request)[2] == b'accepted\n'
    print('Proxmox VE 9.3-1 selection, transfer and preparation progress, PXE answer, disk selection and callbacks verified with a fixture.')


def create_iso(path, tree, files):
    tree.mkdir()
    for name, data in files.items():
        target = tree / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    subprocess.run(['genisoimage', '-R', '-o', path, tree], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return sha256(path.read_bytes()).hexdigest()



def check_redhat_download(binary, root, public, database, tls, auth, headers, env, fixture_iso, digest):
    route = '/settings/images/rhel'
    catalogue = '/settings/images/add'
    status, _, page = request(catalogue, tls=tls, headers=auth)
    assert status == 200
    panel = page.split(b'<section id="catalog-panel-rhel9"', 1)[1].split(b'</section>', 1)[0]
    assert b'data-catalog-versions="rhel9"' in panel and b'id="rhel-token"' not in page
    assert all(f'value="rhel9:{version}-{arch}"'.encode() in panel
               for version in ('9.9', '9.8') for arch in ('amd64', 'arm64'))
    assert request(route, tls=tls)[0] == 401
    assert request(route, tls=tls, headers=auth)[:2] == (303, catalogue + '#catalog-panel-rhel9')
    with sqlite3.connect(database) as db:
        jobs, = db.execute("SELECT COUNT(*) FROM init_jobs WHERE job_type='media:prepare:rhel'").fetchone()
    status, _, doc = request(catalogue, tls=tls, form={'image': 'rhel9:9.9-amd64'}, headers=headers)
    assert status == 200 and b'Generate Token' in doc and b'type="password"' in doc
    assert b'<input type="hidden" name="image" value="9.9-amd64">' in doc
    assert b'data-rhel-import="9.9-amd64"' in doc and b'id="rhel-source-9.9-amd64" name="source"' in doc
    assert b'value="9.9-arm64"' not in doc and b'action="/settings/images/rhel"' in doc
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT COUNT(*) FROM init_jobs WHERE job_type='media:prepare:rhel'").fetchone() == (jobs,)
    form = {'image': '9.9-amd64', 'token': 'fixture.redhat.token'}
    assert request(route, tls=tls, form=form, headers=auth)[0] == 403
    for patch in ({'image': '10.3-amd64'}, {'token': 'invalid/opaque-proof'}, {'sha256': 'a'*64}):
        status, _, doc = request(route, tls=tls, form={**form, **patch}, headers=headers)
        assert status in (400, 422) and b'opaque-proof' not in doc

    fixture_scripts = root/'redhat-scripts'
    fixture_scripts.mkdir()
    # Only the test runner substitutes the upstream connection. The real worker still handles
    # credentials, allowlisting, digest verification and extraction without production overrides.
    fixture_scripts.joinpath('prepare-pxe-media.py').write_text(f"""
import importlib.util
from io import BytesIO
import json
from pathlib import Path
import sys
from urllib.parse import parse_qs

spec = importlib.util.spec_from_file_location("media", {str(ROOT/'docker/worker/scripts/prepare-pxe-media.py')!r})
media = importlib.util.module_from_spec(spec)
spec.loader.exec_module(media)
request = json.load(sys.stdin)
assert request["redhat_token"] == "fixture.redhat.token"
assert request["redhat_token"] not in sys.argv
case = Path({str(root/'redhat-case')!r}).read_text()
iso = Path({str(fixture_iso)!r}).read_bytes()
calls = []

class Response(BytesIO):
    def __init__(self, status, payload=b""):
        super().__init__(payload)
        self.status = status
        self.length = str(len(payload))

    def getheader(self, key):
        return self.length if key == "Content-Length" else None

class RedHat:
    def __init__(self, host, timeout):
        self.host = host
        calls.append(host)

    def request(self, method, path, body=None, headers=None):
        if self.host == "sso.redhat.com":
            assert method == "POST" and path.endswith("/token")
            assert parse_qs(body) == {{"refresh_token": ["fixture.redhat.token"],
                                       "client_id": ["rhsm-api"], "grant_type": ["refresh_token"]}}
            self.response = Response(400 if case == "refused" else 200, b'{{"access_token":"fixture.short.token"}}')
        elif self.host == "api.access.redhat.com":
            assert method == "GET" and path == "/management/v1/images/" + request["sha256"] + "/download"
            assert headers["Authorization"] == "Bearer fixture.short.token" and body is None
            hostname = "untrusted.invalid" if case == "redirect" else "access.cdn.redhat.com"
            url = "https://" + hostname + "/redhat.iso?proof=opaque-proof"
            self.response = Response(200, json.dumps({{"body": {{"href": url}}}}).encode())
        elif self.host == "access.cdn.redhat.com":
            assert method == "GET" and path == "/redhat.iso?proof=opaque-proof"
            assert headers is None and body is None
            self.response = Response(200, iso)
        else:
            raise AssertionError("Untrusted source contacted")

    def getresponse(self):
        return self.response

    def close(self):
        self.response.close()

media.PublicHttpsConnection = RedHat
try:
    summary = media.prepare(request, Path({str(public)!r}), lambda percent: print(f"progress:{{percent}}", flush=True))
except media.MediaError as error:
    if case == "refused":
        assert calls == ["sso.redhat.com"]
    elif case == "redirect":
        assert calls == ["sso.redhat.com", "api.access.redhat.com"]
    else:
        assert calls == ["sso.redhat.com", "api.access.redhat.com", "access.cdn.redhat.com"]
    print(error)
    sys.exit(1)
print(summary)
""", encoding='utf-8')
    official_digest = '9833bfb1888a307228cc2487912c0529d5253ffe96c79ef1a5219011e4ab067e'
    for case, expected_state, expected_progress, expected_message in [
        ('refused', 'failed', 10, 'Jeton API Red Hat refusé'),
        ('redirect', 'failed', 15, 'hôte HTTPS'),
        ('mismatch', 'failed', 85, 'empreinte SHA-256'),
        ('success', 'success', 100, 'prêt dans le menu PXE'),
    ]:
        (root/'redhat-case').write_text(case)
        status, location, _ = request(route, tls=tls, form=form, headers=headers)
        assert status == 303 and location.startswith('/jobs/')
        job = location.rsplit('/', 1)[1]
        key = f'media_import_request_{job}'
        with sqlite3.connect(database) as db:
            saved, = db.execute('SELECT value FROM settings WHERE key=?', (key,)).fetchone()
            assert form['token'] not in saved
            data = json.loads(saved)
            assert data['sha256'] == official_digest
            # Substitute the synthetic ISO's content digest once catalogue selection is verified.
            if case == 'success':
                data['sha256'] = digest
                db.execute('UPDATE settings SET value=? WHERE key=?', (json.dumps(data), key))
        queued = request(location, tls=tls, headers=auth)[2]
        assert b'<progress' in queued
        assert request(location+'/status', tls=tls, headers=auth)[0] == 200
        subprocess.run([binary, '--run-media-import', database, job, fixture_scripts], check=True, env=env)
        with sqlite3.connect(database) as db:
            assert db.execute('SELECT value FROM settings WHERE key=?', (key,)).fetchone() is None
            assert db.execute('SELECT value FROM settings WHERE key=?',
                              (f'rhel_dvd_job_{job}',)).fetchone() == (official_digest,)
            state, percent, message = db.execute(
                'SELECT status,progress_percent,message FROM init_jobs WHERE id=?', (job,)).fetchone()
            assert (state, percent) == (expected_state, expected_progress), (case, state, percent, message)
            assert expected_message in message and 'fixture.redhat.token' not in message and 'opaque-proof' not in message
        if state == 'failed':
            doc = request(location, tls=tls, headers=auth)[2]
            assert b'Relancer avec un jeton Red Hat' in doc and b'/api/init-retry-job/' not in doc
            request('/api/init-retry-job/' + job, tls=tls, form={}, headers=headers)
            with sqlite3.connect(database) as db:
                assert db.execute('SELECT status FROM init_jobs WHERE id=?', (job,)).fetchone() == ('failed',)
    assert (public/'media/rhel9'/digest/'.pxe-media.json').is_file()
    print('Verified authenticated RHEL download, private token handling, failure recovery and PXE preparation.')


def check_media(binary, root, public, database, tls, auth, headers, env):
    inbox = public / 'media/inbox'
    inbox.mkdir(mode=0o700, parents=True)
    def submit(kind, source, digest, profile='', expected='success', expected_progress=None):
        form = {'kind': kind, 'source': source, 'sha256': digest, 'profile': profile}
        if kind == 'rhel9':
            assert request(MEDIA, tls=tls, form=form, headers=headers)[0] == 422
            form['confirm'] = 'yes'
        status, location, _ = request(MEDIA, tls=tls, form=form, headers=headers)
        assert status == 303 and location.startswith('/jobs/')
        # Windows media add a query that keeps the images navigation open.
        job = location.rsplit('/', 1)[1].partition('?')[0]
        if kind == 'windows-iso':
            page = request(location, tls=tls, headers=auth)[2]
            assert b'Journal de la pr' in page and 'Tâche ajoutée à la file'.encode() in page
            assert request(f'/jobs/{job}/status', tls=tls, headers=auth)[0] == 200
        if source.startswith('https://'):
            with sqlite3.connect(database) as db:
                saved = db.execute('SELECT value FROM settings WHERE key=?', (f'media_import_request_{job}',)).fetchone()[0]
                assert source not in saved and 'opaque-proof' not in saved
        subprocess.run([binary, '--run-media-import', database, job, ROOT/'docker/worker/scripts'],
                       check=True, env=env)
        with sqlite3.connect(database) as db:
            state, message, progress, log = db.execute(
                'SELECT status,message,progress_percent,log FROM init_jobs WHERE id=?', (job,)).fetchone()
            assert state == expected, (state, message)
            if expected_progress is not None:
                assert progress == expected_progress
            assert 'opaque-proof' not in message and 'opaque-proof' not in log
            assert ('Terminé' if state == 'success' else 'Échec') in log and message in log
        return message

    assert request(MEDIA, tls=tls)[0] == 401
    assert request(MEDIA, tls=tls, headers=auth)[0] == 200
    bad = {'kind':'rhel9', 'source':'../private.iso', 'sha256':'a'*64, 'profile':''}
    assert request(MEDIA, tls=tls, form=bad, headers=headers)[0] == 422
    assert request(MEDIA, tls=tls, form={**bad, 'source':'https://unauthorized.invalid/DVD.iso'}, headers=headers)[0] == 422
    boot = {name: name.encode() for name in ('images/install.img', 'images/pxeboot/vmlinuz', 'images/pxeboot/initrd.img')}
    boot['images/pxeboot/vmlinuz'] = b'MZ fixture kernel'
    checksums = ''.join(f'{name} = sha256:{sha256(data).hexdigest()}\n' for name, data in boot.items())
    treeinfo = f'[general]\narch = x86_64\nfamily = Red Hat Enterprise Linux\nversion = 9.9\n[checksums]\n{checksums}'.encode()
    rhel_sha = create_iso(inbox/'rhel9.iso', root/'rhel-tree', {
        **boot, '.treeinfo': treeinfo, 'BaseOS/repodata/repomd.xml': b'baseos',
        'AppStream/repodata/repomd.xml': b'appstream', 'BaseOS/Packages/example-0^20260728.rpm': b'fixture-rpm',
    })
    assert 'SHA-256' in submit('rhel9', 'rhel9.iso', 'a'*64, expected='failed')
    check_redhat_download(binary, root, public, database, tls, auth, headers, env, inbox/'rhel9.iso', rhel_sha)
    submit('rhel9', 'absent.iso', rhel_sha)
    prefix = f'/pxe/rhel9/{rhel_sha}/'
    assert prefix.encode() in request('/pxe/linux/amd64/grub.cfg', source=WINDOWS_CLIENT)[2]
    assert prefix.encode() not in request('/pxe/linux/arm64/grub.cfg', source=WINDOWS_CLIENT)[2]
    assert request(prefix+'.treeinfo', source=WINDOWS_CLIENT)[2] == treeinfo
    assert request(prefix+'.treeinfo', source=OUTSIDE_CLIENT)[0] == 403
    assert request(prefix+'BaseOS/Packages/example-0%5E20260728.rpm', source=WINDOWS_CLIENT,
                   headers={'Range':'bytes=0-6'}) == (206, None, b'fixture')
    assert request(prefix+'.pxe-media.json', source=WINDOWS_CLIENT)[0] == 404
    assert request(prefix+'BaseOS/../../inbox/rhel9.iso', source=WINDOWS_CLIENT)[0] == 404

    image = b'MSWIM\0\0\0fixture Windows image'
    digest = sha256(image).hexdigest()
    class Download(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            if self.path == '/redirect':
                self.send_response(302)
                self.send_header('Location', '/install.wim?signature=opaque-proof')
                self.end_headers()
            elif self.path == '/install.wim?signature=opaque-proof':
                self.send_response(200)
                self.send_header('Content-Length', str(len(image)))
                self.end_headers()
                self.wfile.write(image)
            else:
                self.send_error(404)

    source_tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    source_tls.load_cert_chain(root/'cert.pem', root/'key.pem')
    with ThreadingHTTPServer((CDN, 443), Download) as cdn:
        cdn.socket = source_tls.wrap_socket(cdn.socket, server_side=True)
        thread = Thread(target=cdn.serve_forever, daemon=True)
        thread.start()
        try:
            assert digest in submit('windows-wim', f'https://{CDN}/redirect', digest)
            message = submit('windows-esd', 'https://localhost/private?signature=opaque-proof',
                             'b'*64, expected='failed')
            assert 'adresse publique' in message
        finally:
            cdn.shutdown()
            thread.join()
    iso = create_iso(inbox/'windows.iso', root/'windows-tree', {'sources/install.wim': image})
    assert 'SHA-256' in submit('windows-iso', 'windows.iso', 'a'*64, expected='failed', expected_progress=85)
    malformed = create_iso(inbox/'windows-no-install.iso', root/'windows-no-install-tree', {'sources/boot.wim': image})
    assert 'sources/install.wim' in submit('windows-iso', 'windows-no-install.iso', malformed, expected='failed', expected_progress=90)
    assert digest in submit('windows-iso', 'windows.iso', iso)
    assert digest in submit('windows-iso', 'missing.iso', iso)
    binaries = {name: name.encode() for name in ('wimboot','BCD','boot.sdi','boot.wim')}
    metadata = {'edition':'Professional', 'edition_label':'Importée Pro', 'image_index':6,
                'install_image':'install.wim', 'install_sha256':digest}
    for name, key in zip(binaries, ('wimboot_sha256','bcd_sha256','boot_sdi_sha256','winpe_sha256')):
        metadata[key] = sha256(binaries[name]).hexdigest()
    def winpe_archive(profile, edition):
        name = f'{profile}.zip'
        archive = inbox / name
        manifest = {**metadata, **edition,
                    'install_image_uri': f'http://192.0.2.1/pxe/windows/{profile}/install.wim'}
        with ZipFile(archive, 'w') as output:
            output.writestr('case.json', json.dumps(manifest))
            for asset, data in binaries.items():
                output.writestr('boot/' + asset, data)
        return name, sha256(archive.read_bytes()).hexdigest()

    professional, pro_sha = winpe_archive('kit-local', {})
    home, home_sha = winpe_archive('kit-home', {'edition': 'Core', 'edition_label': 'Importée Famille', 'image_index': 1})
    assert 'correspondre' in submit('winpe', professional, pro_sha, 'id-incorrect', expected='failed')
    submit('winpe', professional, pro_sha, 'kit-local')
    submit('winpe', home, home_sha, 'kit-home')
    submit('winpe', 'missing.zip', pro_sha, 'kit-local')
    cache = public/'media/windows-cache'/digest/'install.wim'
    assert all((public/'winpe/amd64'/profile/'install.wim').stat().st_ino == cache.stat().st_ino
               for profile in ('kit-local', 'kit-home'))
    assert 'Importée Pro'.encode() in request(SETTINGS, tls=tls, headers=auth)[2]
    assert request(SETTINGS, tls=tls, form={'edition':'kit-local'}, headers=headers)[0] == 303
    assert b'/pxe/windows/kit-local/' in request(BOOT, source=WINDOWS_CLIENT)[2]
    assert request('/pxe/windows/kit-local/install.wim', source=WINDOWS_CLIENT)[2] == image
    assert request('/pxe/windows/kit-local/install.wim', source=OTHER_CLIENT)[0] == 404
    assert request('/media/inbox/windows.iso', source=WINDOWS_CLIENT)[0] == 404
    print('Verified media preparation, approved HTTPS redirection, RHEL PXE tree, Windows deduplication and live WinPE selection.')
    return rhel_sha


def verify_access(secure, private, admin, database):
    users, tokens, api = '/admin/access/users', '/admin/access/tokens', '/api/v1'
    profile, personal = '/admin/profile', '/admin/profile/tokens'

    def form(path, fields, headers=admin, **kwargs):
        return request(path, **secure, headers=headers, form=fields, **kwargs)

    def secret(response):
        assert response[0] == 200 and response[1] == 'no-store', response[0]
        return re.search(rb'>\s*(pxe_[0-9a-f]{64})</textarea>', response[2])[1].decode()

    def bearer(token):
        return {'Authorization': f'Bearer {token}', 'Content-Type': 'application/json'}

    def api_call(path, token, **kwargs):
        return request(api+path, **secure, headers=bearer(token), **kwargs)

    credentials = {'username':'observer', 'password':'fixture-observer-password'}
    observer = {'Authorization': 'Basic '+base64.b64encode(b'observer:fixture-observer-password').decode(),
                'Origin': admin['Origin'], 'Content-Type': admin['Content-Type']}
    assert request(users, **secure, headers=admin)[0] == 200
    assert form(users, {'action':'create', **credentials, 'scope':'devices.read'})[:2] == (303, users)
    assert request('/admin/', **secure, headers=observer)[:2] == (302, '/admin/inventaire')
    visible = request('/admin/inventaire', **secure, headers=observer)
    assert visible[0] == 200 and personal.encode() in visible[2] and users.encode() not in visible[2]
    assert re.search(rb'<span class="profile-name"[^>]*>observer</span>', visible[2])
    assert b'action="/logout"' in visible[2]
    assert request(profile, **secure)[0] == 401
    identity = request(profile, **secure, headers=observer)
    assert identity[0] == 200 and b'<h1>Mon profil</h1>' in identity[2] and b'name="current"' in identity[2]
    assert request(users, **secure, headers=observer)[0] == 403
    assert form(users, {'action':'create', 'username':'intrus', 'password':'fixture-attacker-password',
                        'admin':'1'}, observer)[0] == 403
    assert form('/admin/inventaire', {'mac':'02:00:00:00:20:01'}, observer)[0] == 403
    images_user = {'username': 'media-editor', 'password': 'fixture-media-editor-password'}
    assert form(users, {'action': 'create', **images_user, 'scope': 'images.write'})[:2] == (303, users)
    media_editor = {**admin, 'Authorization': 'Basic '+base64.b64encode(
        b'media-editor:fixture-media-editor-password').decode()}
    redhat = '/settings/images/rhel'
    assert request(redhat, **secure, headers=observer)[0] == 403
    assert request(redhat, **secure, headers=media_editor)[:2] == (
        303, '/settings/images/add#catalog-panel-rhel9',
    )
    with sqlite3.connect(database) as db:
        redhat_job, other_job = [
            db.execute("INSERT INTO init_jobs(job_type,status) VALUES(?,'success') RETURNING id", (kind,)).fetchone()[0]
            for kind in ('media:prepare:rhel', 'media:prepare')
        ]
    for suffix in ('', '/status', '/poll'):
        assert request(f'/jobs/{redhat_job}{suffix}', **secure, headers=media_editor)[0] == 200
        assert request(f'/jobs/{other_job}{suffix}', **secure, headers=media_editor)[0] == 403
        assert request(f'/jobs/{redhat_job}{suffix}', **secure, headers=observer)[0] == 403
    assert form(f'/api/init-retry-job/{redhat_job}', {}, media_editor)[0] == 403
    reader = {'username': 'jobs-reader', 'password': 'fixture-jobs-reader-password'}
    assert form(users, {'action': 'create', **reader, 'scope': 'jobs.read'})[:2] == (303, users)
    jobs_reader = {**admin, 'Authorization': 'Basic '+base64.b64encode(
        b'jobs-reader:fixture-jobs-reader-password').decode()}
    with sqlite3.connect(database) as db:
        db.execute("UPDATE init_jobs SET log='Fixture private task log' WHERE id=?", [other_job])
    code, _, board = request('/jobs', **secure, headers=jobs_reader)
    assert code == 200 and b'jobs-board--split' not in board and b'Fixture private task log' not in board
    assert request(f'/jobs/{other_job}', **secure, headers=jobs_reader)[0] == 403
    assert request('/jobs', **secure, headers=media_editor)[0] == 403
    assert b'jobs-board--split' not in request(f'/jobs/{redhat_job}', **secure, headers=media_editor)[2]
    with sqlite3.connect(database) as db:
        owner = db.execute("SELECT id FROM users WHERE username='observer'").fetchone()[0]
        first_admin = db.execute("SELECT id FROM users WHERE username='lan-admin'").fetchone()[0]
        assert db.execute('SELECT password_hash,managed_password_hash IS NOT NULL FROM users WHERE id=?',
                          [owner]).fetchone() == ('!', 1)
    assert form(users, {'action':'update', 'id':first_admin, 'enabled':'1'})[0] == 409
    assert form(tokens, {'action':'create', 'name':'test', 'days':'1','scope':'jobs.read'}, observer)[0] == 422
    assert form(tokens, {'action':'create', 'name':'test', 'days':'1','scope':'admin'}, observer)[0] == 422
    outside = {**observer, 'Origin':'https://outside.example'}
    assert form(tokens, {'action':'create', 'name':'test', 'days':'1','scope':'devices.read'}, outside)[0] == 403
    issued = secret(form(personal, {'action':'create','name':'Inventaire seul','days':'1','scope':'devices.read'},
                         observer, response_header='Cache-Control'))
    assert issued.encode() not in request(tokens, **secure, headers=observer)[2]
    with sqlite3.connect(database) as db:
        token_id, digest = db.execute('SELECT id,secret_hash FROM api_tokens WHERE user_id=?', [owner]).fetchone()
        assert digest == sha256(issued.encode()).digest()
    assert b'Inventaire seul' in request(personal, **secure, headers=observer)[2]
    assert b'Inventaire seul' not in request(personal, **secure, headers=admin)[2]
    assert b'Inventaire seul' in request(tokens, **secure, headers=admin)[2]
    assert form(personal, {'action':'revoke','id':token_id}, admin)[0] == 404

    login = form('/login', credentials, response_header='Set-Cookie')
    assert login[0] == 303 and login[1]
    cookie = {'Cookie':login[1].split(';', 1)[0]}
    assert request('/admin/inventaire', **secure, headers=cookie)[0] == 200
    assert request(api+'/devices', **secure, headers=cookie)[0] == 401
    assert api_call('/devices', issued)[0] == 200
    assert api_call('/jobs', issued)[0] == 403
    assert api_call('/devices', issued, json_body={'mac':'02:00:00:00:20:01'})[0] == 403
    assert request('/admin/inventaire', **secure, headers=bearer(issued))[0] == 401
    assert request(api+'/devices', **private, headers=bearer(issued))[0] == 404
    other = form('/login', credentials, response_header='Set-Cookie')
    other_cookie = {'Cookie':other[1].split(';', 1)[0]}
    browser = {**cookie, 'Origin':admin['Origin'], 'Content-Type':admin['Content-Type']}
    new_password = 'fixture-renewed-observer-password'
    change = {'current':credentials['password'], 'password':new_password, 'confirm':new_password}
    assert form(profile, change, {**browser, 'Origin':'https://outside.example'})[0] == 403
    assert form(profile, {**change, 'current':'incorrect-password'}, browser)[0] == 422
    assert form(profile, {**change, 'confirm':'other-confirmation'}, browser)[0] == 422
    changed = form(profile, change, browser, response_header='Set-Cookie')
    assert changed[0] == 303 and changed[1] and changed[1].split(';', 1)[0] != cookie['Cookie']
    renewed = {'Cookie':changed[1].split(';', 1)[0]}
    confirmed = request(profile+'?password=updated', **secure, headers=renewed)
    assert confirmed[0] == 200 and 'Mot de passe modifié'.encode() in confirmed[2]
    assert request(profile, **secure, headers=other_cookie)[0] == 401
    assert request(profile, **secure, headers=cookie)[0] == 401
    assert request(profile, **secure, headers=observer)[0] == 401
    observer['Authorization'] = 'Basic '+base64.b64encode(f'observer:{new_password}'.encode()).decode()
    assert api_call('/devices', issued)[0] == 200
    rotated = secret(form(personal, {'action':'rotate','id':token_id,'scope':'devices.read'},
                           observer, response_header='Cache-Control'))
    assert rotated != issued and api_call('/devices', issued)[0] == 401
    assert api_call('/devices', rotated)[0] == 200
    assert form(personal, {'action':'revoke','id':token_id}, observer)[:2] == (303, personal)
    assert api_call('/devices', rotated)[0] == 401

    operator = secret(form(tokens, [('action','create'),('name','Automatisation'),('days','2'),
                                    ('scope','devices.read'),('scope','devices.write'),('scope','devices.power')],
                           response_header='Cache-Control'))
    created = api_call('/devices', operator, json_body={'mac':'02:00:00:00:20:01','hostname':'fixture-api'})
    assert created[0] == 201
    device = json.loads(created[2])['id']
    assert created[1] == f'{api}/devices/{device}'
    assert json.loads(api_call(f'/devices/{device}', operator)[2])['hostname'] == 'fixture-api'
    assert api_call(f'/devices/{device}/actions/reboot', operator, json_body={})[0] == 202
    assert api_call('/jobs', operator)[0] == 403
    assert form(tokens, {'action':'revoke','id':token_id+1}, observer)[0] == 404
    assert form(tokens, {'action':'rotate','id':token_id+1,'scope':'devices.read'}, observer)[0] == 404
    pending = secret(form(tokens, {'action':'create','name':'Interdit après désactivation','days':'1','scope':'devices.read'},
                          observer, response_header='Cache-Control'))
    assert form(users, {'action':'update','id':owner,'enabled':'1'})[:2] == (303, users)
    assert api_call('/devices', pending)[0] == 401
    assert form(users, {'action':'update','id':owner,'enabled':'1','scope':'devices.read'})[:2] == (303, users)
    assert api_call('/devices', pending)[0] == 401
    assert form(users, {'action':'update','id':owner,'scope':'devices.read'})[:2] == (303, users)
    assert request('/admin/inventaire', **secure, headers=observer)[0] == 401
    assert form(users, {'action':'update','id':owner,'enabled':'1','scope':'devices.read'})[:2] == (303, users)
    assert request('/admin/inventaire', **secure, headers=cookie)[0] in (302, 401)
    with sqlite3.connect(database) as db:
        db.execute('UPDATE api_tokens SET expires_at=unixepoch() WHERE user_id=?', [first_admin])
    assert api_call('/devices', operator)[0] == 401

    fields = {'action': 'create', 'scope': 'devices.read'}
    page = request(personal, **secure, headers=observer)[2]
    assert b'data-form-open' in page and b'option value="30d" selected' in page and b'Retour au profil' in page
    for validity, duration in (('24h', 1), ('7d', 7), ('30d', 30), ('90d', 90)):
        now = int(time.time())
        secret(form(personal, {**fields, 'name': validity, 'validity': validity},
                    observer, response_header='Cache-Control'))
        with sqlite3.connect(database) as db:
            expires_at, = db.execute('SELECT expires_at FROM api_tokens WHERE user_id=? AND name=?',
                                     [owner, validity]).fetchone()
        assert now <= expires_at - duration * 86400 <= int(time.time())
    deadline = (int(time.time()) + 86400) // 60 * 60
    local_clock = time.strftime('%Y-%m-%dT%H:%M', time.gmtime(deadline + 7200))
    secret(form(personal, {**fields, 'name': 'Date locale', 'validity': 'custom',
                           'expires_at': local_clock, 'expiry_offset': '120'},
                observer, response_header='Cache-Control'))
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT expires_at FROM api_tokens WHERE user_id=? AND name='Date locale'",
                          [owner]).fetchone() == (deadline,)
    for invalid in ('2000-01-01T00:00', '2097-02-29T00:00'):
        invalid_page = form(personal, {**fields, 'name': 'Date invalide', 'validity': 'custom',
                                       'expires_at': invalid}, observer)
        assert invalid_page[0] == 422 and b'data-dialog-reopen' in invalid_page[2]
    unlimited = secret(form(personal, {**fields, 'name': 'Durée illimitée', 'validity': 'never'},
                            observer, response_header='Cache-Control'))
    with sqlite3.connect(database) as db:
        unlimited_id, = db.execute("SELECT id FROM api_tokens WHERE user_id=? AND name='Durée illimitée'",
                                   [owner]).fetchone()
        assert db.execute("SELECT 1 FROM api_tokens WHERE user_id=? AND name='Date invalide'", [owner]).fetchone() is None
    assert b'Sans expiration</span>' in request(personal, **secure, headers=observer)[2]
    assert api_call('/devices', unlimited)[0] == 200
    assert form(personal, {'action': 'revoke', 'id': unlimited_id}, observer)[:2] == (303, personal)
    assert api_call('/devices', unlimited)[0] == 401
    print('Verified independent accounts, granular browser and API permissions, hashed tokens, rotation, revocation and expiration.')


def verify_access_migration(binary, root):
    database = root/'legacy-access.sqlite'
    config = root/'legacy-access.conf'
    with sqlite3.connect(database) as db:
        db.executescript((ROOT/'app/db/schema.sqlite.sql').read_text())
        # `service` d’abord : sa contrainte lit les autres colonnes.
        for column in ('service', 'is_admin', 'enabled', 'permissions', 'external', 'session_epoch', 'managed_password_hash'):
            db.execute(f'ALTER TABLE users DROP COLUMN {column}')
        db.execute("INSERT INTO users(username,password_hash) VALUES('legacy','legacy-hash')")
    config.write_text(json.dumps({'driver':'sqlite','path':str(database)}))
    subprocess.run([binary, '--migrate-schema', config], check=True)
    with sqlite3.connect(database) as db:
        assert db.execute('SELECT username,password_hash,is_admin,enabled,service FROM users').fetchall() == [
            ('legacy','legacy-hash',1,1,0)]
        try:
            db.execute('UPDATE users SET service=1')
        except sqlite3.IntegrityError:
            pass
        else:
            raise AssertionError('Un compte de personne ne devient pas un compte de service')
        db.execute("INSERT INTO users(username,password_hash) VALUES('new','new-hash')")
    subprocess.run([binary, '--migrate-schema', config], check=True)
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT is_admin FROM users WHERE username='new'").fetchone() == (0,)


def verify_authentik_access(binary, config, secure, origin, env):
    users = '/admin/access/users'
    mode = {**env, 'AUTH_MODE':'authentik', 'AUTHENTIK_TRUSTED_PROXY_CIDRS':f'{LAN_CLIENT}/32'}
    with subprocess.Popen([binary, '--serve-guided', config], env=mode) as service:
        try:
            for _ in range(80):
                if service.poll() is not None:
                    raise RuntimeError('Authentik fixture stopped during startup')
                try:
                    if request('/healthz', **secure)[0] == 200:
                        break
                except OSError:
                    time.sleep(.2)
            else:
                raise RuntimeError('Authentik fixture did not start')
            admin = {'X-Forwarded-User':'sso-admin', 'Origin':origin,
                     'Content-Type':'application/x-www-form-urlencoded'}
            viewer = {**admin, 'X-Forwarded-User':'sso-viewer'}
            assert request('/admin/inventaire', **secure, headers=viewer)[0] == 200
            assert request(users, **secure, headers=admin, form={'action':'activate'})[:2] == (303, users)
            assert request('/admin/inventaire', **secure, headers=viewer)[0] == 403
            assert request(users, **secure, headers=admin,
                           form={'action':'create','username':'sso-viewer','scope':'devices.read'})[:2] == (303, users)
            assert request('/admin/inventaire', **secure, headers=viewer)[0] == 200
            assert request('/admin/inventaire', **secure, headers={**viewer,'X-Forwarded-User':'SSO-VIEWER'})[0] == 403
            assert request(users, **secure, headers=viewer)[0] == 403
            profile = request('/admin/profile', **secure, headers=viewer)
            assert profile[0] == 200 and b'Authentik' in profile[2] and b'name="current"' not in profile[2]
            assert request('/admin/profile', **secure, headers=viewer, form={'current':'test'})[0] == 403
            assert request('/admin/inventaire', **secure, headers=viewer, form={'mac':'02:00:00:00:20:03'})[0] == 403
        finally:
            service.terminate()
    print('Verified trusted SSO transition from legacy access to explicit administrator and viewer accounts.')


def verify_git_options(root, secure, admin, database):
    endpoint = '/init/options'
    prepare_repositories(root)

    def api(action, repo, identifier=None, **options):
        form = {'git_probe_action': action, 'repo_url': repo, **options}
        if identifier is not None:
            form['git_probe'] = identifier
        code, _, body = request(endpoint, **secure, headers=admin, form=form)
        return code, json.loads(body)

    git_env = {**os.environ, 'PXE_DB_PATH': str(database), 'PYTHONPATH': str(ROOT/'app'),
               'GIT_SSL_CAINFO': str(root/'cert.pem'), 'GIT_CONFIG_GLOBAL': os.devnull, 'GIT_CONFIG_NOSYSTEM': '1',
               'NO_PROXY': LAN, 'no_proxy': LAN}

    def run_worker(**overrides):
        subprocess.run([sys.executable, '-B', '-c', 'from worker import process_wizard_git_probe; process_wizard_git_probe()'],
                       env={**git_env, **overrides}, check=True, timeout=25)

    def check(repo, **options):
        code, started = api('check', repo, **options)
        assert code == 200 and started['state'] == 'pending'
        run_worker()
        code, result = api('status', repo, started['id'])
        assert code == 200 and result['state'] == 'ready', (code, result)
        return result

    def submit(form):
        return request(endpoint, **secure, headers=admin, form=form)[:2]

    with git_server(root, LAN, root/'cert.pem', root/'key.pem') as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            base = f'https://{LAN}:{server.server_port}'
            repository = base+'/branches.git'
            form = {'git_probe_action': 'check', 'repo_url': repository}
            assert request(endpoint, **secure, form=form)[0] == 403
            assert request(endpoint, **secure, headers={**admin, 'Origin': 'https://other.invalid'}, form=form)[0] == 403
            anonymous = {'Origin': admin['Origin'], 'Content-Type': 'application/x-www-form-urlencoded'}
            assert request(endpoint, **secure, headers=anonymous, form=form)[0] == 401
            assert api('check', repository.replace('https://', 'http://'))[0] == 422
            status, pending = api('check', repository)
            assert status == 200 and pending['state'] == 'pending' and not pending['branches']
            git_http = subprocess.run(['git', 'ls-remote', '--symref', '--', repository, 'HEAD', 'refs/heads/*'],
                                      env=git_env, capture_output=True, timeout=10)
            assert git_http.returncode == 0, git_http.stderr.decode(errors='replace')
            run_worker()
            status, result = api('status', repository, pending['id'])
            assert status == 200 and result['state'] == 'ready', (status, result.get('state'), result.get('message'))
            assert result['branches'] == ['release/next', 'stable'] and result['default_branch'] == 'stable'
            assert result['inspected_branch'] == 'stable' and result['profile_state'] == 'found'
            assert result['profiles'] == [{'name': 'Debian du banc', 'path': '.pxe-tools/repository.json'}]
            choices = {'git': 'on', 'repo_url': repository, 'git_probe': result['id']}
            assert submit({**choices, 'repo_branch': 'release/next'})[0] == 422
            assert submit({**choices, 'repo_profile': 'pxe/special.json'})[0] == 422
            assert submit({**choices, 'git_whole_repository': 'on'})[0] == 422
            assert submit(choices) == (303, '/init/done')
            with sqlite3.connect(database) as db:
                draft = db.execute("SELECT value FROM settings WHERE key='rust_wizard_options'").fetchone()[0]
            assert (json.loads(draft)['branch'], json.loads(draft)['profile']) == ('stable', '.pxe-tools/repository.json')

            advanced = check(repository, repo_branch='release/next')
            assert advanced['inspected_branch'] == 'release/next' and advanced['profile_state'] == 'found'
            assert [profile['name'] for profile in advanced['profiles']] == ['Debian du banc', 'Recette suivante']
            selection = {**choices, 'git_probe': advanced['id'], 'repo_branch': 'release/next'}
            assert submit(selection)[0] == 422
            assert submit({**selection, 'repo_profile': 'pxe-profile.json'}) == (303, '/init/done')
            page = request(endpoint, **secure, headers=admin)[2]
            assert b'<option value="release/next" selected>release/next</option>' in page
            assert b'<option value="pxe-profile.json" selected>Recette suivante</option>' in page
            assert b'<details id="wizard-git-private">' in page
            assert b'id="wizard-git-use-ssh"' in page and b'docs/git-private-access.md' in page
            print('Onboarding Git rendered fixture:', base64.b64encode(gzip.compress(page)).decode())

            explicit = check(repository, git_profile_path='pxe/special.json')
            assert explicit['profiles'] == [{'name': 'Profil spécial', 'path': 'pxe/special.json'}]
            explicit_choices = {**choices, 'git_probe': explicit['id'], 'git_profile_path': 'pxe/special.json'}
            assert submit({**explicit_choices, 'git_profile_path': 'pxe-profile.json'})[0] == 422
            assert submit(explicit_choices) == (303, '/init/done')

            legacy = base + '/legacy.git'
            missing = check(legacy)
            legacy_choices = {'git': 'on', 'repo_url': legacy, 'git_probe': missing['id']}
            assert missing['profile_state'] == 'missing' and missing['whole_allowed']
            assert submit(legacy_choices)[0] == 422
            assert submit({**legacy_choices, 'git_whole_repository': 'on'}) == (303, '/init/done')
            with sqlite3.connect(database) as db:
                db.execute("INSERT OR REPLACE INTO settings(key,value) VALUES('ansible_approved_sources','on')")
            try:
                assert not api('status', legacy, missing['id'])[1]['whole_allowed']
                assert submit({**legacy_choices, 'git_whole_repository': 'on'})[0] == 422
            finally:
                with sqlite3.connect(database) as db:
                    db.execute("DELETE FROM settings WHERE key='ansible_approved_sources'")

            invalid = base + '/invalid.git'
            malformed = check(invalid)
            assert malformed['profile_state'] == 'invalid' and malformed['profiles'] == []
            assert submit({'git': 'on', 'repo_url': invalid, 'git_probe': malformed['id'], 'git_whole_repository': 'on'})[0] == 422
            empty_repo = base+'/empty.git'
            _, new = api('check', empty_repo)
            assert api('status', invalid, malformed['id'])[0] == 409
            assert submit(choices)[0] == 422
            run_worker()
            _, result = api('status', empty_repo, new['id'])
            assert result['state'] == 'ready' and result['branches'] == []
            _, pending = api('check', repository)
            run_worker(PATH=str(root/'no-git'))
            assert api('status', repository, pending['id'])[1]['state'] == 'git_unavailable'
            inaccessible = base + '/inaccessible.git'
            _, pending = api('check', inaccessible)
            run_worker()
            _, failure = api('status', inaccessible, pending['id'])
            assert failure['state'] == 'failed' and 'Vérifiez son adresse' in failure['message']
            refresh = {'git': 'on', 'repo_url': inaccessible, 'git_lookup': 'refresh'}
            status, _, page = request(endpoint, **secure, headers=admin, form=refresh)
            assert status == 200 and b'<details id="wizard-git-private" open>' in page
            assert b'Add deploy key' in page and b'V\xc3\xa9rifiez son adresse' in page
            ssh_repo = 'git@example.invalid:repo.git'
            _, pending = api('check', ssh_repo)
            run_worker(PXE_GIT_SSH_KEY=str(root/'missing-key'))
            assert api('status', ssh_repo, pending['id'])[1]['state'] == 'ssh_unavailable'
        finally:
            server.shutdown()
            thread.join()
    print('Verified Git branches and profiles over TLS, explicit legacy fallback, missing access, and stale requests.')


def check_startup_update(binary, root, tls, env):
    runtime = root/'startup-update'
    runtime.mkdir()
    config = runtime/'db.conf'
    (runtime/'docker-update.py').write_text(
        'import json, sys\n'
        'assert sys.argv[1:] == ["0.1.0~beta55"]\n'
        'print(json.dumps({"installed":"v0.1.0-beta55", "candidate":"v0.1.0-beta57"}))\n')
    service_env = {**env, 'PXE_SETUP_IN_CONTAINER': '1', 'PXE_DOCKER_IMAGE_VERSION': '0.1.0~beta55',
                   'BOOTSTRAP_SCRIPTS_DIR': str(runtime)}
    secure = {'host': LAN, 'source': LAN_CLIENT, 'tls': tls}
    endpoint = '/init/update-status'
    with subprocess.Popen([binary, '--serve-guided', config], env=service_env) as service:
        try:
            for _ in range(60):
                try:
                    assert 'Bienvenue dans TWT Deploy'.encode() in request('/init/welcome', **secure)[2]
                    break
                except OSError:
                    time.sleep(.2)
            else:
                raise AssertionError('The Docker welcome page did not start')
            for _ in range(60):
                try:
                    status, _, page = request(endpoint, **secure)
                    if status == 200 and b'ghcr.io/twtcloud/twt-deploy:v0.1.0-beta57' in page:
                        break
                except OSError:
                    pass
                time.sleep(.2)
            else:
                raise AssertionError('The Docker startup update notice did not appear')
            status, _, page = request('/init/welcome', **secure)
            assert status == 200 and b'v0.1.0-beta57' in page
            assert b'docker compose -f compose/docker-compose.yml up -d --pull always pxe-tools' in page
            assert b'Passer' in page and b'name="code"' not in page
            assert b'/init/update-install' not in page
            status, _, page = request('/init/code', **secure)
            assert status == 200 and b'name="code"' in page and b'v0.1.0-beta57' not in page
            assert request(endpoint, host=LAN, source=OUTSIDE_CLIENT, tls=tls)[0] == 404
            assert request(endpoint, host=LAN, source=LAN_CLIENT)[:2] == (302, f'https://{LAN}:{HTTPS}{endpoint}')
            assert request(endpoint, **secure, form={'action': 'install'})[0] == 405
            assert not config.exists()
        finally:
            service.terminate()
    print('Verified the Docker update proposal on first launch, before database or account creation.')


def check_lan(binary, root, tls, env):
    runtime = root/'lan'
    runtime.mkdir(mode=0o700)
    sessions = runtime/'sessions'
    sessions.mkdir(mode=0o700)
    (root/'setup-code').write_text('a'*48)
    config = runtime/'db.conf'
    private = {'host': LAN, 'source': LAN_CLIENT}
    secure = {**private, 'tls': tls}
    origin = f'https://{LAN}:{HTTPS}'
    env = {**env, 'PXE_SETUP_DATA_ROOT': str(runtime), 'PXE_DB_PATH': str(runtime/'install.sqlite'),
           'PXE_SESSION_DIR': str(sessions), 'PXE_ADMIN_BIND': ''}
    with subprocess.Popen([binary, '--serve-guided', config], env=env) as service:
        try:
            for _ in range(80):
                if service.poll() is not None:
                    raise RuntimeError('LAN listener stopped during startup')
                try:
                    if request('/healthz', **secure)[0] == 200:
                        break
                except OSError:
                    time.sleep(.2)
            else:
                raise RuntimeError('LAN fixture was not ready')
            assert request('/', **private)[:2] == (302, origin+'/admin/')
            assert request('/', **private, headers={'Host': 'other.invalid'})[:2] == (302, origin+'/admin/')
            assert request('/admin/', **secure)[:2] == (302, '/init/welcome')
            assert request('/init/welcome', host=LAN, source=OUTSIDE_CLIENT, tls=tls)[0] == 404
            onboarding_paths = (
                '/init/network', '/init/options', '/init/images', '/init/done', '/init/complete',
                '/init/network?from=settings',
            )
            stale = {'Cookie': '__Host-pxe-session=' + '0'*32}
            for path in onboarding_paths:
                assert request(path, **secure)[:2] == (302, '/init/welcome')
                assert request(path, **secure, headers=stale)[:2] == (302, '/init/welcome')
            assert request('/init/network', **secure, method='HEAD')[:2] == (302, '/init/welcome')
            assert request('/init/network', host=LAN, source=OUTSIDE_CLIENT, tls=tls)[0] == 404
            assert request('/init/network', **private)[:2] == (302, origin+'/init/network')
            assert request('/admin/inventaire', **secure)[0] == 401

            def wizard_page(path, phase, *, headers=None, form=None, expected=200):
                status, content_type, document = request(
                    path, **secure, headers=headers, form=form, response_header='Content-Type')
                assert status == expected and content_type.startswith('text/html'), (path, status)
                assert b'class="wizard-main"' in document
                if phase:
                    current = document.split(b'aria-current="step">', 1)[1].split(b'</li>', 1)[0]
                    assert b'<div>' + phase.encode() + b'</div>' in current
                link = re.search(rb'<link rel="stylesheet" href="([^"]+)">', document)
                assert link and link[1].startswith(b'/console-assets/style.css')
                return link[1].decode(), document

            def check_setup_command(path, phase):
                _, document = wizard_page(path, phase)
                assert b'<code id="setup-command">sudo pxe-tools setup</code>' in document
                assert b'id="copy-setup-command"' in document and 'Copié'.encode() in document
                assert b'a'*48 not in document
                _, policy, _ = request(path, **secure, response_header='Content-Security-Policy')
                script = re.search(rb'<script>(.*?)</script>', document, re.S)[1]
                digest = base64.b64encode(sha256(script).digest()).decode()
                assert f"script-src 'sha256-{digest}'" in policy.split('; ')

            css_path, welcome = wizard_page('/init/welcome', None)
            assert 'Bienvenue dans TWT Deploy'.encode() in welcome
            assert b'href="/init/code" data-setup-next' in welcome and b'name="code"' not in welcome
            assert request('/init/db', **secure)[:2] == (302, '/init/admin')
            assert request('/init/admin', **secure)[:2] == (302, '/init/code')
            check_setup_command('/init/code', 'Code')
            style_status, css_type, style = request(css_path, **secure, response_header='Content-Type')
            assert style_status == 200 and css_type.startswith('text/css')
            assert b'.auth-layout' in style and b'.workspace' in style and b'.wizard-main' in style
            assert request('/console-assets/style.css', **private)[0] == 404
            assert request('/console-assets/private', **secure)[0] == 404
            assert request('/login', **secure, response_header='Location')[:2] == (302, '/init/welcome')
            status, policy, code_page = request('/init/code', **secure, response_header='Referrer-Policy')
            assert status == 200 and policy == 'same-origin' and b'/console-assets/style.css' in code_page
            try:
                request('/healthz', tls=tls, host=CDN)
            except ConnectionRefusedError:
                pass
            else:
                raise AssertionError('The console opened a non-private address')
            headers = {'Origin': origin, 'Content-Type': 'application/x-www-form-urlencoded'}
            _, invalid_code = wizard_page('/init/admin', 'Compte', headers=headers,
                                          form={'code':'b'*48}, expected=403)
            assert b'Code de configuration invalide' in invalid_code and b'b'*48 not in invalid_code
            assert request('/init/admin', **secure, form={'code':'a'*48},
                           headers={**headers, 'Origin':'https://other.invalid'})[0] == 403
            assert request('/init/network', **secure, headers=headers, form={'role':'console'})[0] == 401
            status, grant, _ = request('/init/code', **secure, headers=headers, form={'code':'a'*48},
                                       response_header='Set-Cookie')
            assert status == 303 and grant
            setup_headers = {**headers, 'Cookie': grant.partition(';')[0]}
            assert not config.exists()
            for path in onboarding_paths:
                assert request(path, **secure, headers=setup_headers)[:2] == (302, '/init/admin')
            assert request('/init/db', **secure, headers=headers,
                           form={'code':'a'*48})[:2] == (303, '/init/admin')
            assert request('/init/network', **secure, headers=stale)[:2] == (302, '/init/welcome')
            assert request('/init/network', **secure, headers=setup_headers)[:2] == (302, '/init/admin')
            credentials = {'username':'lan-admin', 'password':'fixture-lan-password'}
            assert request('/init/admin', **secure, headers=setup_headers,
                           form={**credentials, 'password_confirm': credentials['password']})[:2] == (303, '/init/network')
            login = '/login?next=%2Finit%2Fnetwork'
            assert request('/init/network', **secure)[:2] == (302, login)
            assert request('/init/network', **secure, headers=stale)[:2] == (302, login)
            assert request('/init/network?from=settings', **secure)[:2] == (302, '/settings/network')
            assert request('/login', **secure, headers=headers, form=credentials)[0] == 303
            authorization = base64.b64encode(b'lan-admin:fixture-lan-password').decode()
            admin = {'Authorization': 'Basic ' + authorization, **headers}
            original_config = config.read_bytes()
            try:
                config.write_text('{')
                assert request('/init/network', **secure, headers=admin) == (503, None, b'Console unavailable\n')
            finally:
                config.write_bytes(original_config)
            _, network_page = wizard_page('/init/network', 'Réseau PXE', headers=admin)
            print('Verified onboarding redirects, session boundaries and an unavailable configuration.')
            assert 'Configurer le démarrage réseau'.encode() in network_page
            assert b'name="role" value="proxy" checked' in network_page
            assert 'Garder mon DHCP et ajouter le démarrage PXE'.encode() in network_page
            assert 'Confier le DHCP et le démarrage PXE à TWT Deploy'.encode() in network_page
            assert 'Réseau des appareils à démarrer'.encode() in network_page
            assert all(f'name="{field}"'.encode() not in network_page
                       for field in ('pxe_ip', 'pxe_subnet', 'dhcp_proxy_cidr'))
            for address in (LAN, LAN_CLIENT):
                assert re.search(rb'type="checkbox" name="network_address_\d+" value="lo\|'
                                 + re.escape(address.encode()) + rb'">', network_page)
            assert b'lo|127.0.0.1' not in network_page
            plan = {'role':'proxy', 'pxe_interface':'lo', 'pxe_ip':LAN, 'pxe_subnet':'10.77.0.0/24'}
            assert request('/init/network', **secure, form={**plan, 'network_address_0': 'other|10.77.0.1'},
                           headers=admin)[0] == 422
            detected = {'role': 'proxy', 'network_address_0': f'lo|{LAN}', 'pxe_ip': 'invalid',
                        'custom_client_subnet': 'yes', 'pxe_subnet': '0.0.0.0/0',
                        'dhcp_proxy_cidr': '0.0.0.0/0'}
            assert request('/init/network', **secure, form=detected, headers=admin)[:2] == (303,'/init/options')
            with sqlite3.connect(runtime/'install.sqlite') as db:
                values = dict(db.execute('SELECT key,value FROM settings'))
                assert json.loads(values['rust_wizard_network']) == {
                    'role': 'proxy', 'interface': 'lo', 'address': LAN, 'subnet': f'{LAN}/32',
                }
                assert values.get('pxe_enabled') != 'on' and values.get('dhcp_proxy_enabled') != 'on'
            _, resumed_network = wizard_page('/init/network', 'Réseau PXE', headers=admin)
            assert f'value="lo|{LAN}" checked>'.encode() in resumed_network
            assert request('/init/network', **secure, form=plan, headers=admin)[0] == 422
            with sqlite3.connect(runtime/'install.sqlite') as db:
                saved, = db.execute("SELECT value FROM settings WHERE key='rust_wizard_network'").fetchone()
                assert json.loads(saved)['subnet'] == f'{LAN}/32'
            _, options = wizard_page('/init/options', 'Options', headers=admin)
            assert 'Stockage des ISO'.encode() in options
            assert b'name="git"' in options
            assert b'name="ansible"' not in options
            assert request('/init/images', **secure, headers=admin)[:2] == (302, '/init/options')
            assert request('/init/done', **secure, headers=admin)[:2] == (302, '/init/options')
            verify_git_options(root, secure, admin, runtime/'install.sqlite')
            assert request('/init/options', **secure, form={}, headers=admin)[0] == 303
            with sqlite3.connect(runtime/'install.sqlite') as db:
                assert db.execute("SELECT 1 FROM settings WHERE key='rust_wizard_git_probe'").fetchone() is None
            _, pending_media = wizard_page('/init/done', 'Vérification', headers=admin)
            assert b'name="confirmation" value="yes"' in pending_media
            assert "en arrière-plan".encode() in pending_media
            with sqlite3.connect(runtime/'install.sqlite') as db:
                assert db.execute('SELECT COUNT(*) FROM os_images').fetchone() == (0,)
                assert db.execute("SELECT COUNT(*) FROM init_jobs WHERE job_type='bootstrap:prepare_alpine_service'").fetchone() == (0,)
            status, csp, console = request('/admin/inventaire', **secure, headers=admin,
                                           response_header='Content-Security-Policy')
            assert status == 200 and b'class="rail"' in console and b'aria-current="page"' in console
            ops = console.split('aria-label="Opérations"'.encode(), 1)[1].split(b'</div>', 1)[0]
            assert ops.index(b'href="/overview"') < ops.index(b'href="/admin/inventaire"')
            assert b'aria-controls="mobile-navigation"' in console
            assert b'<dialog id="mobile-navigation"' in console
            script = re.search(rb'<script>(.*?)</script>', console, re.S)[1]
            digest = base64.b64encode(sha256(script).digest()).decode()
            assert f"script-src 'sha256-{digest}'" in csp.split('; ')
            assert request('/pxe/linux/amd64/grub.cfg', **private)[0] == 404
            with sqlite3.connect(runtime/'install.sqlite') as db:
                draft, = db.execute("SELECT value FROM settings WHERE key='rust_wizard_network'").fetchone()
                staged, = db.execute("SELECT value FROM settings WHERE key='rust_wizard_options'").fetchone()
            result = request('/init/complete', **secure, headers=admin,
                             form={'confirmation': 'yes', 'plan': draft, 'options': staged})
            assert result[:2] == (303, '/overview?setup=complete')
            with sqlite3.connect(runtime/'install.sqlite') as db:
                values = dict(db.execute('SELECT key,value FROM settings'))
                assert values['wizard_completed'] == '1'
                assert values['pxe_enabled'] == values['dhcp_proxy_enabled'] == 'off'
                assert json.loads(values['rust_wizard_pending_activation']) == json.loads(draft)
                jobs = dict(db.execute("SELECT job_type,status FROM init_jobs WHERE job_type LIKE 'bootstrap:%'"))
                assert jobs['bootstrap:prepare_alpine_service'] == 'pending'
                assert jobs['bootstrap:activate_initial_pxe'] == 'pending'
                assert 'bootstrap:restart_dnsmasq' not in jobs
                assert db.execute('SELECT COUNT(*) FROM os_images').fetchone() == (0,)
                db.execute("""INSERT INTO os_images(distro,version,version_full,arch,codename,enabled,status)
                              VALUES('debian','12.14.0','12.14.0','amd64','bookworm',1,'downloaded')""")
                db.execute("""INSERT INTO os_images(distro,version,version_full,arch,codename,enabled,status,extract_method)
                              VALUES('ubuntu','24.04.5','24.04.5','arm64','noble',1,'pending','iso_extract')""")
            verify_access(secure, private, admin, runtime/'install.sqlite')
            verify_restored_console(secure, private, admin, runtime/'install.sqlite', plan, Path(env['HTTP_ROOT']))
        finally:
            service.terminate()
    verify_authentik_access(binary, config, secure, origin, env)
    env['PXE_ADMIN_BIND'] = '127.0.0.1'
    assert subprocess.check_output([binary, '--admin-listen-addresses'], env=env, text=True).splitlines() == ['127.0.0.1']
    print('Default LAN console, HTTPS setup, login, origin checks and explicit loopback verified.')


def verify_restored_console(secure, private, admin, database, plan, http_root):
    network = '/settings/network'
    media = http_root/'netboot'/'debian'/'12.14.0'/'amd64'
    media.mkdir(parents=True, exist_ok=True)
    (media/'linux').write_bytes(b'test kernel')
    (media/'initrd.gz').write_bytes(b'test initrd')
    image_status = request('/api/images-status', **secure, headers=admin)
    assert image_status[0] == 200
    assert b'data-state="pending"' in image_status[2] and b'data-state="downloaded"' in image_status[2]
    with sqlite3.connect(database) as db:
        db.execute("UPDATE os_images SET status='downloading',progress_percent=37 WHERE distro='ubuntu'")
    download = request('/api/images-status?view=transfers', **secure, headers=admin)[2]
    assert b'<progress value="37" max="100"' in download and b'37 %' in download
    with sqlite3.connect(database) as db:
        db.execute("UPDATE os_images SET status='pending',progress_percent=0 WHERE distro='ubuntu'")
    images = request('/settings/images', **secure, headers=admin)[2]
    assert b'/console-assets/debian.svg' in images
    assert 'Dernière image de découverte et de secours'.encode() in images
    catalogue = request('/settings/images/add', **secure, headers=admin)[2]
    assert b'/console-assets/debian.svg' in catalogue and b'/console-assets/ubuntu.svg' in catalogue
    assert b'/settings/images/media?kind=windows-iso' in catalogue
    windows_media = request('/settings/images/media?kind=windows-iso&source=computer', **secure, headers=admin)[2]
    assert b'<input name="kind" type="hidden" value="windows-iso">' in windows_media
    assert b'type="file" accept=".iso"' in windows_media and b'DVD RHEL' not in windows_media
    assert request(network, **private)[:2] == (302, f'https://{LAN}:{HTTPS}{network}')
    assert request(network, **secure)[0] == 401
    assert request('/init/network?from=settings', **secure, headers=admin)[:2] == (302, network)
    assert request('/admin/', **secure, headers=admin)[:2] == (302, '/overview')
    status, _, overview = request('/overview', **secure, headers=admin)
    assert status == 200 and b'Console seule' in overview
    for section in (b'id="overview-networks"', b'id="overview-services"',
                    b'id="overview-activity"', b'id="overview-files"'):
        assert section in overview
    overview = request('/overview', **secure, headers=admin)[2]
    assert b'1 disponible' in overview and b'Debian 12.14.0' in overview
    (media/'initrd.gz').unlink()
    overview = request('/overview', **secure, headers=admin)[2]
    assert b'0 disponibles' in overview and 'Fichiers absents ou illisibles'.encode() in overview
    damaged = request('/settings/images', **secure, headers=admin)[2]
    assert b'<dialog class="image-delete-dialog"' in damaged
    assert b'name="_method" value="DELETE"' in damaged
    network_page = request(network, **secure, headers=admin)[2]
    assert b'name="dhcp_proxy_cidr"' in network_page and b'name="custom_client_subnet"' in network_page
    assert b'name="role" value="console" checked' in network_page
    assert request(network, **secure, form=plan,
                   headers={**admin, 'Origin': 'https://outside.example'})[0] == 403
    assert request(network, **secure, form={**plan, 'dhcp_proxy_cidr': '10.77.1.0/24'}, headers=admin)[0] == 422
    proxy = {'role': 'proxy', 'network_address_0': f'lo|{LAN}', 'custom_client_subnet': 'yes',
             'pxe_subnet': '10.77.0.0/24', 'dhcp_proxy_cidr': '10.77.0.0/25'}
    assert request(network, **secure, form=proxy, headers=admin)[:2] == (303, network)
    with sqlite3.connect(database) as db:
        values = dict(db.execute('SELECT key,value FROM settings'))
        assert values['pxe_enabled'] == 'on' and values['dhcp_proxy_enabled'] == 'on'
        assert values['dhcp_proxy_netmask'] == '255.255.255.128' and values['pxe_subnet'] == '10.77.0.0/24'
        job, = json.loads(values['appliance_last_job_ids'])
        assert db.execute('SELECT job_type,status FROM init_jobs WHERE id=?', [job]).fetchone() == (
            'bootstrap:apply_pxe_network', 'pending',
        )
    job_page = f'/jobs/{job}'
    pending = request(network, **secure, headers=admin)[2]
    assert b'data-network-state="pending"' in pending and f'data-network-job="{job_page}/status"'.encode() in pending
    assert 'Réglages enregistrés'.encode() in pending and b'Suivre la t' not in pending
    assert request(network, **secure, form={'role': 'console'}, headers=admin)[0] == 409
    def network_notices(route):
        code, _, payload = request('/admin/notifications', **secure, headers=admin)
        assert code == 200
        return [item for item in json.loads(payload) if item['href'] == route]

    queued, = network_notices(job_page)
    assert queued['title'] == 'Application du réseau PXE en attente'
    with sqlite3.connect(database) as db:
        db.execute("UPDATE init_jobs SET status='running',started_at=CURRENT_TIMESTAMP WHERE id=?", [job])
    running, = network_notices(job_page)
    assert running['key'] == queued['key'] and running['title'] == 'Application du réseau PXE en cours'
    with sqlite3.connect(database) as db:
        db.execute("""UPDATE init_jobs SET status='success',ended_at=CURRENT_TIMESTAMP,
                     log='<fixture-network-log>' WHERE id=?""", [job])
    notices = network_notices(job_page)
    assert {item['title'] for item in notices} == {'Application du réseau PXE demandée', 'Réglages réseau appliqués'}
    assert len({item['key'] for item in notices}) == 2
    assert b'data-network-state="success"' in request(network, **secure, headers=admin)[2]
    journal = request(job_page, **secure, headers=admin)[2]
    assert b'&lt;fixture-network-log&gt;' in journal and b'data-job-journal' in journal
    assert b'data-journal-step="-1"' in journal and b'data-journal-step="1"' in journal
    assert b'PXE avec proxy DHCP' in request('/overview', **secure, headers=admin)[2]
    saved_settings = request(network, **secure, headers=admin)[2]
    assert b'value="10.77.0.0/25"' in saved_settings and b'value="10.77.0.0/24"' in saved_settings
    assert b'name="custom_client_subnet" value="yes" checked' in saved_settings
    assert request(network, **secure, form={'role': 'console'}, headers=admin)[:2] == (303, network)
    with sqlite3.connect(database) as db:
        values = dict(db.execute('SELECT key,value FROM settings'))
        assert values['pxe_enabled'] == 'off' and values['pxe_ip'] == LAN
        failed_job, = json.loads(values['appliance_last_job_ids'])
        db.execute("""UPDATE init_jobs SET status='failed',ended_at=CURRENT_TIMESTAMP,
                     log='Échec de l’application du réseau PXE · Application et vérification des services réseau'
                     WHERE id=?""", [failed_job])
        preset = db.execute(
            """INSERT INTO presets(name,distro,codename,admin_user_login,admin_user_pwhash,advanced_config_json)
               VALUES('modèle-source','debian','trixie','setup','fixture-hash',?) RETURNING id""",
            [json.dumps({'apt': {'non_free': True}, 'packages': {'pkgsel_include': []}})],
        ).fetchone()[0]
    assert b'data-network-state="failed"' in request(network, **secure, headers=admin)[2]
    failure_page = f'/jobs/{failed_job}'
    failure = request(failure_page, **secure, headers=admin)[2]
    assert b'job-journal" data-job-journal open' in failure
    assert 'Échec de l’application du réseau PXE · Application et vérification'.encode() in failure
    assert any(item['tone'] == 'error' for item in network_notices(failure_page))
    source = f'/presets/{preset}'
    options, copier = source+'/options', source+'/duplicate'
    assert b'name="keymap"' in request(options, **secure, headers=admin)[2]
    assert request(options, **secure, form={'hostname': 'https://bad.invalid'}, headers=admin)[0] == 422
    assert request(options, **secure, form={'locale': 'en_US.UTF-8', 'keymap': 'us', 'zone': 'UTC',
                                           'pkgsel_include': ''}, headers=admin)[:2] == (303, options)
    status, copy, _ = request(copier, **secure, form={'name': 'modèle-copie'}, headers=admin)
    assert status == 303 and copy != source and copy.startswith('/presets/')
    assert request(copier, **secure, form={'name': 'modèle-copie'}, headers=admin)[0] == 409
    with sqlite3.connect(database) as db:
        rows = db.execute('SELECT advanced_config_json,admin_user_pwhash FROM presets ORDER BY id').fetchall()
        assert len(rows) == 2 and rows[0] == rows[1] and rows[0][1] == 'fixture-hash'
        config = json.loads(rows[0][0])
        assert config['apt'] == {'non_free': True}
        assert config['packages'] == {'pkgsel_include': []}
        assert config['localization'] == {'locale': 'en_US.UTF-8', 'keymap': 'us'}
        simple = db.execute(
            """INSERT INTO presets(name,distro,codename,admin_user_login,admin_user_pwhash)
               VALUES('modele-guide','debian','trixie','setup','fixture-hash') RETURNING id""",
        ).fetchone()[0]
        db.execute("INSERT INTO machines(mac,hostname,status) VALUES('02:00:00:00:20:07','server_xyz','installed')")
        db.execute("INSERT INTO machines(mac,hostname,status) VALUES('02:00:00:00:20:08','server-xyz','discovered')")
    guided = f'/presets/{simple}/options'
    assert request(guided, **secure, form={'keymap': 'us', 'ntp': 'false',
                                          'tasksel': 'ssh-server, standard', 'contrib': 'true',
                                          'eject_cdrom': 'false'}, headers=admin)[:2] == (303, guided)
    with sqlite3.connect(database) as db:
        saved = json.loads(db.execute('SELECT advanced_config_json FROM presets WHERE id=?',
                                      [simple]).fetchone()[0])
    assert saved == {'localization': {'keymap': 'us'}, 'timezone': {'ntp': False},
                     'packages': {'tasksel': ['ssh-server', 'standard']}, 'apt': {'contrib': True},
                     'finish': {'eject_cdrom': False}}
    preset_list = request('/presets', **secure, headers=admin)[2]
    assert re.search(rb'modele-guide</a></td><td>[^<]+</td><td>Debian guid\xc3\xa9</td>', preset_list)
    inventory = request('/admin/inventaire?' + urlencode({'q': 'SERVER_'}), **secure, headers=admin)[2]
    assert b'server_xyz' in inventory and b'server-xyz' not in inventory
    inventory = request('/admin/inventaire?status=discovered', **secure, headers=admin)[2]
    assert b'server-xyz' in inventory and b'server_xyz' not in inventory
    print('Restored network settings, overview, inventory filters, preset options and duplication verified.')


def main(binary):
    for address in (LAN, LAN_CLIENT):
        subprocess.run(['ip', '-4', 'address', 'add', address+'/32', 'dev', 'lo', 'scope', 'global'], check=True)
    with tempfile.TemporaryDirectory(prefix='pxe-editions-', dir='/run') as temporary:
        root = Path(temporary)
        verify_access_migration(binary, root)
        public = root/'http'
        media(public, 'windows10-core', 'Core', 'Windows 10 Famille', 1)
        media(public, 'windows11-professional', 'Professional', 'Windows 11 Pro & test', 6)
        database = root/'fixture.sqlite'
        with sqlite3.connect(database) as db:
            db.executescript((ROOT/'app/db/schema.sqlite.sql').read_text())
            db.executemany('INSERT INTO settings(key,value) VALUES(?,?)', [
                ('pxe_enabled', 'on'), ('pxe_ip', SERVER), ('pxe_interface', 'lo'),
                ('pxe_subnet', '192.0.2.0/24'), ('wizard_completed', '1'),
            ])
            db.execute('INSERT INTO users(username,password_hash,is_admin) VALUES(?,?,1)', (
                'fixture-admin', '$2y$12$zGZhsSwt3AHDHVbliUPl5eMV46SsqfpLUsIOAcZiq1frkQPqxaEcK',
            ))
            linux_media(public, db)
        config = root/'db.conf'
        config.write_text(json.dumps({'driver': 'sqlite', 'path': str(database)}))
        subprocess.run([
            'openssl', 'req', '-new', '-x509', '-newkey', 'rsa:2048', '-nodes',
            '-subj', '/CN=127.0.0.1', '-addext', f'subjectAltName=IP:127.0.0.1,IP:{CDN},IP:{LAN},IP:{SERVER}',
            '-days', '1', '-keyout', str(root/'key.pem'), '-out', str(root/'cert.pem'),
        ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        tls = ssl.create_default_context(cafile=str(root/'cert.pem'))
        encoded = base64.b64encode(b'fixture-admin:fixture-login-password').decode()
        auth = {'Authorization': 'Basic ' + encoded}
        form_headers = {**auth, 'Origin': f'https://127.0.0.1:{HTTPS}',
                        'Content-Type': 'application/x-www-form-urlencoded'}
        master = root/'master.key'
        master.write_bytes(b'x'*32)
        master.chmod(0o600)
        signing = root/'signing-tools'
        signing.mkdir()
        secure_boot_tools.install(signing)
        (public/'MOK.der').write_bytes(secure_boot_tools.SIGNATURE)
        env = {**os.environ, 'HTTP_ROOT': str(public), 'TLS_DIR': str(root),
               'PATH': f"{signing}:{os.environ['PATH']}", 'MOK_DIR': str(root/'mok'),
               'PXE_MASTER_KEY_PATH': str(master), 'SSL_CERT_FILE': str(root/'cert.pem'),
               'PXE_MEDIA_DOWNLOAD_HOSTS': f'{CDN},localhost',
               'PXE_HTTP_PORT': str(HTTP), 'PXE_HTTPS_PORT': str(HTTPS),
               'PXE_WINPE_CLIENT_IP': WINDOWS_CLIENT,
               'PXE_RHEL9_AMD64_REPO': 'http://192.0.2.99:8090/rhel/9/',
               'PXE_RHEL9_ARM64_REPO': 'http://192.0.2.99/rhel/9/?secret=fixture'}
        check_lan(binary, root, tls, env)
        check_startup_update(binary, root, tls, env)
        with subprocess.Popen([binary, '--serve-guided', config], env=env) as service:
            try:
                for _ in range(80):
                    if service.poll() is not None:
                        raise RuntimeError('Rust listener stopped during startup')
                    try:
                        if request('/healthz', tls=tls)[0] == 200:
                            break
                    except OSError:
                        time.sleep(.2)
                else:
                    raise RuntimeError('Rust Windows edition fixture was not ready')

                assert request(SETTINGS, tls=tls)[0] == 401
                assert request(SETTINGS, tls=tls, host=LAN, source=LAN_CLIENT, headers=auth)[0] == 200
                assert request('/pxe/linux/amd64/grub.cfg', host=LAN, source=LAN_CLIENT)[0] == 404
                status, _, page = request(SETTINGS, tls=tls, headers=auth)
                assert status == 200 and b'Windows 10 Famille' in page and b'Windows 11 Pro &amp; test' in page
                assert request(BOOT, source=WINDOWS_CLIENT)[0] == 409
                assert request(SETTINGS, tls=tls, form={'edition': 'missing'}, headers=form_headers)[0] == 400
                for profile in ('windows10-core', 'windows11-professional'):
                    assert request(SETTINGS, tls=tls, form={'edition': profile},
                                   headers=form_headers)[:2] == (303, SETTINGS)
                    status, _, body = request(BOOT, source=WINDOWS_CLIENT)
                    assert status == 200 and f'/pxe/windows/{profile}/'.encode() in body
                    for filename in ('boot.wim', 'install.wim'):
                        path = f'/pxe/windows/{profile}/{filename}'
                        status, _, response = request(path, source=WINDOWS_CLIENT, headers={'Range': 'bytes=0-6'})
                        assert status == 206 and response == b'windows'
                        assert request(path, source=OTHER_CLIENT)[0] == 404
                    assert request(f'/pxe/windows/{profile}/case.json', source=WINDOWS_CLIENT)[0] == 404
                assert request('/pxe/windows/boot.wim', source=WINDOWS_CLIENT)[0] == 404
                check_model_systems(database, tls, auth, form_headers)
                check_windows_model(database, tls, auth, form_headers)
                check_windows_iso_models(public, database, tls, auth, form_headers)
                check_linux(tls, auth, form_headers, root)
                check_proxmox_catalogue(binary, root, database, tls, auth, env)
                check_catalog_selection(database, tls, auth, form_headers)
                rhel_sha = check_media(binary, root, public, database, tls, auth, form_headers, env)
                check_automatic_linux(database, tls, auth, form_headers, rhel_sha)
                check_proxmox(binary, root, public, database, tls, auth, form_headers, env)
                check_windows_evaluation_catalogue(database, tls, auth, form_headers)
            finally:
                service.terminate()
        check_scheduled_windows(binary, config, env, database, tls, auth, form_headers)
        print('Authenticated edition selection, distinct WinPE paths and private installation media verified.')


if __name__ == '__main__':
    main(Path(sys.argv[1]).resolve(strict=True))
