#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Serve synthetic local Git repositories over HTTPS for integration tests."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import ssl
import subprocess
import sys
from urllib.parse import urlsplit


def prepare_repositories(root):
    for path in (root/'branches.git', root/'empty.git', root/'legacy.git', root/'invalid.git'):
        subprocess.run(['git', 'init', '--bare', '--initial-branch=stable', path], capture_output=True, check=True)

    def profile(name):
        return json.dumps({'schema_version': 1, 'name': name, 'presets_path': 'models',
                           'paths': ['models', 'site.yml'], 'playbooks': {'debian': 'site.yml'}}).encode()

    def branch(repository, name, files, directories=()):
        git = ['git', '--git-dir', root/repository]

        def tree(blobs, children=()):
            entries = bytearray()
            for label, content in blobs.items():
                blob = subprocess.check_output([*git, 'hash-object', '-w', '--stdin'], input=content).strip()
                entries.extend(b'100644 blob ' + blob + b'\t' + label.encode() + b'\n')
            for label, children_blobs in children:
                entries.extend(b'040000 tree ' + tree(children_blobs) + b'\t' + label.encode() + b'\n')
            return subprocess.check_output([*git, 'mktree'], input=entries).strip()

        revision = subprocess.check_output(
            [*git, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid',
             'commit-tree', tree(files, directories).decode(), '-m', 'Fixture'],
        ).decode().strip()
        subprocess.run([*git, 'update-ref', f'refs/heads/{name}', revision], check=True)

    playbook = {'site.yml': b'---\n[]\n'}
    standard = ('.pxe-tools', {'repository.json': profile('Debian du banc')})
    branch('branches.git', 'stable', playbook, (standard, ('pxe', {'special.json': profile('Profil spécial')})))
    branch('branches.git', 'release/next', {**playbook, 'pxe-profile.json': profile('Recette suivante')}, (standard,))
    branch('legacy.git', 'stable', playbook)
    branch('invalid.git', 'stable', {'pxe-profile.json': b'{"schema_version": 0}'})


def git_server(root, host, certificate, key):
    class GitHTTP(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def serve_git(self):
            route = urlsplit(self.path)
            size = int(self.headers.get('Content-Length', '0'))
            payload = self.rfile.read(size) if size else b''
            response = subprocess.run(['git', 'http-backend'], input=payload, capture_output=True, check=True, env={
                **os.environ, 'GIT_PROJECT_ROOT': str(root), 'GIT_HTTP_EXPORT_ALL': '1',
                'PATH_INFO': route.path, 'QUERY_STRING': route.query, 'REQUEST_METHOD': self.command,
                'CONTENT_TYPE': self.headers.get('Content-Type', ''), 'CONTENT_LENGTH': str(size),
                'HTTP_GIT_PROTOCOL': self.headers.get('Git-Protocol', ''),
            }).stdout
            header, data = response.split(b'\r\n\r\n', 1)
            fields = dict(line.decode().split(': ', 1) for line in header.split(b'\r\n'))
            self.send_response(int(fields.pop('Status', '200').split()[0]))
            fields['Content-Length'] = str(len(data))
            for name, value in fields.items():
                self.send_header(name, value)
            self.end_headers()
            self.wfile.write(data)

        do_GET = serve_git
        do_POST = serve_git

    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(certificate, key)
    server = ThreadingHTTPServer((host, 0), GitHTTP)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    return server


if __name__ == '__main__':
    root, host, certificate, key = sys.argv[1:]
    root = Path(root).resolve(strict=True)
    prepare_repositories(root)
    with git_server(root, host, certificate, key) as server:
        print(server.server_port, flush=True)
        server.serve_forever()
