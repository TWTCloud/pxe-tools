#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Stand in for curl and gpgv during the isolated Proxmox catalogue test."""
from hashlib import sha256
import os
from pathlib import Path
import sys

fixture = Path(os.environ["PXE_TEST_PROXMOX_CATALOG"])
if Path(sys.argv[0]).name == "curl":
    url = sys.argv[-1]
    root = "https://download.proxmox.com/iso/"
    name = url.removeprefix(root)
    if not url.startswith(root) or name not in ("SHA256SUMS", "SHA256SUMS.asc"):
        sys.exit(22)
    sys.stdout.buffer.write((fixture / name).read_bytes())
elif Path(sys.argv[0]).name == "gpgv":
    assert sys.argv[1] == "--homedir" and sys.argv[3] == "--keyring"
    key, signature, index = map(Path, sys.argv[4:])
    assert key.read_bytes() == (fixture / "pxe-proxmox-release.gpg").read_bytes()
    sys.exit(0 if signature.read_text().strip() == sha256(index.read_bytes()).hexdigest() else 1)
else:
    sys.exit(2)
