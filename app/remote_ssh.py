#!/usr/bin/python3 -I
# SPDX-License-Identifier: LGPL-3.0-only
"""The SSH program given to Ansible for a server TWT Deploy did not install.

It hands the command and its three streams to the session opened by the worker, and returns the
status of SSH. A request about a shared connection (-O) only closes the one of the session: the next
command opens another. It is shipped with the application: a container mounts /dev/shm without execution."""
import json
import os
import socket
import sys


def run(arguments: list[str]) -> int:
    start = arguments.index('--session')
    path, host = arguments[start + 1:start + 3]
    command = arguments[start + 3:]
    if command[-3:] == ['-O', 'check', host]:
        return 0
    if command[-3:] == ['-O', 'stop', host]:
        request = None
    elif len(command) >= 2 and command[-2] == host:
        request = command[-1]
    else:
        print(f'TWT Deploy : cette exécution ne peut joindre que {host}.', file=sys.stderr)
        return 255
    directory, address = os.path.split(path)
    os.chdir(directory)
    with socket.socket(socket.AF_UNIX) as channel:
        channel.connect(address)
        socket.send_fds(channel, [b'\0'], [0, 1, 2])
        channel.sendall(json.dumps(request, ensure_ascii=False).encode('utf-8', 'surrogateescape') + b'\n')
        with channel.makefile('rb') as reply:
            return int(reply.readline(4) or b'255')


if __name__ == '__main__':
    try:
        sys.exit(run(sys.argv[1:]))
    except (OSError, ValueError) as error:
        print(f'TWT Deploy : connexion au serveur interrompue ({error}).', file=sys.stderr)
        sys.exit(255)
