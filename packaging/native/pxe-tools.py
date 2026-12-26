#!/usr/bin/python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Display the local initial setup instructions for the native package."""

import argparse
import http.client
from ipaddress import IPv4Address
import os
from pathlib import Path
import re
import shutil
import ssl
import subprocess
import sys


SERVICE = 'pxe-tools-pxe-http.service'
BINARY = '/usr/lib/pxe-tools/pxe-tools-server'
DB_CONF = '/etc/pxe-tools/db.conf'
SETUP_CODE = Path('/run/pxe-tools-guided/setup-code')
SETUP_ROUTES = {'/init/welcome', '/init/admin'}
# Debian installs ss in /usr/bin, Enterprise Linux only in /usr/sbin.
SS = '/usr/bin/ss' if os.path.exists('/usr/bin/ss') else '/usr/sbin/ss'


def listeners():
    pid = subprocess.check_output(
        ['/usr/bin/systemctl', 'show', '--property=MainPID', '--value', SERVICE],
        text=True, timeout=5,
    ).strip()
    if not re.fullmatch(r'[1-9][0-9]*', pid):
        raise RuntimeError(f'La console PXE Tools est arrêtée. Vérifiez systemctl status {SERVICE}.')

    output = subprocess.check_output(
        [SS, '-H', '-ltnp', '-4'], text=True, timeout=5,
    )
    owned = re.compile(r'\bpid=' + pid + r'[,)]')
    sockets = set()
    for line in output.splitlines():
        fields = line.split(maxsplit=5)
        if len(fields) < 6 or not owned.search(fields[5]):
            continue
        address, _, port = fields[3].rpartition(':')
        if address in ('*', '0.0.0.0'):
            continue  # The native Rust server binds explicit IPv4 addresses.
        sockets.add((IPv4Address(address), int(port)))
    return sorted(sockets)


def setup_route(address, port):
    # The listener is owned by the local service. First-run instances can
    # use self-signed TLS. The probe sends neither a setup code nor a login.
    connection = http.client.HTTPSConnection(
        str(address), port, timeout=3, context=ssl._create_unverified_context(),
    )
    try:
        connection.request('HEAD', '/admin/')
        response = connection.getresponse()
        if response.status == 302:
            route = response.getheader('Location')
            if route in SETUP_ROUTES or route == '/init':
                return route
            if route in ('/admin/inventaire', '/admin/devices', '/login') or (route and route.startswith('/login?')):
                return '/admin/'
        if response.status in (200, 401):
            return '/admin/'
    except (OSError, http.client.HTTPException):
        pass  # The service also owns the plain HTTP PXE listener.
    finally:
        connection.close()
    return None


def firewall_hint(ports):
    """Enterprise Linux runs firewalld: the console is unreachable until its ports are open."""
    firewall = shutil.which('firewall-cmd')
    # Exit status 1 means firewalld runs and the packaged service is not enabled.
    if not firewall or subprocess.run([firewall, '--quiet', '--query-service=pxe-tools'], timeout=10).returncode != 1:
        return
    print('Pare-feu actif. Pour ouvrir les ports de PXE Tools :')
    print('  sudo firewall-cmd --permanent --add-service=pxe-tools')
    for port in sorted(ports - {80, 443}):
        print(f'  sudo firewall-cmd --permanent --add-port={port}/tcp')
    print('  sudo firewall-cmd --reload')


def show_setup():
    endpoints = []
    sockets = listeners()
    for address, port in sockets:
        if route := setup_route(address, port):
            authority = str(address) if port == 443 else f'{address}:{port}'
            endpoints.append((address, route, f'https://{authority}{route}'))
    if not endpoints:
        raise RuntimeError(f'La console HTTPS est indisponible. Vérifiez systemctl status {SERVICE}.')

    pending = [endpoint for endpoint in endpoints if endpoint[1] in SETUP_ROUTES]
    resetting = [endpoint for endpoint in endpoints if endpoint[1] == '/init']
    choices = pending or resetting or endpoints
    code = None
    if pending:
        try:
            code = SETUP_CODE.read_text(encoding='ascii').strip()
        except (OSError, UnicodeError):
            raise RuntimeError('Le code de configuration est indisponible.') from None
        if not re.fullmatch(r'[0-9]{4}-[0-9]{4}|[0-9]{8}|[0-9]{4}(?:-[0-9]{4}){3}|[0-9]{16}|'
                            r'[0-9a-fA-F]{4}(?:-[0-9a-fA-F]{4}){2}|[0-9a-fA-F]{12}|[0-9a-fA-F]{48}', code):
            raise RuntimeError('Le code de configuration est invalide.')

    if pending:
        print('Configuration initiale')
    elif resetting:
        print('Réinitialisation en cours')
    else:
        print('Le compte initial est déjà configuré. Ouvrez la console HTTPS.')
    for _, _, url in [endpoint for endpoint in choices if not endpoint[0].is_loopback] or choices:
        fragment = f'#code={code}' if code is not None else ''
        print(f'  {url}{fragment}')
    if code is not None:
        print(f'Code de configuration\n  {code}')
    firewall_hint({port for _, port in sockets})


def configure_web_port(port):
    if not re.fullmatch(r'[0-9]{1,5}', port) or not 1 <= int(port) <= 65535:
        raise RuntimeError('Choisissez un port HTTPS entre 1 et 65535.')
    state = subprocess.check_output(
        ['/usr/bin/systemctl', 'show', '--property=ActiveState', '--value', SERVICE],
        text=True, timeout=5,
    ).strip()
    if state not in {'inactive', 'failed'}:
        raise RuntimeError('Utilisez les paramètres HTTPS de la console quand le service est actif.')
    result = subprocess.run(
        ['/usr/sbin/runuser', '-u', 'www-data', '--', BINARY, '--set-console-https-port', DB_CONF, port],
        capture_output=True, text=True, timeout=5,
    )
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or 'Impossible d’enregistrer le port HTTPS.')
    print(f'Port HTTPS {int(port)} enregistré pour le prochain démarrage de PXE Tools.')


def remote(arguments):
    """The command runs as the service account, which owns the database and the Vault file."""
    os.execv('/usr/sbin/runuser', ['runuser', '-u', 'www-data', '--', BINARY, '--remote-hosts', DB_CONF, *arguments])


def main():
    parser = argparse.ArgumentParser(prog='pxe-tools', description='Administration locale de PXE Tools')
    subcommands = parser.add_subparsers(dest='commande', required=True)
    subcommands.add_parser('setup', help='affiche le lien et le code de configuration')
    web_port = subcommands.add_parser('web-port', help='définit le port HTTPS pour le prochain démarrage')
    web_port.add_argument('port')
    # Listed for the help only: its arguments belong to the server binary.
    subcommands.add_parser('remote', help='configure un serveur que PXE Tools n’a pas installé', add_help=False)
    args, extra = parser.parse_known_args()
    if extra and args.commande != 'remote':
        parser.error(f'arguments inconnus : {" ".join(extra)}')
    if os.geteuid() != 0:
        command = {'setup': 'setup', 'remote': 'remote'}.get(args.commande, 'web-port PORT')
        parser.exit(1, f'Exécutez sudo pxe-tools {command} sur le serveur.\n')
    try:
        if args.commande == 'setup':
            show_setup()
        elif args.commande == 'remote':
            remote(sys.argv[2:])
        else:
            configure_web_port(args.port)
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f'{error}\n')


if __name__ == '__main__':
    main()
