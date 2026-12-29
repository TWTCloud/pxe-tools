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
PUBLISHED_VERSIONS = {'0.8.3-beta1': '0.8.3-beta.1', '0.9.0-beta1': '0.9.0-beta1.r441.g3124c31'}


def require_amd64():
    if platform.machine() not in ('x86_64', 'amd64'):
        raise Refusal('L’image officielle de TWT Cast est disponible uniquement sur Linux AMD64.')


def validate(values):
    require_amd64()
    if len(values['admin_email']) > 254:
        raise Refusal('Renseignez une adresse e-mail de 254 caractères au maximum.')


def services(app):
    require_amd64()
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
    require_amd64()
    data = app.path / APP_DATA
    certificate = data / 'server.pem'
    if first_password:
        data.chmod(0o700)
        os.chown(data, UID, UID)
    app.command('up', '-d', 'controller')
    if first_password:
        # Both published versions initialize SQLite before creating setup.code.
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
    if version.strip() != PUBLISHED_VERSIONS[app.state['version']]:
        raise Refusal('TWT Cast n’annonce pas la version attendue.')


def reset(app, password):
    app.cli('controller', *binary(app), 'reset-password', '--', app.login, data=password + '\n')


def before_restore(app):
    require_amd64()
    app.command('run', '--rm', '--no-deps', '-T', 'controller', *binary(app), 'restore-invalidate')
