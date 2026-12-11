#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Serve two synthetic local Git repositories over HTTPS for integration tests."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import ssl
import subprocess
import sys
from urllib.parse import urlsplit


def prepare_repositories(root):
    bare = root/'branches.git'
    empty = root/'empty.git'
    for path in (bare, empty):
        subprocess.run(['git', 'init', '--bare', '--initial-branch=stable', path], capture_output=True, check=True)
    git = ['git', '--git-dir', bare]
    tree = subprocess.check_output([*git, 'mktree'], input=b'').decode().strip()
    commit = subprocess.check_output(
        [*git, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', 'commit-tree', tree, '-m', 'Fixture'],
    ).decode().strip()
    for branch in ('stable', 'release/next'):
        subprocess.run([*git, 'update-ref', f'refs/heads/{branch}', commit], check=True)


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
