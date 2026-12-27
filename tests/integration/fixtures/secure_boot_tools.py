"""Stand-ins for sbsign and sbverify, which the test image does not provide."""

SIGNATURE = b' signed'

# Like the real tool, the stand-in only signs PE images.
SBSIGN = '''#!/usr/bin/env python3
import os, pathlib, sys
args = sys.argv[1:]
image = pathlib.Path(args[-1]).read_bytes()
if not image.startswith(b'MZ') or args[args.index('--key') + 1] != os.environ['MOK_DIR'] + '/MOK.key':
    sys.exit(1)
pathlib.Path(args[args.index('--output') + 1]).write_bytes(image + b' signed')
'''
SBVERIFY = '''#!/usr/bin/env python3
import pathlib, sys
sys.exit(not pathlib.Path(sys.argv[-1]).read_bytes().endswith(b' signed'))
'''


def install(directory):
    for name, script in (('sbsign', SBSIGN), ('sbverify', SBVERIFY)):
        tool = directory / name
        tool.write_text(script, encoding='ascii')
        tool.chmod(0o755)
