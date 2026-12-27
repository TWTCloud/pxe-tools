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
    path = Path(os.path.abspath(path))
    mounts = [mount for mount in json.loads(result.stdout)['filesystems'] if path.is_relative_to(mount['target'])]
    if not mounts:
        return False
    # The table is not sorted by depth, and a later mount can hide a deeper one:
    # both the last and the deepest mount listed over the path have to be local.
    deepest = max(reversed(mounts), key=lambda mount: len(Path(mount['target']).parts))
    return {mounts[-1]['fstype'], deepest['fstype']} <= LOCAL


if __name__ == '__main__':
    sys.exit(not on_local_disk(sys.argv[1]))
