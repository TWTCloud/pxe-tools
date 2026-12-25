"""A stand-in for findmnt(8): a local root, and one directory mounted from the network."""

FINDMNT = '''#!/usr/bin/env python3
import json, os
mounts = [('/', 'ext4')]
share = os.environ.get('PXE_FAKE_NETWORK_SHARE')
if share:
    # A share mounted over a local directory: both are listed, and the last one serves the path.
    mounts += [(share, 'ext4'), (share, 'nfs4')]
print(json.dumps({'filesystems': [{'target': target, 'fstype': kind} for target, kind in mounts]}))
'''


def install(directory):
    tool = directory / 'findmnt'
    tool.write_text(FINDMNT, encoding='ascii')
    tool.chmod(0o755)
