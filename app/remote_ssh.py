#!/usr/bin/python3 -I
# SPDX-License-Identifier: LGPL-3.0-only
"""The SSH program given to Ansible for a server PXE Tools did not install.

It hands the command and its three streams to the session opened by the worker, and returns the
status of SSH. It is shipped with the application: a container mounts /dev/shm without execution."""
import json
import os
import socket
import sys


def run(arguments: list[str]) -> int:
    start = arguments.index('--session')
    path, host = arguments[start + 1:start + 3]
    command = arguments[start + 3:]
    # Another server, or a request about a shared connection: this session has neither.
    if len(command) < 2 or command[-2] != host:
        return 255
    directory, address = os.path.split(path)
    os.chdir(directory)
    with socket.socket(socket.AF_UNIX) as channel:
        channel.connect(address)
        socket.send_fds(channel, [b'\0'], [0, 1, 2])
        channel.sendall(json.dumps(command[-1]).encode() + b'\n')
        with channel.makefile('rb') as reply:
            return int(reply.readline(4) or b'255')


if __name__ == '__main__':
    try:
        sys.exit(run(sys.argv[1:]))
    except (OSError, ValueError):
        sys.exit(255)
