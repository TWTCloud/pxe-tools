"""A stand-in for stat(1) that reports one directory as a network share."""

STAT = '''#!/usr/bin/env python3
import os, shutil, sys
args = sys.argv[1:]
if args[:3] == ['-f', '-c', '%T']:
    share = os.environ.get('PXE_FAKE_NETWORK_SHARE')
    print('nfs' if share and args[-1].startswith(share) else 'ext2/ext3')
else:
    others = [folder for folder in os.environ['PATH'].split(os.pathsep) if folder != os.path.dirname(__file__)]
    os.execv(shutil.which('stat', path=os.pathsep.join(others)), ['stat', *args])
'''


def install(directory):
    tool = directory / 'stat'
    tool.write_text(STAT, encoding='ascii')
    tool.chmod(0o755)
