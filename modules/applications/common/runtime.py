# SPDX-License-Identifier: AGPL-3.0-only
import http.client
import ipaddress
import json
import os
import re
import socket
import stat
import subprocess
import tarfile
import tempfile
import time
from pathlib import Path
from urllib.parse import quote

PROJECT = 'pxe-tools-applications'
NETWORK = PROJECT + '-web'
SYSTEM = os.environ.get('PXE_APPLICATIONS_RUNTIME', 'debian')
ENGINE = 'podman' if SYSTEM == 'fedora' else 'docker'
COMPOSE = {'debian': ['docker-compose'], 'ubuntu': ['docker', 'compose'], 'fedora': ['podman-compose']}[SYSTEM]
PRIVATE_NETWORKS = tuple(map(ipaddress.ip_network, ('10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16', '127.0.0.0/8')))


class Refusal(Exception):
    pass


def private_json(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd) as stream:
        mode = os.fstat(stream.fileno()).st_mode
        if not stat.S_ISREG(mode) or stat.S_IMODE(mode) != 0o600:
            raise Refusal('Le fichier JSON doit être un fichier ordinaire de droits 0600.')
        return json.load(stream)


def write(path, content):
    if path.exists() and path.read_text() == content:
        return
    with tempfile.NamedTemporaryFile(mode='w', dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(content)
            stream.flush()
            os.fsync(stream.fileno())
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def save(path, data):
    write(path, json.dumps(data, ensure_ascii=False, indent=2) + '\n')


def run(args, *, data=None, check=True, timeout=180):
    # The caller receives useful stdout for probes and stderr for private diagnostics.
    return subprocess.run(
        [str(arg) for arg in args], input=data or '', text=True, timeout=timeout,
        capture_output=True, check=check,
    )


def project_logs(project):
    try:
        containers = run([ENGINE, 'ps', '-aq', '--filter', f'label=com.docker.compose.project={project}'],
                         timeout=5).stdout.splitlines()
    except (OSError, UnicodeError, subprocess.SubprocessError):
        return 'Impossible de lister les conteneurs du projet.'
    logs = []
    for container in containers:
        try:
            result = run([ENGINE, 'logs', '--tail', '30', container], check=False, timeout=5)
            logs.append(f'Conteneur {container}\n{result.stdout}{result.stderr}')
        except (OSError, UnicodeError, subprocess.SubprocessError):
            logs.append(f'Journaux indisponibles pour le conteneur {container}.')
    return '\n'.join(logs) or 'Aucun conteneur trouvé pour le projet.'


def setting_secrets(fields, values):
    return {values[field['name']] for field in fields
            if field.get('secret') and isinstance(values.get(field['name']), str) and values[field['name']]}


def state_secrets(fields, state):
    state = state or {}
    return setting_secrets(fields, state.get('settings', {})) | {
        state[key] for key in ('db_password', 'app_key') if isinstance(state.get(key), str) and state[key]
    }


def redact(text, secrets):
    variants = {variant for value in secrets if value for variant in (
        value, quote(value, safe='', errors='surrogatepass'), json.dumps(value)[1:-1],
        json.dumps(value, ensure_ascii=False)[1:-1], value.replace('$', '$$'),
    )}
    if not variants:
        return text
    pattern = '|'.join(map(re.escape, sorted(variants, key=len, reverse=True)))
    return re.sub(pattern, '***', text)


def compose(directory, project, *args, **kwargs):
    command = [*COMPOSE, '--project-name', project, '-f', directory / 'compose.json']
    return run([*command, *args], **kwargs)


def start_services(directory, project, timeout, *units):
    if ENGINE == 'docker':
        compose(directory, project, 'up', '-d', '--wait', '--wait-timeout', str(timeout), *units)
        return
    compose(directory, project, 'up', '-d', *units)

    def ready():
        for unit in units:
            container = compose(directory, project, 'ps', '-q', unit).stdout.strip()
            if not container:
                return False
            state = json.loads(run([ENGINE, 'inspect', container]).stdout)[0]['State']
            health = state.get('Health') or state.get('Healthcheck')
            if not state['Running'] or (health and health['Status'] not in ('', 'healthy')):
                return False
        return True

    wait_for(ready, timeout, 'Les conteneurs ne sont pas prêts.')


def wait_for(probe, timeout, failure):
    deadline = time.monotonic() + timeout
    while True:
        try:
            if probe():
                return
        except (OSError, http.client.HTTPException, ValueError):
            pass
        if time.monotonic() >= deadline:
            raise Refusal(failure)
        time.sleep(2)


def request(address, port, hostname, path, context=None, method='GET'):
    if context is None:
        connection = http.client.HTTPConnection(address, port, timeout=4)
    else:
        connection = http.client.HTTPSConnection(hostname, port, timeout=4, context=context)
        connection._create_connection = lambda _, timeout, source_address: (
            socket.create_connection((address, port), timeout, source_address)
        )
    try:
        connection.request(method, path, headers={'Host': hostname, 'X-Forwarded-Proto': 'https'})
        response = connection.getresponse()
        return response.status, response.read(2**20)
    finally:
        connection.close()


def hostname(value):
    labels = value.split('.')
    return len(value) <= 253 and all(
        re.fullmatch(r'[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?', label) for label in labels
    ) and not labels[-1].isdigit()


def settings(fields, values):
    if not isinstance(values, dict) or values.keys() - {field['name'] for field in fields}:
        raise Refusal('Les réglages contiennent un champ inconnu.')
    result = {}
    for field in fields:
        name, kind = field['name'], field['type']
        value = values.get(name, field['default'])
        if isinstance(value, str) and kind == 'hostname':
            value = value.lower()
        valid = value is None and not field['required']
        if type(value) is str and kind in ('string', 'email', 'hostname', 'select'):
            valid = bool(value.strip()) and len(value) <= 4096 and all(ord(ch) >= 32 for ch in value)
            if kind == 'hostname':
                valid = valid and hostname(value)
            if kind == 'email':
                valid = valid and bool(re.fullmatch(r'[^@\s]+@[^@\s]+\.[^@\s]+', value))
            if kind == 'select':
                valid = valid and value in field['choices']
            if 'pattern' in field:
                valid = valid and bool(re.fullmatch(field['pattern'], value))
        if type(value) is bool and kind == 'boolean':
            valid = True
        if type(value) is int and kind == 'integer':
            valid = field.get('min', value) <= value <= field.get('max', value)
        if type(value) is list and kind == 'list':
            valid = all(isinstance(item, str) and item in field['choices'] for item in value)
            valid = valid and len(value) == len(set(value))
        if not valid:
            raise Refusal(f'Vérifiez le champ « {name} ».')
        result[name] = value
    return result


def facade(value):
    if not isinstance(value, dict) or value.keys() - {'mode', 'bind'}:
        raise Refusal('Vérifiez les réglages de la façade.')
    mode, address = value.get('mode'), value.get('bind')
    if mode == 'public' and address is None:
        return {'mode': mode, 'bind': '0.0.0.0'}
    if mode == 'behind' and address is None:
        address = '127.0.0.1'
    if mode in ('lan', 'behind') and isinstance(address, str):
        try:
            ip = ipaddress.IPv4Address(address)
            if any(ip in network and ip not in (network.network_address, network.broadcast_address)
                   for network in PRIVATE_NETWORKS):
                return {'mode': mode, 'bind': str(ip)}
        except (ipaddress.AddressValueError, TypeError):
            pass
    raise Refusal('Choisissez une façade publique, locale ou derrière un serveur web. '
                  'Pour une écoute privée, fournissez une adresse IPv4 de la machine.')


def environment(values):
    # Compose interpolates dollars even when the configuration file is JSON.
    return {key: str(value).replace('$', '$$') for key, value in values.items()}


def service(image, volumes=(), variables=None, **options):
    if ENGINE == 'podman':
        # Les conteneurs d’initialisation et le service utilisent les mêmes dossiers.
        volumes = [volume + (',z' if volume.endswith(':ro') else ':z') for volume in volumes]
        name = image.split(':', 1)[0].split('/')
        image = 'docker.io/' + ('library/' if len(name) == 1 else '') + image
    return dict(image=image, restart='unless-stopped', volumes=list(volumes),
                environment=environment(variables or {}), **options)


def healthcheck(*args):
    return dict(test=['CMD', *args], interval='2s', timeout='3s', retries=45)


def postgres(app, major):
    # Official images changed the volume layout with PostgreSQL 18.
    volume = '/var/lib/postgresql' if major >= 18 else '/var/lib/postgresql/data'
    return service(app.state['images']['db'], [f'./data/db:{volume}'], {
        'POSTGRES_DB': 'app', 'POSTGRES_USER': 'app', 'POSTGRES_PASSWORD': app.state['db_password'],
    }, healthcheck=healthcheck('pg_isready', '-h', '127.0.0.1', '-U', 'app', '-d', 'app'))


def archive(source, destination):
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination.parent) as stream:
        run(['tar', '-cf', stream.name, '-C', source, '.'], timeout=3600)
        os.fsync(stream.fileno())
        # Publish only a complete archive and never overwrite an existing backup.
        os.link(stream.name, destination)


def extract(source, destination):
    fd = os.open(source, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, 'rb') as stream:
        info = os.fstat(stream.fileno())
        if not stat.S_ISREG(info.st_mode) or stat.S_IMODE(info.st_mode) != 0o600 or info.st_uid != os.geteuid():
            raise Refusal('La sauvegarde doit appartenir au compte qui restaure et avoir les droits 0600.')
        with tarfile.open(fileobj=stream, mode='r:') as backup:
            # Validate paths, links and member types while retaining database UID/GID and modes.
            def preserve_data(member, directory):
                tarfile.data_filter(member, directory)
                return tarfile.tar_filter(member, directory)

            backup.extractall(destination, numeric_owner=True, filter=preserve_data)
