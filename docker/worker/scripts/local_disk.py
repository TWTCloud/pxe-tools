#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""A verified file stays the same until it is read again only where nobody else can write it."""
import json
import os
from pathlib import Path
import subprocess
import sys

# Kernel names. Network, FUSE and unknown filesystems are treated as shares.
LOCAL = {'ext2', 'ext3', 'ext4', 'xfs', 'btrfs', 'zfs', 'f2fs', 'tmpfs'}


def on_local_disk(path):
    # Answered from the mount table, never by asking the path: the owner of a share chooses
    # where its links lead, and they would be followed to a local disk.
    result = subprocess.run(['findmnt', '--json', '--list', '--output', 'TARGET,FSTYPE'],
                            capture_output=True, text=True)
    if result.returncode:
        return False
    path, kind = Path(os.path.abspath(path)), None
    for mount in json.loads(result.stdout)['filesystems']:
        # Of the mounts listed over a path, the last one serves it.
        if path.is_relative_to(mount['target']):
            kind = mount['fstype']
    return kind in LOCAL


if __name__ == '__main__':
    sys.exit(not on_local_disk(sys.argv[1]))
