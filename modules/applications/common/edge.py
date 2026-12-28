# SPDX-License-Identifier: AGPL-3.0-only
import ssl

from runtime import NETWORK, PROJECT, Refusal, compose, hostname, private_json, request, run, save, service, wait_for, write


def caddyfile(routes, mode):
    lines = ['{', '    skip_install_trust', '}']
    for app_id, route in sorted(routes.items()):
        host = route['hostname']
        address = f'http://{host}:8080' if mode == 'behind' else host
        lines.append(f'{address} {{')
        if mode == 'lan':
            lines.append('    tls internal')
        if route['deny']:
            lines.extend([f'    @setup path_regexp {route["deny"]}', '    respond @setup 404'])
        lines.append(f'    reverse_proxy {app_id}:{route["port"]} {{')
        if mode == 'behind':
            lines.append('        header_up X-Forwarded-Proto https')
        lines.extend(['    }', '}'])
    return '\n'.join(lines) + '\n'


def listeners(config):
    if config['mode'] == 'behind':
        return [f'{config["bind"]}:8080:8080']
    if config['mode'] == 'lan':
        return [f'{config["bind"]}:80:80', f'{config["bind"]}:443:443']
    return ['80:80', '443:443']


class Edge:
    def __init__(self, root):
        self.path = root / 'caddy'
        self.index = self.path / 'routes.json'
        self.config = self.path / 'facade.json'
        self.file = self.path / 'etc/Caddyfile'

    def routes(self):
        return private_json(self.index) if self.index.exists() else {}

    def check(self, app_id, host, config):
        if not hostname(host) or (config['mode'] == 'public' and '.' not in host):
            raise Refusal('Renseignez un nom d’hôte valide pour la façade choisie.')
        if self.config.exists() and config != private_json(self.config)['facade']:
            raise Refusal('La façade de cette machine utilise déjà un autre réglage.')
        if any(route['hostname'] == host and other != app_id for other, route in self.routes().items()):
            raise Refusal('Cette adresse est déjà utilisée par une application.')

    def ensure(self, config, image):
        saved = {'facade': config, 'image': image}
        if not self.config.exists():
            for directory in (self.file.parent, self.path / 'data', self.path / 'config'):
                directory.mkdir(parents=True, exist_ok=True)
        else:
            saved = private_json(self.config)
        if run(['docker', 'network', 'inspect', NETWORK], check=False).returncode:
            run(['docker', 'network', 'create', NETWORK])
        save(self.path / 'compose.json', {
            'services': {'caddy': service(saved['image'], [
                './etc:/etc/caddy:ro', './data:/data', './config:/config',
            ], ports=listeners(saved['facade']), networks=['edge'])},
            'networks': {'edge': {'external': True, 'name': NETWORK}},
        })
        if not self.file.exists():
            write(self.file, caddyfile(self.routes(), config['mode']))
        compose(self.path, PROJECT, 'up', '-d', '--wait', '--wait-timeout', '30')
        save(self.config, saved)

    def route(self, app_id, entry):
        routes = self.routes()
        if not self.config.exists() or not self.file.exists():
            return
        mode = private_json(self.config)['facade']['mode']
        if entry is None:
            routes.pop(app_id, None)
        else:
            routes[app_id] = entry
        previous = self.file.read_text()
        candidate = caddyfile(routes, mode)
        if candidate != previous:
            write(self.file, candidate)
            try:
                compose(self.path, PROJECT, 'exec', '-T', 'caddy', 'caddy', 'reload',
                        '--config', '/etc/caddy/Caddyfile', '--adapter', 'caddyfile')
            except Exception:
                write(self.file, previous)
                raise
        save(self.index, routes)

    def verify(self, route, config, path, progress):
        host = route['hostname']
        address = '127.0.0.1' if config['mode'] == 'public' else config['bind']
        if config['mode'] == 'behind':
            progress('certificat', 'delegue')
            port, context = 8080, None
        else:
            port = 443
            progress('certificat', 'en_cours')

            def tls_context():
                if config['mode'] == 'lan':
                    return ssl.create_default_context(cafile=self.path / 'data/caddy/pki/authorities/local/root.crt')
                return ssl.create_default_context()

            wait_for(lambda: request(address, port, host, path, tls_context(), 'HEAD')[0] < 500,
                     120, 'Le certificat de la façade est indisponible.')
            context = tls_context()
            progress('certificat')

        progress('controle', 'en_cours')
        wait_for(lambda: request(address, port, host, path, context)[0] == 200,
                 20, 'La page de connexion ne répond pas via la façade.')
        progress('controle')
