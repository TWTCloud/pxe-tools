#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""A verified file stays the same until it is read again only where nobody else can write it."""
import subprocess
import sys

# stat(1) names. Network, FUSE and unknown filesystems are treated as shares.
LOCAL = {'ext2/ext3', 'xfs', 'btrfs', 'zfs', 'f2fs', 'tmpfs'}


def on_local_disk(path):
    result = subprocess.run(['stat', '-f', '-c', '%T', '--', path], capture_output=True, text=True)
    return result.returncode == 0 and result.stdout.strip() in LOCAL


if __name__ == '__main__':
    sys.exit(not on_local_disk(sys.argv[1]))
