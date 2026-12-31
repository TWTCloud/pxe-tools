# SPDX-License-Identifier: AGPL-3.0-only
import os
import platform

from runtime import Refusal, service, wait_for, write

PORT = 8080
LOGIN_PATH = '/login'
DENY = r'(?i)^/+(setup|signup)([/.;]|$)'
STEPWISE = False
DATA_SERVICE = 'controller'
APP_DATA = 'data/twt-cast'
APP_DIR = '/var/lib/display-control'
CONTROLLER_PORT = 8780
UID = 1000
LEGACY_VERSION = '0.8.3-beta1'
PUBLISHED_VERSIONS = {
    'amd64': {
        LEGACY_VERSION: '0.8.3-beta.1',
        '0.9.0-beta1': '0.9.0-beta1.r441.g3124c31',
    },
    'arm64': {
        '0.9.0-beta1.arm64.r1.gd53de9c': '0.9.0-beta1.arm64.r1.gd53de9c',
        '0.9.0-beta1.arm64.r2.gf1b36ab': '0.9.0-beta1.arm64.r2.gf1b36ab',
    },
}


def host_architecture():
    machine = platform.machine()
    if machine in ('x86_64', 'amd64'):
        return 'amd64'
    if machine in ('aarch64', 'arm64'):
        return 'arm64'
    raise Refusal('La recette TWT Cast requiert une cible AMD64 ou ARM64.')


def expected_version(app):
    architecture = host_architecture()
    version = app.state['version']
    expected = PUBLISHED_VERSIONS[architecture].get(version)
    if expected is None:
        raise Refusal(f'La version TWT Cast {version} ne correspond pas à la cible {architecture.upper()}.')
    image = app.manifest['images']['web'].get(version)
    if image is None or app.state['images']['web'] != image:
        raise Refusal('L’image TWT Cast ne correspond pas à la version épinglée dans la recette.')
    return expected


def validate(values):
    host_architecture()
    if len(values['admin_email']) > 254:
        raise Refusal('Renseignez une adresse e-mail de 254 caractères au maximum.')


def services(app):
    expected_version(app)
    host = app.values['hostname']
    config = app.path / 'support/Caddyfile'
    # The controller listens in HTTPS only. The inner proxy is attached to the
    # shared edge, while only its private network can reach the controller.
    write(config, f'''{{
    auto_https off
}}
:{PORT} {{
    reverse_proxy https://controller:{CONTROLLER_PORT} {{
        header_up Host {host}
        transport http {{
            tls_server_name {host}
            tls_trust_pool file /etc/caddy/controller.pem
        }}
    }}
}}
''')
    # SIGINT lets the previous Python release finish its shutdown handler too.
    return {
        'controller': service(app.state['images']['web'], [f'./{APP_DATA}:{APP_DIR}'], {
            'DISPLAY_ROLE': 'server',
            'DISPLAY_DATA_DIR': APP_DIR,
            'DISPLAY_PUBLIC_URL': app.url,
            'DISPLAY_PUBLIC_HOST': host,
            'DISPLAY_SERVER_PORT': CONTROLLER_PORT,
            'DISPLAY_SIGNUP_ENABLED': 'false',
            'DISPLAY_MQTT_ENABLED': 'false',
        }, init=True, stop_signal='SIGINT', security_opt=['no-new-privileges:true']),
        'web': service(app.state['images']['caddy'], ['./support:/etc/caddy:ro'],
                       security_opt=['no-new-privileges:true']),
    }


def binary(app):
    if app.state['version'] == LEGACY_VERSION:
        return ('python3', '-m', 'display_control')
    return ('/usr/local/bin/twt-cast',)


def start(app, first_password, upgrade):
    expected = expected_version(app)
    data = app.path / APP_DATA
    certificate = data / 'server.pem'
    if first_password:
        data.chmod(0o700)
        os.chown(data, UID, UID)
    app.command('up', '-d', 'controller')
    if first_password:
        # The controller initializes SQLite before creating setup.code.
        wait_for(lambda: (data / 'setup.code').is_file(), 90,
                 'TWT Cast n’a pas préparé sa base de données privée.')
        app.cli('controller', *binary(app), 'create-account', app.login, data=first_password + '\n')
        app.command('restart', 'controller')
    wait_for(certificate.is_file, 30, 'Le contrôleur TWT Cast ne fournit pas son certificat TLS.')
    write(app.path / 'support/controller.pem', certificate.read_text(encoding='ascii'))
    app.command('up', '-d', 'web')

    def ready():
        code, _ = app.http(LOGIN_PATH)
        return code == 200 and not (data / 'setup.code').exists()

    wait_for(ready, 90, 'TWT Cast n’ouvre pas la page de connexion privée avec le certificat attendu.')
    if app.state['version'] == LEGACY_VERSION:
        version = app.cli('controller', 'python3', '-c', 'from display_control import __version__; print(__version__)')
    else:
        version = app.cli('controller', *binary(app), '--version')
    if version.strip() != expected:
        raise Refusal('TWT Cast n’annonce pas la version attendue.')


def reset(app, password):
    expected_version(app)
    app.cli('controller', *binary(app), 'reset-password', '--', app.login, data=password + '\n')


def before_restore(app):
    expected_version(app)
    app.command('run', '--rm', '--no-deps', '-T', 'controller', *binary(app), 'restore-invalidate')
